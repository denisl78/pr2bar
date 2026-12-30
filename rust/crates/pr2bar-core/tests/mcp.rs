use pr2bar_core::mcp::{GROUP_FIELD, INSTRUCTIONS, McpServer, tools};
use pr2bar_core::{AgentSession, Store};
use serde_json::{Value, json};
use std::collections::HashMap;

fn server(dir: &std::path::Path, session: Option<AgentSession>) -> McpServer {
    McpServer::new(Store::open(dir).unwrap(), session)
}

fn send(server: &McpServer, message: Value) -> Value {
    serde_json::from_str(&server.handle(&message.to_string()).expect("a reply")).unwrap()
}

/// Calls a tool and returns its JSON answer, and whether it was an error.
fn call(server: &McpServer, name: &str, args: Value) -> (Value, bool) {
    let reply = send(server, json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}));
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().unwrap();
    let error = result["isError"].as_bool().unwrap_or(false);
    (serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.into())), error)
}

#[test]
fn protocol() {
    let dir = tempfile::tempdir().unwrap();
    let s = server(dir.path(), None);
    let init = send(&s, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}));
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    let newer = send(&s, json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "2099-01-01"}}));
    assert_eq!(newer["result"]["protocolVersion"], "2025-11-25", "the newest known one");
    assert_eq!(s.handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#), None, "notifications get no reply");
    assert_eq!(send(&s, json!("not an object"))["error"]["code"], -32700);
    assert_eq!(send(&s, json!({"jsonrpc": "2.0", "id": 3, "method": "nope"}))["error"]["code"], -32601);
    let unknown = send(&s, json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "merge_pr"}}));
    assert_eq!(unknown["error"]["code"], -32602);
    let listed = send(&s, json!({"jsonrpc": "2.0", "id": 5, "method": "tools/list"}));
    assert_eq!(listed["result"]["tools"].as_array().unwrap().len(), 11);
    assert!(!tools().iter().any(|t| t["name"].as_str().unwrap().starts_with("merge")), "MCP has no merge tool");
}

#[test]
fn edits_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let chat = "4721a313-bd20-426e-b9c5-24ebcb598a52";
    let env: HashMap<String, String> = [("CLAUDE_CODE_SESSION_ID".to_string(), chat.to_string())].into();
    let s = server(dir.path(), AgentSession::from_env(&env, "/w"));

    let (added, error) = call(&s, "add_prs", json!({
        "links": ["https://github.com/acme/web/pull/1 and https://bitbucket.org/acme/api/pull-requests/2", "not a link"],
        "group": "Checkout"
    }));
    assert!(!error);
    assert_eq!(added["added"], 2);
    assert_eq!(added["not_pull_request_links"], json!(["not a link"]));
    assert!(added["note"].as_str().unwrap().contains("isn't running"));
    let first = &added["groups"][0];
    assert_eq!(first["group"], "Checkout");
    assert_eq!(first["prs"][0]["status"], "not checked yet");
    assert_eq!(first["prs"][0]["session_linked"], "this session");

    let (_, error) = call(&s, "add_prs", json!({"links": ["nothing here"]}));
    assert!(error, "no links at all");

    let (order, error) = call(&s, "wait_for", json!({"link": "web#1", "after": "api#2"}));
    assert!(!error);
    assert_eq!(order["after"], "https://bitbucket.org/acme/api/pull-requests/2");
    let (_, error) = call(&s, "wait_for", json!({"link": "api#2", "after": "web#1"}));
    assert!(error, "no circles");
    let (listed, _) = call(&s, "list_prs", json!({"group": "checkout"}));
    assert_eq!(listed["groups"][0]["prs"][0]["waiting_for"], "https://bitbucket.org/acme/api/pull-requests/2");
    assert_eq!(listed["groups"][0]["prs"][0]["can_merge"], false);

    let (other, _) = call(&server(dir.path(), None), "list_prs", json!({}));
    assert_eq!(other["groups"][0]["prs"][0]["session_linked"], "another session");
    let (_, error) = call(&server(dir.path(), None), "link_session", json!({"links": ["web#1"]}));
    assert!(error, "only from a session pr2bar can open");

    let (missing, error) = call(&s, "list_prs", json!({"group": "Nope"}));
    assert!(error);
    assert_eq!(missing, json!("There is no group called \"Nope\". Groups: Checkout"));

    let (_, error) = call(&s, "rename_group", json!({"group": "Checkout", "new_name": "Payments"}));
    assert!(!error);
    let (moved, _) = call(&s, "move_prs", json!({"links": ["acme/api#2", "x#9"], "group": ""}));
    assert_eq!((moved["moved"].clone(), moved["not_tracked"].clone()), (json!(1), json!(["x#9"])));
    let (gone, _) = call(&s, "remove_group", json!({"group": "payments"}));
    assert_eq!(gone, json!({"removed_group": "Payments", "ungrouped_prs": 1}));
    let (removed, _) = call(&s, "remove_prs", json!({"links": "web#1"}));
    assert_eq!(removed["removed"], json!(["https://github.com/acme/web/pull/1"]));
    let (left, _) = call(&s, "list_prs", json!({}));
    assert_eq!(left["groups"][0]["group"], Value::Null);
    assert_eq!(left["groups"][0]["prs"].as_array().unwrap().len(), 1);
}

