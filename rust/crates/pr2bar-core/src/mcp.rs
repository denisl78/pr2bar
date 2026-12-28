//! A small MCP server over stdin/stdout, started with `pr2bar --mcp`.
//! It edits the shared list only. It has no access to the tokens.

use crate::link::PrLink;
use crate::models::{AppState, Group, TrackedPr, now};
use crate::session::AgentSession;
use crate::store::Store;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::time::{Duration, Instant};

/// The request handed to the updated program when this one switches to it.
const HANDED_OVER: &str = "PR2BAR_MCP_REQUEST";
/// How many times this server has switched, so that it can never keep switching.
const SWITCHES: &str = "PR2BAR_MCP_SWITCHES";

/// After an update, agents keep running the old program until their session restarts. Instead, the server switches
/// itself to the updated program between two requests: same process, same pipes to the agent, same session details,
/// so the agent notices nothing. It keeps nothing in memory between requests, so nothing is lost.
#[cfg(target_os = "linux")]
fn replace_if_updated(request: &str) {
    use std::os::unix::process::CommandExt;
    let Ok(exe) = std::fs::read_link("/proc/self/exe") else { return };
    let exe = exe.to_string_lossy().into_owned();
    // Replaced while it ran: Linux shows the old program as deleted. The new one is at the same path.
    let Some(path) = exe.strip_suffix(" (deleted)") else { return };
    let switches: u32 = std::env::var(SWITCHES).ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    if switches >= 5 || !std::path::Path::new(path).is_file() {
        return;
    }
    let error = std::process::Command::new(path)
        .args(std::env::args_os().skip(1))
        .env(HANDED_OVER, request)
        .env(SWITCHES, (switches + 1).to_string())
        .exec();
    // Only reached when the switch failed: this one carries on.
    eprintln!("pr2bar: couldn't switch to the updated program: {error}");
}

#[cfg(all(unix, not(target_os = "linux")))]
fn replace_if_updated(_: &str) {}

const PROTOCOLS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

pub struct McpServer {
    store: Store,
    /// Where this server was started from: the coding agent session that uses it.
    session: Option<AgentSession>,
}

enum ToolError {
    /// Shown to the agent as is.
    Message(String),
    Io(io::Error),
}

