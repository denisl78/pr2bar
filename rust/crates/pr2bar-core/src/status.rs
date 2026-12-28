//! Turns a service's answers into one status, one short sentence and a list of checks.

use crate::discovery::service_date;
use crate::json::{arr, count, int, names, plural};
use crate::models::{BuildRun, Builds, Check, CheckState, Snapshot, Status, now};
use serde_json::Value;
use std::collections::HashMap;

fn check(label: impl Into<String>, state: CheckState, detail: Option<String>, blocking: bool) -> Check {
    Check { extra: Default::default(), label: label.into(), state, detail, blocking }
}

fn s(v: &Value) -> Option<&str> {
    v.as_str()
}

fn text(v: &Value, or: &str) -> String {
    v.as_str().unwrap_or(or).to_string()
}

// Bitbucket Cloud

/// `mergeability` is None when Bitbucket did not answer the merge check request.
pub fn cloud(pr: &Value, mergeability: Option<&Value>, builds: Builds) -> Snapshot {
    let target = text(&pr["destination"]["branch"]["name"], "?");
    let (mut approved, mut changes) = (vec![], vec![]);
    for p in arr(&pr["participants"]) {
        let name = text(&p["user"]["display_name"], "Someone");
        if s(&p["state"]) == Some("changes_requested") {
            changes.push(name);
        } else if p["approved"].as_bool() == Some(true) {
            approved.push(name);
        }
    }
    let tasks = int(&pr["task_count"]).unwrap_or(0);
    let context = Context { target: target.clone(), builds, tasks, approved: approved.clone(), changes: changes.clone() };

    let mut checks = vec![];
    let (mut conflict, mut git_unknown, mut queued, mut no_permission) = (false, false, false, false);
    for c in mergeability.map(|m| arr(&m["values"])).unwrap_or(&[]) {
        let state = check_state(s(&c["status"]));
        let blocking = c["blocking"].as_bool().unwrap_or(state == CheckState::Fail);
        match s(&c["type"]).unwrap_or("") {
            "pullrequest_state_check" => queued = queued || s(&c["state"]).unwrap_or("").to_uppercase().contains("QUEUE"),
            "current_user_permission_check" => {
                if state == CheckState::Fail {
                    no_permission = true;
                    checks.push(check("Your merge permission", CheckState::Fail, Some("Someone with merge access has to merge it".into()), blocking));
                }
            }
            "git_mergeability_check" => {
                conflict = state == CheckState::Fail;
                git_unknown = state == CheckState::Unknown;
                let detail = if conflict {
                    Some(if s(&c["reason"]) == Some("merge_impossible") {
                        format!("Git can't merge this into {target}")
                    } else {
                        format!("Conflicts with {target}")
                    })
                } else if git_unknown {
                    Some("Bitbucket couldn't check for conflicts".into())
                } else {
                    None
                };
                checks.push(check("Conflicts", state, detail, blocking));
            }
            "standard_merge_check" => checks.push(standard(c, state, blocking, &context)),
            "custom_pre_merge_check" | "custom_on_merge_check" | "custom_merge_check" => {
                let label = s(&c["check"]["name"]).or(s(&c["name"])).unwrap_or("Custom check");
                let detail = s(&c["message"]).or(s(&c["check"]["message"])).map(str::to_string);
                checks.push(check(label, state, detail, blocking));
            }
            "merge_queue_check" => {
                queued = queued || c["queued"].as_bool() == Some(true);
                let detail = queued.then(|| "Waiting in the merge queue".to_string());
                checks.push(check("Merge queue", if queued { CheckState::Pending } else { state }, detail, blocking));
            }
            _ => {}
        }
    }
    checks.extend(context.extra_checks(&checks));

    let (status, summary) = match s(&pr["state"]).unwrap_or("").to_uppercase().as_str() {
        "MERGED" => (Status::Merged, format!("Merged into {target}")),
        "DECLINED" => (Status::Declined, "Declined".into()),
        "SUPERSEDED" => (Status::Declined, "Superseded by another pull request".into()),
        _ => open(
            &checks,
            pr["draft"].as_bool().unwrap_or(false),
            conflict,
            queued,
            mergeability.is_some() && !git_unknown,
            no_permission,
        ),
    };
    Snapshot { extra: Default::default(), build_runs: vec![],
        title: text(&pr["title"], "Untitled"),
        author: text(&pr["author"]["display_name"], ""),
        source_branch: text(&pr["source"]["branch"]["name"], "?"),
        target_branch: target,
        status,
        summary,
        checks: if status.is_final() { vec![] } else { checks },
        builds,
        approved_by: approved,
        changes_requested_by: changes,
        fetched_at: now(),
        updated_at: service_date(pr["updated_on"].as_str()),
        head: s(&pr["source"]["commit"]["hash"]).map(str::to_string),
        merge_method: None,
        update: None,
        comments: None,
    }
}