#[test]
fn lists_comments() {
    let dir = tempfile::tempdir().unwrap();
    let s = server(dir.path(), None);
    call(&s, "add_prs", json!({"links": ["https://bitbucket.org/acme/api/pull-requests/2", "https://github.com/acme/web/pull/1"], "group": "Checkout"}));
    // What the app saves once it has read them.
    let file = dir.path().join("prs.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let prs = saved["prs"].as_array_mut().unwrap();
    let api = prs.iter_mut().find(|p| p["key"] == "bitbucket.org/acme/api/pull-requests/2").unwrap();
    api["commentsSeen"] = json!(1767348120.0);
    api["snapshot"] = json!({"title": "Payments", "status": "running", "summary": "", "author": "Me", "sourceBranch": "a", "targetBranch": "main",
        "checks": [], "builds": {"passed": 0, "failed": 0, "running": 0}, "approvedBy": [], "changesRequestedBy": [], "fetchedAt": 1767348300.0, "comments": [
        {"author": "Ana", "at": 1767348000.0, "text": "Port 8443 here too?", "url": "https://bitbucket.org/acme/api/pull-requests/2/_/diff#comment-1", "open": true},
        {"author": "Bo", "at": 1767348120.0, "text": "liked", "url": "https://bitbucket.org/acme/api/pull-requests/2/_/diff#comment-2", "open": false},
        {"author": "Ana", "at": 1767348240.0, "text": "One nit", "url": "https://bitbucket.org/acme/api/pull-requests/2/_/diff#comment-3"}]});
    std::fs::write(&file, saved.to_string()).unwrap();

    let (all, error) = call(&s, "list_comments", json!({}));
    assert!(!error, "{all}");
    assert_eq!(all["prs"].as_array().unwrap().len(), 1, "only pull requests with comments");
    let api = &all["prs"][0];
    assert_eq!(api["title"], "Payments");
    assert_eq!(api["comments"][0], json!({"author": "Ana", "at": "2026-01-02T10:00:00Z", "text": "Port 8443 here too?",
        "url": "https://bitbucket.org/acme/api/pull-requests/2/_/diff#comment-1", "unread": false, "unresolved": true}));
    assert_eq!(api["comments"][2]["unread"], true);
    assert!(api["comments"][2].get("unresolved").is_none(), "not said where the service doesn't tell");

    let texts = |answer: &Value| answer["prs"][0]["comments"].as_array().unwrap().iter().map(|c| c["text"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(texts(&call(&s, "list_comments", json!({"which": "unread"})).0), ["One nit"]);
    assert_eq!(texts(&call(&s, "list_comments", json!({"which": "unresolved", "group": "Checkout"})).0), ["Port 8443 here too?"]);

    let (one, _) = call(&s, "list_comments", json!({"links": ["web#1", "https://github.com/acme/other/pull/9"]}));
    assert_eq!(one["prs"], json!([{"url": "https://github.com/acme/web/pull/1", "title": null, "comments": []}]), "asked for, so listed even without comments");
    assert_eq!(one["not_tracked"], json!(["https://github.com/acme/other/pull/9"]));
    assert!(call(&s, "list_comments", json!({"group": "Nope"})).1, "an unknown group is an error");
}

#[test]
fn clearing_merged_ones_removes_the_group_they_empty() {
    let dir = tempfile::tempdir().unwrap();
    let s = server(dir.path(), None);
    call(&s, "add_prs", json!({"links": ["https://github.com/acme/web/pull/1", "https://github.com/acme/web/pull/2"], "group": "Done"}));
    call(&s, "add_prs", json!({"links": ["https://github.com/acme/web/pull/3", "https://github.com/acme/web/pull/4"], "group": "Half"}));
    let file = dir.path().join("prs.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for p in saved["prs"].as_array_mut().unwrap() {
        let status = if p["key"].as_str().unwrap().ends_with("/4") { "running" } else { "merged" };
        p["snapshot"] = json!({"title": "T", "status": status, "summary": "", "author": "Me", "sourceBranch": "a", "targetBranch": "main",
            "checks": [], "builds": {"passed": 0, "failed": 0, "running": 0}, "approvedBy": [], "changesRequestedBy": [], "fetchedAt": 1.0});
    }
    std::fs::write(&file, saved.to_string()).unwrap();
    let (out, error) = call(&s, "clear_merged", json!({}));
    assert!(!error, "{out}");
    assert_eq!(out["removed"].as_array().unwrap().len(), 3);
    assert_eq!(out["removed_groups"], json!(["Done"]), "Half still has an open one");
    let (left, _) = call(&s, "list_prs", json!({}));
    assert_eq!(left["groups"].as_array().unwrap().iter().map(|g| g["group"].clone()).collect::<Vec<_>>(), [json!("Half")]);
}

/// Every agent gets the grouping rules when it connects, and again in the field it fills in, not only agents set up
/// with pr2bar's longer instructions.
#[test]
fn agents_are_told_how_to_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = server(dir.path(), None);
    let init = send(&s, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}));
    let told = init["result"]["instructions"].as_str().unwrap();
    assert_eq!(told, INSTRUCTIONS);
    for rule in [
        "Every pull request you create goes in a group named after its piece of work, even a single one.",
        "add_prs with a tracked pull request's link and the group name moves it there",
        "call list_prs and reuse a group that already covers the work",
        "Never a repo or branch name alone.",
        "Don't use clear_merged, remove_group or rename_group unless the user asks.",
    ] {
        assert!(told.contains(rule), "missing: {rule}");
    }
    let listed = send(&s, json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let add = listed["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "add_prs").unwrap();
    assert_eq!(add["inputSchema"]["properties"]["group"]["description"], GROUP_FIELD);
    assert!(GROUP_FIELD.contains("Give one for every pull request you create, even a single one."));
    assert!(add["description"].as_str().unwrap().contains("in the group of their piece of work, also for a single one."));
}
