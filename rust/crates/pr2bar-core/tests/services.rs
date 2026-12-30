//! Tests of checking, notifying and merging, against a pretend Bitbucket, GitHub and GitLab
//! (`mock_server.py`). One test per service or two, in order: each part builds on the one before.

use pr2bar_core::changes::ChangeEvent;
use pr2bar_core::client::{Client, Credential, ServiceError};
use pr2bar_core::discovery::{Discovery, Findings, FoundPr, Search};
use pr2bar_core::refresher::{MergeOutcome, Refresher};
use pr2bar_core::{AppState, Builds, PrLink, Service, Snapshot, Status, Store, TrackedPr};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::Duration;

struct Mock {
    base: String,
    process: Child,
    http: reqwest::blocking::Client,
}

impl Mock {
    fn start() -> Mock {
        // One server per test: they run at the same time. The server takes a free port itself and says which,
        // so that no other test can be given the same one in between.
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mock_server.py");
        let mut process =
            Command::new("python3").arg(script).arg("0").stdout(std::process::Stdio::piped()).spawn().expect("python3");
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(process.stdout.take().expect("its output")), &mut line).expect("its port");
        let port: u16 = line.trim().parse().expect("a port number");
        Mock { base: format!("http://127.0.0.1:{port}"), process, http: reqwest::blocking::Client::new() }
    }

    fn set(&self, routes: Value) {
        self.http.post(format!("{}/set", self.base)).body(routes.to_string()).send().unwrap();
    }

    fn dump(&self) -> Value {
        self.http.get(format!("{}/dump", self.base)).send().unwrap().json().unwrap()
    }

    fn merges(&self) -> Vec<Value> {
        self.dump()["merges"].as_array().cloned().unwrap_or_default()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        let _ = self.process.kill();
    }
}

struct World {
    mock: Mock,
    store: Store,
    refresher: Refresher,
    _dir: tempfile::TempDir,
}

impl World {
    fn pr(&self, key_end: &str) -> TrackedPr {
        self.store.read().unwrap().prs.into_iter().find(|p| p.key.ends_with(key_end) || p.key.contains(key_end)).unwrap()
    }
    fn run(&self) -> Vec<ChangeEvent> {
        self.refresher.run(&self.store, false).unwrap().events
    }
    fn add(&self, url: &str, group: Option<&str>) {
        self.store
            .edit(|s| {
                let g = group.and_then(|g| s.group_id_named(g));
                s.add(&PrLink::find(url), g.as_deref(), None);
                Ok::<_, std::io::Error>(())
            })
            .unwrap();
    }
    fn edit(&self, change: impl FnOnce(&mut AppState)) {
        self.store.edit(|s| Ok::<_, std::io::Error>(change(s))).unwrap();
    }
    fn merge(&self, key: &str, head: &str, target: &str) -> MergeOutcome {
        self.refresher.merge(&self.store, key, Some(head), target).unwrap()
    }
}

fn titles(events: &[ChangeEvent]) -> Vec<&str> {
    events.iter().map(|e| e.title.as_str()).collect()
}

// Bitbucket Cloud answers
const P: &str = "/2.0/repositories/acme/api/pullrequests/";

fn cloud_pr(state: &str, draft: bool, tasks: i64, people: Value) -> Value {
    json!({"title": "Fix login", "state": state, "draft": draft, "task_count": tasks, "participants": people,
           "author": {"display_name": "Dana"}, "source": {"branch": {"name": "fix"}}, "destination": {"branch": {"name": "main"}}})
}
fn open_pr() -> Value {
    cloud_pr("OPEN", false, 0, json!([]))
}
fn person(n: &str, approved: bool, state: Option<&str>) -> Value {
    json!({"user": {"display_name": n}, "approved": approved, "state": state})
}
fn check(kind: &str, status: &str, blocking: bool, extra: Value) -> Value {
    let mut c = json!({"type": kind, "status": status, "blocking": blocking, "required": true});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}
fn clean() -> Value {
    check("git_mergeability_check", "PASSED", false, json!({"reason": "clean"}))
}
fn std_check(kind: &str, status: &str, need: Value, have: Value) -> Value {
    check("standard_merge_check", status, status != "PASSED", json!({"check": {"kind": kind, "requirement": need, "observed": have}}))
}
fn builds(states: &[&str]) -> Value {
    json!({"values": states.iter().map(|s| json!({"state": s})).collect::<Vec<_>>()})
}

// GitHub answers
fn run(name: &str, result: Option<&str>, required: bool, at: &str, flow: &str) -> Value {
    json!({"__typename": "CheckRun", "name": name, "status": if result.is_none() { "IN_PROGRESS" } else { "COMPLETED" }, "conclusion": result,
           "startedAt": at, "isRequired": required, "checkSuite": {"workflowRun": {"event": "pull_request", "workflow": {"name": flow}}}})
}
fn r(name: &str, result: Option<&str>) -> Value {
    run(name, result, false, "2026-01-01T10:00:00Z", "CI")
}
fn required(name: &str, result: Option<&str>) -> Value {
    run(name, result, true, "2026-01-01T10:00:00Z", "CI")
}
fn said(name: &str, state: &str) -> Value {
    json!({"__typename": "StatusContext", "context": name, "contextState": state, "createdAt": "2026-01-01T10:00:00Z", "isRequired": false})
}
fn review(who: &str, state: &str) -> Value {
    json!({"state": state, "author": {"login": who.to_lowercase(), "name": who}})
}
struct Hub {
    pr: Value,
    runs: Vec<Value>,
    next: Option<&'static str>,
    rule: Value,
    repo: Value,
    errors: Vec<Value>,
}
fn hub(verdict: &str) -> Hub {
    Hub { pr: json!({"mergeStateStatus": verdict}), runs: vec![], next: None, rule: Value::Null, repo: json!({}), errors: vec![] }
}
impl Hub {
    fn pr(mut self, fields: Value) -> Hub {
        for (k, v) in fields.as_object().unwrap() {
            self.pr[k] = v.clone();
        }
        self
    }
    fn runs(mut self, runs: Vec<Value>) -> Hub {
        self.runs = runs;
        self
    }
    fn rule(mut self, rule: Value) -> Hub {
        self.rule = rule;
        self
    }
    fn repo(mut self, repo: Value) -> Hub {
        self.repo = repo;
        self
    }
    fn next(mut self, cursor: &'static str) -> Hub {
        self.next = Some(cursor);
        self
    }
    fn errors(mut self, errors: Vec<Value>) -> Hub {
        self.errors = errors;
        self
    }
    fn json(self) -> Value {
        let rollup = if self.runs.is_empty() {
            Value::Null
        } else {
            json!({"contexts": {"pageInfo": {"hasNextPage": self.next.is_some(), "endCursor": self.next}, "nodes": self.runs}})
        };
        let mut pr = json!({"id": "PR_7", "title": "Add search", "state": "OPEN", "isDraft": false, "mergeable": "MERGEABLE",
            "reviewDecision": null, "isInMergeQueue": false, "isMergeQueueEnabled": false, "headRefName": "search", "baseRefName": "main",
            "headRefOid": "aaa", "author": {"login": "dana", "name": null}, "latestOpinionatedReviews": {"nodes": []},
            "reviewThreads": {"nodes": []}, "baseRef": {"refUpdateRule": self.rule}, "statusCheckRollup": rollup});
        for (k, v) in self.pr.as_object().unwrap() {
            pr[k] = v.clone();
        }
        let mut repo = json!({"nameWithOwner": "acme/web", "viewerPermission": "WRITE", "viewerDefaultMergeMethod": "SQUASH",
            "mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": false});
        for (k, v) in self.repo.as_object().unwrap() {
            repo[k] = v.clone();
        }
        repo["pullRequest"] = pr;
        let mut out = json!({"data": {"repository": repo}});
        if !self.errors.is_empty() {
            out["errors"] = self.errors.into();
        }
        out
    }
}