fn standard(c: &Value, state: CheckState, blocking: bool, context: &Context) -> Check {
    let inner = &c["check"];
    let kind = s(&inner["kind"]).or(s(&c["kind"])).unwrap_or("merge_check");
    let need = count(if inner["requirement"].is_null() { &c["requirement"] } else { &inner["requirement"] });
    let have = count(if inner["observed"].is_null() { &c["observed"] } else { &inner["observed"] });
    let bad = state == CheckState::Fail;
    let spaced = kind.replace('_', " ");
    let mut label = spaced.chars().next().map(|f| f.to_uppercase().collect::<String>() + &spaced[f.len_utf8()..]).unwrap_or_default();
    let mut detail = None;

    if kind.contains("approval") {
        label = if kind.contains("default_reviewer") { "Default reviewer approvals" } else { "Approvals" }.into();
        if kind.contains("reset") || kind.contains("smart") {
            label = "Approval reset".into();
        } else if let (Some(need), Some(have)) = (need, have) {
            detail = Some(if bad && need > have {
                let more = need - have;
                format!("Needs {more} more approval{}", if more == 1 { "" } else { "s" })
            } else {
                format!("{have} of {need}")
            });
        } else if bad {
            detail = Some("Needs more approvals".into());
        }
    } else if kind.contains("build") && kind.contains("fail") {
        // Bitbucket also sends separate checks for failed and for running builds. Each says only its own part.
        label = "Failed builds".into();
        let failed = context.builds.failed;
        detail = bad.then(|| if failed > 0 { plural(failed, "build") + " failed" } else { "Has failed builds".into() });
    } else if kind.contains("build") && kind.contains("progress") {
        label = "Running builds".into();
        let running = context.builds.running;
        detail = bad.then(|| if running > 0 { plural(running, "build") + " running" } else { "Builds still running".into() });
    } else if kind.contains("build") {
        label = "Builds".into();
        detail = context.build_text().or_else(|| bad.then(|| "Needs a passing build".into()));
    } else if kind.contains("task") {
        label = "Tasks".into();
        let open = have.unwrap_or(context.tasks);
        detail = bad.then(|| if open > 0 { plural(open, "open task") } else { "Has open tasks".into() });
    } else if kind.contains("change") && kind.contains("request") {
        label = "Change requests".into();
        detail = bad.then(|| context.changes_text().unwrap_or_else(|| "Changes requested".into()));
    } else if kind.contains("behind") {
        label = "Up to date".into();
        detail = bad.then(|| match have {
            Some(n) => format!("{} behind {}", plural(n, "commit"), context.target),
            None => format!("Too far behind {}", context.target),
        });
    }
    check(label, state, detail, blocking)
}

fn check_state(s: Option<&str>) -> CheckState {
    match s.unwrap_or("").to_uppercase().as_str() {
        "PASSED" => CheckState::Pass,
        "FAILED" => CheckState::Fail,
        "PENDING" => CheckState::Pending,
        "SKIPPED" => CheckState::Skipped,
        _ => CheckState::Unknown,
    }
}

// Bitbucket Data Center