impl From<io::Error> for ToolError {
    fn from(e: io::Error) -> Self {
        ToolError::Io(e)
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, ToolError> {
    Err(ToolError::Message(message.into()))
}

type Object = Map<String, Value>;

impl McpServer {
    pub fn new(store: Store, session: Option<AgentSession>) -> McpServer {
        McpServer { store, session }
    }

    /// Answers one JSON-RPC message per line until stdin closes.
    pub fn run(&self) -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        let mut reply = |request: &str| -> io::Result<()> {
            if let Some(reply) = self.handle(request) {
                writeln!(stdout, "{reply}")?;
                stdout.flush()?;
            }
            Ok(())
        };
        // The request the program this one replaced had received, handed over with the switch.
        if let Ok(request) = std::env::var(HANDED_OVER) {
            reply(&request)?;
        }
        #[cfg(unix)]
        {
            use std::os::fd::FromRawFd;
            // Its own buffer over the agent's pipe, rather than stdin's, to know whether more requests already wait.
            // SAFETY: descriptor 0 is the agent's pipe, open for as long as this process runs, and used only here.
            let pipe: &'static std::fs::File = Box::leak(Box::new(unsafe { std::fs::File::from_raw_fd(0) }));
            let mut input = io::BufReader::new(pipe);
            let mut line = String::new();
            loop {
                line.clear();
                if input.read_line(&mut line)? == 0 {
                    return Ok(());
                }
                let request = line.trim_end_matches(['\r', '\n']);
                if request.trim().is_empty() {
                    continue;
                }
                // Nothing else waits, so the updated program can take over from here, starting with this request.
                if input.buffer().is_empty() {
                    replace_if_updated(request);
                }
                reply(request)?;
            }
        }
        #[cfg(not(unix))]
        {
            for line in io::stdin().lock().lines() {
                let line = line?;
                if !line.trim().is_empty() {
                    reply(&line)?;
                }
            }
            Ok(())
        }
    }

    /// The reply to one message, or None for a notification.
    pub fn handle(&self, line: &str) -> Option<String> {
        let Ok(Value::Object(message)) = serde_json::from_str::<Value>(line) else {
            return Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "Parse error"}}).to_string());
        };
        let id = message.get("id").filter(|v| !v.is_null())?.clone(); // none: a notification
        let method = message.get("method")?.as_str()?; // none: a reply we never asked for
        let empty = Value::Object(Object::new());
        let params = message.get("params").filter(|p| p.is_object()).unwrap_or(&empty);
        let ok = |result: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string());
        let error = |code: i32, text: String| Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}}).to_string());

        match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or("");
                let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOLS[PROTOCOLS.len() - 1] };
                ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "pr2bar", "title": "pr2bar", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": INSTRUCTIONS,
                }))
            }
            "ping" => ok(json!({})),
            "tools/list" => ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                let args = params["arguments"].as_object().cloned().unwrap_or_default();
                match self.call(name, &args) {
                    None => error(-32602, format!("Unknown tool: {name}")),
                    Some(Ok(mut result)) => {
                        // A server from before an update: say so, so that the agent can tell the user.
                        if crate::outdated::this_one_is_outdated() {
                            if let Some(out) = result.as_object_mut() {
                                out.insert("restart_needed".into(), "pr2bar was updated after this session started. Restart this session to use the new version; until then, changes made here may leave out what the new version keeps.".into());
                            }
                        }
                        ok(text_result(&result))
                    }
                    Some(Err(ToolError::Message(m))) => ok(json!({"content": [{"type": "text", "text": m}], "isError": true})),
                    Some(Err(ToolError::Io(e))) => ok(json!({
                        "content": [{"type": "text", "text": format!("Could not read or save the list: {e}")}], "isError": true
                    })),
                }
            }
            _ => error(-32601, format!("Method not found: {method}")),
        }
    }

    /// None means there is no tool with this name.
    fn call(&self, name: &str, args: &Object) -> Option<Result<Value, ToolError>> {
        let result = match name {
            "list_prs" => self.list_prs(args),
            "add_prs" => self.add_prs(args),
            "link_session" => self.link_session(args),
            "wait_for" => self.wait_for(args),
            "remove_prs" => self.remove_prs(args),
            "move_prs" => self.move_prs(args),
            "rename_group" => self.rename_group(args),
            "remove_group" => self.remove_group(args),
            "clear_merged" => self.clear_merged(args),
            "refresh_prs" => self.refresh_prs(args),
            "list_comments" => self.list_comments(args),
            _ => return None,
        };
        Some(result)
    }

    // Tools

    fn list_prs(&self, args: &Object) -> Result<Value, ToolError> {
        let state = self.store.read()?;
        let group = group_arg(&state, args, "group")?;
        Ok(self.describe(&state, group.as_ref(), &string(args, "status"), None))
    }

    /// Comments by other people that the app has read, the newest last. The user's own and bots' aren't kept.
    fn list_comments(&self, args: &Object) -> Result<Value, ToolError> {
        let state = self.store.read()?;
        let group = group_arg(&state, args, "group")?;
        let given = match args.get("links") {
            None => vec![],
            Some(_) => refs(args)?,
        };
        let (keys, missing) = tracked(&state, &given);
        let which = string(args, "which");
        let mut prs = vec![];
        for pr in &state.prs {
            if (!given.is_empty() && !keys.contains(&pr.key)) || group.as_ref().is_some_and(|g| pr.group_id.as_deref() != Some(&g.id)) {
                continue;
            }
            let unread = pr.unread();
            let comments: Vec<Value> = pr
                .snapshot
                .as_ref()
                .and_then(|s| s.comments.as_deref())
                .unwrap_or(&[])
                .iter()
                .map(|c| (c, unread.iter().any(|u| std::ptr::eq(u, c))))
                .filter(|(c, new)| match which.as_str() {
                    "unread" => *new,
                    "unresolved" => c.open == Some(true),
                    _ => true,
                })
                .map(|(c, new)| {
                    let mut item = json!({"author": c.author, "at": utc(c.at), "text": c.text, "url": c.url, "unread": new});
                    if let Some(open) = c.open {
                        item["unresolved"] = open.into();
                    }
                    item
                })
                .collect();
            if comments.is_empty() && given.is_empty() {
                continue;
            }
            let title = pr.snapshot.as_ref().map(|s| s.title.clone());
            prs.push(json!({"url": pr.url, "title": title, "comments": comments}));
        }
        let mut out = json!({"prs": prs});
        if !missing.is_empty() {
            out["not_tracked"] = json!(missing);
        }
        if !self.store.app_is_running() {
            out["note"] = "The pr2bar app isn't running, so comments may be old.".into();
        }
        Ok(out)
    }

    fn add_prs(&self, args: &Object) -> Result<Value, ToolError> {
        let given = refs(args)?;
        let found: Vec<PrLink> = given.iter().flat_map(|g| PrLink::find(g)).collect();
        let bad: Vec<&String> = given.iter().filter(|g| PrLink::find(g).is_empty()).collect();
        if found.is_empty() {
            let bad = bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
            return fail(format!(
                "None of these is a pull request link pr2bar supports: {bad}. Expected https://github.com/<owner>/<repo>/pull/<number>, https://bitbucket.org/<workspace>/<repo>/pull-requests/<number> or https://gitlab.com/<group>/<project>/-/merge_requests/<number>, or the same kind of link on a company's own server."
            ));
        }
        let result = self.store.edit(|state| {
            let group = state.group_id_named(&string(args, "group"));
            Ok::<_, io::Error>(state.add(&found, group.as_deref(), self.session.as_ref()))
        })?;
        let keys: HashSet<String> = found.iter().map(PrLink::key).collect();
        // The app notices the change by itself; give it a moment so the reply can include the status.
        self.wait(Duration::from_secs(10), |state| {
            state.prs.iter().all(|p| !keys.contains(&p.key) || p.snapshot.is_some() || p.error.is_some())
        });
        let state = self.store.read()?;
        let mut out = self.describe(&state, None, "", Some(&keys));
        out["added"] = result.added.len().into();
        out["moved"] = result.moved.len().into();
        out["already_tracked"] = result.unchanged.len().into();
        if !bad.is_empty() {
            out["not_pull_request_links"] = json!(bad);
        }
        Ok(out)
    }

    fn link_session(&self, args: &Object) -> Result<Value, ToolError> {
        let given = refs(args)?;
        let Some(session) = &self.session else {
            return fail("This isn't a session pr2bar can open. It works in Claude Code, and in agents running inside Orca or T3 Code.");
        };
        self.store.edit(|state| {
            let (keys, missing) = tracked(state, &given);
            if keys.is_empty() {
                return fail(format!("Not tracked: {}", missing.join(", ")));
            }
            for pr in state.prs.iter_mut().filter(|p| keys.contains(&p.key)) {
                pr.session = Some(session.clone());
            }
            let mut out = json!({"linked": keys.len(), "opens_in": session.app_name().unwrap_or("a terminal, with a copied command")});
            if !missing.is_empty() {
                out["not_tracked"] = json!(missing);
            }
            Ok(out)
        })
    }

    fn wait_for(&self, args: &Object) -> Result<Value, ToolError> {
        self.store.edit(|state| {
            let one = |name: &str| -> Result<String, ToolError> {
                let wanted = string(args, name);
                let keys = state.keys_matching(&wanted);
                match keys.as_slice() {
                    [] => fail(format!("Not tracked: {wanted}. Add it with add_prs first.")),
                    [key] => Ok(key.clone()),
                    _ => fail(format!("{wanted} matches more than one pull request. Give the full link.")),
                }
            };
            let key = one("link")?;
            let first = if string(args, "after").is_empty() { None } else { Some(one("after")?) };
            if !state.set_after(&key, first.as_deref()) {
                return fail("They would end up waiting for each other.");
            }
            let after = first.map(|k| state.prs.iter().find(|p| p.key == k).map(|p| p.url.clone()).unwrap_or(k));
            Ok(json!({"link": string(args, "link"), "after": after.unwrap_or_else(|| "nothing".into())}))
        })
    }

    fn remove_prs(&self, args: &Object) -> Result<Value, ToolError> {
        let given = refs(args)?;
        self.store.edit(|state| {
            let (keys, missing) = tracked(state, &given);
            let gone = state.remove(&keys);
            let mut out = json!({"removed": gone.prs.iter().map(|p| &p.url).collect::<Vec<_>>()});
            if !missing.is_empty() {
                out["not_tracked"] = json!(missing);
            }
            Ok(out)
        })
    }

    fn move_prs(&self, args: &Object) -> Result<Value, ToolError> {
        let given = refs(args)?;
        self.store.edit(|state| {
            let (keys, missing) = tracked(state, &given);
            if keys.is_empty() {
                return fail(format!("Not tracked: {}", missing.join(", ")));
            }
            let group = state.group_id_named(&string(args, "group"));
            state.move_prs(&keys, group.as_deref());
            let mut out = json!({"moved": keys.len(), "group": string(args, "group")});
            if !missing.is_empty() {
                out["not_tracked"] = json!(missing);
            }
            Ok(out)
        })
    }

    fn rename_group(&self, args: &Object) -> Result<Value, ToolError> {
        let new = string(args, "new_name");
        if new.is_empty() {
            return fail("new_name is empty.");
        }
        self.store.edit(|state| {
            let Some(g) = group_arg(state, args, "group")? else { return fail("Give a group name.") };
            if let Some(other) = state.group_named(&new).filter(|o| o.id != g.id) {
                return fail(format!("A group called \"{}\" already exists.", other.name));
            }
            for x in state.groups.iter_mut().filter(|x| x.id == g.id) {
                x.name = new.clone();
            }
            Ok(json!({"renamed": g.name, "to": new}))
        })
    }

    fn remove_group(&self, args: &Object) -> Result<Value, ToolError> {
        let with_prs = args.get("remove_prs").and_then(Value::as_bool).unwrap_or(false);
        self.store.edit(|state| {
            let Some(g) = group_arg(state, args, "group")? else { return fail("Give a group name.") };
            let members = state.prs.iter().filter(|p| p.group_id.as_deref() == Some(&g.id)).count();
            state.remove_group(&g.id, !with_prs);
            let field = if with_prs { "removed_prs" } else { "ungrouped_prs" };
            Ok(json!({"removed_group": g.name, field: members}))
        })
    }

    fn clear_merged(&self, args: &Object) -> Result<Value, ToolError> {
        self.store.edit(|state| {
            let g = group_arg(state, args, "group")?;
            let keys: Vec<String> = state
                .prs
                .iter()
                .filter(|p| p.status() == Some(crate::Status::Merged))
                .filter(|p| g.as_ref().is_none_or(|g| p.group_id.as_deref() == Some(&g.id)))
                .map(|p| p.key.clone())
                .collect();
            // A group this leaves empty goes too.
            let gone = state.remove_finished(&keys);
            let mut out = json!({"removed": gone.prs.iter().map(|p| &p.url).collect::<Vec<_>>()});
            if !gone.groups.is_empty() {
                out["removed_groups"] = json!(gone.groups.iter().map(|g| &g.name).collect::<Vec<_>>());
            }
            Ok(out)
        })
    }

    fn refresh_prs(&self, args: &Object) -> Result<Value, ToolError> {
        let wanted = self.store.edit(|state| {
            state.refresh_requested_at = Some(now());
            group_arg(state, args, "group")
        })?;
        let asked = now();
        self.wait(Duration::from_secs(25), |s| s.last_refresh.unwrap_or(0.0) >= asked);
        Ok(self.describe(&self.store.read()?, wanted.as_ref(), "", None))
    }

    // Helpers

    /// Gives the running app time to update the list. Returns at once if it isn't running.
    fn wait(&self, limit: Duration, done: impl Fn(&AppState) -> bool) {
        if !self.store.app_is_running() {
            return;
        }
        let end = Instant::now() + limit;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(300));
            if self.store.read().is_ok_and(|s| done(&s)) {
                return;
            }
        }
    }

    fn describe(&self, state: &AppState, group: Option<&Group>, status: &str, keys: Option<&HashSet<String>>) -> Value {
        let list = |prs: &[&TrackedPr]| -> Vec<Value> { prs.iter().map(|pr| self.describe_pr(state, pr)).collect() };
        let shown: Vec<&TrackedPr> = state
            .prs
            .iter()
            .filter(|p| keys.is_none_or(|k| k.contains(&p.key)))
            .filter(|p| status.is_empty() || p.status().map(|s| s.as_str()) == Some(status))
            .collect();
        let mut groups = Vec::new();
        for g in state.groups.iter().filter(|g| group.is_none_or(|w| w.id == g.id)) {
            let members: Vec<&TrackedPr> = shown.iter().copied().filter(|p| p.group_id.as_deref() == Some(&g.id)).collect();
            if members.is_empty() && (keys.is_some() || !status.is_empty()) {
                continue;
            }
            groups.push(json!({"group": g.name, "prs": list(&members)}));
        }
        let loose: Vec<&TrackedPr> = shown.iter().copied().filter(|p| p.group_id.is_none()).collect();
        if group.is_none() && !loose.is_empty() {
            groups.push(json!({"group": null, "prs": list(&loose)}));
        }
        let mut out = json!({"groups": groups});
        if !self.store.app_is_running() {
            out["note"] = "The pr2bar app isn't running, so statuses may be old. Changes are saved and checked when it opens.".into();
        }
        out
    }

    fn describe_pr(&self, state: &AppState, pr: &TrackedPr) -> Value {
        let mut out = json!({"url": pr.url, "repo": pr.repo, "number": pr.number});
        if let Some(s) = &pr.snapshot {
            out["title"] = s.title.clone().into();
            out["author"] = s.author.clone().into();
            out["branch"] = format!("{} -> {}", s.source_branch, s.target_branch).into();
            out["status"] = s.status.as_str().into();
            out["summary"] = s.summary.clone().into();
            out["can_merge"] = s.status.mergeable().map_or(Value::Null, Value::from);
            if !s.checks.is_empty() {
                let checks: Vec<Value> = s
                    .checks
                    .iter()
                    .map(|c| {
                        let mut item = json!({"name": c.label, "state": c.state.as_str(), "blocking": c.blocking});
                        if let Some(d) = &c.detail {
                            item["detail"] = d.clone().into();
                        }
                        item
                    })
                    .collect();
                out["checks"] = checks.into();
            }
            if !s.build_runs.is_empty() {
                let builds: Vec<Value> = s
                    .build_runs
                    .iter()
                    .map(|b| {
                        let mut item = json!({"name": b.name, "state": b.state.as_str()});
                        if let Some(url) = &b.url {
                            item["url"] = url.clone().into();
                        }
                        item
                    })
                    .collect();
                out["builds"] = builds.into();
            }
        } else if pr.error.is_none() {
            out["status"] = "not checked yet".into();
        }
        if let Some(first) = state.blocker(pr) {
            out["waiting_for"] = first.url.clone().into();
            out["can_merge"] = false.into();
        }
        if let Some(e) = &pr.error {
            out["error"] = e.clone().into();
        }
        if let Some(linked) = &pr.session {
            let whose = if Some(linked) == self.session.as_ref() { "this session" } else { "another session" };
            out["session_linked"] = whose.into();
        }
        out
    }
}

