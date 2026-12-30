//! pr2bar-ui's window: views of Jira issues, and the whole of an issue on one page.
//!
//! The page asks with `message`, and the app answers by calling `app.…(…)` in it. Everything that talks to Jira runs
//! here, with pr2bar's connection: the page never sees the token. Pictures and files come through `jirafile:`, which
//! the app serves from Jira. What Jira's texts say reaches the page as escaped HTML made in pr2bar-core (`adf`).

use pr2bar_core::client::Client;
use pr2bar_core::credentials::Credentials;
use pr2bar_core::views::{self, View};
use pr2bar_core::{Store, adf, issues, jira};
use serde_json::{Map, Value, json};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt as _;

struct Shared {
    store: Store,
    credentials: Credentials,
    client: Client,
    /// pr2bar-ui's own files, next to pr2bar's.
    folder: PathBuf,
    views: Mutex<Vec<View>>,
    page_ready: Mutex<bool>,
}

fn shared(app: &AppHandle) -> Arc<Shared> {
    app.state::<Arc<Shared>>().inner().clone()
}

/// The Jira site pr2bar is connected to: the first one.
fn site(shared: &Shared) -> Option<String> {
    shared.credentials.jira_sites().into_iter().next()
}

/// The statuses the user counts as finished, from pr2bar's settings.
fn hidden_statuses(shared: &Shared) -> Vec<String> {
    let prefs: Value = std::fs::read(shared.store.directory.join("preferences.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or(Value::Null);
    issues::statuses(prefs["jiraHidden"].as_str().unwrap_or(issues::HIDDEN_STATUSES))
}

pub fn run(store: Store) -> ExitCode {
    let credentials = Credentials::load(store.directory.clone());
    let lookup = credentials.clone();
    let client = Client::new(Arc::new(move |host: &str| lookup.get(host)));
    let folder = views::folder(&store.directory);
    let views = views::load(&folder);
    let shared = Arc::new(Shared { store, credentials, client, folder, views: Mutex::new(views), page_ready: Mutex::new(false) });
    let result = tauri::Builder::default()
        // One window: starting pr2bar-ui again, as pr2bar's menu does, comes here instead.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| started_again(app, &args)))
        .plugin(tauri_plugin_opener::init())
        .manage(shared)
        .register_asynchronous_uri_scheme_protocol("jirafile", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let uri = request.uri().clone();
            std::thread::spawn(move || responder.respond(file_response(&app, &uri)));
        })
        .invoke_handler(tauri::generate_handler![message])
        .setup(|app| {
            let handle = app.handle();
            WebviewWindowBuilder::new(handle, "main", WebviewUrl::App("index.html".into()))
                .title("pr2bar-ui")
                .inner_size(1200.0, 800.0)
                .min_inner_size(720.0, 460.0)
                .build()?;
            #[cfg(target_os = "linux")]
            {
                pr2bar_desktop::desktop::follow_dark_style(handle);
                pr2bar_desktop::theme::watch(handle, run_js);
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pr2bar-ui: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether another pr2bar-ui of this user runs (Linux; elsewhere it is taken as running, and the plugin decides).
pub fn is_running() -> bool {
    #[cfg(target_os = "linux")]
    {
        let me = std::process::id();
        std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { return false };
            pid != me && std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|p| p.file_name().is_some_and(|n| n.to_string_lossy().trim_end_matches(" (deleted)") == "pr2bar-ui"))
        })
    }
    #[cfg(not(target_os = "linux"))]
    true
}

/// Started again while running: `--minimize` minimizes the window, anything else brings it to the front.
fn started_again(app: &AppHandle, args: &[String]) {
    let Some(w) = app.get_webview_window("main") else { return };
    if args.iter().any(|a| a == "--minimize") {
        let _ = w.minimize();
    } else {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn run_js(app: &AppHandle, script: &str) {
    if !*shared(app).page_ready.lock().unwrap_or_else(|e| e.into_inner()) {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval(script);
    }
}

fn js(value: impl serde::Serialize) -> String {
    serde_json::to_string(&value).unwrap_or_else(|_| "null".into())
}

/// Runs `work` away from the window, then gives its answer to `app.<name>(...)` in the page.
fn answer(app: &AppHandle, name: &'static str, work: impl FnOnce(&Shared) -> Value + Send + 'static) {
    let app = app.clone();
    std::thread::spawn(move || {
        let value = work(&shared(&app));
        run_js(&app, &format!("app.{name}({})", js(value)));
    });
}

/// A failure as the page shows it.
fn problem(e: &pr2bar_core::client::ServiceError) -> String {
    use pr2bar_core::client::ServiceError::*;
    match e {
        BadCredential => "Jira refused pr2bar's token. Connect Jira again in pr2bar's Settings.".into(),
        NoAccess => "pr2bar's token may not see this.".into(),
        NotFound => "Not found, or pr2bar's token can't see it.".into(),
        Offline => "Can't reach Jira.".into(),
        RateLimited(_) => "Jira asked to slow down. Try again in a minute.".into(),
        other => other.message(pr2bar_core::Service::Github).replace("GitHub", "Jira"),
    }
}

#[tauri::command]
fn message(app: AppHandle, body: Value) {
    let action = body["action"].as_str().unwrap_or("").to_string();
    let text = |k: &str| body[k].as_str().unwrap_or("").to_string();
    match action.as_str() {
        "ready" => {
            *shared(&app).page_ready.lock().unwrap_or_else(|e| e.into_inner()) = true;
            start(&app);
            #[cfg(target_os = "linux")]
            pr2bar_desktop::theme::send(&app, run_js);
        }
        "loadView" => {
            let id = text("id");
            let Some(view) = shared(&app).views.lock().unwrap().iter().find(|v| v.id == id).cloned() else { return };
            answer(&app, "viewLoaded", move |s| json!({"id": id, "result": search_view(s, &view, 4)}));
        }
        "previewView" => {
            let Ok(view) = serde_json::from_value::<View>(body["view"].clone()) else { return };
            let request = body["request"].clone();
            answer(&app, "previewed", move |s| {
                let mut result = search_view(s, &view, 1);
                if let Some(site) = site(s) {
                    if let Ok(Some(wrong)) = s.client.jira_check_jql(&site, &views::jql(&view)) {
                        result["problem"] = wrong.into();
                    }
                }
                json!({"request": request, "result": result})
            });
        }
        "saveViews" => {
            let Ok(list) = serde_json::from_value::<Vec<View>>(body["views"].clone()) else { return };
            let s = shared(&app);
            let saved = views::save(&s.folder, &list);
            *s.views.lock().unwrap() = list.clone();
            run_js(&app, &format!("app.viewsSaved({}, {})", js(&list), js(saved.err().map(|e| e.to_string()))));
        }
        "openIssue" => {
            let key = text("key");
            answer(&app, "issueLoaded", move |s| json!({"key": key, "result": load_issue(s, &key)}));
        }
        "moreComments" => {
            let (key, start) = (text("key"), body["start"].as_u64().unwrap_or(0) as u32);
            let newest_first = body["newestFirst"].as_bool().unwrap_or(true);
            answer(&app, "moreComments", move |s| {
                let Some(site) = site(s) else { return json!({"key": key, "problem": "Jira isn't connected"}) };
                let me = s.client.jira_myself(&site).ok().and_then(|m| m["accountId"].as_str().map(str::to_string));
                match s.client.jira_comments(&site, &key, start, newest_first) {
                    Ok(page) => json!({"key": key, "start": start, "comments": comments(&page, me.as_deref(), &[]), "total": page["total"]}),
                    Err(e) => json!({"key": key, "problem": problem(&e)}),
                }
            });
        }
        "find" => {
            let query = text("text");
            answer(&app, "found", move |s| json!({"text": query, "result": find(s, &query)}));
        }
        "openInJira" => {
            let key = text("key");
            if let (Some(site), true) = (site(&shared(&app)), jira::is_key(&key)) {
                let _ = app.opener().open_url(format!("https://{site}/browse/{key}"), None::<&str>);
            }
        }
        "openLink" => {
            let url = text("url");
            if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:") {
                let _ = app.opener().open_url(url, None::<&str>);
            }
        }
        _ => {}
    }
}

/// What the page needs at the start: the site, the views, and whether Jira is connected.
fn start(app: &AppHandle) {
    let s = shared(app);
    let views = s.views.lock().unwrap().clone();
    let model = json!({"site": site(&s), "views": views, "fields": columns_offered()});
    run_js(app, &format!("app.start({})", js(model)));
}

/// The columns a view can show, with their names.
fn columns_offered() -> Value {
    json!([["key", "Key"], ["summary", "Summary"], ["status", "Status"], ["assignee", "Assignee"], ["reporter", "Reporter"],
        ["priority", "Priority"], ["issuetype", "Type"], ["project", "Project"], ["labels", "Labels"], ["updated", "Updated"],
        ["created", "Created"], ["duedate", "Due"]])
}

/// The issues of a view, up to `pages` pages, leaving out the statuses the user counts as finished.
fn search_view(s: &Shared, view: &View, pages: usize) -> Value {
    let Some(site) = site(s) else { return json!({"problem": "Jira isn't connected"}) };
    let jql = views::jql(view);
    let mut fields: Vec<String> = ["summary", "status", "assignee", "updated", "priority", "issuetype"].iter().map(|f| f.to_string()).collect();
    fields.extend(view.columns.iter().map(|c| c.field.clone()).filter(|f| f != "key"));
    fields.sort();
    fields.dedup();
    let field_refs: Vec<&str> = fields.iter().map(String::as_str).collect();
    let hidden = hidden_statuses(s);
    let (mut rows, mut next, mut more) = (vec![], None::<String>, false);
    for _ in 0..pages {
        match s.client.jira_search(&site, &jql, &field_refs, next.as_deref()) {
            Ok(page) => {
                rows.extend(page.issues.iter().filter(|i| views::keep(view, i, &hidden)).map(row));
                next = page.next;
                more = next.is_some();
                if !more || rows.len() >= 100 {
                    break;
                }
            }
            Err(e) => return json!({"jql": jql, "problem": problem(&e), "issues": rows}),
        }
    }
    json!({"jql": jql, "issues": rows, "more": more})
}

/// An issue as a row of a view: its key, its status, and each field as text.
fn row(issue: &Value) -> Value {
    let f = &issue["fields"];
    let mut texts = Map::new();
    if let Some(fields) = f.as_object() {
        for (id, value) in fields {
            if let Some(t) = field_text(value) {
                texts.insert(id.clone(), t.into());
            }
        }
    }
    json!({
        "key": issue["key"], "summary": f["summary"], "status": f["status"]["name"],
        "category": f["status"]["statusCategory"]["key"], "updated": f["updated"], "fields": texts,
    })
}

/// The switcher: an issue by its key, or issues by their text.
fn find(s: &Shared, query: &str) -> Value {
    let Some(site) = site(s) else { return json!({"problem": "Jira isn't connected"}) };
    let query = query.trim();
    if query.is_empty() {
        return json!({"issues": []});
    }
    let key = query.to_uppercase();
    let quoted = query.replace('\\', "\\\\").replace('"', "\\\"");
    let jql = if jira::is_key(&key) { format!("key = \"{key}\"") } else { format!("text ~ \"{quoted}\" ORDER BY updated DESC") };
    match s.client.jira_search(&site, &jql, &["summary", "status", "updated"], None) {
        Ok(page) => json!({"issues": page.issues.iter().take(20).map(row).collect::<Vec<_>>()}),
        Err(e) => json!({"problem": problem(&e)}),
    }
}

/// A field's value as a line of text, for a table or the issue page. None when it has none.
fn field_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::Null => return None,
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "Yes".into() } else { "No".into() },
        Value::Array(items) => items.iter().filter_map(field_text).collect::<Vec<_>>().join(", "),
        Value::Object(o) if o.get("type").and_then(Value::as_str) == Some("doc") => adf_plain(value),
        Value::Object(o) => ["displayName", "name", "value", "key"].iter().find_map(|k| o.get(*k).and_then(Value::as_str)).map(str::to_string)?,
    };
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The words of a document, on one line.
fn adf_plain(doc: &Value) -> String {
    fn walk(node: &Value, out: &mut String) {
        if let Some(t) = node["text"].as_str() {
            out.push_str(t);
        }
        for child in node["content"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            walk(child, out);
            if child["type"] == "paragraph" {
                out.push(' ');
            }
        }
    }
    let mut out = String::new();
    walk(doc, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fields shown on their own on the issue page, or not at all.
const NOT_IN_THE_LIST: [&str; 22] = [
    "summary", "description", "status", "comment", "attachment", "issuelinks", "subtasks", "parent", "worklog", "watches", "votes",
    "lastViewed", "aggregateprogress", "progress", "aggregatetimeestimate", "aggregatetimeoriginalestimate",
    "aggregatetimespent", "timetracking", "statuscategorychangedate", "thumbnail", "workratio", "environment",
];

/// Everything the issue page shows.
fn load_issue(s: &Shared, key: &str) -> Value {
    let Some(site) = site(s) else { return json!({"problem": "Jira isn't connected"}) };
    let issue = match s.client.jira_issue(&site, key) {
        Ok(i) => i,
        Err(e) => return json!({"problem": problem(&e)}),
    };
    let me = s.client.jira_myself(&site).ok().and_then(|m| m["accountId"].as_str().map(str::to_string));
    let f = &issue["fields"];
    let names = issue["names"].as_object().cloned().unwrap_or_default();
    let files: Vec<Value> = f["attachment"].as_array().cloned().unwrap_or_default();
    let mut list: Vec<Value> = f
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(id, _)| !NOT_IN_THE_LIST.contains(&id.as_str()))
                .filter_map(|(id, v)| {
                    let text = field_text(v)?;
                    let name = names.get(id).and_then(Value::as_str).unwrap_or(id);
                    Some(json!({"id": id, "name": name, "text": text}))
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let description = &f["description"];
    let comments_page = s.client.jira_comments(&site, key, 0, true).unwrap_or(Value::Null);
    let links: Vec<Value> = f["issuelinks"]
        .as_array()
        .map(|links| {
            links
                .iter()
                .filter_map(|l| {
                    let (kind, other) = if l["outwardIssue"].is_object() { (&l["type"]["outward"], &l["outwardIssue"]) } else { (&l["type"]["inward"], &l["inwardIssue"]) };
                    Some(json!({"kind": kind, "key": other["key"].as_str()?, "summary": other["fields"]["summary"], "status": other["fields"]["status"]["name"]}))
                })
                .collect()
        })
        .unwrap_or_default();
    let subtasks: Vec<Value> = f["subtasks"].as_array().map(|t| t.iter().map(|t| json!({"key": t["key"], "summary": t["fields"]["summary"], "status": t["fields"]["status"]["name"]})).collect()).unwrap_or_default();
    let history: Vec<Value> = issue["changelog"]["histories"]
        .as_array()
        .map(|h| {
            h.iter()
                .rev()
                .take(40)
                .map(|e| {
                    let changes: Vec<Value> = e["items"].as_array().map(|items| items.iter().map(|i| json!({"field": i["field"], "from": i["fromString"], "to": i["toString"]})).collect()).unwrap_or_default();
                    json!({"who": e["author"]["displayName"], "at": e["created"], "changes": changes})
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "key": issue["key"], "url": format!("https://{site}/browse/{key}"), "summary": f["summary"],
        "status": f["status"]["name"], "category": f["status"]["statusCategory"]["key"],
        "type": f["issuetype"]["name"], "priority": f["priority"]["name"], "project": f["project"]["name"],
        "assignee": f["assignee"]["displayName"], "reporter": f["reporter"]["displayName"],
        "created": f["created"], "updated": f["updated"],
        "parent": f["parent"]["key"].as_str().map(|k| json!({"key": k, "summary": f["parent"]["fields"]["summary"]})),
        "description": description.is_object().then(|| adf::to_html(description, &|a| file_for(&files, a))),
        "fields": list,
        "files": files.iter().map(|a| json!({"id": a["id"], "name": a["filename"], "mime": a["mimeType"], "size": a["size"]})).collect::<Vec<_>>(),
        "links": links, "subtasks": subtasks,
        "comments": comments(&comments_page, me.as_deref(), &files), "commentTotal": comments_page["total"],
        "moves": issue["transitions"].as_array().map(|t| t.iter().filter_map(|t| t["name"].as_str()).collect::<Vec<_>>()).unwrap_or_default(),
        "history": history,
    })
}

/// The comments of a page, newest or oldest first as asked, each with its HTML.
fn comments(page: &Value, me: Option<&str>, files: &[Value]) -> Vec<Value> {
    page["comments"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|c| {
                    json!({
                        "id": c["id"], "author": c["author"]["displayName"], "at": c["created"], "edited": c["updated"],
                        "mine": me.is_some() && c["author"]["accountId"].as_str() == me,
                        "html": adf::to_html(&c["body"], &|a| file_for(files, a)),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A picture in a text, by the name of the file it is among the issue's files.
fn file_for(files: &[Value], attrs: &Value) -> Option<String> {
    let name = attrs["alt"].as_str()?;
    let file = files.iter().find(|f| f["filename"].as_str() == Some(name))?;
    let id = file["id"].as_str()?;
    file["mimeType"].as_str().filter(|m| m.starts_with("image/"))?;
    Some(format!("jirafile://localhost/{id}"))
}

/// `jirafile://localhost/<id>` (and `?thumb=1`): a file of an issue, from Jira. Pictures only, so nothing it serves
/// can run in the page.
fn file_response(app: &AppHandle, uri: &tauri::http::Uri) -> tauri::http::Response<Vec<u8>> {
    let bad = |code: u16| tauri::http::Response::builder().status(code).body(Vec::new()).unwrap_or_default();
    let s = shared(app);
    let Some(site) = site(&s) else { return bad(404) };
    let id = uri.path().trim_start_matches('/');
    let thumbnail = uri.query().is_some_and(|q| q.split('&').any(|p| p == "thumb=1"));
    match s.client.jira_file(&site, id, thumbnail) {
        Ok(file) if file.mime.starts_with("image/") && !file.mime.contains("svg") => tauri::http::Response::builder()
            .header("Content-Type", file.mime)
            .header("Cache-Control", "max-age=3600")
            .body(file.bytes)
            .unwrap_or_else(|_| bad(500)),
        Ok(_) => bad(415),
        Err(_) => bad(404),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_as_text() {
        assert_eq!(field_text(&json!({"displayName": "Ana Lee", "accountId": "x"})).as_deref(), Some("Ana Lee"));
        assert_eq!(field_text(&json!([{"name": "backend"}, {"value": "Prod"}, null])).as_deref(), Some("backend, Prod"));
        assert_eq!(field_text(&json!(3.5)).as_deref(), Some("3.5"));
        assert_eq!(field_text(&json!("  ")), None);
        assert_eq!(field_text(&json!([])), None);
        let doc = json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "a"}]}, {"type": "paragraph", "content": [{"type": "text", "text": "b"}]}]});
        assert_eq!(field_text(&doc).as_deref(), Some("a b"));
    }

    #[test]
    fn pictures_by_file_name_and_only_pictures() {
        let files = vec![json!({"id": "10", "filename": "shot.png", "mimeType": "image/png"}), json!({"id": "11", "filename": "log.txt", "mimeType": "text/plain"})];
        assert_eq!(file_for(&files, &json!({"alt": "shot.png"})).as_deref(), Some("jirafile://localhost/10"));
        assert_eq!(file_for(&files, &json!({"alt": "log.txt"})), None);
        assert_eq!(file_for(&files, &json!({"alt": "other.png"})), None);
    }
}