/// `merge` is the answer of `GET .../merge`; None when it could not be read.
pub fn server(pr: &Value, merge: Option<&Value>, builds: Builds) -> Snapshot {
    let target = text(&pr["toRef"]["displayId"], "?");
    let (mut approved, mut changes) = (vec![], vec![]);
    for r in arr(&pr["reviewers"]) {
        let name = text(&r["user"]["displayName"], "Someone");
        if s(&r["status"]) == Some("NEEDS_WORK") {
            changes.push(name);
        } else if r["approved"].as_bool() == Some(true) {
            approved.push(name);
        }
    }
    let context = Context {
        target: target.clone(),
        builds,
        tasks: int(&pr["properties"]["openTaskCount"]).unwrap_or(0),
        approved: approved.clone(),
        changes: changes.clone(),
    };
    let mut checks = vec![];
    let (mut conflict, mut git_unknown) = (false, false);
    if let Some(merge) = merge {
        conflict = merge["conflicted"].as_bool().unwrap_or(false);
        git_unknown = !conflict && s(&merge["outcome"]) == Some("UNKNOWN");
        let state = if conflict { CheckState::Fail } else if git_unknown { CheckState::Unknown } else { CheckState::Pass };
        checks.push(check("Conflicts", state, conflict.then(|| format!("Conflicts with {target}")), conflict));
        for veto in arr(&merge["vetoes"]) {
            let short = s(&veto["summaryMessage"]).unwrap_or("Merge check failed");
            let long = s(&veto["detailedMessage"]);
            checks.push(check(short, CheckState::Fail, long.filter(|l| *l != short).map(str::to_string), true));
        }
    }
    checks.extend(context.extra_checks(&checks));

    let (status, summary) = match s(&pr["state"]).unwrap_or("").to_uppercase().as_str() {
        "MERGED" => (Status::Merged, format!("Merged into {target}")),
        "DECLINED" => (Status::Declined, "Declined".into()),
        _ => {
            let known = merge.is_some() && !git_unknown;
            // Bitbucket says "no" without a listed reason: blocked, but we can't name the cause.
            if merge.is_some_and(|m| m["canMerge"].as_bool() == Some(false)) && !checks.iter().any(|c| c.blocking) && known {
                checks.push(check("Merge blocked by Bitbucket", CheckState::Fail, None, true));
            }
            open(&checks, pr["draft"].as_bool().unwrap_or(false), conflict, false, known, false)
        }
    };
    Snapshot { extra: Default::default(), build_runs: vec![],
        title: text(&pr["title"], "Untitled"),
        author: text(&pr["author"]["user"]["displayName"], ""),
        source_branch: text(&pr["fromRef"]["displayId"], "?"),
        target_branch: target,
        status,
        summary,
        checks: if status.is_final() { vec![] } else { checks },
        builds,
        approved_by: approved,
        changes_requested_by: changes,
        fetched_at: now(),
        updated_at: int(&pr["updatedDate"]).map(|ms| ms as f64 / 1000.0),
        head: s(&pr["fromRef"]["latestCommit"]).map(str::to_string),
        merge_method: None,
        update: None,
        comments: None,
    }
}

// GitHub

struct Run {
    name: String,
    state: CheckState,
    required: bool,
    url: Option<String>,
}