#[test]
fn checking_notifying_and_merging() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let creds: HashMap<String, Credential> = [
        ("bitbucket.org", "me@example.com", "good"),
        ("git.corp.io", "", "dc"),
        ("github.com", "", "gh"),
        ("ghe.corp.io", "", "gh"),
    ]
    .into_iter()
    .map(|(h, e, t)| (h.to_string(), Credential { email: e.into(), token: t.into() }))
    .collect();
    let lookup = creds.clone();
    let client = Client::with(Arc::new(move |h: &str| lookup.get(h).cloned()), Some(mock.base.clone()), Duration::ZERO);
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };

    // Cloud
    w.add("https://bitbucket.org/acme/api/pull-requests/1", Some("Login"));
    let step = |pr: Value, checks: Option<Vec<Value>>, b: Value| -> (Snapshot, Vec<ChangeEvent>) {
        let checks = checks.map(|c| json!({"values": c})).unwrap_or(json!({"_code": 403}));
        w.mock.set(json!({format!("{P}1"): pr, format!("{P}1/mergeability/checks"): checks, format!("{P}1/statuses"): b}));
        let events = w.run();
        (w.pr("api/pull-requests/1").snapshot.unwrap(), events)
    };
    let none = || json!({"values": []});

    let (s, e) = step(open_pr(), Some(vec![clean(), std_check("minimum_approvals", "FAILED", json!(2), json!(0))]), builds(&["INPROGRESS"]));
    assert_eq!(s.status, Status::Blocked, "needs approvals");
    assert_eq!(s.summary, "Needs 2 more approvals");
    assert!(e.is_empty(), "no notification for the first check");

    let lee = json!([person("Lee", true, None)]);
    let (s, e) = step(
        cloud_pr("OPEN", false, 0, lee.clone()),
        Some(vec![clean(), std_check("minimum_approvals", "FAILED", json!({"count": 2}), json!({"count": 1}))]),
        none(),
    );
    assert_eq!(s.summary, "Needs 1 more approval", "counts inside objects");
    assert_eq!(titles(&e), ["Approved by Lee"]);

    let (s, e) = step(
        cloud_pr("OPEN", false, 0, lee),
        Some(vec![
            clean(),
            std_check("minimum_approvals", "PASSED", json!(1), json!(1)),
            check("standard_merge_check", "PENDING", true, json!({"check": {"kind": "minimum_successful_builds"}})),
        ]),
        builds(&["INPROGRESS", "SUCCESSFUL"]),
    );
    assert_eq!((s.status, s.summary.as_str()), (Status::Running, "1 build running"));
    assert!(e.is_empty(), "running is quiet");

    let ready = || {
        vec![
            check("pullrequest_state_check", "PASSED", false, json!({"state": "OPEN"})),
            clean(),
            std_check("minimum_approvals", "PASSED", json!(1), json!(1)),
            std_check("minimum_successful_builds", "PASSED", json!(1), json!(1)),
        ]
    };
    let (s, e) = step(open_pr(), Some(ready()), builds(&["SUCCESSFUL"]));
    assert_eq!((s.status, s.summary.as_str()), (Status::Ready, "Ready to merge"));
    assert_eq!(titles(&e), ["Ready to merge"]);
    assert_eq!(e[0].subtitle, "api #1", "event subtitle");

    let (_, e) = step(open_pr(), Some(vec![clean(), std_check("minimum_successful_builds", "PENDING", json!(1), json!(0))]), builds(&["INPROGRESS"]));
    assert!(e.is_empty());
    let (_, e) = step(open_pr(), Some(ready()), builds(&["SUCCESSFUL"]));
    assert!(e.is_empty(), "ready, running, ready does not repeat");
    let (s, e) = step(open_pr(), Some(vec![clean(), std_check("minimum_successful_builds", "FAILED", json!(1), json!(0))]), builds(&["FAILED"]));
    assert_eq!(titles(&e), ["Build failed"]);
    assert_eq!(s.summary, "1 build failed");
    let (s, e) = step(
        cloud_pr("OPEN", false, 2, json!([person("Noa", false, Some("changes_requested"))])),
        Some(vec![
            clean(),
            std_check("no_unresolved_tasks", "FAILED", json!(0), json!(2)),
            std_check("no_changes_requested", "FAILED", json!(0), json!(1)),
            std_check("maximum_commits_behind", "FAILED", json!(0), json!(3)),
        ]),
        none(),
    );
    assert_eq!(s.summary, "2 open tasks · Changes requested by Noa · 3 commits behind main", "several reasons");
    assert_eq!(titles(&e), ["Changes requested by Noa"]);
    let (s, e) = step(open_pr(), Some(vec![check("git_mergeability_check", "FAILED", true, json!({"reason": "conflicts"}))]), none());
    assert_eq!((s.status, s.summary.as_str()), (Status::Conflict, "Conflicts with main"));
    assert_eq!(titles(&e), ["Merge conflict"]);
    let (s, e) = step(open_pr(), None, none());
    assert_eq!(s.status, Status::Unknown, "merge checks refused");
    assert!(e.is_empty(), "unknown is quiet");
    let (s, _) = step(open_pr(), Some(vec![check("git_mergeability_check", "UNKNOWN", true, json!({})), std_check("minimum_approvals", "PASSED", json!(1), json!(1))]), none());
    assert_eq!(s.status, Status::Unknown, "git unknown");
    let (s, _) = step(open_pr(), Some(vec![clean(), check("current_user_permission_check", "FAILED", true, json!({}))]), none());
    assert_eq!((s.status, s.summary.as_str()), (Status::Ready, "Ready to merge by someone with access"));
    let (s, _) = step(open_pr(), Some(vec![clean()]), builds(&["FAILED"]));
    assert_eq!(s.summary, "Ready to merge · 1 build failed", "advisory build");
    let (s, _) = step(cloud_pr("OPEN", true, 0, json!([])), Some(vec![clean()]), none());
    assert_eq!(s.status, Status::Draft);
    let (s, _) = step(
        open_pr(),
        Some(vec![clean(), check("custom_pre_merge_check", "FAILED", true, json!({"check": {"name": "Jira linked"}, "message": "No Jira key in title"}))]),
        none(),
    );
    assert_eq!(s.summary, "No Jira key in title", "custom check");
    let (s, _) = step(
        open_pr(),
        Some(vec![
            check("pullrequest_state_check", "PASSED", true, json!({"state": "QUEUED"})),
            check("merge_queue_check", "PENDING", true, json!({"queued": true})),
        ]),
        none(),
    );
    assert_eq!((s.status, s.summary.as_str()), (Status::Running, "In the merge queue"));

    // Bitbucket's three build checks, as argo-manifest sends them while a build runs
    let (s, _) = step(
        open_pr(),
        Some(vec![
            clean(),
            std_check("minimum_successful_builds", "FAILED", Value::Null, Value::Null),
            std_check("failed_builds", "PASSED", Value::Null, Value::Null),
            std_check("in_progress_builds", "FAILED", Value::Null, Value::Null),
        ]),
        builds(&["INPROGRESS"]),
    );
    assert_eq!(s.summary, "1 build running", "one reason, said once");
    let labels: Vec<&str> = s.checks.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["Conflicts", "Builds", "Failed builds", "Running builds"], "each build check has its own name");
    assert_eq!(s.checks[2].detail, None, "a passing check says nothing more");

    // Bitbucket's merge checks have a small allowance of their own. Running out of it pauses only those.
    w.add("https://bitbucket.org/acme/api/pull-requests/60", None);
    w.mock.set(json!({format!("{P}1"): open_pr(), format!("{P}1/mergeability/checks"): {"values": [clean()]},
        format!("{P}60"): open_pr(), format!("{P}60/mergeability/checks"): {"_code": 429}}));
    let outcome = w.refresher.run(&w.store, false).unwrap();
    assert_eq!(w.pr("requests/60").error.as_deref(), Some("Bitbucket asked to slow down. Checking again in a minute"), "a new one says why");
    assert!(w.refresher.paused_until.lock().unwrap().is_empty(), "Bitbucket itself isn't paused");
    assert!(outcome.check_again_in.is_some_and(|s| (60.0..=120.0).contains(&s)), "and the next check comes soon");
    // While merge checks are paused, one that was checked before keeps its last status, without an error.
    let before = w.pr("api/pull-requests/1").snapshot.unwrap().fetched_at;
    w.edit(|s| s.prs.iter_mut().filter(|p| p.number == 1).for_each(|p| p.error = Some("an older error".into())));
    w.run();
    let one = w.pr("api/pull-requests/1");
    assert_eq!((one.error, one.snapshot.map(|s| s.fetched_at)), (None, Some(before)), "left as it was, without an older error");
    w.refresher.details_paused_until.lock().unwrap().clear();
    w.mock.set(json!({format!("{P}60/mergeability/checks"): {"values": [clean()]}}));
    w.run();
    assert_eq!((w.pr("api/pull-requests/1").error, w.pr("requests/60").error), (None, None), "both checked after the pause");
    w.edit(|s| {
        s.remove(&["bitbucket.org/acme/api/pull-requests/60".to_string()]);
    });

    // Errors keep the last known status
    w.mock.set(json!({format!("{P}1"): {"_code": 500}}));
    w.run();
    assert_eq!(w.pr("api/pull-requests/1").error.as_deref(), Some("Bitbucket answered with error 500"));
    assert_eq!(w.pr("api/pull-requests/1").snapshot.unwrap().title, "Fix login", "old details kept");
    w.mock.set(json!({format!("{P}1"): {"_code": 429, "_headers": {"Retry-After": "120"}}}));
    w.run();
    let wait = w.refresher.paused_until.lock().unwrap()["bitbucket.org"] - pr2bar_core::models::now();
    assert_eq!((wait / 10.0).round(), 12.0, "rate limit wait");
    w.mock.set(json!({format!("{P}1"): open_pr()}));
    w.run();
    assert_eq!(w.pr("api/pull-requests/1").error.as_deref(), Some("Bitbucket's request limit was reached"), "not asked again until then");
    w.refresher.paused_until.lock().unwrap().clear();
    let evil = w.mock.base.replace("127.0.0.1", "localhost") + "/evil";
    w.mock.set(json!({"evil_auth": "none", format!("{P}1"): {"_code": 302, "_headers": {"Location": evil}}}));
    w.run();
    assert_eq!(w.mock.dump()["evil_auth"], "none", "token never follows a redirect to another host");

    // Merged, and finished groups
    w.add("https://bitbucket.org/acme/api/pull-requests/2", Some("login"));
    w.mock.set(json!({format!("{P}2"): cloud_pr("MERGED", false, 0, json!([]))}));
    let (s, e) = step(cloud_pr("MERGED", false, 0, json!([])), None, none());
    assert_eq!(s.status, Status::Merged);
    assert_eq!(titles(&e), ["Merged"]);
    assert_eq!(e[0].body, "Fix login\nAll 2 in Login are merged", "finished group");
    let (s, _) = step(open_pr(), Some(vec![clean()]), none());
    assert_eq!(s.status, Status::Merged, "merged ones are not polled again");
    assert!(s.updated_at.is_some(), "but one with no date yet got one, once");

    // Data Center
    let d = "/rest/api/1.0/projects/OPS/repos/argo/pull-requests/7";
    let dc = json!({"title": "Bump chart", "state": "OPEN", "author": {"user": {"displayName": "Sam"}},
        "fromRef": {"displayId": "bump", "latestCommit": "abc"}, "toRef": {"displayId": "master"},
        "reviewers": [{"user": {"displayName": "Ron"}, "approved": true, "status": "APPROVED"}]});
    w.add("https://git.corp.io/projects/OPS/repos/argo/pull-requests/7", None);
    w.mock.set(json!({d: dc, format!("{d}/merge"): {"canMerge": false, "conflicted": false, "outcome": "CLEAN",
        "vetoes": [{"summaryMessage": "Requires 2 approvals", "detailedMessage": "You still need 1 approval"}]},
        "/rest/build-status/1.0/commits/abc": {"values": [
            {"state": "SUCCESSFUL", "key": "ci", "name": "Jenkins ci", "url": "https://ci.corp.io/job/argo/12/"},
            {"state": "SUCCESSFUL", "key": "lint", "url": "javascript:alert(1)"}]}}));
    w.run();
    let s = w.pr("argo").snapshot.unwrap();
    assert_eq!((s.status, s.summary.as_str(), s.builds.passed), (Status::Blocked, "You still need 1 approval", 2));
    let runs: Vec<(&str, Option<&str>)> = s.build_runs.iter().map(|b| (b.name.as_str(), b.url.as_deref())).collect();
    assert_eq!(runs, [("Jenkins ci", Some("https://ci.corp.io/job/argo/12/")), ("lint", None)], "with its link; only web links");
    w.mock.set(json!({format!("{d}/merge"): {"canMerge": true, "conflicted": false, "outcome": "CLEAN", "vetoes": []}}));
    assert_eq!(titles(&w.run()), ["Ready to merge"], "DC ready");
    w.mock.set(json!({format!("{d}/merge"): {"canMerge": false, "conflicted": true, "outcome": "CONFLICTED", "vetoes": []}}));
    assert_eq!(titles(&w.run()), ["Merge conflict"], "DC conflict");

    // Merging
    let m = format!("{P}50");
    let headed = |state: &str, head: &str| {
        let mut p = cloud_pr(state, false, 0, json!([]));
        p["source"] = json!({"branch": {"name": "fix"}, "commit": {"hash": head}});
        p["destination"] = json!({"branch": {"name": "main", "default_merge_strategy": "squash"}});
        p
    };
    w.add("https://bitbucket.org/acme/api/pull-requests/50", None);
    let k = "bitbucket.org/acme/api/pull-requests/50";
    let okay = json!({"_code": 200, "_body": {"state": "MERGED"}, "_then": {m.clone(): headed("MERGED", "aaa")}});
    w.mock.set(json!({m.clone(): headed("OPEN", "aaa"), format!("{m}/mergeability/checks"): {"values": [clean()]}, format!("POST {m}/merge"): okay}));
    w.run();
    assert_eq!(w.pr("requests/50").snapshot.unwrap().head.as_deref(), Some("aaa"), "head commit is recorded");
    w.mock.set(json!({m.clone(): headed("OPEN", "bbb")}));
    let updated = MergeOutcome::Stopped("Not merged, it was updated since you last looked. Review it, then merge again".into());
    assert_eq!(w.merge(k, "aaa", "main"), updated, "new commits stop a merge");
    assert_eq!(w.merge(k, "bbb", "release"), updated, "other target stops a merge");
    w.mock.set(json!({format!("{m}/mergeability/checks"): {"values": [clean(), std_check("minimum_approvals", "FAILED", json!(1), json!(0))]}}));
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::Stopped("Not merged, it changed: Needs 1 more approval".into()));
    w.mock.set(json!({format!("{m}/mergeability/checks"): {"_code": 403}}));
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::Stopped("Not merged, it changed: Merge checks not available".into()));
    assert_eq!(w.mock.merges().len(), 0, "nothing was sent when stopped");
    w.mock.set(json!({format!("{m}/mergeability/checks"): {"values": [clean()]},
        format!("POST {m}/merge"): {"_code": 403, "_body": {"error": {"message": "Your credentials lack one or more required privilege scopes."}}}}));
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::NeedsScope("This token can't merge. It needs write:pullrequest:bitbucket".into()));
    w.mock.set(json!({format!("POST {m}/merge"): {"_code": 409, "_body": {"error": {"message": "Refs changed"}}}}));
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::Stopped("Bitbucket didn't merge it: Refs changed".into()));
    w.mock.set(json!({format!("POST {m}/merge"): {"_code": 555}}));
    assert_eq!(
        w.merge(k, "bbb", "main"),
        MergeOutcome::Stopped("Bitbucket didn't confirm the merge. Check the pull request before trying again".into()),
        "timeout is not called a failure"
    );
    w.mock.set(json!({format!("POST {m}/merge"): {"_code": 307, "_headers": {"Location": format!("{}{m}/merge", w.mock.base)}}}));
    w.merge(k, "bbb", "main");
    assert_eq!(w.mock.merges().len(), 4, "one request per attempt, no retry or redirect");
    w.mock.set(json!({format!("POST {m}/merge"): {"_code": 202}}));
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::Accepted, "merge queue");
    w.mock.set(json!({format!("POST {m}/merge"): okay}));
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::Merged);
    assert_eq!(w.mock.merges().last().unwrap()[1], "{\"merge_strategy\":\"squash\"}", "default strategy is used");
    assert_eq!(w.pr("requests/50").status(), Some(Status::Merged), "merged status is saved");
    assert!(w.run().iter().all(|e| e.key != k), "no notification for your own merge");
    assert_eq!(w.merge(k, "bbb", "main"), MergeOutcome::Stopped("It was already merged".into()), "no second merge");
    let mut dc_ready = dc.clone();
    dc_ready["version"] = json!(9);
    w.mock.set(json!({d: dc_ready, format!("{d}/merge"): {"canMerge": true, "conflicted": false, "outcome": "CLEAN", "vetoes": []},
        format!("POST {d}/merge"): {"_code": 200, "_body": {"state": "MERGED"}}}));
    assert_eq!(w.merge("git.corp.io/projects/ops/repos/argo/pull-requests/7", "abc", "master"), MergeOutcome::Merged, "DC merge");
    assert_eq!(w.mock.merges().last().unwrap()[0], format!("{d}/merge?version=9"), "DC sends the version");
    w.edit(|s| {
        s.remove(&[k.to_string()]);
    });

    // Credentials
    w.add("https://other.io/projects/A/repos/b/pull-requests/1", None);
    w.refresher.run(&w.store, true).unwrap();
    assert_eq!(w.pr("other.io").error.as_deref(), Some("Add a token for other.io"), "missing token");
    let c = &w.refresher.client;
    let bad = Credential { email: "me@example.com".into(), token: "bad".into() };
    assert_eq!(c.verify(Service::Bitbucket, "bitbucket.org", "", &bad).map(|e| e.message(Service::Bitbucket)).as_deref(), Some("Bitbucket rejected the token"));
    w.mock.set(json!({"/2.0/user": {"_code": 403}}));
    assert_eq!(c.verify(Service::Bitbucket, "bitbucket.org", "", &creds["bitbucket.org"]), None, "narrow token is accepted");

    // Polling pace
    let mut many = AppState::default();
    many.add(&PrLink::find(&(1..=20).map(|n| format!("https://bitbucket.org/a/b/pull-requests/{n}")).collect::<Vec<_>>().join(" ")), None, None);
    assert_eq!(Refresher::interval(&many), 360.0, "20 open pull requests slow the pace");
    assert_eq!(Refresher::interval(&AppState::default()), 120.0, "default pace");

    // GitHub
    w.edit(|s| *s = AppState::default());
    let g = "GQL acme/web/7";
    let gk = "github.com/acme/web/pull/7";
    let look = |answer: Value| -> (Snapshot, Vec<ChangeEvent>) {
        w.mock.set(json!({g: answer}));
        let events = w.run();
        let pr = w.pr("web/pull/7");
        assert_eq!(pr.error, None, "no error");
        (pr.snapshot.unwrap(), events)
    };
    w.add("https://github.com/acme/web/pull/7", None);
    let unresolved = json!({"reviewThreads": {"nodes": [{"isResolved": false}, {"isResolved": true}, {"isResolved": false}]}});

    let (s, e) = look(
        hub("BLOCKED")
            .pr(json!({"reviewDecision": "REVIEW_REQUIRED", "latestOpinionatedReviews": {"nodes": [review("Lee", "APPROVED")]}}))
            .runs(vec![required("test", None), r("lint", Some("SUCCESS"))])
            .rule(json!({"requiredApprovingReviewCount": 2}))
            .json(),
    );
    assert_eq!((s.status, s.summary.as_str(), s.title.as_str(), s.author.as_str()), (Status::Blocked, "Needs 1 more approval", "Add search", "dana"));
    assert_eq!(s.checks.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Conflicts", "Approvals", "Required checks", "Other checks"]);
    assert_eq!(s.checks[2].detail.as_deref(), Some("test is running"));
    assert!(e.is_empty(), "first look is quiet");
    let (s, e) = look(hub("BLOCKED").runs(vec![required("test", None)]).json());
    assert_eq!(s.status, Status::Running, "only waiting for a check");
    assert!(e.is_empty());
    let (s, _) = look(hub("BLOCKED").runs(vec![r("test", Some("SUCCESS"))]).rule(json!({"requiredStatusCheckContexts": ["test", "deploy"]})).json());
    assert_eq!(s.summary, "Waiting for deploy", "a required check that hasn't reported");
    let (s, e) = look(
        hub("CLEAN")
            .pr(json!({"reviewDecision": "APPROVED", "latestOpinionatedReviews": {"nodes": [review("Lee", "APPROVED")]}}))
            .runs(vec![required("test", Some("SUCCESS")), r("docs", Some("SKIPPED")), said("cov", "SUCCESS")])
            .json(),
    );
    assert_eq!((s.status, s.summary.as_str()), (Status::Ready, "Ready to merge"));
    assert_eq!(titles(&e), ["Ready to merge"]);
    assert_eq!(e[0].subtitle, "web #7");
    assert_eq!(s.builds, Builds { passed: 2, failed: 0, running: 0 }, "skipped checks don't count");
    assert_eq!((s.head.as_deref(), s.merge_method.as_deref()), (Some("aaa"), Some("squash")));
    let (s, e) = look(hub("BLOCKED").runs(vec![required("test", Some("FAILURE")), r("lint", Some("SUCCESS"))]).json());
    assert_eq!(s.summary, "test failed");
    assert_eq!(titles(&e), ["Checks failed"]);
    let (s, _) = look(
        hub("CLEAN")
            .runs(vec![
                run("test", Some("SUCCESS"), false, "2026-01-02T10:00:00Z", "CI"),
                r("test", Some("CANCELLED")),
                run("test", Some("SUCCESS"), false, "2026-01-01T10:00:00Z", "Nightly"),
            ])
            .json(),
    );
    assert_eq!(s.builds, Builds { passed: 2, failed: 0, running: 0 }, "only the newest run of each check");
    let (s, _) = look(hub("UNSTABLE").runs(vec![r("lint", Some("FAILURE"))]).json());
    assert_eq!((s.status, s.summary.as_str()), (Status::Ready, "Ready to merge · lint failed"));
    let (s, _) = look(hub("UNSTABLE").runs(vec![r("lint", None), r("e2e", None)]).json());
    assert_eq!(s.summary, "Ready to merge · 2 checks running");
    assert_eq!(look(hub("HAS_HOOKS").json()).0.status, Status::Ready);
    let changes = hub("BLOCKED").pr(json!({"reviewDecision": "CHANGES_REQUESTED", "latestOpinionatedReviews": {"nodes": [review("Noa", "CHANGES_REQUESTED")]}}));
    assert_eq!(look(changes.json()).0.summary, "Changes requested by Noa");
    assert_eq!(look(hub("BLOCKED").pr(unresolved.clone()).json()).0.summary, "2 unresolved conversations");
    assert_eq!(look(hub("CLEAN").pr(unresolved).json()).0.summary, "Ready to merge · 2 unresolved conversations");
    assert_eq!(look(hub("BLOCKED").json()).0.summary, "Blocked by the repository's rules");
    let (s, _) = look(hub("BEHIND").json());
    assert_eq!((s.status, s.summary.as_str()), (Status::Blocked, "Behind main"));
    let (s, e) = look(hub("DIRTY").pr(json!({"mergeable": "CONFLICTING"})).json());
    assert_eq!((s.status, s.summary.as_str()), (Status::Conflict, "Conflicts with main"));
    assert_eq!(titles(&e), ["Merge conflict"]);
    assert_eq!(look(hub("BLOCKED").pr(json!({"isDraft": true, "reviewDecision": "REVIEW_REQUIRED"})).json()).0.status, Status::Draft);
    let (s, _) = look(hub("CLEAN").pr(json!({"isInMergeQueue": true, "isMergeQueueEnabled": true})).json());
    assert_eq!((s.summary.as_str(), s.merge_method.as_deref()), ("In the merge queue", Some("queue")));
    assert_eq!(look(hub("CLEAN").repo(json!({"viewerPermission": "READ"})).json()).0.summary, "Ready to merge by someone with access");
    let (s, _) = look(json!([hub("UNKNOWN").pr(json!({"mergeable": "UNKNOWN"})).json(), hub("CLEAN").json()]));
    assert_eq!(s.status, Status::Ready, "asks again when GitHub is still working it out");
    let (s, e) = look(hub("UNKNOWN").pr(json!({"mergeable": "UNKNOWN"})).json());
    assert_eq!(s.status, Status::Unknown, "still unknown");
    assert!(e.is_empty(), "unknown is quiet");
    // A token that can't read checks: GitHub leaves them out and says so.
    let hidden_runs = || {
        json!({"type": "FORBIDDEN", "message": "Resource not accessible by personal access token",
               "path": ["repository", "pullRequest", "statusCheckRollup", "contexts", "nodes", 0]})
    };
    let (s, _) = look(hub("BLOCKED").runs(vec![Value::Null, said("cov", "SUCCESS")]).errors(vec![hidden_runs()]).json());
    assert_eq!(s.summary, "Blocked by a rule or a check this token can't read");
    assert!(s.checks.iter().any(|c| c.detail.as_deref() == Some("This token can't read all check results")));
    assert_eq!(look(hub("CLEAN").errors(vec![hidden_runs()]).json()).0.summary, "Ready to merge", "hidden checks don't matter when ready");
    w.mock.set(json!({format!("{g} c1"): hub("CLEAN").runs(vec![required("last", Some("FAILURE"))]).json()}));
    assert_eq!(look(hub("BLOCKED").runs(vec![r("first", Some("SUCCESS"))]).next("c1").json()).0.summary, "last failed", "more than one page of checks");
    let method = |given: &str, linear: bool| {
        pr2bar_core::status::github_merge_method(&json!({"viewerDefaultMergeMethod": given, "mergeCommitAllowed": true,
            "squashMergeAllowed": true, "rebaseMergeAllowed": false, "pullRequest": {"baseRef": {"refUpdateRule": {"requiresLinearHistory": linear}}}}))
    };
    assert_eq!((method("MERGE", false).as_deref(), method("REBASE", true).as_deref()), (Some("merge"), Some("squash")), "only allowed methods");
    // Closed, and opened again
    let (s, e) = look(hub("BLOCKED").pr(json!({"state": "CLOSED"})).json());
    assert_eq!(s.summary, "Closed");
    assert_eq!(titles(&e), ["Closed"]);
    assert_eq!(titles(&look(hub("CLEAN").json()).1), ["Ready to merge"], "opened again");

    // GitHub problems
    let trouble = |answer: Value| -> Option<String> {
        w.mock.set(json!({g: answer}));
        w.run();
        w.pr("web/pull/7").error
    };
    let gone = json!({"repository": null});
    assert_eq!(trouble(json!({"data": gone, "errors": [{"type": "NOT_FOUND", "message": "x"}]})).as_deref(), Some("Not found, or the token can't see it"));
    assert_eq!(
        trouble(json!({"data": gone, "errors": [{"type": "FORBIDDEN", "message": "Resource protected by organization SAML enforcement.", "extensions": {"saml_failure": true}}]})).as_deref(),
        Some("Authorize the token for this organization in GitHub's token settings (Configure SSO)")
    );
    assert_eq!(trouble(json!({"_code": 401})).as_deref(), Some("GitHub rejected the token"));
    assert_eq!(trouble(json!({"_code": 502})).as_deref(), Some("GitHub answered with error 502"));
    assert_eq!(trouble(json!({"_code": 403})).as_deref(), Some("The token has no access to this pull request"));
    let reset = (pr2bar_core::models::now() as i64 + 900).to_string();
    w.mock.set(json!({g: {"_code": 403, "_headers": {"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": reset}}}));
    w.run();
    let wait = w.refresher.paused_until.lock().unwrap()["github.com"] - pr2bar_core::models::now();
    assert_eq!((wait / 100.0).round(), 9.0, "waits until GitHub's limit starts again");
    w.add("https://bitbucket.org/acme/api/pull-requests/1", None);
    w.mock.set(json!({format!("{P}1"): open_pr(), format!("{P}1/mergeability/checks"): {"values": [clean()]}}));
    w.run();
    assert_eq!(w.pr("api/pull-requests/1").status(), Some(Status::Ready), "Bitbucket carries on meanwhile");
    assert_eq!(w.pr("web/pull/7").error.as_deref(), Some("GitHub's request limit was reached"), "and GitHub waits");
    w.refresher.paused_until.lock().unwrap().clear();
    let mut hundred = AppState::default();
    hundred.add(&(1..=100).flat_map(|n| PrLink::find(&format!("https://github.com/a/b/pull/{n}"))).collect::<Vec<_>>(), None, None);
    assert_eq!(Refresher::interval(&hundred), 360.0, "long GitHub lists are checked less often");
    let bad = Credential { email: String::new(), token: "bad".into() };
    assert_eq!(c.verify(Service::Github, "github.com", "", &bad).map(|e| e.message(Service::Github)).as_deref(), Some("GitHub rejected the token"));
    let mut verdicts = vec![];
    for scopes in [Some("repo, read:org"), Some("gist"), Some(""), None] {
        let mut me = json!({"data": {"viewer": {"login": "sam"}}});
        if let Some(scopes) = scopes {
            me["_headers"] = json!({"X-OAuth-Scopes": scopes});
        }
        w.mock.set(json!({"GQL viewer": me}));
        verdicts.push(c.verify(Service::Github, "github.com", "", &creds["github.com"]).map(|e| e.message(Service::Github)));
    }
    let missing = Some("This token is missing the repo scope".to_string());
    assert_eq!(verdicts, [None, missing.clone(), missing, None], "scopes");

    // Merging on GitHub
    let put = "POST /repos/acme/web/pulls/7/merge";
    let sent_before = w.mock.merges().len();
    let try_merge = || w.merge(gk, "aaa", "main");
    w.mock.set(json!({g: hub("CLEAN").pr(json!({"headRefOid": "bbb"})).json()}));
    w.run();
    assert_eq!(try_merge(), updated, "GitHub: new commits stop a merge");
    w.mock.set(json!({g: hub("BLOCKED").pr(json!({"reviewDecision": "REVIEW_REQUIRED"})).json()}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("Not merged, it changed: Needs an approval".into()));
    assert_eq!(w.mock.merges().len(), sent_before, "GitHub: nothing was sent when stopped");
    w.mock.set(json!({g: hub("CLEAN").json(), put: {"_code": 405, "_body": {"message": "Squash merges are not allowed on this repository."}}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitHub didn't merge it: Squash merges are not allowed on this repository.".into()));
    w.mock.set(json!({put: {"_code": 403, "_body": {"message": "Resource not accessible by personal access token"}}}));
    assert_eq!(try_merge(), MergeOutcome::NeedsScope("This token can't merge. It needs the repo scope".into()));
    w.mock.set(json!({put: {"_code": 502}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitHub didn't confirm the merge. Check the pull request before trying again".into()));
    w.mock.set(json!({put: {"_code": 200, "_body": {"merged": true}, "_then": {g: hub("UNKNOWN").pr(json!({"state": "MERGED"})).json()}}}));
    assert_eq!(try_merge(), MergeOutcome::Merged, "GitHub: merged");
    let puts = w.mock.merges();
    assert_eq!(puts.len(), sent_before + 4, "GitHub: one request per attempt");
    let body: Value = serde_json::from_str(puts.last().unwrap()[1].as_str().unwrap()).unwrap();
    assert_eq!((body["sha"].as_str(), body["merge_method"].as_str()), (Some("aaa"), Some("squash")), "only the confirmed commit, with the shown method");
    w.edit(|s| {
        s.prs[0].snapshot = None;
        s.prs[0].baseline = None;
    });
    w.mock.set(json!({g: hub("CLEAN").pr(json!({"isMergeQueueEnabled": true})).json(),
        "GQL enqueue": {"data": {"enqueuePullRequest": {"mergeQueueEntry": {"position": 1}}}, "_then": 0}}));
    assert_eq!(try_merge(), MergeOutcome::Accepted, "GitHub: joins the merge queue");
    assert_eq!(w.mock.merges().last().unwrap()[0], "GQL enqueue", "through the queue, not a direct merge");
    w.mock.set(json!({"GQL enqueue": {"data": null, "errors": [{"type": "UNPROCESSABLE", "message": "Pull request is already in the queue"}]}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitHub didn't merge it: Pull request is already in the queue".into()));

    // Merge order
    w.edit(|s| *s = AppState::default());
    let [first, second, third] = [21, 22, 23].map(|n| format!("github.com/acme/web/pull/{n}"));
    for n in [21, 22, 23] {
        w.add(&format!("https://github.com/acme/web/pull/{n}"), None);
    }
    w.edit(|s| {
        assert!(s.set_after(&second, Some(&first)));
        assert!(s.set_after(&third, Some(&second)));
    });
    let order = |states: Vec<(u32, Value)>| -> Vec<ChangeEvent> {
        let routes: serde_json::Map<String, Value> = states.into_iter().map(|(n, v)| (format!("GQL acme/web/{n}"), v)).collect();
        w.mock.set(Value::Object(routes));
        w.run()
    };
    let readiness = || {
        let s = w.store.read().unwrap();
        s.prs.iter().map(|p| s.is_ready(p)).collect::<Vec<_>>()
    };
    order(vec![(21, hub("BLOCKED").json()), (22, hub("BLOCKED").json()), (23, hub("CLEAN").json())]);
    assert_eq!(readiness(), [false, false, false], "ready, but waiting");
    assert!(order(vec![(22, hub("CLEAN").json())]).is_empty(), "no \"ready\" while it waits");
    assert_eq!(w.merge(&second, "aaa", "main"), MergeOutcome::Stopped("Not merged, web #21 has to be merged first".into()));
    assert_eq!(order(vec![(21, hub("CLEAN").json())]).iter().map(|e| e.subtitle.as_str()).collect::<Vec<_>>(), ["web #21"]);
    let released = order(vec![(21, hub("CLEAN").pr(json!({"state": "MERGED"})).json())]);
    assert_eq!(released.iter().map(|e| format!("{} {}", e.title, e.subtitle)).collect::<Vec<_>>(), ["Merged web #21", "Ready to merge web #22"]);
    assert_eq!(released.last().unwrap().body, "Add search\nweb #21 is merged", "and why");
    assert_eq!(readiness(), [false, true, false], "one at a time");
    assert!(order(vec![]).is_empty(), "announced once");
    w.edit(|s| {
        s.remove(&[second.clone()]);
    });
    assert_eq!(readiness(), [false, true], "taking it out of the list ends the wait");

    // Finding pull requests
    w.edit(|s| *s = AppState::default());
    let ws = "/2.0/workspaces/acme/pullrequests/%7Bme%7D";
    let listed = |repo: &str, n: u32, title: &str, by: &str, more: Value| {
        let mut pr = json!({"title": title, "created_on": "2026-01-02T10:00:00.123456+00:00",
            "author": {"display_name": by, "uuid": if by == "Me" { "{me}" } else { "{x}" }},
            "links": {"html": {"href": format!("https://bitbucket.org/acme/{repo}/pull-requests/{n}")}}});
        for (k, v) in more.as_object().unwrap() {
            pr[k] = v.clone();
        }
        pr
    };
    let part = |state: Value, approved: bool| {
        json!({"participants": [{"user": {"uuid": "{other}"}, "approved": true}, {"user": {"uuid": "{me}"}, "approved": approved, "state": state}]})
    };
    let look2 = Search { workspaces: vec!["acme".into()], repos: vec!["acme/api".into(), "acme/secret".into(), "acme/web".into()], ..Search::default() };
    w.mock.set(json!({"/2.0/user": {"uuid": "{me}"},
        ws: {"values": [listed("api", 1, "One", "Me", json!({})), listed("new", 2, "Two", "Me", json!({"draft": true}))]},
        "/2.0/repositories/acme/api/pullrequests": {"values": [listed("api", 11, "Look at this", "Dana", part(Value::Null, false)),
            listed("api", 12, "Approved by me", "Dana", part(Value::Null, true)), listed("api", 13, "Sent back", "Dana", part(json!("changes_requested"), false)),
            listed("api", 14, "Draft", "Dana", json!({"draft": true})), listed("api", 15, "Mine", "Me", json!({}))]},
        "/2.0/repositories/acme/secret/pullrequests": {"_code": 403}, "/2.0/repositories/acme/web/pullrequests": {"values": []}}));
    let hits = c.discover(Service::Bitbucket, "bitbucket.org", &look2).unwrap();
    assert_eq!(hits.mine.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["One", "Two"], "my Bitbucket pull requests");
    assert_eq!(hits.mine.iter().map(|p| p.draft).collect::<Vec<_>>(), [false, true], "drafts are marked");
    assert_eq!(hits.mine[0].since, Some(1767348000.0), "Bitbucket date");
    assert_eq!(hits.reviews.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Look at this", "Sent back"], "not approved, draft or my own");
    assert_eq!(hits.reviews.iter().map(|p| p.changes_asked).collect::<Vec<_>>(), [false, true], "whose turn it is");
    let asked = w.mock.dump();
    let decoded = |v: &Value| percent_encoding::percent_decode_str(v.as_str().unwrap()).decode_utf8().unwrap().into_owned();
    assert_eq!(
        decoded(&asked["query /2.0/repositories/acme/api/pullrequests"]),
        "q=state=\"OPEN\" AND reviewers.uuid=\"{me}\"&fields=+values.participants&pagelen=50&page=1",
        "only open ones that ask for me"
    );
    assert_eq!(asked[format!("query {ws}")], "state=OPEN&pagelen=50&page=1", "only my open ones");
    // Bitbucket's /user/workspaces adds the workspaces that aren't in the list yet.
    w.mock.set(json!({"/2.0/user/workspaces": {"values": [{"workspace": {"slug": "acme"}}, {"workspace": {"slug": "Other"}}]},
        "/2.0/workspaces/other/pullrequests/%7Bme%7D": {"values": [{"title": "Elsewhere", "created_on": "2026-01-02T10:00:00Z",
            "author": {"display_name": "Me"}, "links": {"html": {"href": "https://bitbucket.org/other/tools/pull-requests/3"}}}]}}));
    let mine_only = Search { reviews: false, ..look2.clone() };
    let titles_mine: Vec<String> = c.discover(Service::Bitbucket, "bitbucket.org", &mine_only).unwrap().mine.into_iter().map(|p| p.title).collect();
    assert_eq!(titles_mine, ["One", "Two", "Elsewhere"], "every workspace of the user, each once");
    w.mock.set(json!({"/2.0/user": {"_code": 403}}));
    let refused = c.discover(Service::Bitbucket, "bitbucket.org", &look2).unwrap_err();
    assert_eq!(refused.message(Service::Bitbucket), "To find your pull requests, the token also needs read:user:bitbucket");

    let dd = "/rest/api/1.0/dashboard/pull-requests?state=OPEN&limit=100&role=";
    let dc_pr = |n: u32, title: &str| {
        json!({"title": title, "createdDate": 1767348000000i64, "author": {"user": {"displayName": "Dana"}},
               "links": {"self": [{"href": format!("https://git.corp.io/projects/OPS/repos/deploy/pull-requests/{n}")}]}})
    };
    w.mock.set(json!({format!("{dd}AUTHOR"): {"values": [dc_pr(1, "Mine")]}, format!("{dd}REVIEWER&participantStatus=UNAPPROVED"): {"values": [dc_pr(2, "Look")]},
        format!("{dd}REVIEWER&participantStatus=NEEDS_WORK"): {"values": [dc_pr(3, "Back")]}}));
    let hits = c.discover(Service::Bitbucket, "git.corp.io", &Search::default()).unwrap();
    assert_eq!(hits.mine.iter().map(|p| p.key.as_str()).collect::<Vec<_>>(), ["git.corp.io/projects/ops/repos/deploy/pull-requests/1"]);
    assert_eq!(hits.reviews.iter().map(|p| p.changes_asked).collect::<Vec<_>>(), [false, true], "Data Center reviews");
    assert_eq!(hits.mine[0].since, Some(1767348000.0), "Data Center date");

    let node = |n: u32, title: &str, latest: Option<&str>, asked: Option<&str>, host: &str| {
        json!({"url": format!("https://{host}/acme/web/pull/{n}"), "title": title, "isDraft": false, "createdAt": "2026-01-01T10:00:00Z",
               "author": {"login": "dana", "name": "Dana"}, "viewerLatestReview": latest.map(|l| json!({"state": l})),
               "timelineItems": {"nodes": asked.map(|a| vec![json!({"createdAt": a})]).unwrap_or_default()}})
    };
    let gh = "github.com";
    let back = Some("CHANGES_REQUESTED");
    w.mock.set(json!({"GQL search": {"data": {
        "mine": {"nodes": [node(1, "Mine", None, None, gh), node(9, "Elsewhere", None, None, "evil.example")]},
        "asked": {"nodes": [node(2, "Look", None, Some("2026-01-03T10:00:00Z"), gh), node(3, "Asked again", back, None, gh)]},
        "reviewed": {"nodes": [node(3, "Asked again", back, None, gh), node(4, "Back", back, None, gh), node(5, "Somebody else did", Some("APPROVED"), None, gh)]}}}}));
    let hits = c.discover(Service::Github, gh, &Search::default()).unwrap();
    assert_eq!(hits.mine.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Mine"], "only links to the server that was asked");
    assert_eq!(hits.reviews.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Look", "Asked again", "Back"]);
    assert_eq!(hits.reviews.iter().map(|p| p.changes_asked).collect::<Vec<_>>(), [false, false, true], "GitHub: whose turn it is");
    assert_eq!(hits.reviews[0].since, Some(1767434400.0), "waits since it was asked");
    let searched = &w.mock.dump()["searched"];
    assert_eq!(searched["asked"], "is:pr is:open archived:false draft:false review-requested:@me");
    assert_eq!(searched["mine"], "is:pr is:open archived:false author:@me");

    // What is kept between looks
    let found_dir = tempfile::tempdir().unwrap();
    let mut finds = Discovery::load(found_dir.path());
    let services: BTreeMap<String, Service> = [("github.com".to_string(), Service::Github)].into();
    let f = |n: u32, changes: bool| {
        FoundPr::new(Some(&format!("https://github.com/acme/web/pull/{n}")), "github.com", Some(&format!("T{n}")), Some("Dana"), Some(n as f64), false, changes).unwrap()
    };
    let numbers = |list: Vec<FoundPr>| list.into_iter().map(|p| p.number).collect::<Vec<_>>();
    let take = |finds: &mut Discovery, mine: Vec<FoundPr>, reviews: Vec<FoundPr>, tracked: Vec<FoundPr>| {
        let results = [("github.com".to_string(), Ok(Findings { mine, reviews }))].into();
        numbers(finds.take(&results, &services, &tracked.iter().map(|p| p.key.clone()).collect(), true))
    };
    finds.remember(&[f(1, false).key]);
    assert!(take(&mut finds, vec![f(1, false), f(2, false), f(3, false)], vec![f(7, false)], vec![f(1, false)]).is_empty(), "the first look never notifies");
    assert_eq!(numbers(finds.new_ones()), [3, 2], "new ones, newest first");
    finds.ignore(&[f(2, false).key]);
    assert_eq!(numbers(finds.new_ones()), [3], "ignored");
    assert_eq!(take(&mut finds, vec![f(1, false), f(2, false), f(3, false)], vec![f(7, false), f(8, false)], vec![]), [8], "a new request notifies once");
    assert_eq!(numbers(finds.new_ones()), [3], "one that was taken out of the list isn't offered again");
    assert!(take(&mut finds, vec![f(1, false), f(2, false), f(3, false)], vec![f(7, false), f(8, false)], vec![]).is_empty(), "not twice");
    finds.hide(&[f(7, false).key]);
    assert_eq!(numbers(finds.waiting()), [8], "hidden");
    assert!(take(&mut finds, vec![f(3, false)], vec![f(7, true), f(8, true)], vec![]).is_empty(), "my answer is quiet");
    assert!(finds.waiting().is_empty(), "it's the author's turn");
    assert_eq!(numbers(finds.reviews()), [8], "and shown as such");
    assert_eq!(take(&mut finds, vec![f(3, false)], vec![f(8, false)], vec![]), [8], "asked again after changes");
    assert!(finds.saved.hidden.is_empty() && finds.saved.known.is_empty(), "forgets choices about closed ones");
    let offline: BTreeMap<String, Result<Findings, ServiceError>> = [("github.com".to_string(), Err(ServiceError::Offline))].into();
    assert!(finds.take(&offline, &services, &BTreeSet::new(), true).is_empty());
    assert_eq!(numbers(finds.waiting()), [8], "keeps what it knew");
    assert_eq!(finds.problems.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["Can't reach GitHub"], "and says so");
    assert_eq!(numbers(Discovery::load(found_dir.path()).waiting()), [8], "survives a restart");

    // Only from the last days
    let recent = |n: u32, days_ago: f64| FoundPr { since: Some(pr2bar_core::models::now() - days_ago * 86400.0), ..f(n, false) };
    let undated = FoundPr { since: None, ..f(23, false) };
    let some = || vec![recent(20, 1.0), recent(21, 40.0), undated.clone()];
    take(&mut finds, some(), some(), vec![]);
    assert_eq!((finds.new_ones().len(), finds.reviews().len()), (3, 3), "all by default");
    finds.days = 30;
    assert_eq!(numbers(finds.new_ones()), [20, 23], "an unknown date still shows");
    assert_eq!(numbers(finds.waiting()), [23, 20]);
    let more = || vec![recent(20, 1.0), recent(21, 40.0), recent(24, 2.0), recent(25, 31.0)];
    assert_eq!(take(&mut finds, some(), more(), vec![]), [24], "tells only about recent ones");
    finds.ignore(&[f(21, false).key]);
    take(&mut finds, some(), more(), vec![]);
    finds.days = 0;
    assert_eq!(numbers(finds.new_ones()), [20, 23], "a choice about an older one is kept");
    assert_eq!(finds.reviews().len(), 4, "the older ones are back");
    finds.take(&BTreeMap::new(), &BTreeMap::new(), &BTreeSet::new(), true);
    assert!(finds.saved.reviews.is_empty() && finds.saved.mine.is_empty(), "nothing left without an account");
    assert_eq!(Discovery::events(&[f(8, false)]), [ChangeEvent { key: "github.com/acme/web/pull/8".into(), url: "https://github.com/acme/web/pull/8".into(),
        title: "Review requested".into(), subtitle: "web #8".into(), body: "T8\nBy Dana".into() }]);
    assert_eq!(titles(&Discovery::events(&(1..=5).map(|n| f(n, false)).collect::<Vec<_>>())), ["5 pull requests need your review"]);
    finds.add_repo("other/tools");
    let mut some = AppState::default();
    some.add(&PrLink::find("https://bitbucket.org/Acme/api/pull-requests/1 https://bitbucket.org/Acme/api/pull-requests/2 https://github.com/a/b/pull/1"), None, None);
    let plan = finds.search(&some, "bitbucket.org", true, true);
    assert_eq!((plan.repos.clone(), plan.workspaces.clone()), (vec!["acme/api".to_string(), "other/tools".into()], vec!["acme".to_string(), "other".into()]));
    let many = Search { repos: (1..=100).map(|n| format!("a/{n}")).collect(), ..Search::default() };
    assert_eq!((Discovery::interval(&[plan]), Discovery::interval(&[many])), (600.0, 1200.0), "how often it looks");
}

/// Closer to a real answer than the fields pr2bar reads: `more` replaces some of them.
fn lab(verdict: &str, more: Value) -> Value {
    let mut mr = json!({"project_id": 42, "iid": 5, "title": "Add cache", "state": "opened", "draft": false, "sha": "aaa",
        "source_branch": "cache", "target_branch": "main", "author": {"name": "Dana", "username": "dana"},
        "merge_status": "can_be_merged", "detailed_merge_status": verdict, "has_conflicts": false,
        "blocking_discussions_resolved": true, "squash_on_merge": false, "merge_when_pipeline_succeeds": false,
        "head_pipeline": null, "user": {"can_merge": true}});
    for (k, v) in more.as_object().unwrap() {
        mr[k] = v.clone();
    }
    mr
}

#[test]
fn gitlab() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let gl = Credential { email: String::new(), token: "gl".into() };
    let given = gl.clone();
    let hosts = ["gitlab.com", "git.corp.io"];
    let client = Client::with(Arc::new(move |h: &str| hosts.contains(&h).then(|| given.clone())), Some(mock.base.clone()), Duration::ZERO);
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };
    let c = &w.refresher.client;
    let k = "gitlab.com/acme/tools/web/-/merge_requests/5";
    let m = "/api/v4/projects/acme%2Ftools%2Fweb/merge_requests/5";
    w.add(&format!("https://{k}"), None);
    let person = |name: &str, state: &str| json!({"user": {"name": name}, "state": state});
    let look = |mr: Value, left: i64, approved: &[&str], reviewers: Value| -> (Snapshot, Vec<ChangeEvent>) {
        let by: Vec<Value> = approved.iter().map(|n| json!({"user": {"name": n}})).collect();
        w.mock.set(json!({m: mr, format!("{m}/approvals"): {"approvals_left": left, "approved_by": by}, format!("{m}/reviewers"): reviewers}));
        let events = w.run();
        let pr = w.pr("merge_requests/5");
        assert_eq!(pr.error, None);
        (pr.snapshot.unwrap(), events)
    };
    let none = || json!([]);
    let pipeline = |status: &str| json!({"head_pipeline": {"status": status}});

    // Status
    let (s, e) = look(lab("not_approved", pipeline("success")), 2, &[], none());
    assert_eq!((s.status, s.summary.as_str()), (Status::Blocked, "Needs 2 more approvals"));
    assert!(e.is_empty(), "no notification for the first check");
    assert_eq!((s.author.as_str(), s.source_branch.as_str(), s.target_branch.as_str(), s.head.as_deref()), ("Dana", "cache", "main", Some("aaa")));
    let (s, e) = look(lab("not_approved", pipeline("success")), 1, &["Lee"], none());
    assert_eq!(s.summary, "Needs 1 more approval");
    assert_eq!(titles(&e), ["Approved by Lee"]);
    let (s, e) = look(lab("mergeable", json!({"squash_on_merge": true, "head_pipeline": {"status": "success"}})), 0, &["Lee"], none());
    assert_eq!((s.status, s.summary.as_str(), s.merge_method.as_deref()), (Status::Ready, "Ready to merge", Some("squash")));
    assert_eq!(titles(&e), ["Ready to merge"]);
    assert_eq!(e[0].subtitle, "web #5");
    let (s, e) = look(lab("ci_still_running", pipeline("running")), 0, &[], none());
    assert_eq!((s.status, s.summary.as_str(), s.builds.running), (Status::Running, "Pipeline is running", 1));
    assert!(e.is_empty(), "running is quiet");
    let (s, e) = look(lab("ci_must_pass", pipeline("failed")), 1, &[], none());
    assert_eq!((s.status, s.summary.as_str()), (Status::Blocked, "Needs 1 more approval · Pipeline failed"), "more than GitLab's first reason");
    assert_eq!(titles(&e), ["Pipeline failed"]);
    assert_eq!(look(lab("ci_must_pass", json!({})), 0, &[], none()).0.summary, "A pipeline has to pass", "there is none yet");
    assert_eq!(look(lab("mergeable", pipeline("failed")), 0, &[], none()).0.summary, "Ready to merge · Pipeline failed", "advisory pipeline");
    let sent_back = || json!([person("Noa", "requested_changes"), person("Lee", "unreviewed")]);
    let (s, e) = look(lab("requested_changes", json!({"blocking_discussions_resolved": false})), 0, &[], sent_back());
    assert_eq!((s.status, s.summary.as_str()), (Status::Blocked, "Changes requested by Noa · Unresolved threads"));
    assert_eq!(titles(&e), ["No longer ready to merge"]);
    let (s, _) = look(lab("mergeable", json!({})), 0, &[], sent_back());
    assert_eq!((s.status, s.summary.as_str()), (Status::Ready, "Ready to merge · Changes requested by Noa"), "only advice on the free tier");
    let (s, e) = look(lab("conflict", json!({"has_conflicts": true, "merge_status": "cannot_be_merged"})), 0, &[], none());
    assert_eq!((s.status, s.summary.as_str()), (Status::Conflict, "Conflicts with main"));
    assert_eq!(titles(&e), ["Merge conflict"]);
    assert_eq!(look(lab("need_rebase", json!({})), 0, &[], none()).0.summary, "Behind main, needs a rebase");
    let (s, _) = look(lab("some_new_rule", json!({})), 0, &[], none());
    assert_eq!((s.status, s.summary.as_str()), (Status::Blocked, "Blocked by GitLab: some new rule"), "a rule from a newer GitLab");
    assert_eq!(look(lab("draft_status", json!({"draft": true})), 1, &[], none()).0.status, Status::Draft);
    assert_eq!(look(lab("mergeable", json!({"user": {"can_merge": false}})), 0, &[], none()).0.summary, "Ready to merge by someone with access");
    let in_turn = json!([lab("unchecked", json!({"_next": 1})), lab("mergeable", json!({"_next": 1}))]);
    assert_eq!(look(in_turn, 0, &[], none()).0.status, Status::Ready, "asks again when GitLab is still working it out");
    let (s, e) = look(lab("checking", json!({})), 0, &[], none());
    assert_eq!(s.status, Status::Unknown, "still unknown");
    assert!(e.is_empty(), "unknown is quiet");
    let mut old = lab("", json!({}));
    old.as_object_mut().unwrap().remove("detailed_merge_status");
    assert_eq!(look(old, 0, &[], none()).0.status, Status::Ready, "servers before 15.6");
    w.mock.set(json!({m: lab("mergeable", json!({})), format!("{m}/approvals"): {"_code": 404}, format!("{m}/reviewers"): {"_code": 403}}));
    w.run();
    assert_eq!(w.pr("merge_requests/5").status(), Some(Status::Ready), "extra details may be missing");

    // Closed, and opened again
    let (s, e) = look(lab("not_open", json!({"state": "closed"})), 0, &[], none());
    assert_eq!(s.summary, "Closed");
    assert_eq!(titles(&e), ["Closed"]);
    assert_eq!(titles(&look(lab("mergeable", json!({})), 0, &[], none()).1), ["Ready to merge"], "opened again");
    let mut hundred = AppState::default();
    hundred.add(&(1..=100).flat_map(|n| PrLink::find(&format!("https://gitlab.com/a/b/-/merge_requests/{n}"))).collect::<Vec<_>>(), None, None);
    assert_eq!(Refresher::interval(&hundred), 120.0, "long GitLab lists aren't checked less often");

    // Problems
    let trouble = |answer: Value| {
        w.mock.set(json!({m: answer}));
        w.run();
        w.pr("merge_requests/5").error
    };
    assert_eq!(trouble(json!({"_code": 404})).as_deref(), Some("Not found, or the token can't see it"));
    assert_eq!(trouble(json!({"_code": 502})).as_deref(), Some("GitLab answered with error 502"));
    assert_eq!(trouble(json!({"_code": 429, "_headers": {"Retry-After": "90"}})).as_deref(), Some("GitLab's request limit was reached"));
    w.refresher.paused_until.lock().unwrap().clear();

    // Tokens
    let me = "/api/v4/personal_access_tokens/self";
    let tried = |routes: Value| {
        w.mock.set(routes);
        c.verify(Service::Gitlab, "gitlab.com", "", &gl).map(|e| e.message(Service::Gitlab))
    };
    let missing = Some("This token is missing the api or read_api scope".to_string());
    assert_eq!(tried(json!({me: {"id": 1, "scopes": ["api"]}})), None);
    assert_eq!(tried(json!({me: {"id": 1, "scopes": ["read_user", "read_api"]}})), None);
    assert_eq!(tried(json!({me: {"id": 1, "scopes": ["read_user"]}})), missing);
    assert_eq!(tried(json!({me: {"id": 1, "granular_scopes": [{"access": "user"}]}})), None, "fine-grained");
    assert_eq!(tried(json!({me: {"_code": 404}, "/api/v4/user": {"id": 7}})), None, "older servers");
    let bad = Credential { email: String::new(), token: "bad".into() };
    assert_eq!(c.verify(Service::Gitlab, "gitlab.com", "", &bad), Some(ServiceError::BadCredential));

    // Merging
    let put = "POST /api/v4/projects/42/merge_requests/5/merge";
    let project = "/api/v4/projects/42";
    let try_merge = || w.merge(k, "aaa", "main");
    look(lab("mergeable", json!({"sha": "bbb"})), 0, &[], none());
    let updated = MergeOutcome::Stopped("Not merged, it was updated since you last looked. Review it, then merge again".into());
    assert_eq!(try_merge(), updated, "new commits stop a merge");
    w.mock.set(json!({m: lab("not_approved", json!({}))}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("Not merged, it changed: Needs an approval".into()));
    w.mock.set(json!({m: lab("mergeable", json!({})), project: {"id": 42, "merge_trains_enabled": true}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitLab didn't merge it: this project uses merge trains, so add it to the train on GitLab".into()));
    assert!(w.mock.dump()["merges"].is_null(), "nothing was sent when stopped");
    w.mock.set(json!({project: {"id": 42, "merge_trains_enabled": false}, put: {"_code": 403, "_body": {"error": "insufficient_scope", "scope": "api"}}}));
    assert_eq!(try_merge(), MergeOutcome::NeedsScope("This token can't merge. It needs the api scope".into()));
    w.mock.set(json!({put: {"_code": 401, "_body": {"message": "401 Unauthorized"}}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitLab didn't merge it: you may not be allowed to merge into this branch".into()));
    w.mock.set(json!({put: {"_code": 409, "_body": {"message": "SHA does not match HEAD of source branch: bbb"}}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitLab didn't merge it: SHA does not match HEAD of source branch: bbb".into()));
    w.mock.set(json!({put: {"_code": 502}}));
    assert_eq!(try_merge(), MergeOutcome::Stopped("GitLab didn't confirm the merge. Check the pull request before trying again".into()));
    let sent = w.mock.merges().len();
    w.mock.set(json!({put: {"_code": 200, "_body": {"state": "merged"}, "_then": {m: lab("not_open", json!({"state": "merged"}))}}}));
    assert_eq!(try_merge(), MergeOutcome::Merged);
    let puts = w.mock.merges();
    assert_eq!((sent, puts.len()), (4, 5), "one request per attempt");
    assert_eq!(puts.last().unwrap()[1], r#"{"sha":"aaa"}"#, "only the confirmed commit, with the merge request's own settings");

    // Finding merge requests
    let node = |n: u32, title: &str, state: Option<&str>, host: &str| {
        json!({"webUrl": format!("https://{host}/acme/web/-/merge_requests/{n}"), "title": title, "draft": false, "createdAt": "2026-01-02T10:00:00Z",
               "author": {"name": "Dana"}, "reviewers": {"nodes": [
                   {"id": "gid://gitlab/User/1", "mergeRequestInteraction": {"reviewState": "APPROVED"}},
                   {"id": "gid://gitlab/User/7", "mergeRequestInteraction": {"reviewState": state}}]}})
    };
    let host = "git.corp.io";
    w.mock.set(json!({"GitLab search": {"data": {"currentUser": {"id": "gid://gitlab/User/7",
        "mine": {"nodes": [node(1, "Mine", None, host), node(9, "Elsewhere", None, "evil.example")]},
        "asked": {"nodes": [node(2, "Look", Some("UNREVIEWED"), host), node(3, "Approved", Some("APPROVED"), host), node(4, "Back", Some("REQUESTED_CHANGES"), host),
            node(5, "Commented", Some("REVIEWED"), host), node(6, "Started", Some("REVIEW_STARTED"), host)]}}}}}));
    let hits = c.discover(Service::Gitlab, host, &Search::default()).unwrap();
    assert_eq!(hits.mine.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Mine"], "only links to the server that was asked");
    assert_eq!(hits.reviews.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Look", "Back", "Started"], "my own review counts, not somebody else's");
    assert_eq!(hits.reviews.iter().map(|p| p.changes_asked).collect::<Vec<_>>(), [false, true, false], "whose turn it is");
    assert_eq!(hits.mine[0].since, Some(1767348000.0));
    w.mock.set(json!({"GitLab search": {"data": {"currentUser": null}}}));
    assert_eq!(c.discover(Service::Gitlab, host, &Search::default()), Err(ServiceError::BadAnswer));
}

/// Every service, the same story: old comments are quiet, new ones by other people are told once.
#[test]
fn comments() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let client = Client::with(
        Arc::new(|h: &str| {
            let (email, token) = match h {
                "bitbucket.org" => ("me@example.com", "good"),
                "git.corp.io" => ("", "dc"),
                "gitlab.com" => ("", "gl"),
                _ => ("", "gh"),
            };
            Some(Credential { email: email.into(), token: token.into() })
        }),
        Some(mock.base.clone()),
        Duration::ZERO,
    );
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };
    let told = || w.refresher.run(&w.store, false).unwrap().comments;
    let unread = |key: &str| w.pr(key).unread().iter().map(|c| format!("{}: {}", c.author, c.text)).collect::<Vec<_>>();
    let at = |minute: u32| format!("2026-01-02T10:{minute:02}:00Z");

    // GitHub: on the pull request, on the code, and what doesn't count
    let by = |name: &str, kind: &str| json!({"__typename": kind, "login": name.to_lowercase(), "name": name});
    let gh = |comments: Value, reviews: Value| {
        let mut h = json!({"data": {"repository": {"viewerPermission": "WRITE", "pullRequest": {"id": "PR_1", "title": "Add cache", "state": "OPEN", "mergeable": "MERGEABLE",
            "mergeStateStatus": "CLEAN", "headRefName": "a", "baseRefName": "main", "headRefOid": "aaa", "author": by("Me", "User")}}}});
        h["data"]["repository"]["pullRequest"]["comments"] = json!({"nodes": comments});
        h["data"]["repository"]["pullRequest"]["reviews"] = json!({"nodes": reviews});
        w.mock.set(json!({"GQL acme/web/1": h}));
    };
    let direct = |id: i64, m: u32, who: Value, mine: bool, text: &str| {
        json!({"databaseId": id, "createdAt": at(m), "bodyText": text, "viewerDidAuthor": mine, "isMinimized": false, "author": who})
    };
    let review = |id: i64, m: u32, who: &str, body: &str, on_code: Value| {
        json!({"databaseId": id, "submittedAt": at(m), "bodyText": body, "viewerDidAuthor": false, "isMinimized": false, "author": by(who, "User"), "comments": {"nodes": on_code}})
    };
    let key = "github.com/acme/web/pull/1";
    w.add(&format!("https://{key}"), None);
    let old = direct(1, 1, by("Ana", "User"), false, "Old one");
    gh(json!([old]), json!([]));
    assert!(told().is_empty(), "what was there before is quiet");
    assert!(unread(key).is_empty(), "and counts as read");
    let quiet = [direct(2, 2, by("Me", "User"), true, "Mine"), direct(3, 3, by("Checker", "Bot"), false, "Coverage 80%")];
    gh(json!([old, quiet[0], quiet[1]]), json!([review(4, 4, "Lee", "", json!([]))]));
    assert!(told().is_empty(), "my own, bots, and an approval without a word");
    let new = direct(5, 5, by("Ana", "User"), false, "Why  not\n Redis?");
    gh(json!([old, quiet[0], quiet[1], new]), json!([]));
    assert_eq!(told(), [ChangeEvent { key: key.into(), url: format!("https://{key}#issuecomment-5"), title: "Ana commented".into(),
        subtitle: "web #1".into(), body: "Add cache\nWhy not Redis?".into() }]);
    assert!(told().is_empty(), "told once");
    assert_eq!(unread(key), ["Ana: Why not Redis?"], "unread until opened");
    let inline = review(6, 6, "Lee", "", json!([{"bodyText": "Typo here"}]));
    gh(json!([new]), json!([inline]));
    let e = told();
    assert_eq!((titles(&e), e[0].url.as_str()), (vec!["Lee commented"], "https://github.com/acme/web/pull/1#pullrequestreview-6"), "on the code");
    assert_eq!(unread(key), ["Ana: Why not Redis?", "Lee: Typo here"]);
    gh(Value::Null, Value::Null);
    w.mock.set(json!({"GQL acme/web/1": {"_code": 502}}));
    assert!(told().is_empty());
    assert_eq!(unread(key).len(), 2, "kept when GitHub can't be read");
    w.edit(|s| s.prs[0].mark_read());
    assert!(unread(key).is_empty(), "read");
    gh(json!([direct(7, 7, by("Ana", "User"), false, "a"), direct(8, 8, by("Ana", "User"), false, "b")]), json!([]));
    assert_eq!(titles(&told()), ["Ana left 2 comments"]);
    gh(json!([direct(9, 9, by("Ana", "User"), false, "c"), direct(10, 10, Value::Null, false, "d")]), json!([]));
    assert_eq!(titles(&told()), ["2 new comments"]);
    w.refresher.merge(&w.store, key, Some("other"), "main").unwrap();
    gh(json!([direct(11, 11, by("Ana", "User"), false, "e")]), json!([]));
    w.refresher.merge(&w.store, key, Some("other"), "main").unwrap();
    assert_eq!(titles(&told()), ["Ana commented"], "one that a merge saw first is still told");
    w.edit(|s| drop(s.remove(&[key.to_string()])));

    // GitLab
    let key = "gitlab.com/acme/web/-/merge_requests/5";
    let m = "/api/v4/projects/acme%2Fweb/merge_requests/5";
    let note = |id: i64, m: u32, who: &str, system: bool| json!({"id": id, "body": format!("Note {id}"), "system": system, "created_at": at(m), "author": {"name": who, "username": who.to_lowercase()}});
    let gl = |count: i64, notes: Value| {
        w.mock.set(json!({m: lab("mergeable", json!({"user_notes_count": count, "updated_at": at(count as u32)})), format!("{m}/notes"): notes, "/api/v4/user": {"username": "me"}}));
    };
    w.add(&format!("https://{key}"), None);
    gl(0, json!([]));
    assert!(told().is_empty());
    assert!(w.mock.dump().get(format!("got {m}/notes")).is_none(), "nothing to read");
    gl(3, json!([note(4, 4, "project_7_bot_ab", false), note(3, 3, "Ana", true), note(2, 2, "Me", false), note(1, 1, "Ana", false)]));
    let e = told();
    assert_eq!((titles(&e), e[0].url.clone()), (vec!["Ana commented"], format!("https://{key}#note_1")), "the first comment ever");
    told();
    assert_eq!(w.mock.dump()[format!("got {m}/notes")], 1, "read again only after a change");
    w.mock.set(json!({m: lab("mergeable", json!({"user_notes_count": 9})), format!("{m}/notes"): {"_code": 500}}));
    assert!(told().is_empty());
    assert_eq!((w.pr(key).error.clone(), unread(key).len()), (None, 1), "a failure doesn't spoil the status");
    w.edit(|s| drop(s.remove(&[key.to_string()])));

    // Bitbucket Cloud
    let key = "bitbucket.org/acme/api/pull-requests/7";
    let base = format!("{P}7");
    let said = |id: i64, m: u32, who: &str, more: Value| {
        let mut c = json!({"id": id, "created_on": at(m), "content": {"raw": format!("Say {id}")}, "user": {"display_name": who, "uuid": format!("{{{who}}}"), "type": "user"}});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    let cloud = |count: i64, list: Value| {
        let mut pr = open_pr();
        pr["comment_count"] = json!(count);
        w.mock.set(json!({base.clone(): pr, format!("{base}/comments"): {"values": list}, "/2.0/user": {"uuid": "{Me}"}}));
    };
    w.add(&format!("https://{key}"), None);
    cloud(1, json!([said(1, 1, "Ana", json!({}))]));
    assert!(told().is_empty());
    cloud(5, json!([said(5, 5, "Ana", json!({})), said(4, 4, "Ana", json!({"deleted": true})), said(3, 3, "Ana", json!({"pending": true})), said(2, 2, "Me", json!({}))]));
    let e = told();
    assert_eq!((titles(&e), e[0].url.clone()), (vec!["Ana commented"], format!("https://{key}/_/diff#comment-5")));
    w.edit(|s| drop(s.remove(&[key.to_string()])));

    // Bitbucket Data Center, with a reply inside another comment
    let key = "git.corp.io/projects/OPS/repos/deploy/pull-requests/9";
    let base = "/rest/api/1.0/projects/OPS/repos/deploy/pull-requests/9";
    let dc = |id: i64, m: i64, name: &str, replies: Value| json!({"id": id, "text": format!("Text {id}"), "createdDate": 1767348000000i64 + m * 60000, "author": {"name": name, "displayName": name, "type": "NORMAL"}, "comments": replies});
    let server = |properties: Value, updated: i64, list: Value| {
        w.mock.set(json!({base: {"title": "Deploy", "state": "OPEN", "updatedDate": updated, "properties": properties, "author": {"user": {"displayName": "Me"}},
            "fromRef": {"displayId": "a", "latestCommit": "c1"}, "toRef": {"displayId": "main"}}, format!("{base}/activities"): {"values": list}}));
    };
    w.add(&format!("https://{key}"), None);
    server(json!({"openTaskCount": 0}), 1, json!([]));
    assert!(told().is_empty());
    let reply = dc(3, 3, "Ana", json!([]));
    server(json!({"commentCount": 3}), 2, json!([{"action": "APPROVED"}, {"action": "COMMENTED", "comment": reply}, {"action": "COMMENTED", "comment": dc(1, 1, "Me@Corp", json!([reply]))}]));
    let e = told();
    assert_eq!((titles(&e), e[0].url.clone()), (vec!["Ana commented"], format!("https://{key}/overview?commentId=3")), "a reply, once");

    // Whose token it is isn't known: rather nothing than the user's own comments
    let key = "bitbucket.org/acme/api/pull-requests/7";
    let client = Client::with(Arc::new(|_: &str| Some(Credential { email: "me@example.com".into(), token: "good".into() })), Some(w.mock.base.clone()), Duration::ZERO);
    w.mock.set(json!({"/2.0/user": {"_code": 403}}));
    let link = &PrLink::find(&format!("https://{key}"))[0];
    assert_eq!(client.snapshot(link).unwrap().comments, None);
}

/// Which comments are in threads not resolved yet, on the services that tell.
#[test]
fn unresolved_comments() {
    let mock = Mock::start();
    let client = Client::with(
        Arc::new(|h: &str| {
            let (email, token) = match h {
                "bitbucket.org" => ("me@example.com", "good"),
                "git.corp.io" => ("", "dc"),
                _ => ("", "gl"),
            };
            Some(Credential { email: email.into(), token: token.into() })
        }),
        Some(mock.base.clone()),
        Duration::ZERO,
    );
    let at = |minute: u32| format!("2026-01-02T10:{minute:02}:00Z");
    let open = |key: &str| {
        let link = &PrLink::find(&format!("https://{key}"))[0];
        client.snapshot(link).unwrap().comments.unwrap().iter().map(|c| (c.text.clone(), c.open)).collect::<Vec<_>>()
    };

    // Bitbucket Cloud: the first comment of a thread says, for its replies too
    let base = format!("{P}7");
    let said = |id: i64, m: u32, who: &str, more: Value| {
        let mut c = json!({"id": id, "created_on": at(m), "content": {"raw": format!("Say {id}")}, "user": {"display_name": who, "uuid": format!("{{{who}}}"), "type": "user"}, "resolution": null});
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    let mut pr = open_pr();
    pr["comment_count"] = json!(5);
    let done = json!({"type": "comment_resolution", "created_on": at(9)});
    mock.set(json!({base.clone(): pr, format!("{base}/comments"): {"values": [
        said(5, 5, "Ana", json!({"parent": {"id": 4}})),
        said(4, 4, "Me", json!({})),
        said(3, 3, "Bo", json!({"parent": {"id": 1}})),
        said(2, 2, "Ana", json!({"parent": {"id": 99}})),
        said(1, 1, "Ana", json!({"resolution": done})),
    ]}, "/2.0/user": {"uuid": "{Me}"}}));
    assert_eq!(
        open("bitbucket.org/acme/api/pull-requests/7"),
        [("Say 1".into(), Some(false)), ("Say 2".into(), None), ("Say 3".into(), Some(false)), ("Say 5".into(), Some(true))],
        "a reply to the user's own open thread counts; one whose thread wasn't read is unknown"
    );

    // Bitbucket Data Center: threadResolved on the first comment, replies inside it
    let base = "/rest/api/1.0/projects/OPS/repos/deploy/pull-requests/9";
    let dc = |id: i64, name: &str, resolved: Option<bool>, replies: Value| {
        let mut c = json!({"id": id, "text": format!("Text {id}"), "createdDate": 1767348000000i64 + id * 60000, "author": {"name": name, "displayName": name, "type": "NORMAL"}, "comments": replies});
        if let Some(r) = resolved {
            c["threadResolved"] = json!(r);
        }
        c
    };
    mock.set(json!({base: {"title": "Deploy", "state": "OPEN", "updatedDate": 1, "properties": {"commentCount": 4}, "author": {"user": {"displayName": "Me"}},
        "fromRef": {"displayId": "a", "latestCommit": "c1"}, "toRef": {"displayId": "main"}}, format!("{base}/activities"): {"values": [
        {"action": "COMMENTED", "comment": dc(1, "Ana", Some(false), json!([dc(2, "Bo", None, json!([]))]))},
        {"action": "COMMENTED", "comment": dc(3, "Ana", Some(true), json!([]))},
        {"action": "COMMENTED", "comment": dc(4, "Ana", None, json!([]))},
    ]}}));
    assert_eq!(
        open("git.corp.io/projects/OPS/repos/deploy/pull-requests/9"),
        [("Text 1".into(), Some(true)), ("Text 2".into(), Some(true)), ("Text 3".into(), Some(false)), ("Text 4".into(), None)],
        "older servers don't say"
    );

    // GitLab: each note of a thread that can be resolved
    let m = "/api/v4/projects/acme%2Fweb/merge_requests/5";
    let note = |id: i64, more: Value| {
        let mut n = json!({"id": id, "body": format!("Note {id}"), "system": false, "created_at": at(id as u32), "author": {"name": "Ana", "username": "ana"}});
        for (k, v) in more.as_object().unwrap() {
            n[k] = v.clone();
        }
        n
    };
    mock.set(json!({m: lab("mergeable", json!({"user_notes_count": 3, "updated_at": at(3)})), "/api/v4/user": {"username": "me"}, format!("{m}/notes"): [
        note(3, json!({"resolvable": false})), note(2, json!({"resolvable": true, "resolved": true})), note(1, json!({"resolvable": true, "resolved": false}))]}));
    assert_eq!(open("gitlab.com/acme/web/-/merge_requests/5"), [("Note 1".into(), Some(true)), ("Note 2".into(), Some(false)), ("Note 3".into(), None)]);
}

/// Declining, or closing on GitHub and GitLab: sent once, only while it is open.
#[test]
fn declining() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let client = Client::with(
        Arc::new(|h: &str| {
            let (email, token) = match h {
                "bitbucket.org" => ("me@example.com", "good"),
                "gitlab.com" => ("", "gl"),
                _ => ("", "gh"),
            };
            Some(Credential { email: email.into(), token: token.into() })
        }),
        Some(mock.base.clone()),
        Duration::ZERO,
    );
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };
    let decline = |key: &str| w.refresher.decline(&w.store, key).unwrap();
    let status = |key: &str| w.pr(key).status();

    // Bitbucket Cloud
    let key = "bitbucket.org/acme/api/pull-requests/7";
    w.add(&format!("https://{key}"), None);
    w.mock.set(json!({format!("{P}7"): open_pr(), format!("POST {P}7/decline"): {"_code": 403, "_body": {"error": {"message": "You are not a reviewer"}}}}));
    assert_eq!(decline(key).as_deref(), Some("Bitbucket didn't decline it: You are not a reviewer"));
    w.mock.set(json!({format!("POST {P}7/decline"): {"_code": 200, "_then": {format!("{P}7"): cloud_pr("DECLINED", false, 0, json!([]))}}}));
    assert_eq!(decline(key), None);
    assert_eq!(status(key), Some(Status::Declined), "shows as declined right away");
    // And leaves the list like a merged one, by the same setting: after an hour by default, or once its group is through.
    let now = pr2bar_core::models::now();
    let state = w.store.read().unwrap();
    assert!(state.finished_before(now - 3600.0).is_empty(), "not yet: it was closed a moment ago");
    assert_eq!(state.finished_before(now + 1.0), [key]);
    assert_eq!(state.done(), [key], "it has no group");
    let sent = w.mock.merges().len();
    assert_eq!(decline(key).as_deref(), Some("It was already declined"));
    assert_eq!(w.mock.merges().len(), sent, "nothing sent for one that is over");

    // GitHub
    let key = "github.com/acme/web/pull/7";
    let route = "GQL acme/web/7";
    w.add(&format!("https://{key}"), None);
    w.mock.set(json!({route: hub("CLEAN").json(), "GQL close": {"data": {"closePullRequest": {"pullRequest": {"state": "CLOSED"}}}, "_then": {route: hub("CLEAN").pr(json!({"state": "CLOSED"})).json()}}}));
    assert_eq!(decline(key), None);
    assert_eq!(status(key), Some(Status::Declined));
    let all = w.mock.merges();
    assert_eq!(all.last().unwrap(), &json!(["GQL close", "{\"id\": \"PR_7\"}"]));

    // GitLab, by the project's number
    let key = "gitlab.com/acme/web/-/merge_requests/5";
    let m = "/api/v4/projects/acme%2Fweb/merge_requests/5";
    w.add(&format!("https://{key}"), None);
    w.mock.set(json!({m: lab("mergeable", json!({})), "POST /api/v4/projects/42/merge_requests/5": {"_code": 200, "_then": {m: lab("not_open", json!({"state": "closed"}))}}}));
    assert_eq!(decline(key), None);
    assert_eq!(status(key), Some(Status::Declined));
    let all = w.mock.merges();
    assert_eq!(all.last().unwrap(), &json!(["/api/v4/projects/42/merge_requests/5", "{\"state_event\":\"close\"}"]));
}

/// One whose repository was deleted: not ready any more, and gone after a day, unless it comes back.
#[test]
fn missing_ones() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let client = Client::with(Arc::new(|_: &str| Some(Credential { email: "me@example.com".into(), token: "good".into() })), Some(mock.base.clone()), Duration::ZERO);
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };
    let key = "bitbucket.org/acme/api/pull-requests/7";
    w.add(&format!("https://{key}"), None);
    let ready = open_pr();
    w.mock.set(json!({format!("{P}7"): ready.clone()}));
    w.run();
    w.edit(|s| s.prs[0].snapshot.as_mut().unwrap().status = Status::Ready);
    let ready_now = |w: &World| {
        let s = w.store.read().unwrap();
        s.prs.iter().filter(|p| s.is_ready(p)).count()
    };
    assert_eq!(ready_now(&w), 1);

    w.mock.set(json!({format!("{P}7"): null}));
    w.run();
    let pr = w.pr(key);
    assert!(pr.missing_since.is_some() && pr.error.is_some());
    assert_eq!(ready_now(&w), 0, "not counted as ready on the icon");
    assert!(!pr.is_finished(), "not gone yet: the token may get its access back");
    let since = pr.missing_since;
    w.run();
    assert_eq!(w.pr(key).missing_since, since, "counted from the first time");

    w.mock.set(json!({format!("{P}7"): ready}));
    w.run();
    assert_eq!((w.pr(key).missing_since, w.pr(key).error), (None, None), "back again");

    w.mock.set(json!({format!("{P}7"): null}));
    w.run();
    w.edit(|s| s.prs[0].missing_since = Some(pr2bar_core::models::now() - pr2bar_core::models::GONE_AFTER - 60.0));
    let state = w.store.read().unwrap();
    assert!(state.prs[0].is_finished());
    assert_eq!(state.finished_before(pr2bar_core::models::now() - 30.0), [key], "leaves like a closed one, from when it counted as gone");
    assert!(state.finished_before(pr2bar_core::models::now() - 3600.0).is_empty(), "not before the chosen time");
    assert_eq!(state.done(), [key]);
}

/// Each build with its link: Bitbucket build statuses, GitHub check runs and statuses, the GitLab pipeline.
#[test]
fn build_links() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let client = Client::with(
        Arc::new(|h: &str| {
            let (email, token) = match h {
                "bitbucket.org" => ("me@example.com", "good"),
                "gitlab.com" => ("", "gl"),
                _ => ("", "gh"),
            };
            Some(Credential { email: email.into(), token: token.into() })
        }),
        Some(mock.base.clone()),
        Duration::ZERO,
    );
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };
    let runs = |key: &str| {
        w.pr(key).snapshot.unwrap().build_runs.iter().map(|b| (b.name.clone(), b.state.as_str().to_string(), b.url.clone())).collect::<Vec<_>>()
    };
    let one = |name: &str, state: &str, url: Option<&str>| (name.to_string(), state.to_string(), url.map(str::to_string));

    // Bitbucket Cloud
    let key = "bitbucket.org/acme/api/pull-requests/7";
    w.add(&format!("https://{key}"), None);
    w.mock.set(json!({format!("{P}7"): open_pr(), format!("{P}7/statuses"): {"values": [
        {"state": "FAILED", "key": "ci", "name": "Pipeline #31", "url": "https://bitbucket.org/acme/api/pipelines/results/31"},
        {"state": "INPROGRESS", "key": "jenkins", "name": "", "url": "https://ci.example.com/job/api/9/"}]}}));
    w.run();
    assert_eq!(runs(key), [one("Pipeline #31", "fail", Some("https://bitbucket.org/acme/api/pipelines/results/31")), one("jenkins", "pending", Some("https://ci.example.com/job/api/9/"))]);

    // GitHub
    let key = "github.com/acme/web/pull/7";
    w.add(&format!("https://{key}"), None);
    let mut test = r("test", Some("FAILURE"));
    test["detailsUrl"] = json!("https://github.com/acme/web/actions/runs/5/job/6");
    let status = json!({"__typename": "StatusContext", "context": "deploy/preview", "contextState": "SUCCESS", "createdAt": "2026-01-01T10:00:00Z", "isRequired": false, "targetUrl": "https://preview.example.com/7"});
    w.mock.set(json!({"GQL acme/web/7": hub("UNSTABLE").runs(vec![test, status]).json()}));
    w.run();
    assert_eq!(runs(key), [one("test", "fail", Some("https://github.com/acme/web/actions/runs/5/job/6")), one("deploy/preview", "pass", Some("https://preview.example.com/7"))]);

    // GitLab
    let key = "gitlab.com/acme/web/-/merge_requests/5";
    w.add(&format!("https://{key}"), None);
    w.mock.set(json!({"/api/v4/projects/acme%2Fweb/merge_requests/5": lab("mergeable", json!({"head_pipeline": {"id": 88, "status": "running", "web_url": "https://gitlab.com/acme/web/-/pipelines/88"}}))}));
    w.run();
    assert_eq!(runs(key), [one("Pipeline #88", "pending", Some("https://gitlab.com/acme/web/-/pipelines/88"))]);
}

/// Jira for pr2bar-ui: search page by page, one issue, changes sent once in the shape Jira wants, and its reasons.
#[test]
fn jira_for_the_window() {
    let mock = Mock::start();
    let client = Client::with(Arc::new(|_: &str| Some(Credential { email: String::new(), token: "dc".into() })), Some(mock.base.clone()), Duration::ZERO);
    let site = "acme.atlassian.net";
    let search = "POST /rest/api/3/search/jql";
    mock.set(json!({search: {"_code": 200, "_body": {"issues": [{"key": "WEB-1"}], "nextPageToken": "p2", "isLast": false}}}));
    let first = client.jira_search(site, "project = WEB", &["summary"], None).unwrap();
    assert_eq!((first.issues.len(), first.next.as_deref()), (1, Some("p2")));
    mock.set(json!({search: {"_code": 200, "_body": {"issues": [{"key": "WEB-2"}], "nextPageToken": "p3", "isLast": true}}}));
    let last = client.jira_search(site, "project = WEB", &["summary"], first.next.as_deref()).unwrap();
    assert_eq!(last.next, None, "the last page");
    let sent: Value = serde_json::from_str(mock.merges().last().unwrap()[1].as_str().unwrap()).unwrap();
    assert_eq!(sent, json!({"jql": "project = WEB", "fields": ["summary"], "maxResults": 50, "nextPageToken": "p2"}));

    mock.set(json!({"/rest/api/3/issue/WEB-7": {"key": "WEB-7", "fields": {"summary": "Fix login"}, "names": {"summary": "Summary"}}}));
    assert_eq!(client.jira_issue(site, "WEB-7").unwrap()["fields"]["summary"], "Fix login");
    assert!(w_query(&mock, "/rest/api/3/issue/WEB-7").contains("expand=names,editmeta,transitions,transitions.fields,changelog"));
    assert_eq!(client.jira_issue(site, "WEB-7/../x"), Err(ServiceError::NotFound), "only keys reach a path");

    mock.set(json!({"POST /rest/api/3/issue/WEB-7": {"_code": 204}}));
    client.jira_edit(site, "WEB-7", &json!({"summary": "Fix the login"})).unwrap();
    assert_eq!(serde_json::from_str::<Value>(mock.merges().last().unwrap()[1].as_str().unwrap()).unwrap(), json!({"fields": {"summary": "Fix the login"}}));
    mock.set(json!({"POST /rest/api/3/issue/WEB-7": {"_code": 400, "_body": {"errorMessages": [], "errors": {"summary": "You must specify a summary"}}}}));
    assert_eq!(client.jira_edit(site, "WEB-7", &json!({"summary": ""})).unwrap_err().message(pr2bar_core::Service::Github), "summary: You must specify a summary", "Jira's own reason");
    let sends = mock.merges().len();

    mock.set(json!({"POST /rest/api/3/issue/WEB-7/transitions": {"_code": 204}}));
    client.jira_transition(site, "WEB-7", "31", &json!({"resolution": {"name": "Fixed"}})).unwrap();
    assert_eq!(serde_json::from_str::<Value>(mock.merges().last().unwrap()[1].as_str().unwrap()).unwrap(), json!({"transition": {"id": "31"}, "fields": {"resolution": {"name": "Fixed"}}}));
    assert_eq!(client.jira_transition(site, "WEB-7", "31 OR x", &json!({})), Err(ServiceError::NotFound));
    assert_eq!(mock.merges().len(), sends + 1, "each change sent once, nothing for a bad id");

    let body = pr2bar_core::adf::from_markdown("Done in **2.6**");
    mock.set(json!({"POST /rest/api/3/issue/WEB-7/comment": {"_code": 201, "_body": {"id": "100"}}, "POST /rest/api/3/issue/WEB-7/comment/100": {"_code": 200, "_body": {"id": "100"}}}));
    assert_eq!(client.jira_add_comment(site, "WEB-7", &body).unwrap()["id"], "100");
    client.jira_edit_comment(site, "WEB-7", "100", &body).unwrap();
    assert_eq!(serde_json::from_str::<Value>(mock.merges().last().unwrap()[1].as_str().unwrap()).unwrap()["body"]["content"][0]["content"][1]["marks"][0]["type"], "strong");

    // A file: Jira redirects to the media server with a signed link, which is followed without the token.
    mock.set(json!({"/rest/api/3/attachment/content/42": {"_code": 302, "_headers": {"Location": format!("{}/media/42?token=signed", mock.base)}}, "/media/42": {"picture": true}}));
    let file = client.jira_file(site, "42", false).unwrap();
    assert_eq!((file.mime.as_str(), file.bytes.as_slice()), ("application/octet-stream", br#"{"picture": true}"#.as_slice()), "no type given: bytes as they are");
    assert_eq!(mock.dump()["media auth"], Value::Null, "no token to the media server");
    mock.set(json!({"/rest/api/3/attachment/content/43": {"_code": 302, "_headers": {"Location": "https://evil.example/steal"}}}));
    assert_eq!(client.jira_file(site, "43", false), Err(ServiceError::BadAnswer), "nowhere else");
}

/// What the pretend server was asked after the path.
fn w_query(mock: &Mock, path: &str) -> String {
    mock.dump()[format!("query {path}")].as_str().unwrap_or("").to_string()
}

/// Bringing a branch up to date, on the services that can do it.
#[test]
fn updating() {
    let mock = Mock::start();
    let dir = tempfile::tempdir().unwrap();
    let client = Client::with(
        Arc::new(|h: &str| Some(Credential { email: String::new(), token: if h == "gitlab.com" { "gl" } else { "gh" }.into() })),
        Some(mock.base.clone()),
        Duration::ZERO,
    );
    let w = World { store: Store::open(dir.path()).unwrap(), refresher: Refresher::new(client), mock, _dir: dir };
    let update = |key: &str, head: &str| w.refresher.update(&w.store, key, Some(head), "main").unwrap();

    // GitHub
    let key = "github.com/acme/web/pull/7";
    let route = "GQL acme/web/7";
    let behind = || hub("BEHIND").pr(json!({"viewerCanUpdateBranch": true})).json();
    w.add(&format!("https://{key}"), None);
    let offered = |answer: Value| {
        w.mock.set(json!({route: answer}));
        w.run();
        w.pr(key).snapshot.unwrap().update
    };
    assert_eq!(offered(hub("BEHIND").pr(json!({"viewerCanUpdateBranch": false})).json()), None, "somebody else's branch");
    assert_eq!(offered(hub("CLEAN").pr(json!({"viewerCanUpdateBranch": true})).json()), None, "behind, but nobody minds");
    let closed = hub("BEHIND").pr(json!({"viewerCanUpdateBranch": true, "state": "CLOSED"})).json();
    assert_eq!(offered(closed), None);
    assert_eq!(offered(behind()).as_deref(), Some("merge"));
    assert_eq!(update(key, "old").as_deref(), Some("Not updated, it changed since you last looked. Try again"));
    assert_eq!(w.refresher.update(&w.store, key, Some("aaa"), "dev").unwrap().as_deref(), Some("Not updated, it changed since you last looked. Try again"));
    w.mock.set(json!({route: hub("CLEAN").json()}));
    assert_eq!(update(key, "aaa").as_deref(), Some("Not updated, it changed: Ready to merge"));
    assert!(w.mock.merges().is_empty(), "nothing was sent when stopped");
    w.mock.set(json!({route: behind(), "GQL update": {"data": {"updatePullRequestBranch": null}, "errors": [{"type": "FORBIDDEN", "message": "needs workflow scope"}]}}));
    assert_eq!(update(key, "aaa").as_deref(), Some("GitHub didn't update it: needs workflow scope"));
    w.mock.set(json!({"GQL update": {"_code": 502}}));
    assert_eq!(update(key, "aaa").as_deref(), Some("GitHub didn't confirm the update. Check the pull request before trying again"));
    let sent = w.mock.merges().len();
    let after = hub("BLOCKED").pr(json!({"headRefOid": "bbb"})).runs(vec![required("test", None)]).json();
    w.mock.set(json!({"GQL update": {"data": {"updatePullRequestBranch": {"pullRequest": {"headRefOid": "bbb"}}}, "_then": {route: after}}}));
    assert_eq!(update(key, "aaa"), None);
    let all = w.mock.merges();
    assert_eq!((sent, all.len()), (2, 3), "one request per attempt");
    assert_eq!(serde_json::from_str::<Value>(all[2][1].as_str().unwrap()).unwrap(), json!({"id": "PR_7", "head": "aaa"}), "only the confirmed commit");
    let s = w.pr(key).snapshot.unwrap();
    assert_eq!((s.head.as_deref(), s.update), (Some("bbb"), None), "the new commit shows right away");
    w.mock.set(json!({route: hub("CLEAN").pr(json!({"headRefOid": "bbb"})).json()}));
    assert_eq!(titles(&w.run()), ["Ready to merge"], "and says when it can be merged");
    w.edit(|s| drop(s.remove(&[key.to_string()])));

    // GitLab
    let key = "gitlab.com/acme/web/-/merge_requests/5";
    let m = "/api/v4/projects/acme%2Fweb/merge_requests/5";
    let put = "POST /api/v4/projects/42/merge_requests/5/rebase";
    w.add(&format!("https://{key}"), None);
    w.mock.set(json!({m: lab("need_rebase", json!({})), put: {"_code": 403, "_body": {"message": "403 Forbidden - Source branch is protected from force push"}}}));
    w.run();
    assert_eq!(w.pr(key).snapshot.unwrap().update.as_deref(), Some("rebase"));
    assert_eq!(update(key, "aaa").as_deref(), Some("GitLab didn't update it: Forbidden - Source branch is protected from force push"));
    w.mock.set(json!({put: {"_code": 403, "_body": {"error": "insufficient_scope"}}}));
    assert_eq!(update(key, "aaa").as_deref(), Some("GitLab didn't update it: the token needs the api scope"));
    assert!(w.refresher.client.update(&PrLink::find(&format!("https://{key}"))[0], "old").is_err(), "new commits stop it");
    w.mock.set(json!({put: {"_code": 202, "_body": {"rebase_in_progress": true}, "_then": {m: lab("mergeable", json!({"sha": "bbb"}))}}}));
    assert_eq!(update(key, "aaa"), None);
    assert_eq!(w.pr(key).snapshot.unwrap().head.as_deref(), Some("bbb"));
}

#[test]
fn merged_ones_that_can_go() {
    let mut s = AppState::default();
    let group = s.group_id_named("Search");
    s.add(&PrLink::find("https://github.com/a/b/pull/1 https://github.com/a/b/pull/2"), None, None);
    s.add(&PrLink::find("https://github.com/a/b/pull/3 https://github.com/a/b/pull/4"), group.as_deref(), None);
    let set = |s: &mut AppState, i: usize, state: &str| {
        let answer = hub("CLEAN").pr(json!({"state": state})).json();
        s.prs[i].snapshot = Some(pr2bar_core::status::github(&answer["data"]["repository"], &[], false));
    };
    let done = |s: &AppState| s.done().iter().map(|k| k.rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
    assert!(done(&s).is_empty(), "never checked");
    set(&mut s, 0, "MERGED");
    set(&mut s, 1, "CLOSED");
    set(&mut s, 2, "MERGED");
    set(&mut s, 3, "OPEN");
    assert_eq!(done(&s), ["1", "2"], "merged and closed ones, but not part of a group that isn't through");
    set(&mut s, 3, "CLOSED");
    assert_eq!(done(&s), ["1", "2", "3", "4"], "the group is through: one merged, one closed");
}

#[test]
fn merged_long_enough_ago() {
    let mut s = AppState::default();
    let group = s.group_id_named("Search");
    s.add(&PrLink::find("https://github.com/a/b/pull/1"), None, None);
    s.add(&PrLink::find("https://github.com/a/b/pull/2 https://github.com/a/b/pull/3 https://github.com/a/b/pull/4"), group.as_deref(), None);
    let set = |s: &mut AppState, i: usize, state: &str, updated: Option<f64>, fetched: f64| {
        let answer = hub("CLEAN").pr(json!({"state": state})).json();
        let mut snap = pr2bar_core::status::github(&answer["data"]["repository"], &[], false);
        (snap.updated_at, snap.fetched_at) = (updated, fetched);
        s.prs[i].snapshot = Some(snap);
    };
    let gone = |s: &AppState, cutoff: f64| s.finished_before(cutoff).iter().map(|k| k.rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
    set(&mut s, 0, "MERGED", Some(100.0), 500.0);
    set(&mut s, 1, "CLOSED", Some(300.0), 500.0);
    set(&mut s, 2, "OPEN", Some(50.0), 500.0);
    set(&mut s, 3, "CLOSED", None, 150.0);
    assert_eq!(gone(&s, 200.0), ["1", "4"], "by when it ended, else when it was seen so; in a group too, with open ones");
    assert_eq!(gone(&s, 400.0), ["1", "2", "4"], "a closed one too");

    // A group that loses its last one this way goes too; one that was empty already stays.
    let _ = s.group_id_named("Next");
    set(&mut s, 2, "MERGED", Some(100.0), 500.0);
    let removed = s.remove_finished(&s.finished_before(400.0));
    assert_eq!(removed.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Search"]);
    assert_eq!(s.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Next"]);
    assert!(s.prs.is_empty());
    assert_eq!(gone(&s, 50.0), Vec::<String>::new());
}

#[test]
fn issues_assigned_to_me() {
    use pr2bar_core::issues::Issue;
    let mock = Mock::start();
    let creds: HashMap<String, Credential> = [("acme.atlassian.net", "dc"), ("github.com", "gh"), ("gitlab.com", "gl")]
        .into_iter()
        .map(|(h, t)| (h.to_string(), Credential { email: String::new(), token: t.into() }))
        .collect();
    let lookup = creds.clone();
    let c = Client::with(Arc::new(move |h: &str| lookup.get(h).cloned()), Some(mock.base.clone()), Duration::ZERO);
    let ids = |list: Vec<Issue>| list.into_iter().map(|i| format!("{} {} {} {:?}", i.id, i.project, i.title, i.status)).collect::<Vec<_>>();

    mock.set(json!({"POST /rest/api/3/search/jql": {"_code": 200, "_body": {"issues": [
        {"key": "ACME-7", "fields": {"summary": "Fix the login page", "status": {"name": "In Progress"}, "updated": "2026-01-02T10:00:00.000+0000", "project": {"key": "ACME", "name": "Acme Web"}}},
        {"key": "OPS-3", "fields": {"summary": "Rotate keys", "status": {"name": "To Do"}, "project": {"key": "OPS"}}}]}}}));
    let hidden = pr2bar_core::issues::statuses(pr2bar_core::issues::HIDDEN_STATUSES);
    let jira = c.jira_issues("acme.atlassian.net", &["acme".into()], &hidden).unwrap();
    assert_eq!(ids(jira.clone()), ["ACME-7 Acme Web Fix the login page Some(\"In Progress\")", "OPS-3 OPS Rotate keys Some(\"To Do\")"]);
    assert_eq!(jira[0].url, "https://acme.atlassian.net/browse/ACME-7");
    assert_eq!(jira[0].updated, Some(1767348000.0), "Jira's date");
    let sent: Value = serde_json::from_str(mock.merges().last().unwrap()[1].as_str().unwrap()).unwrap();
    assert!(sent["jql"].as_str().unwrap().contains(r#"project in ("ACME")"#), "only the chosen projects");
    mock.set(json!({"POST /rest/api/3/search/jql": {"_code": 401}}));
    assert_eq!(c.jira_issues("acme.atlassian.net", &[], &hidden).unwrap_err().message(Service::Bitbucket), "Bitbucket rejected the token");

    // Finished issues the workflow doesn't call done: by resolution, category, or a hidden status name. More pages are read.
    let issue = |key: &str, status: &str, category: &str, resolution: Value| json!({"key": key, "fields": {"summary": key,
        "status": {"name": status, "statusCategory": {"key": category}}, "resolution": resolution, "project": {"key": "ACME"}}});
    mock.set(json!({"POST /rest/api/3/search/jql": {"_code": 200, "_body": {"nextPageToken": "page2", "isLast": false, "issues": [
        issue("ACME-1", "In Progress", "indeterminate", Value::Null),
        issue("ACME-2", "Completed", "indeterminate", Value::Null),
        issue("ACME-3", "In Review", "indeterminate", json!({"name": "Done"})),
        issue("ACME-4", "Closed", "done", Value::Null),
        issue("ACME-5", "To Do", "new", Value::Null)]}}}));
    let before = mock.merges().len();
    let open = c.jira_issues("acme.atlassian.net", &[], &hidden).unwrap();
    assert_eq!(open.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["ACME-1", "ACME-5"], "only open ones, each once");
    let sent = mock.merges();
    assert_eq!(sent.len() - before, 4, "reads up to four pages while too few are open");
    let second: Value = serde_json::from_str(sent[before + 1][1].as_str().unwrap()).unwrap();
    assert_eq!(second["nextPageToken"], "page2", "asks for the next page");
    let shown = c.jira_issues("acme.atlassian.net", &[], &[]).unwrap();
    assert!(shown.iter().any(|i| i.id == "ACME-2"), "a status shows when it isn't hidden");
    mock.set(json!({"/rest/api/3/myself": {"accountId": "x"}}));
    assert_eq!(c.jira_verify("acme.atlassian.net", &creds["acme.atlassian.net"]), None, "a working token");

    mock.set(json!({"GQL search": {"data": {"search": {"nodes": [
        {"url": "https://github.com/acme/web/issues/45", "number": 45, "title": "Broken link", "updatedAt": "2026-01-02T10:00:00Z", "repository": {"nameWithOwner": "acme/web"}},
        {}]}}}}));
    assert_eq!(ids(c.github_issues("github.com").unwrap()), ["#45 acme/web Broken link None"], "GitHub, skipping what isn't an issue");
    assert!(mock.dump()["searched"]["q"].as_str().unwrap().contains("is:issue is:open archived:false assignee:@me"));

    mock.set(json!({"/api/v4/issues": [{"web_url": "https://gitlab.com/acme/api/-/issues/12", "iid": 12, "title": "Slow search",
        "updated_at": "2026-01-02T10:00:00.000Z", "references": {"full": "acme/api#12"}}]}));
    let gitlab = c.gitlab_issues("gitlab.com").unwrap();
    assert_eq!(ids(gitlab.clone()), ["#12 acme/api Slow search None"]);
    assert_eq!(gitlab[0].key, "gitlab.com/acme/api/-/issues/12");
}