/// Seconds since 1970 as "2026-01-02T10:04:00Z".
fn utc(at: f64) -> String {
    let secs = at.max(0.0) as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// What every agent is told when it connects, so that all of them group the same way, not only those set up with
/// pr2bar's longer instructions.
pub const INSTRUCTIONS: &str = "The user's menu bar list of pull requests, in groups, one per piece of work. Bitbucket, GitHub and GitLab (merge requests) are supported. After opening a pull request for the user, offer to add it with add_prs.

Groups:
- A single pull request with no related ones goes in no group: leave group empty.
- Pull requests that belong to the same piece of work share a group, even across repos. When a second related one appears, call add_prs with both links and the group name; that moves the one already tracked.
- Before making a group, call list_prs and reuse a group that already covers the work.
- Name a group after the work, in 2 to 5 words, starting with the ticket key if there is one, such as \"PROJ-123 Checkout redesign\". Never a repo or branch name alone.

Only change pull requests and groups of the current work. Don't use clear_merged, remove_group or rename_group unless the user asks.";

/// The `group` field of add_prs.
pub const GROUP_FIELD: &str = "The piece of work it belongs with, such as \"PROJ-123 Checkout redesign\". Leave empty for a single pull request with no related ones. Reuse a name from list_prs when the work already has a group; a new name makes a new group.";

fn text_result(result: &Value) -> Value {
    let text = serde_json::to_string_pretty(result).unwrap_or_else(|_| "{}".into());
    json!({"content": [{"type": "text", "text": text}]})
}

fn string(args: &Object, key: &str) -> String {
    args.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// `links` as a list, or a single string.
fn refs(args: &Object) -> Result<Vec<String>, ToolError> {
    let list: Vec<String> = match args.get("links") {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => vec![],
    };
    if list.is_empty() {
        return fail("Give at least one pull request link.");
    }
    Ok(list)
}

fn group_arg(state: &AppState, args: &Object, key: &str) -> Result<Option<Group>, ToolError> {
    let wanted = string(args, key);
    if wanted.is_empty() {
        return Ok(None);
    }
    if let Some(found) = state.group_named(&wanted) {
        return Ok(Some(found.clone()));
    }
    let known = state.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>().join(", ");
    fail(format!("There is no group called \"{wanted}\". Groups: {}", if known.is_empty() { "none yet" } else { &known }))
}

fn tracked(state: &AppState, refs: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut keys, mut missing) = (Vec::new(), Vec::new());
    for r in refs {
        let k = state.keys_matching(r);
        if k.is_empty() {
            missing.push(r.clone());
        } else {
            keys.extend(k);
        }
    }
    (keys, missing)
}

fn tool(name: &str, title: &str, description: &str, properties: Value, required: &[&str], read_only: bool, destructive: bool) -> Value {
    json!({
        "name": name, "title": title, "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
        "annotations": {"title": title, "readOnlyHint": read_only, "destructiveHint": destructive, "openWorldHint": false},
    })
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

pub fn tools() -> Vec<Value> {
    let links = json!({"type": "array", "items": {"type": "string"}, "minItems": 1,
                       "description": "Pull request links. For tracked ones, repo#12 also works."});
    vec![
        tool("list_prs", "List pull requests",
             "List tracked pull requests by group, with status, whether each can be merged now, and which merge checks block it.",
             json!({"group": text("Only this group, by name."),
                    "status": {"type": "string", "enum": ["ready", "running", "blocked", "conflict", "draft", "merged", "declined", "unknown"],
                               "description": "Only this status."}}), &[], true, false),
        tool("add_prs", "Add pull requests",
             "Track one or more Bitbucket or GitHub pull requests or GitLab merge requests, optionally in a group. Give a group only for related pull requests of one piece of work. The group is created if it doesn't exist. A link that is already tracked moves to the given group. New ones remember this session, so the user can jump back to it from the app.",
             json!({"links": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Bitbucket, GitHub or GitLab pull request links, also from a company's own server."},
                    "group": text(GROUP_FIELD)}), &["links"], false, false),
        tool("link_session", "Link to this session",
             "Connect tracked pull requests to this coding session, so the user can open it from the app. add_prs already does this for new ones; use this only for pull requests that were tracked before, when this session is the one that works on them.",
             json!({"links": links}), &["links"], false, false),
        tool("wait_for", "Wait for another pull request",
             "Say that one tracked pull request must be merged after another, also across repos and groups. Until the other is merged, the app shows it as waiting and offers no Merge button. Leave after empty to undo it. This never merges anything.",
             json!({"link": text("The pull request that has to wait."), "after": text("The pull request to merge first, or empty for no order.")}),
             &["link", "after"], false, false),
        tool("remove_prs", "Remove pull requests", "Stop tracking pull requests. Nothing changes in Bitbucket, GitHub or GitLab.",
             json!({"links": links}), &["links"], false, true),
        tool("move_prs", "Move pull requests", "Move tracked pull requests to a group, created if needed. Leave group empty to ungroup them.",
             json!({"links": links, "group": text("Target group name, or empty for no group.")}), &["links", "group"], false, false),
        tool("rename_group", "Rename group", "Rename a group.",
             json!({"group": text("Current name."), "new_name": text("New name.")}), &["group", "new_name"], false, false),
        tool("remove_group", "Remove group", "Remove a group. Its pull requests stay tracked without a group unless remove_prs is true.",
             json!({"group": text("Group name."), "remove_prs": {"type": "boolean", "description": "Also stop tracking its pull requests. Default false."}}),
             &["group"], false, true),
        tool("clear_merged", "Clear merged", "Stop tracking every merged pull request, in one group or everywhere. A group this leaves empty is removed too.",
             json!({"group": text("Only in this group.")}), &[], false, true),
        tool("list_comments", "List comments",
             "List comments by other people on tracked pull requests, oldest first, with whether each is unread in the app and, where the service tells, whether its thread is still unresolved. Each text is the start of the comment, on one line; follow its url for the whole of it. The app keeps the newest 20 per pull request, and older unresolved ones.",
             json!({"links": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Only these pull requests. For tracked ones, repo#12 also works."},
                    "group": text("Only this group, by name."),
                    "which": {"type": "string", "enum": ["all", "unread", "unresolved"], "description": "Only unread or unresolved ones. Default all."}}),
             &[], true, false),
        tool("refresh_prs", "Check now", "Ask the app to check all pull requests now, then list the results.",
             json!({"group": text("Only list this group.")}), &[], false, false),
    ]
}