/// `nodes` are the check runs and commit statuses of the newest commit.
pub fn github(repo: &Value, nodes: &[Value], checks_hidden: bool) -> Snapshot {
    let pr = &repo["pullRequest"];
    let rule = &pr["baseRef"]["refUpdateRule"];
    let target = text(&pr["baseRefName"], "?");
    let person = |v: &Value| s(&v["name"]).filter(|n| !n.is_empty()).or(s(&v["login"])).unwrap_or("Someone").to_string();
    let reviews = arr(&pr["latestOpinionatedReviews"]["nodes"]);
    let by = |state: &str| reviews.iter().filter(|r| s(&r["state"]) == Some(state)).map(|r| person(&r["author"])).collect::<Vec<_>>();
    let (approved, changes) = (by("APPROVED"), by("CHANGES_REQUESTED"));
    let context = Context { target: target.clone(), builds: Builds::default(), tasks: 0, approved: approved.clone(), changes: changes.clone() };

    // GitHub's verdict decides; everything below explains it.
    let verdict = s(&pr["mergeStateStatus"]).unwrap_or("UNKNOWN");
    let draft = pr["isDraft"].as_bool().unwrap_or(false);
    let blocked = verdict == "BLOCKED" || verdict == "BEHIND" || draft;
    let conflict = verdict == "DIRTY" || s(&pr["mergeable"]) == Some("CONFLICTING");
    let git_unknown = !conflict && s(&pr["mergeable"]) != Some("MERGEABLE");
    let queued = pr["isInMergeQueue"].as_bool().unwrap_or(false);
    let hidden = checks_hidden || nodes.iter().any(Value::is_null);
    let mut checks = vec![check(
        "Conflicts",
        if conflict { CheckState::Fail } else if git_unknown { CheckState::Unknown } else { CheckState::Pass },
        if conflict {
            Some(format!("Conflicts with {target}"))
        } else if git_unknown {
            Some("GitHub is still checking for conflicts".into())
        } else {
            None
        },
        conflict,
    )];

    match s(&pr["reviewDecision"]) {
        Some("APPROVED") => {
            let detail = (!approved.is_empty()).then(|| format!("Approved by {}", names(&approved)));
            checks.push(check("Approvals", CheckState::Pass, detail, false));
        }
        Some("REVIEW_REQUIRED") => {
            let more = int(&rule["requiredApprovingReviewCount"]).unwrap_or(0) - approved.len() as i64;
            let detail = if more > 0 {
                format!("Needs {more} more approval{}", if more == 1 { "" } else { "s" })
            } else if rule["requiresCodeOwnerReviews"].as_bool() == Some(true) {
                "Needs a code owner's approval".into()
            } else {
                "Needs an approval".into()
            };
            checks.push(check("Approvals", CheckState::Fail, Some(detail), blocked));
        }
        Some("CHANGES_REQUESTED") => {
            let detail = context.changes_text().unwrap_or_else(|| "Changes requested".into());
            checks.push(check("Change requests", CheckState::Fail, Some(detail), blocked));
        }
        _ => {}
    }

    let runs = latest(nodes);
    let (required, others): (Vec<&Run>, Vec<&Run>) = runs.iter().partition(|r| r.required);
    let missing: Vec<String> = if blocked && !hidden {
        arr(&rule["requiredStatusCheckContexts"])
            .iter()
            .filter_map(|n| n.as_str())
            .filter(|name| !runs.iter().any(|r| r.name == *name))
            .map(str::to_string)
            .collect()
    } else {
        vec![]
    };
    if !required.is_empty() || !missing.is_empty() {
        let mut c = summary(&required, "Required checks");
        if c.state != CheckState::Fail && !missing.is_empty() {
            c.state = CheckState::Pending;
            c.detail = Some(if missing.len() == 1 { format!("Waiting for {}", missing[0]) } else { format!("Waiting for {} checks", missing.len()) });
        }
        c.blocking = blocked && c.state != CheckState::Pass;
        checks.push(c);
    }
    if !others.is_empty() {
        let label = if required.is_empty() && missing.is_empty() { "Checks" } else { "Other checks" };
        checks.push(summary(&others, label));
    }
    if hidden {
        checks.push(check("Checks", CheckState::Unknown, Some("This token can't read all check results".into()), false));
    } else if verdict == "UNSTABLE" && !runs.iter().any(|r| matches!(r.state, CheckState::Fail | CheckState::Pending)) {
        checks.push(check("Checks", CheckState::Pending, Some("Some checks haven't passed".into()), false));
    }
    if verdict == "BEHIND" {
        checks.push(check("Up to date", CheckState::Fail, Some(format!("Behind {target}")), true));
    }
    checks.extend(context.extra_checks(&checks));

    let unresolved = arr(&pr["reviewThreads"]["nodes"]).iter().filter(|t| t["isResolved"].as_bool() == Some(false)).count();
    if unresolved > 0 {
        let explains =
            rule["requiresConversationResolution"].as_bool() == Some(true) || (verdict == "BLOCKED" && !checks.iter().any(|c| c.blocking));
        checks.push(check("Conversations", CheckState::Fail, Some(plural(unresolved as i64, "unresolved conversation")), blocked && explains));
    }
    if queued {
        checks.push(check("Merge queue", CheckState::Pending, Some("Waiting in the merge queue".into()), true));
    }
    if verdict == "BLOCKED" && !draft && !checks.iter().any(|c| c.blocking) {
        let detail = if hidden { "Blocked by a rule or a check this token can't read" } else { "Blocked by the repository's rules" };
        checks.push(check("Repository rules", CheckState::Fail, Some(detail.into()), true));
    }
    let no_permission = ["READ", "TRIAGE", "MODERATE"].contains(&s(&repo["viewerPermission"]).unwrap_or(""));
    if no_permission {
        checks.push(check("Your merge permission", CheckState::Fail, Some("Someone with write access has to merge it".into()), false));
    }

    let (status, summary_text) = match s(&pr["state"]).unwrap_or("") {
        "MERGED" => (Status::Merged, format!("Merged into {target}")),
        "CLOSED" => (Status::Declined, "Closed".into()),
        _ => open(&checks, draft, conflict, queued, !git_unknown && verdict != "UNKNOWN", no_permission),
    };
    let tally = |state: CheckState| runs.iter().filter(|r| r.state == state).count() as u32;
    let builds = Builds { passed: tally(CheckState::Pass), failed: tally(CheckState::Fail), running: tally(CheckState::Pending) };
    let build_runs = if status.is_final() { vec![] } else { runs.iter().map(|r| BuildRun::new(&r.name, r.state, r.url.as_deref())).collect() };
    Snapshot { extra: Default::default(), build_runs,
        title: text(&pr["title"], "Untitled"),
        author: person(&pr["author"]),
        source_branch: text(&pr["headRefName"], "?"),
        target_branch: target,
        status,
        summary: summary_text,
        checks: if status.is_final() { vec![] } else { checks },
        builds,
        approved_by: approved,
        changes_requested_by: changes,
        fetched_at: now(),
        updated_at: service_date(pr["updatedAt"].as_str()),
        head: s(&pr["headRefOid"]).map(str::to_string),
        merge_method: github_merge_method(repo),
        update: (verdict == "BEHIND" && !status.is_final() && pr["viewerCanUpdateBranch"].as_bool() == Some(true)).then(|| "merge".into()),
        comments: None,
    }
}

/// What GitHub's own button would do for this person: their last or the default method, if it's allowed here.
pub fn github_merge_method(repo: &Value) -> Option<String> {
    if repo["pullRequest"]["isMergeQueueEnabled"].as_bool() == Some(true) {
        return Some("queue".into());
    }
    let linear = repo["pullRequest"]["baseRef"]["refUpdateRule"]["requiresLinearHistory"].as_bool() == Some(true);
    let allowed = |m: &str| match m {
        "merge" => repo["mergeCommitAllowed"].as_bool() == Some(true) && !linear,
        "squash" => repo["squashMergeAllowed"].as_bool() == Some(true),
        "rebase" => repo["rebaseMergeAllowed"].as_bool() == Some(true),
        _ => false,
    };
    let usual = s(&repo["viewerDefaultMergeMethod"]).map(str::to_lowercase).unwrap_or_else(|| "merge".into());
    [usual.as_str(), "merge", "squash", "rebase"].into_iter().find(|m| allowed(m)).map(str::to_string)
}

/// One entry per check. A check that ran again counts only once, with its newest result.
fn latest(nodes: &[Value]) -> Vec<Run> {
    let mut order: Vec<String> = vec![];
    let mut newest: HashMap<String, (String, Run)> = HashMap::new();
    for n in nodes.iter().filter(|n| !n.is_null()) {
        let is_run = s(&n["__typename"]) == Some("CheckRun");
        let name = s(if is_run { &n["name"] } else { &n["context"] }).unwrap_or("Check").to_string();
        let flow = &n["checkSuite"]["workflowRun"];
        let key = [if is_run { "run" } else { "status" }, &name, s(&flow["workflow"]["name"]).unwrap_or(""), s(&flow["event"]).unwrap_or("")]
            .join("\n");
        let state = if is_run && s(&n["status"]) != Some("COMPLETED") {
            CheckState::Pending
        } else {
            match s(if is_run { &n["conclusion"] } else { &n["contextState"] }).unwrap_or("") {
                "SUCCESS" | "NEUTRAL" => CheckState::Pass,
                "SKIPPED" => CheckState::Skipped,
                "PENDING" | "EXPECTED" | "STALE" | "" => CheckState::Pending,
                _ => CheckState::Fail, // FAILURE, ERROR, TIMED_OUT, CANCELLED, ACTION_REQUIRED, STARTUP_FAILURE
            }
        };
        let at = s(if is_run { &n["startedAt"] } else { &n["createdAt"] }).unwrap_or("9999").to_string(); // not started yet
        if newest.get(&key).is_some_and(|(known, _)| *known > at) {
            continue;
        }
        if !newest.contains_key(&key) {
            order.push(key.clone());
        }
        let url = s(if is_run { &n["detailsUrl"] } else { &n["targetUrl"] }).map(str::to_string);
        newest.insert(key, (at, Run { name, state, required: n["isRequired"].as_bool().unwrap_or(false), url }));
    }
    order.into_iter().filter_map(|k| newest.remove(&k).map(|(_, r)| r)).collect()
}

fn summary(runs: &[&Run], label: &str) -> Check {
    let pick = |state: CheckState| runs.iter().filter(|r| r.state == state).collect::<Vec<_>>();
    let (failed, pending, passed) = (pick(CheckState::Fail), pick(CheckState::Pending), pick(CheckState::Pass));
    if !failed.is_empty() {
        let detail = if failed.len() == 1 { format!("{} failed", failed[0].name) } else { format!("{} checks failed", failed.len()) };
        return check(label, CheckState::Fail, Some(detail), false);
    }
    if !pending.is_empty() {
        let detail = if pending.len() == 1 { format!("{} is running", pending[0].name) } else { format!("{} checks running", pending.len()) };
        return check(label, CheckState::Pending, Some(detail), false);
    }
    if passed.is_empty() {
        check(label, CheckState::Skipped, Some("Skipped".into()), false)
    } else {
        check(label, CheckState::Pass, Some(format!("{} passed", passed.len())), false)
    }
}

// GitLab

/// GitLab hasn't worked out yet whether it can be merged.
pub fn gitlab_undecided(mr: &Value) -> bool {
    matches!(gitlab_verdict(mr), "unchecked" | "checking" | "preparing" | "approvals_syncing")
}

/// `detailed_merge_status`, or its older and coarser form from servers before GitLab 15.6.
fn gitlab_verdict(mr: &Value) -> &str {
    s(&mr["detailed_merge_status"]).unwrap_or(match s(&mr["merge_status"]) {
        Some("can_be_merged") => "mergeable",
        Some("cannot_be_merged") => "conflict",
        _ => "unchecked",
    })
}

/// `approvals` and `reviewers` are None when GitLab did not answer those requests.
pub fn gitlab(mr: &Value, approvals: Option<&Value>, reviewers: Option<&Value>) -> Snapshot {
    let target = text(&mr["target_branch"], "?");
    // GitLab's verdict decides, but it names only the first reason. The rest comes from the other fields.
    let verdict = gitlab_verdict(mr);
    let closed_to_merge = verdict != "mergeable";
    let person = |v: &Value| text(&v["user"]["name"], "Someone");
    let approved: Vec<String> = approvals.map(|a| arr(&a["approved_by"]).iter().map(person).collect()).unwrap_or_default();
    let changes: Vec<String> = reviewers
        .map(|r| arr(r).iter().filter(|r| s(&r["state"]) == Some("requested_changes")).map(person).collect())
        .unwrap_or_default();
    let context = Context { target: target.clone(), builds: Builds::default(), tasks: 0, approved: approved.clone(), changes: changes.clone() };

    let conflict = verdict == "conflict" || mr["has_conflicts"].as_bool() == Some(true);
    let git_unknown = !conflict && gitlab_undecided(mr);
    let mut checks = vec![check(
        "Conflicts",
        if conflict { CheckState::Fail } else if git_unknown { CheckState::Unknown } else { CheckState::Pass },
        if conflict {
            Some(format!("Conflicts with {target}"))
        } else if git_unknown {
            Some("GitLab is still checking whether it can be merged".into())
        } else {
            None
        },
        conflict,
    )];

    let missing = approvals.and_then(|a| int(&a["approvals_left"])).unwrap_or(0);
    if closed_to_merge && (missing > 0 || verdict == "not_approved") {
        let detail = if missing > 0 { format!("Needs {} more approval{}", missing, if missing == 1 { "" } else { "s" }) } else { "Needs an approval".into() };
        checks.push(check("Approvals", CheckState::Fail, Some(detail), true));
    }
    if verdict == "requested_changes" {
        let detail = context.changes_text().unwrap_or_else(|| "Changes requested".into());
        checks.push(check("Change requests", CheckState::Fail, Some(detail), true));
    }

    let mut builds = Builds::default();
    let needed = matches!(verdict, "ci_must_pass" | "ci_still_running");
    let (mut state, mut detail) = match s(&mr["head_pipeline"]["status"]) {
        None => (CheckState::Unknown, "A pipeline has to pass"),
        Some("success") => (CheckState::Pass, "Pipeline passed"),
        Some("failed") => (CheckState::Fail, "Pipeline failed"),
        Some("canceled") => (CheckState::Fail, "Pipeline was canceled"),
        Some("skipped") => (CheckState::Skipped, "Pipeline was skipped"),
        Some("manual") => (CheckState::Pending, "Pipeline waits for a manual job"),
        Some(_) => (CheckState::Pending, "Pipeline is running"),
    };
    match state {
        CheckState::Pass => builds.passed = 1,
        CheckState::Fail => builds.failed = 1,
        CheckState::Pending => builds.running = 1,
        _ => {}
    }
    let pipeline = &mr["head_pipeline"];
    let pipeline_run = (!pipeline.is_null()).then(|| {
        let name = int(&pipeline["id"]).map_or_else(|| "Pipeline".to_string(), |id| format!("Pipeline #{id}"));
        BuildRun::new(&name, state, s(&pipeline["web_url"]))
    });
    if verdict == "ci_still_running" && state != CheckState::Pending {
        (state, detail) = (CheckState::Pending, "Pipeline is running");
    } else if verdict == "ci_must_pass" && matches!(state, CheckState::Pass | CheckState::Skipped | CheckState::Unknown) {
        (state, detail) = (CheckState::Fail, "A pipeline has to pass"); // the one shown isn't the one GitLab needs
    }
    if state != CheckState::Unknown {
        checks.push(check("Pipeline", state, Some(detail.into()), needed));
    }

    // False only when the project asks for every thread to be resolved.
    if verdict == "discussions_not_resolved" || mr["blocking_discussions_resolved"].as_bool() == Some(false) {
        checks.push(check("Threads", CheckState::Fail, Some("Unresolved threads".into()), closed_to_merge));
    }
    let rule = match verdict {
        "need_rebase" => Some(("Up to date", format!("Behind {target}, needs a rebase"))),
        "merge_request_blocked" => Some(("Dependencies", "Another merge request has to be merged first".into())),
        "status_checks_must_pass" => Some(("Status checks", "External status checks have to pass".into())),
        "jira_association_missing" => Some(("Jira issue", "No Jira issue in the title or description".into())),
        "security_policy_violations" => Some(("Security policies", "Doesn't meet a security policy".into())),
        "security_policy_pipeline_check" => Some(("Security policies", "Every pipeline has to pass for a security policy".into())),
        "locked_paths" | "locked_lfs_files" => Some(("Locked files", "Changes files that somebody locked".into())),
        "merge_time" => Some(("Merge time", "Scheduled to be merged later".into())),
        "title_regex" => Some(("Title", "The title doesn't follow the project's rule".into())),
        "commits_status" => Some(("Commits", "The source branch is gone or has no commits".into())),
        "mergeable" | "conflict" | "not_approved" | "requested_changes" | "ci_must_pass" | "ci_still_running" | "discussions_not_resolved"
        | "draft_status" | "not_open" => None,
        _ if git_unknown => None,
        // From a newer GitLab: its own word for it is better than nothing.
        other => Some(("Project rules", format!("Blocked by GitLab: {}", other.replace('_', " ")))),
    };
    if let Some((label, detail)) = rule {
        checks.push(check(label, CheckState::Fail, Some(detail), true));
    }
    if mr["merge_when_pipeline_succeeds"].as_bool() == Some(true) {
        checks.push(check("Auto-merge", CheckState::Pass, Some("Merges by itself when everything passes".into()), false));
    }
    checks.extend(context.extra_checks(&checks));
    let no_permission = mr["user"]["can_merge"].as_bool() == Some(false);
    if no_permission {
        checks.push(check("Your merge permission", CheckState::Fail, Some("Someone who can merge into this branch has to do it".into()), false));
    }

    let draft = mr["draft"].as_bool().or(mr["work_in_progress"].as_bool()).unwrap_or(false) || verdict == "draft_status";
    let (status, summary) = match s(&mr["state"]).unwrap_or("") {
        "merged" => (Status::Merged, format!("Merged into {target}")),
        "closed" => (Status::Declined, "Closed".into()),
        "locked" => (Status::Running, "Being merged".into()),
        _ => open(&checks, draft, conflict, false, !git_unknown, no_permission),
    };
    Snapshot { extra: Default::default(), build_runs: pipeline_run.into_iter().filter(|_| !status.is_final()).collect(),
        title: text(&mr["title"], "Untitled"),
        author: text(&mr["author"]["name"], ""),
        source_branch: text(&mr["source_branch"], "?"),
        target_branch: target,
        status,
        summary,
        checks: if status.is_final() { vec![] } else { checks },
        builds,
        approved_by: approved,
        changes_requested_by: changes,
        fetched_at: now(),
        updated_at: service_date(mr["updated_at"].as_str()),
        head: s(&mr["sha"]).map(str::to_string),
        merge_method: (mr["squash_on_merge"].as_bool() == Some(true)).then(|| "squash".into()),
        update: (verdict == "need_rebase" && !status.is_final()).then(|| "rebase".into()),
        comments: None,
    }
}

// Shared

struct Context {
    target: String,
    builds: Builds,
    tasks: i64,
    approved: Vec<String>,
    changes: Vec<String>,
}

impl Context {
    fn build_text(&self) -> Option<String> {
        let b = &self.builds;
        if b.failed > 0 {
            Some(plural(b.failed, "build") + " failed")
        } else if b.running > 0 {
            Some(plural(b.running, "build") + " running")
        } else if b.passed > 0 {
            Some(format!("{} passed", b.passed))
        } else {
            None
        }
    }

    fn changes_text(&self) -> Option<String> {
        (!self.changes.is_empty()).then(|| format!("Changes requested by {}", names(&self.changes)))
    }

    /// Useful facts that no configured merge check covers. They never block.
    fn extra_checks(&self, existing: &[Check]) -> Vec<Check> {
        let covered = |word: &str| existing.iter().any(|c| c.label.to_lowercase().contains(word));
        let mut out = vec![];
        if self.builds.total() > 0 && !covered("build") {
            let state = if self.builds.failed > 0 {
                CheckState::Fail
            } else if self.builds.running > 0 {
                CheckState::Pending
            } else {
                CheckState::Pass
            };
            out.push(check("Builds", state, self.build_text(), false));
        }
        if !self.approved.is_empty() && !covered("approv") {
            out.push(check("Approvals", CheckState::Pass, Some(format!("Approved by {}", names(&self.approved))), false));
        }
        if let Some(changes) = self.changes_text().filter(|_| !covered("change")) {
            out.push(check("Change requests", CheckState::Fail, Some(changes), false));
        }
        if self.tasks > 0 && !covered("task") {
            out.push(check("Tasks", CheckState::Fail, Some(plural(self.tasks, "open task")), false));
        }
        out
    }
}

fn open(checks: &[Check], draft: bool, conflict: bool, queued: bool, known: bool, no_permission: bool) -> (Status, String) {
    // Lacking merge rights doesn't make the pull request itself unready.
    let mine = |c: &&Check| c.label != "Your merge permission";
    let blockers: Vec<&Check> = checks.iter().filter(|c| c.blocking).filter(mine).collect();
    // Two checks can give the same reason, such as "1 build running": say it once.
    let join = |list: &[&Check]| {
        let mut parts: Vec<String> = vec![];
        for text in list.iter().map(|c| c.detail.clone().unwrap_or_else(|| c.label.clone())) {
            if !parts.contains(&text) {
                parts.push(text);
            }
        }
        parts.join(" · ")
    };

    if draft {
        return (Status::Draft, "Draft".into());
    }
    if conflict {
        let shown: Vec<&Check> = if blockers.is_empty() { checks.iter().filter(|c| c.label == "Conflicts").collect() } else { blockers };
        return (Status::Conflict, join(&shown));
    }
    if queued {
        return (Status::Running, "In the merge queue".into());
    }
    let failed: Vec<&Check> = blockers.iter().copied().filter(|c| c.state == CheckState::Fail).collect();
    if !failed.is_empty() {
        return (Status::Blocked, join(&failed));
    }
    let pending: Vec<&Check> = blockers.iter().copied().filter(|c| c.state == CheckState::Pending).collect();
    if !pending.is_empty() {
        return (Status::Running, join(&pending));
    }
    if !known || !blockers.is_empty() {
        return (Status::Unknown, if blockers.is_empty() { "Merge checks not available".into() } else { join(&blockers) });
    }
    let mut summary = String::from("Ready to merge");
    if no_permission {
        summary += " by someone with access";
    }
    let rest: Vec<&Check> = checks.iter().filter(|c| !c.blocking).filter(mine).collect();
    let warning = rest.iter().find(|c| c.state == CheckState::Fail).or_else(|| rest.iter().find(|c| c.state == CheckState::Pending));
    if let Some(w) = warning {
        summary += " · ";
        summary += w.detail.as_deref().unwrap_or(&w.label);
    }
    (Status::Ready, summary)
}

#[cfg(test)]
mod when_it_changed {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_service_says_when_a_pull_request_last_changed() {
        let day = Some(1767348000.0); // 2026-01-02 10:00 UTC
        let cloud = cloud(&json!({"state": "OPEN", "updated_on": "2026-01-02T10:00:00.123456+00:00"}), None, Builds::default());
        let server = server(&json!({"state": "OPEN", "updatedDate": 1767348000000i64}), None, Builds::default());
        let github = github(&json!({"pullRequest": {"state": "OPEN", "updatedAt": "2026-01-02T10:00:00Z"}}), &[], false);
        let gitlab = gitlab(&json!({"state": "opened", "updated_at": "2026-01-02T10:00:00.000Z"}), None, None);
        assert_eq!([cloud.updated_at, server.updated_at, github.updated_at, gitlab.updated_at], [day; 4]);
        assert_eq!(super::cloud(&json!({"state": "OPEN"}), None, Builds::default()).updated_at, None, "unknown stays unknown");
    }
}
