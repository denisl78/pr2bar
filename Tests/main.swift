import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// Run with Tests/run.sh. Uses the mock server, never the real Bitbucket or GitHub.
var failures = 0, passes = 0
func expect<T: Equatable>(_ got: T, _ want: T, _ what: String, line: Int = #line) {
    if got == want { passes += 1 } else { failures += 1; print("FAIL line \(line): \(what)\n   got  \(got)\n   want \(want)") }
}
let base = CommandLine.arguments[1]
let dir = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("prt-" + UUID().uuidString)
let store = try Store(directory: dir)
let creds: [String: Credential] = ["bitbucket.org": Credential(email: "me@example.com", token: "good"),
                                   "git.corp.io": Credential(email: "", token: "dc"),
                                   "github.com": Credential(email: "", token: "gh"), "ghe.corp.io": Credential(email: "", token: "gh")]
let client = PRClient(baseOverride: base, retryDelay: 0) { creds[$0] }
let refresher = Refresher(store: store, client: client)

func set(_ routes: [String: Any]) async throws {
    var r = URLRequest(url: URL(string: base + "/set")!)
    r.httpMethod = "POST"; r.httpBody = try JSONSerialization.data(withJSONObject: routes)
    _ = try await URLSession.shared.data(for: r)
}
func pr(_ key: String) throws -> TrackedPR { try store.read().prs.first { $0.key.contains(key) }! }

// MARK: Links
let text = """
Hi! please review <https://bitbucket.org/acme/payments-api/pull-requests/12/fix-login-bug|PR 12> and
https://bitbucket.org/acme/payments-api/pull-requests/12/diff#comment-1 (same one),
https://git.corp.io/projects/OPS/repos/deploy-config/pull-requests/7/overview, also
https://git.corp.io:8443/bitbucket/users/sam/repos/scratch/pull-requests/3.
and [GitHub](https://www.github.com/Acme/web.app/pull/45/files#diff-1), https://ghe.corp.io/platform/infra/pull/6.
Not one: https://bitbucket.org/acme/payments-api/src/main/ https://github.com/a/b/pull/new/fix https://github.com/a/b/issues/3
https://patch-diff.githubusercontent.com/raw/a/b/pull/3.diff
"""
let found = PRLink.find(in: text)
expect(found.map(\.url), ["https://bitbucket.org/acme/payments-api/pull-requests/12",
                          "https://git.corp.io/projects/OPS/repos/deploy-config/pull-requests/7",
                          "https://git.corp.io:8443/bitbucket/users/sam/repos/scratch/pull-requests/3",
                          "https://github.com/Acme/web.app/pull/45", "https://ghe.corp.io/platform/infra/pull/6"], "links in text")
expect(found.map(\.service), [.bitbucket, .bitbucket, .bitbucket, .github, .github], "which service")
expect(found[3].key, "github.com/acme/web.app/pull/45", "one key however it is written")
expect(found[2].project, "~sam", "personal repo")
expect(found.map { PRLink.find(in: $0.url) == [$0] }, [true, true, true, true, true], "links survive a round trip")

// MARK: Cloud
let P = "/2.0/repositories/acme/api/pullrequests/"
func cloudPR(_ state: String = "OPEN", draft: Bool = false, tasks: Int = 0, people: [[String: Any]] = []) -> [String: Any] {
    ["title": "Fix login", "state": state, "draft": draft, "task_count": tasks, "participants": people,
     "author": ["display_name": "Dana"], "source": ["branch": ["name": "fix"]], "destination": ["branch": ["name": "main"]]]
}
func person(_ n: String, approved: Bool = false, state: String? = nil) -> [String: Any] {
    ["user": ["display_name": n], "approved": approved, "state": state as Any? ?? NSNull()]
}
func check(_ type: String, _ status: String, _ blocking: Bool, _ extra: [String: Any] = [:]) -> [String: Any] {
    ["type": type, "status": status, "blocking": blocking, "required": true].merging(extra) { $1 }
}
let clean = check("git_mergeability_check", "PASSED", false, ["reason": "clean"])
func std(_ kind: String, _ status: String, _ need: Any, _ have: Any) -> [String: Any] {
    check("standard_merge_check", status, status != "PASSED", ["check": ["kind": kind, "requirement": need, "observed": have]])
}
func builds(_ s: String...) -> [String: Any] { ["values": s.map { ["state": $0] }] }

_ = try store.edit { s in s.add(PRLink.find(in: "https://bitbucket.org/acme/api/pull-requests/1"), groupID: s.groupID(named: "Login")) }
func step(_ pr: [String: Any], _ checks: [[String: Any]]?, _ b: [String: Any] = ["values": []]) async throws -> (Snapshot, [ChangeEvent]) {
    try await set([P + "1": pr, P + "1/mergeability/checks": checks.map { ["values": $0] as [String: Any] } ?? ["_code": 403], P + "1/statuses": b])
    let out = try await refresher.run()
    return (try Tests.pr("api/pull-requests/1").snapshot!, out.events)
}
enum Tests { static func pr(_ k: String) throws -> TrackedPR { try store.read().prs.first { $0.key.hasSuffix(k) }! } }

var (s, e) = try await step(cloudPR(), [clean, std("minimum_approvals", "FAILED", 2, 0)], builds("INPROGRESS"))
expect(s.status, .blocked, "needs approvals"); expect(s.summary, "Needs 2 more approvals", "approval text")
expect(e, [], "no notification for the first check")

(s, e) = try await step(cloudPR(people: [person("Lee", approved: true)]), [clean, std("minimum_approvals", "FAILED", ["count": 2], ["count": 1])])
expect(s.summary, "Needs 1 more approval", "counts inside objects"); expect(e.map(\.title), ["Approved by Lee"], "approval event")

(s, e) = try await step(cloudPR(people: [person("Lee", approved: true)]), [clean, std("minimum_approvals", "PASSED", 1, 1),
    check("standard_merge_check", "PENDING", true, ["check": ["kind": "minimum_successful_builds"]])], builds("INPROGRESS", "SUCCESSFUL"))
expect(s.status, .running, "build running"); expect(s.summary, "1 build running", "build text"); expect(e, [], "running is quiet")

let ready = [check("pullrequest_state_check", "PASSED", false, ["state": "OPEN"]), clean, std("minimum_approvals", "PASSED", 1, 1), std("minimum_successful_builds", "PASSED", 1, 1)]
(s, e) = try await step(cloudPR(), ready, builds("SUCCESSFUL"))
expect(s.status, .ready, "ready"); expect(s.summary, "Ready to merge", "ready text"); expect(e.map(\.title), ["Ready to merge"], "ready event")
expect(e.first?.subtitle, "api #1", "event subtitle")

(s, e) = try await step(cloudPR(), [clean, std("minimum_successful_builds", "PENDING", 1, 0)], builds("INPROGRESS")); expect(e, [], "quiet")
(s, e) = try await step(cloudPR(), ready, builds("SUCCESSFUL")); expect(e, [], "ready, running, ready does not repeat")
(s, e) = try await step(cloudPR(), [clean, std("minimum_successful_builds", "FAILED", 1, 0)], builds("FAILED"))
expect(e.map(\.title), ["Build failed"], "build failed event"); expect(s.summary, "1 build failed", "build failed text")
(s, e) = try await step(cloudPR(tasks: 2, people: [person("Noa", state: "changes_requested")]),
    [clean, std("no_unresolved_tasks", "FAILED", 0, 2), std("no_changes_requested", "FAILED", 0, 1), std("maximum_commits_behind", "FAILED", 0, 3)])
expect(s.summary, "2 open tasks · Changes requested by Noa · 3 commits behind main", "several reasons")
expect(e.map(\.title), ["Changes requested by Noa"], "changes requested event")
(s, e) = try await step(cloudPR(), [check("git_mergeability_check", "FAILED", true, ["reason": "conflicts"])])
expect(s.status, .conflict, "conflict"); expect(s.summary, "Conflicts with main", "conflict text"); expect(e.map(\.title), ["Merge conflict"], "conflict event")
(s, e) = try await step(cloudPR(), nil)
expect(s.status, .unknown, "merge checks refused"); expect(e, [], "unknown is quiet")
(s, e) = try await step(cloudPR(), [check("git_mergeability_check", "UNKNOWN", true), std("minimum_approvals", "PASSED", 1, 1)])
expect(s.status, .unknown, "git unknown")
(s, e) = try await step(cloudPR(), [clean, check("current_user_permission_check", "FAILED", true)])
expect(s.status, .ready, "no merge rights"); expect(s.summary, "Ready to merge by someone with access", "no merge rights text")
(s, e) = try await step(cloudPR(), [clean], builds("FAILED")); expect(s.summary, "Ready to merge · 1 build failed", "advisory build")
(s, e) = try await step(cloudPR(draft: true), [clean]); expect(s.status, .draft, "draft")
(s, e) = try await step(cloudPR(), [clean, check("custom_pre_merge_check", "FAILED", true, ["check": ["name": "Jira linked"], "message": "No Jira key in title"])])
expect(s.summary, "No Jira key in title", "custom check")
(s, e) = try await step(cloudPR(), [check("pullrequest_state_check", "PASSED", true, ["state": "QUEUED"]), check("merge_queue_check", "PENDING", true, ["queued": true])])
expect(s.status, .running, "merge queue"); expect(s.summary, "In the merge queue", "merge queue text")

// MARK: Errors keep the last known status
try await set([P + "1": ["_code": 500]]); _ = try await refresher.run()
expect(try Tests.pr("api/pull-requests/1").error, "Bitbucket answered with error 500", "error text")
expect(try Tests.pr("api/pull-requests/1").snapshot?.title, "Fix login", "old details kept")
try await set([P + "1": ["_code": 429, "_headers": ["Retry-After": "120"]]])
_ = try await refresher.run()
expect((refresher.pausedUntil["bitbucket.org"]!.timeIntervalSinceNow / 10).rounded(), 12, "rate limit wait")
try await set([P + "1": cloudPR()]); _ = try await refresher.run()
expect(try Tests.pr("api/pull-requests/1").error, "Bitbucket's request limit was reached", "not asked again until then")
refresher.pausedUntil = [:]
try await set(["evil_auth": "none", P + "1": ["_code": 302, "_headers": ["Location": base.replacingOccurrences(of: "127.0.0.1", with: "localhost") + "/evil"]]])
_ = try await refresher.run()
let (dump, _) = try await URLSession.shared.data(from: URL(string: base + "/dump")!)
expect(JSONValue(data: dump)["evil_auth"].string, "none", "token never follows a redirect to another host")

// MARK: Merged, and finished groups
_ = try store.edit { s in s.add(PRLink.find(in: "https://bitbucket.org/acme/api/pull-requests/2"), groupID: s.group(named: "login")?.id) }
try await set([P + "2": cloudPR("MERGED")])
(s, e) = try await step(cloudPR("MERGED"), nil)
expect(s.status, .merged, "merged"); expect(e.map(\.title), ["Merged"], "merged event")
expect(e.first?.body, "Fix login\nAll 2 in Login are merged", "finished group")
(s, e) = try await step(cloudPR("OPEN"), [clean]); expect(s.status, .merged, "merged ones are not polled again")

// MARK: Data Center
let D = "/rest/api/1.0/projects/OPS/repos/argo/pull-requests/7"
let dc: [String: Any] = ["title": "Bump chart", "state": "OPEN", "author": ["user": ["displayName": "Sam"]],
    "fromRef": ["displayId": "bump", "latestCommit": "abc"], "toRef": ["displayId": "master"], "reviewers": [["user": ["displayName": "Ron"], "approved": true, "status": "APPROVED"]]]
_ = try store.edit { s in s.add(PRLink.find(in: "https://git.corp.io/projects/OPS/repos/argo/pull-requests/7"), groupID: nil) }
try await set([D: dc, D + "/merge": ["canMerge": false, "conflicted": false, "outcome": "CLEAN", "vetoes": [["summaryMessage": "Requires 2 approvals", "detailedMessage": "You still need 1 approval"]]],
               "/rest/build-status/1.0/commits/stats/abc": ["successful": 2, "failed": 0, "inProgress": 0]])
_ = try await refresher.run()
s = try pr("argo").snapshot!
expect(s.status, .blocked, "veto"); expect(s.summary, "You still need 1 approval", "veto text"); expect(s.builds.passed, 2, "DC builds")
try await set([D + "/merge": ["canMerge": true, "conflicted": false, "outcome": "CLEAN", "vetoes": []]])
expect(try await refresher.run().events.map(\.title), ["Ready to merge"], "DC ready")
try await set([D + "/merge": ["canMerge": false, "conflicted": true, "outcome": "CONFLICTED", "vetoes": []]])
expect(try await refresher.run().events.map(\.title), ["Merge conflict"], "DC conflict")

// MARK: Merging
let M = P + "50"
func merges() async throws -> [JSONValue] {
    JSONValue(data: try await URLSession.shared.data(from: URL(string: base + "/dump")!).0)["merges"].array
}
func headed(_ state: String = "OPEN", _ head: String = "aaa") -> [String: Any] {
    var p = cloudPR(state); p["source"] = ["branch": ["name": "fix"], "commit": ["hash": head]]
    p["destination"] = ["branch": ["name": "main", "default_merge_strategy": "squash"]]; return p
}
_ = try store.edit { s in s.add(PRLink.find(in: "https://bitbucket.org/acme/api/pull-requests/50"), groupID: nil) }
let K = "bitbucket.org/acme/api/pull-requests/50"
let okay: [String: Any] = ["_code": 200, "_body": ["state": "MERGED"], "_then": [M: headed("MERGED")]]
try await set([M: headed(), M + "/mergeability/checks": ["values": [clean]], "POST " + M + "/merge": okay]); _ = try await refresher.run()
expect(try Tests.pr("requests/50").snapshot?.head, "aaa", "head commit is recorded")
try await set([M: headed("OPEN", "bbb")])
expect(try await refresher.merge(key: K, head: "aaa", target: "main"), .stopped("Not merged, it was updated since you last looked. Review it, then merge again"), "new commits stop a merge")
expect(try await refresher.merge(key: K, head: "bbb", target: "release"), .stopped("Not merged, it was updated since you last looked. Review it, then merge again"), "other target stops a merge")
try await set([M + "/mergeability/checks": ["values": [clean, std("minimum_approvals", "FAILED", 1, 0)]]])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .stopped("Not merged, it changed: Needs 1 more approval"), "blocked stops a merge")
try await set([M + "/mergeability/checks": ["_code": 403]])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .stopped("Not merged, it changed: Merge checks not available"), "unknown stops a merge")
expect(try await merges().count, 0, "nothing was sent when stopped")
try await set([M + "/mergeability/checks": ["values": [clean]], "POST " + M + "/merge": ["_code": 403, "_body": ["error": ["message": "Your credentials lack one or more required privilege scopes."]]]])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .needsScope("This token can't merge. It needs write:pullrequest:bitbucket"), "missing scope")
try await set(["POST " + M + "/merge": ["_code": 409, "_body": ["error": ["message": "Refs changed"]]]])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .stopped("Bitbucket didn't merge it: Refs changed"), "refusal reason")
try await set(["POST " + M + "/merge": ["_code": 555]])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .stopped("Bitbucket didn't confirm the merge. Check the pull request before trying again"), "timeout is not called a failure")
try await set(["POST " + M + "/merge": ["_code": 307, "_headers": ["Location": base + M + "/merge"]]])
_ = try await refresher.merge(key: K, head: "bbb", target: "main")
expect(try await merges().count, 4, "one request per attempt, no retry or redirect")
try await set(["POST " + M + "/merge": ["_code": 202]])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .accepted, "merge queue")
try await set(["POST " + M + "/merge": okay])
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .merged, "merged")
expect(try await merges().last?.array.last?.string, "{\"merge_strategy\":\"squash\"}", "default strategy is used")
expect(try Tests.pr("requests/50").snapshot?.status, .merged, "merged status is saved")
expect(try await refresher.run().events.filter { $0.key == K }, [], "no notification for your own merge")
expect(try await refresher.merge(key: K, head: "bbb", target: "main"), .stopped("It was already merged"), "no second merge")
var dcReady = dc; dcReady["version"] = 9
try await set([D: dcReady, D + "/merge": ["canMerge": true, "conflicted": false, "outcome": "CLEAN", "vetoes": []], "POST " + D + "/merge": ["_code": 200, "_body": ["state": "MERGED"]]])
expect(try await refresher.merge(key: "git.corp.io/projects/ops/repos/argo/pull-requests/7", head: "abc", target: "master"), .merged, "DC merge")
expect(try await merges().last?.array.first?.string, D + "/merge?version=9", "DC sends the version")
expect(MCPServer.tools.contains { ($0["name"] as? String ?? "").hasPrefix("merge") }, false, "MCP has no merge tool")
_ = try store.edit { $0.remove([K]) }

// MARK: Credentials
_ = try store.edit { s in s.add(PRLink.find(in: "https://other.io/projects/A/repos/b/pull-requests/1"), groupID: nil) }
_ = try await refresher.run(onlyNew: true)
expect(try pr("other.io").error, "Add a token for other.io", "missing token")
expect(await client.verify(.bitbucket, host: "bitbucket.org", contextPath: "", credential: Credential(email: "me@example.com", token: "bad"))?.message(.bitbucket), "Bitbucket rejected the token", "bad token")
try await set(["/2.0/user": ["_code": 403]])
expect(await client.verify(.bitbucket, host: "bitbucket.org", contextPath: "", credential: creds["bitbucket.org"]!)?.message(.bitbucket), nil, "narrow token is accepted")

// MARK: Undo, groups, polling pace
var gone = Removed()
try store.edit { s in gone = s.removeGroup(s.group(named: "Login")!.id, keepPRs: false) }
expect(try store.read().prs.count, 2, "group removed"); try store.edit { $0.restore(gone) }
expect(try store.read().prs.filter { $0.groupID != nil }.count, 2, "group restored")
var many = AppState(); _ = many.add(PRLink.find(in: (1...20).map { "https://bitbucket.org/a/b/pull-requests/\($0)" }.joined(separator: " ")), groupID: nil)
expect(Refresher.interval(for: many), 360, "20 open pull requests slow the pace")
expect(Refresher.interval(for: AppState()), 120, "default pace")

// MARK: Taking over from PR Tracker
func home(_ names: String...) throws -> URL {
    let h = dir.appendingPathComponent(UUID().uuidString)
    for n in names {
        try FileManager.default.createDirectory(at: h.appendingPathComponent(n), withIntermediateDirectories: true)
        try Store(directory: h.appendingPathComponent(n)).edit { s in _ = s.groupID(named: n) }
    }
    return h
}
func groups(_ h: URL) throws -> [String] { try Store(directory: Store.locate(in: h)).read().groups.map(\.name) }
let oldOnly = try home("PR Tracker")
expect(try groups(oldOnly), ["PR Tracker"], "the old list is taken over")
expect(FileManager.default.fileExists(atPath: oldOnly.appendingPathComponent("PR Tracker").path), false, "the old folder is gone")
expect(try groups(oldOnly), ["PR Tracker"], "and it is still there the next time")
expect(try groups(home("PR Tracker", "pr2bar")), ["pr2bar"], "an existing new list is never replaced")
expect(Store.locate(in: dir.appendingPathComponent("none")).lastPathComponent, "pr2bar", "a new user gets the new folder")
let busy = try home("PR Tracker"), oldApp = try Store(directory: busy.appendingPathComponent("PR Tracker"))
expect(oldApp.claimRunning(), true, "old app runs")
expect(Store.locate(in: busy).lastPathComponent, "PR Tracker", "the list isn't moved while the old app runs")

// MARK: Coding agent sessions
let leaf = "3540ecf3-47c3-4876-b825-81bf5d6b3595", chat = "4721a313-bd20-426e-b9c5-24ebcb598a52"
let env = ["ORCA_PANE_KEY": "tab1:\(leaf)", "ORCA_WORKTREE_ID": "repo::/w/fix it", "CLAUDE_CODE_SESSION_ID": chat]
let inOrca = AgentSession(environment: env, directory: "/w/it's")!
expect(inOrca.orcaPane, "tab1:\(leaf)", "pane is read"); expect(inOrca.inOrca, true, "in Orca")
expect(inOrca.resumeCommand, "cd '/w/it'\\''s' && claude --resume \(chat)", "resume command is quoted")
expect(AgentSession(environment: [:], directory: "/w"), nil, "no session outside an agent")
expect(AgentSession(environment: ["CLAUDE_CODE_SESSION_ID": "x; rm"], directory: "/w"), nil, "odd ids are ignored")
expect(AgentSession(environment: ["CLAUDE_CODE_SESSION_ID": chat], directory: "/w")?.inOrca, false, "Claude Code outside Orca")
expect(AgentSession(environment: ["ORCA_AGENT_SESSION_ID": "s"], directory: "/w")?.inOrca, true, "an Orca chat")

let t3Home = dir.appendingPathComponent("t3"), machine = "0b9f7c1e-52a4-4c1d-9e0f-6f0f3c2a7d11"
let t3Env = ["T3CODE_THREAD_ID": "import:claude/x y", "T3CODE_HOME": t3Home.path, "CLAUDE_CODE_SESSION_ID": chat]
expect(AgentSession(environment: t3Env, directory: "/w")?.t3Link, nil, "no link without T3 Code's own id")
expect(AgentSession(environment: t3Env, directory: "/w")?.resumeCommand != nil, true, "but it can still be resumed")
try FileManager.default.createDirectory(at: t3Home.appendingPathComponent("userdata"), withIntermediateDirectories: true)
try (machine + "\n").write(to: t3Home.appendingPathComponent("userdata/environment-id"), atomically: true, encoding: .utf8)
let inT3 = AgentSession(environment: t3Env, directory: "/w")!
expect(inT3.t3Link, "t3code://threads/\(machine)/import%3Aclaude%2Fx%20y", "T3 Code thread link")
expect(URL(string: inT3.t3Link!)?.scheme, "t3code", "the link is valid")
expect([inT3.appName, inOrca.appName, AgentSession(environment: ["CLAUDE_CODE_SESSION_ID": chat], directory: "/w")?.appName], ["T3 Code", "Orca", nil], "app names")
let before = #"{"inOrca":true,"orcaPane":"t:l","directory":"/w"}"#
expect(try JSONDecoder().decode(AgentSession.self, from: Data(before.utf8)).appName, "Orca", "sessions saved by 1.4 still work")

var calls: [String] = []
func orca(_ lists: [[String]?], activate: Bool = true, navigated: Bool = true) -> Orca {
    calls = []
    var left = lists
    return Orca(run: { a in
        calls.append(a.filter { $0 != "--json" }.joined(separator: " "))
        switch a[1] {
        case "list":
            let now = left.count > 1 ? left.removeFirst() : left[0]
            return now.map { JSONValue(["result": ["terminals": $0.map { ["handle": "term_" + $0.prefix(4), "leafId": $0, "tabId": "other"] }]]) }
        case "switch": return JSONValue(["result": ["focus": ["navigated": navigated]]])
        default: return activate ? JSONValue(["result": [:] as [String: Any]]) : nil
        }
    }, pause: { _ in })
}
expect(orca([["aaaa", leaf]]).open(inOrca, starting: false), .opened, "finds the terminal, even in another tab")
expect(calls.last, "terminal switch --terminal term_3540", "switches to it")
expect(orca([["aaaa"], [leaf]]).open(inOrca, starting: false), .opened, "wakes a sleeping one")
expect(calls[1], "worktree activate --worktree id:repo::/w/fix it", "through its workspace")
expect(orca([["aaaa"]]).open(inOrca, starting: false), .workspaceOnly, "closed terminal")
expect(orca([[]], activate: false).open(inOrca, starting: false), .notFound, "deleted workspace")
expect(orca([nil]).open(inOrca, starting: false), .notRunning, "Orca isn't running")
expect(orca([nil, nil, [leaf]]).open(inOrca, starting: true), .opened, "waits for Orca to start")
let inChat = AgentSession(environment: ["ORCA_AGENT_SESSION_ID": "s"], directory: "/w")!
expect(orca([[leaf]]).open(inChat, starting: false), .workspaceOnly, "a chat opens its workspace")
expect(calls.last, "worktree activate --worktree path:/w", "by folder")

func ask(_ s: AgentSession?, _ tool: String, _ link: String) -> String {
    let body: [String: Any] = ["id": 1, "method": "tools/call", "params": ["name": tool, "arguments": ["links": [link]]]]
    return String(data: MCPServer(store: store, session: s).handle(try! JSONSerialization.data(withJSONObject: body))!, encoding: .utf8)!
}
let L = "https://bitbucket.org/acme/api/pull-requests/"
_ = ask(inOrca, "add_prs", L + "70"); expect(try Tests.pr("requests/70").session, inOrca, "a new one remembers its session")
_ = ask(inChat, "add_prs", L + "70"); expect(try Tests.pr("requests/70").session, inOrca, "adding again from elsewhere doesn't take it over")
_ = ask(inChat, "link_session", L + "70"); expect(try Tests.pr("requests/70").session, inChat, "linking does")
expect(ask(nil, "link_session", L + "70").contains("isError"), true, "no session to link")
let script = dir.appendingPathComponent("orca")
try "#!/bin/sh\n[ \"$1\" = bad ] && exit 1\n[ \"$1\" = slow ] && exec sleep 20\necho '{\"ok\":true,\"result\":{\"n\":2}}'\n".write(to: script, atomically: true, encoding: .utf8)
try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
let real = Orca.command(at: script.path, timeout: 1)
expect(real(["ok"])?["result"]["n"].int, 2, "runs a real command"); expect(real(["bad"])?.exists, nil, "a failure is nil"); expect(real(["slow"])?.exists, nil, "a stuck command is stopped")

// MARK: Editing other tools' settings
func json(_ text: String, _ change: (inout JSONText) throws -> Void) -> String {
    do { var j = try JSONText(text); try change(&j); _ = try JSONText(j.text); return j.text } catch { return "ERROR" }
}
let commented = """
{
    // my servers
    "servers": {
        "a": { "command": "x" }, /* old */
    },
    "z": [1, -2.5e3, true, null],
}

"""
expect(json(commented) { try $0.set(["servers", "b"], to: "2") }, commented.replacingOccurrences(of: "{ \"command\": \"x\" },", with: "{ \"command\": \"x\" },\n        \"b\": 2,"), "comments and commas survive")
expect(json(commented) { try $0.set(["servers", "b"], to: "2"); try $0.remove(["servers", "b"]) }, commented, "removing puts it back")
expect(json("") { try $0.set(["m", "p"], to: "{}") }, "{\n  \"m\": {\"p\": {}}\n}\n", "an empty file")
expect(json("{\"a\":1}") { try $0.set(["b"], to: "2") }, "{\"a\":1, \"b\": 2}", "a one-line file stays on one line")
expect(json("{\n  \"m\": {}\n}") { try $0.set(["m", "p"], to: "1") }, "{\n  \"m\": {\n    \"p\": 1\n  }\n}", "an empty object")
expect(json("{\"m\": {\"p\": {\"command\": \"old\", \"env\": {\"A\": \"}\"}}}}") { try $0.set(["m", "p", "command"], to: "\"new\"") },
       "{\"m\": {\"p\": {\"command\": \"new\", \"env\": {\"A\": \"}\"}}}}", "other values are kept")
expect(json("{\"l\": [\"x\"]}") { try $0.add(["x", "y"], to: ["l"]) }, "{\"l\": [\"x\", \"y\"]}", "only what is missing is added")
expect(json("{\"l\": [\"x\", \"y\", \"z\"]}") { try $0.remove(["x", "z"], from: ["l"]) }, "{\"l\": [\"y\"]}", "and only that is removed")
expect(json("{\"a\": \"q\\\"}\", \"b\": 1}") { try $0.remove(["b"]) }, "{\"a\": \"q\\\"}\"}", "quotes inside text")
for bad in ["{\"a\": }", "{\"a\": 1", "[1]", "{} x", "{\"a\" 1}", "{\"a\": 1 \"b\": 2}", "{\"a\": \"x\n\"}"] { expect(json(bad) { _ in }, "ERROR", "refuses \(bad)") }
expect(json("{\"m\": []}") { try $0.set(["m", "p"], to: "1") }, "ERROR", "a list where an object belongs")

let toml = "model = \"x\"\n\n[mcp_servers.other]\ncommand = \"npx\"\n\n[projects.\"/a\"]\ntrust_level = \"trusted\"\n"
var codexText = try CodexText(toml, server: "pr2bar")
codexText.setServer(command: "/A pp/pr2bar", extra: ["args = [\"--mcp\"]"])
expect(codexText.text, toml + "\n[mcp_servers.pr2bar]\ncommand = \"/A pp/pr2bar\"\nargs = [\"--mcp\"]\n", "a Codex table is added at the end")
expect(codexText.hasServer(command: "/A pp/pr2bar"), true, "and found"); expect(codexText.hasServer(command: "/other"), false, "with its own path")
codexText.removeServer(); expect(codexText.text, toml, "and removed without a trace")
var codexOld = try CodexText("[mcp_servers.\"pr2bar\"]\nargs = [\"--mcp\"]\ncommand = '/old'\n[mcp_servers.pr2bar.env]\nA = \"b\"\n[x]\ny = 1\n", server: "pr2bar")
codexOld.setServer(command: "/new", extra: [])
expect(codexOld.text, "[mcp_servers.\"pr2bar\"]\nargs = [\"--mcp\"]\ncommand = \"/new\"\n[mcp_servers.pr2bar.env]\nA = \"b\"\n[x]\ny = 1\n", "an existing table keeps its extras")
codexOld.removeServer(); expect(codexOld.text, "[x]\ny = 1\n", "its sub-tables go with it")
expect((try? CodexText("mcp_servers = { a = {} }", server: "pr2bar")) == nil, true, "inline servers are refused")

// MARK: Setting up agents
let person = dir.appendingPathComponent("home with space").path
func file(_ p: String, _ text: String) throws {
    let u = URL(fileURLWithPath: person + "/" + p)
    try FileManager.default.createDirectory(at: u.deletingLastPathComponent(), withIntermediateDirectories: true)
    try text.write(to: u, atomically: true, encoding: .utf8)
}
func text(_ p: String) -> String { (try? String(contentsOfFile: person + "/" + p, encoding: .utf8)) ?? "none" }
var claudeCalls: [[String]] = [], claudeWorks = true
let setup = AgentSetup(home: person, binary: "/Apps/pr2bar.app/pr2bar", instructions: "## pr2bar\nUse it.\n") { a in
    claudeCalls.append(a)
    guard claudeWorks else { return false }
    try? file(".claude.json", a[1] == "add" ? "{\"mcpServers\": {\"pr2bar\": {\"command\": \"\(a[6])\"}}}" : "{\"mcpServers\": {}}")
    return true
}
expect(setup.status().map(\.id), [], "no agents, nothing to show")
try file(".claude/settings.json", "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  },\n  \"model\": \"opus\"\n}\n")
try file(".codex/config.toml", toml); try file("dotfiles/AGENTS.md", "# Mine\n")
try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: person + "/.codex/config.toml")
try FileManager.default.createSymbolicLink(atPath: person + "/.codex/AGENTS.md", withDestinationPath: person + "/dotfiles/AGENTS.md")
try file(".copilot/config.json", "{}"); try file(".cursor/mcp.json", commented)
expect(setup.status().map(\.id), ["claude", "codex", "copilot", "cursor"], "finds the agents that are here")
expect(setup.status()[0].todo, ["MCP server", "instructions", "permissions"], "says what it would add")
expect(setup.status()[0].files, ["~/.claude.json", "~/.claude/CLAUDE.md", "~/.claude/settings.json"], "and where")
let untouched = [".claude/settings.json", ".codex/config.toml", ".cursor/mcp.json", "dotfiles/AGENTS.md"].map(text)
for a in setup.status() { try setup.setUp(a.id) }
expect(setup.status().map(\.todo), [[], [], [], []], "all are set up")
expect(claudeCalls, [["mcp", "add", "--scope", "user", "pr2bar", "--", "/Apps/pr2bar.app/pr2bar", "--mcp"]], "through the claude command")
expect(text(".claude/settings.json").contains("\"Bash(ls)\",\n      \"mcp__pr2bar__list_prs\",\n"), true, "permissions join the list")
expect(text(".claude/settings.json").contains("clear_merged"), false, "bulk tools are not allowed")
expect(text("dotfiles/AGENTS.md"), "# Mine\n\n<!-- pr2bar:start -->\n## pr2bar\nUse it.\n<!-- pr2bar:end -->\n", "the linked file is changed, not the link")
expect((try? FileManager.default.destinationOfSymbolicLink(atPath: person + "/.codex/AGENTS.md")) != nil, true, "the link stays")
expect((try FileManager.default.attributesOfItem(atPath: person + "/.codex/config.toml")[.posixPermissions] as? NSNumber)?.intValue, 0o600, "file permissions stay")
expect(text(".codex/config.toml.pr2bar-backup"), toml, "there is a backup")
expect(JSONValue(data: Data(text(".copilot/mcp-config.json").utf8))["mcpServers"]["pr2bar"]["tools"].array.count, 1, "a new file is valid")
let once = [".claude/settings.json", ".codex/config.toml", ".cursor/mcp.json", ".copilot/mcp-config.json"].map(text)
for a in setup.status() { try setup.setUp(a.id) }
expect([".claude/settings.json", ".codex/config.toml", ".cursor/mcp.json", ".copilot/mcp-config.json"].map(text), once, "doing it twice changes nothing")
expect(claudeCalls.count, 1, "not even through claude")
var moved = setup; moved.binary = "/New/pr2bar"; moved.instructions = "## pr2bar\nBetter.\n"
expect(moved.status()[0].todo, ["MCP server", "instructions"], "a moved app and new instructions need an update")
try moved.setUp("claude"); expect(claudeCalls.suffix(2).map { $0[1] }, ["remove", "add"], "the old entry is replaced")
expect(text(".claude/CLAUDE.md"), "<!-- pr2bar:start -->\n## pr2bar\nBetter.\n<!-- pr2bar:end -->\n", "the block is replaced")
for a in setup.status() { try setup.remove(a.id) }
expect([".claude/settings.json", ".codex/config.toml", ".cursor/mcp.json", "dotfiles/AGENTS.md"].map(text), untouched, "removing restores every file")
try file(".claude/CLAUDE.md", "## pr2bar\nMy own words.\n"); try setup.setUp("claude")
expect(text(".claude/CLAUDE.md"), "## pr2bar\nMy own words.\n", "your own instructions are left alone")
try setup.remove("claude"); claudeWorks = false
expect((try? setup.setUp("claude")) == nil, true, "a failing claude command is reported")
expect(text(".claude/settings.json"), untouched[0], "and then nothing else changes")
try file(".cursor/mcp.json", "{ broken")
expect(setup.status().last?.problem, "~/.cursor/mcp.json has something pr2bar can't edit safely, so nothing was changed.", "a broken file is named")
expect((try? setup.setUp("cursor")) == nil, true, "and refused"); expect(text(".cursor/mcp.json"), "{ broken", "and untouched")
let docs = try String(contentsOfFile: "docs/claude-code-instructions.md", encoding: .utf8), shipped = try String(contentsOfFile: "Resources/agent-instructions.md", encoding: .utf8)
expect(docs.contains(shipped), true, "the page shows the same instructions as the app uses")
try file(".local/bin/claude", "#!/bin/sh\n[ \"$2\" = ok ]\n"); try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: person + "/.local/bin/claude")
expect(AgentSetup.claudeRunner(home: person)(["mcp", "ok"]), true, "runs the real command"); expect(AgentSetup.claudeRunner(home: person)(["mcp", "no"]), false, "and sees it fail")

// MARK: Updates
expect(["1.6.0", "1.6.1", "1.10.0", "2.0.0", "1.5.9"].map { Release(tag: "v" + $0)!.isNewer(than: "1.6.0") }, [false, true, true, true, false], "version order")
expect(["1.6.0", "v1.6", "v1.6.0; rm", "v1.6.0\n", "latest"].map { Release(tag: $0) == nil }, [true, true, true, true, true], "odd tags are refused")

// MARK: GitHub
try store.edit { $0 = AppState() }
let G = "GQL acme/web/7", GK = "github.com/acme/web/pull/7"
func run(_ name: String, _ result: String?, required: Bool = false, at: String = "2026-01-01T10:00:00Z", flow: String = "CI") -> [String: Any] {
    ["__typename": "CheckRun", "name": name, "status": result == nil ? "IN_PROGRESS" : "COMPLETED", "conclusion": result as Any? ?? NSNull(), "startedAt": at,
     "isRequired": required, "checkSuite": ["workflowRun": ["event": "pull_request", "workflow": ["name": flow]]]]
}
func said(_ name: String, _ state: String, required: Bool = false) -> [String: Any] {
    ["__typename": "StatusContext", "context": name, "contextState": state, "createdAt": "2026-01-01T10:00:00Z", "isRequired": required]
}
func review(_ who: String, _ state: String) -> [String: Any] { ["state": state, "author": ["login": who.lowercased(), "name": who]] }
/// What GitHub answers for one pull request. `pr` and `repo` replace single fields.
func hub(_ verdict: String, _ pr: [String: Any] = [:], runs: [Any] = [], next: String? = nil, rule: [String: Any]? = nil, repo: [String: Any] = [:], errors: [[String: Any]] = []) -> [String: Any] {
    let rollup: Any = runs.isEmpty ? NSNull() : ["contexts": ["pageInfo": ["hasNextPage": next != nil, "endCursor": next as Any? ?? NSNull()], "nodes": runs] as [String: Any]]
    let base: [String: Any] = ["id": "PR_7", "title": "Add search", "state": "OPEN", "isDraft": false, "mergeable": "MERGEABLE", "mergeStateStatus": verdict, "reviewDecision": NSNull(),
        "isInMergeQueue": false, "isMergeQueueEnabled": false, "headRefName": "search", "baseRefName": "main", "headRefOid": "aaa", "author": ["login": "dana", "name": NSNull()],
        "latestOpinionatedReviews": ["nodes": []], "reviewThreads": ["nodes": []], "baseRef": ["refUpdateRule": rule as Any? ?? NSNull()], "statusCheckRollup": rollup]
    let whole: [String: Any] = ["nameWithOwner": "acme/web", "viewerPermission": "WRITE", "viewerDefaultMergeMethod": "SQUASH", "mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": false]
    var out: [String: Any] = ["data": ["repository": whole.merging(repo) { $1 }.merging(["pullRequest": base.merging(pr) { $1 }]) { $1 }]]
    if !errors.isEmpty { out["errors"] = errors }
    return out
}
func look(_ answer: Any) async throws -> (Snapshot, [ChangeEvent]) {
    try await set([G: answer])
    let out = try await refresher.run()
    expect(try Tests.pr("web/pull/7").error, nil, "no error")
    return (try Tests.pr("web/pull/7").snapshot!, out.events)
}
_ = try store.edit { s in s.add(PRLink.find(in: "https://github.com/acme/web/pull/7"), groupID: nil) }
let unresolved = ["reviewThreads": ["nodes": [["isResolved": false], ["isResolved": true], ["isResolved": false]]]]

(s, e) = try await look(hub("BLOCKED", ["reviewDecision": "REVIEW_REQUIRED", "latestOpinionatedReviews": ["nodes": [review("Lee", "APPROVED")]]],
                            runs: [run("test", nil, required: true), run("lint", "SUCCESS")], rule: ["requiredApprovingReviewCount": 2]))
expect(s.status, .blocked, "GitHub review needed"); expect(s.summary, "Needs 1 more approval", "how many"); expect(s.title, "Add search", "title"); expect(s.author, "dana", "login without a name")
expect(s.checks.map(\.label), ["Conflicts", "Approvals", "Required checks", "Other checks"], "GitHub check list"); expect(s.checks[2].detail, "test is running", "running check by name"); expect(e, [], "first look is quiet")
(s, e) = try await look(hub("BLOCKED", runs: [run("test", nil, required: true)])); expect(s.status, .running, "only waiting for a check"); expect(e, [], "quiet while running")
(s, e) = try await look(hub("BLOCKED", runs: [run("test", "SUCCESS")], rule: ["requiredStatusCheckContexts": ["test", "deploy"]])); expect(s.summary, "Waiting for deploy", "a required check that hasn't reported")
(s, e) = try await look(hub("CLEAN", ["reviewDecision": "APPROVED", "latestOpinionatedReviews": ["nodes": [review("Lee", "APPROVED")]]], runs: [run("test", "SUCCESS", required: true), run("docs", "SKIPPED"), said("cov", "SUCCESS")]))
expect(s.status, .ready, "GitHub ready"); expect(s.summary, "Ready to merge", "ready text"); expect(e.map(\.title), ["Ready to merge"], "ready event"); expect(e.first?.subtitle, "web #7", "names the repo")
expect(s.builds, Builds(passed: 2, failed: 0, running: 0), "skipped checks don't count"); expect(s.head, "aaa", "head"); expect(s.mergeMethod, "squash", "merge method")
(s, e) = try await look(hub("BLOCKED", runs: [run("test", "FAILURE", required: true), run("lint", "SUCCESS")])); expect(s.summary, "test failed", "failing check by name"); expect(e.map(\.title), ["Checks failed"], "failed event")
(s, e) = try await look(hub("CLEAN", runs: [run("test", "SUCCESS", at: "2026-01-02T10:00:00Z"), run("test", "CANCELLED"), run("test", "SUCCESS", flow: "Nightly")])); expect(s.builds, Builds(passed: 2, failed: 0, running: 0), "only the newest run of each check")
(s, e) = try await look(hub("UNSTABLE", runs: [run("lint", "FAILURE")])); expect(s.status, .ready, "optional checks don't block"); expect(s.summary, "Ready to merge · lint failed", "but are mentioned")
(s, e) = try await look(hub("UNSTABLE", runs: [run("lint", nil), run("e2e", nil)])); expect(s.summary, "Ready to merge · 2 checks running", "optional checks running")
(s, e) = try await look(hub("HAS_HOOKS")); expect(s.status, .ready, "ready with server hooks")
(s, e) = try await look(hub("BLOCKED", ["reviewDecision": "CHANGES_REQUESTED", "latestOpinionatedReviews": ["nodes": [review("Noa", "CHANGES_REQUESTED")]]])); expect(s.summary, "Changes requested by Noa", "changes requested")
(s, e) = try await look(hub("BLOCKED", unresolved)); expect(s.summary, "2 unresolved conversations", "conversations explain it")
(s, e) = try await look(hub("CLEAN", unresolved)); expect(s.summary, "Ready to merge · 2 unresolved conversations", "or are only mentioned")
(s, e) = try await look(hub("BLOCKED")); expect(s.summary, "Blocked by the repository's rules", "no reason given")
(s, e) = try await look(hub("BEHIND")); expect(s.summary, "Behind main", "out of date"); expect(s.status, .blocked, "and blocked")
(s, e) = try await look(hub("DIRTY", ["mergeable": "CONFLICTING"])); expect(s.status, .conflict, "GitHub conflict"); expect(s.summary, "Conflicts with main", "conflict text"); expect(e.map(\.title), ["Merge conflict"], "conflict event")
(s, e) = try await look(hub("BLOCKED", ["isDraft": true, "reviewDecision": "REVIEW_REQUIRED"])); expect(s.status, .draft, "GitHub draft")
(s, e) = try await look(hub("CLEAN", ["isInMergeQueue": true, "isMergeQueueEnabled": true])); expect(s.summary, "In the merge queue", "GitHub queue"); expect(s.mergeMethod, "queue", "queue method")
(s, e) = try await look(hub("CLEAN", repo: ["viewerPermission": "READ"])); expect(s.summary, "Ready to merge by someone with access", "no write access")
(s, e) = try await look([hub("UNKNOWN", ["mergeable": "UNKNOWN"]), hub("CLEAN")]); expect(s.status, .ready, "asks again when GitHub is still working it out")
(s, e) = try await look(hub("UNKNOWN", ["mergeable": "UNKNOWN"])); expect(s.status, .unknown, "still unknown"); expect(e, [], "unknown is quiet")
// A token that can't read checks: GitHub leaves them out and says so.
let hiddenRuns: [String: Any] = ["type": "FORBIDDEN", "message": "Resource not accessible by personal access token", "path": ["repository", "pullRequest", "statusCheckRollup", "contexts", "nodes", 0]]
(s, e) = try await look(hub("BLOCKED", runs: [NSNull(), said("cov", "SUCCESS")], errors: [hiddenRuns])); expect(s.summary, "Blocked by a rule or a check this token can't read", "hidden checks"); expect(s.checks.contains { $0.detail == "This token can't read all check results" }, true, "says so")
(s, e) = try await look(hub("CLEAN", errors: [hiddenRuns])); expect(s.summary, "Ready to merge", "hidden checks don't matter when it is ready")
try await set([G + " c1": hub("CLEAN", runs: [run("last", "FAILURE", required: true)])])
(s, e) = try await look(hub("BLOCKED", runs: [run("first", "SUCCESS")], next: "c1")); expect(s.summary, "last failed", "more than one page of checks")
expect(["merge": ("MERGE", false), "squash": ("REBASE", true)].map { want, given in
    StatusMapper.githubMergeMethod(JSONValue(["viewerDefaultMergeMethod": given.0, "mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": false,
        "pullRequest": ["baseRef": ["refUpdateRule": ["requiresLinearHistory": given.1]]]])) == want }, [true, true], "only allowed methods")
// Closed, and opened again
(s, e) = try await look(hub("BLOCKED", ["state": "CLOSED"])); expect(s.summary, "Closed", "closed"); expect(e.map(\.title), ["Closed"], "closed event")
(s, e) = try await look(hub("CLEAN")); expect(e.map(\.title), ["Ready to merge"], "opened again")

// Problems
func trouble(_ answer: [String: Any]) async throws -> String? { try await set([G: answer]); _ = try await refresher.run(); return try Tests.pr("web/pull/7").error }
let none: [String: Any] = ["repository": NSNull()]
expect(try await trouble(["data": none, "errors": [["type": "NOT_FOUND", "message": "x"]]]), "Not found, or the token can't see it", "GitHub not found")
expect(try await trouble(["data": none, "errors": [["type": "FORBIDDEN", "message": "Resource protected by organization SAML enforcement.", "extensions": ["saml_failure": true]]]]), "Authorize the token for this organization in GitHub's token settings (Configure SSO)", "single sign-on")
expect(try await trouble(["_code": 401]), "GitHub rejected the token", "GitHub bad token"); expect(try await trouble(["_code": 502]), "GitHub answered with error 502", "GitHub down")
expect(try await trouble(["_code": 403]), "The token has no access to this pull request", "GitHub refusal")
try await set([G: ["_code": 403, "_headers": ["X-RateLimit-Remaining": "0", "X-RateLimit-Reset": String(Int(Date().timeIntervalSince1970) + 900)]]]); _ = try await refresher.run()
expect((refresher.pausedUntil["github.com"]!.timeIntervalSinceNow / 100).rounded(), 9, "waits until GitHub's limit starts again")
_ = try store.edit { s in s.add(PRLink.find(in: "https://bitbucket.org/acme/api/pull-requests/1"), groupID: nil) }
try await set([P + "1": cloudPR(), P + "1/mergeability/checks": ["values": [clean]]]); _ = try await refresher.run()
expect(try Tests.pr("api/pull-requests/1").snapshot?.status, .ready, "Bitbucket carries on meanwhile"); expect(try Tests.pr("web/pull/7").error, "GitHub's request limit was reached", "and GitHub waits")
refresher.pausedUntil = [:]
var hundred = AppState(); _ = hundred.add((1...100).flatMap { PRLink.find(in: "https://github.com/a/b/pull/\($0)") }, groupID: nil)
expect(Refresher.interval(for: hundred), 360, "long GitHub lists are checked less often")
expect(await client.verify(.github, host: "github.com", contextPath: "", credential: Credential(email: "", token: "bad"))?.message(.github), "GitHub rejected the token", "GitHub bad token")
let me: [String: Any] = ["data": ["viewer": ["login": "sam"]]]
var verdicts: [String?] = []
for scopes in ["repo, read:org", "gist", "", nil] {
    try await set(["GQL viewer": me.merging(scopes.map { ["_headers": ["X-OAuth-Scopes": $0]] } ?? [:]) { $1 }])
    verdicts.append(await client.verify(.github, host: "github.com", contextPath: "", credential: creds["github.com"]!)?.message(.github))
}
expect(verdicts, [nil, "This token is missing the repo scope", "This token is missing the repo scope", nil], "scopes")

// Merging on GitHub
let PUT = "POST /repos/acme/web/pulls/7/merge", sentBefore = try await merges().count
func tryMerge(_ head: String = "aaa") async throws -> Refresher.MergeOutcome { try await refresher.merge(key: GK, head: head, target: "main") }
try await set([G: hub("CLEAN", ["headRefOid": "bbb"])]); _ = try await refresher.run()
expect(try await tryMerge(), .stopped("Not merged, it was updated since you last looked. Review it, then merge again"), "GitHub: new commits stop a merge")
try await set([G: hub("BLOCKED", ["reviewDecision": "REVIEW_REQUIRED"])]); expect(try await tryMerge(), .stopped("Not merged, it changed: Needs an approval"), "GitHub: blocked stops a merge")
expect(try await merges().count, sentBefore, "GitHub: nothing was sent when stopped")
try await set([G: hub("CLEAN"), PUT: ["_code": 405, "_body": ["message": "Squash merges are not allowed on this repository."]]]); expect(try await tryMerge(), .stopped("GitHub didn't merge it: Squash merges are not allowed on this repository."), "GitHub: refusal reason")
try await set([PUT: ["_code": 403, "_body": ["message": "Resource not accessible by personal access token"]]]); expect(try await tryMerge(), .needsScope("This token can't merge. It needs the repo scope"), "GitHub: missing scope")
try await set([PUT: ["_code": 502]]); expect(try await tryMerge(), .stopped("GitHub didn't confirm the merge. Check the pull request before trying again"), "GitHub: timeout is not called a failure")
try await set([PUT: ["_code": 200, "_body": ["merged": true], "_then": [G: hub("UNKNOWN", ["state": "MERGED"])]]]); expect(try await tryMerge(), .merged, "GitHub: merged")
let put = try await merges(); expect(put.count, sentBefore + 4, "GitHub: one request per attempt")
let putBody = JSONValue(data: Data((put.last!.array[1].string ?? "").utf8)); expect([putBody["sha"].string, putBody["merge_method"].string], ["aaa", "squash"], "GitHub: only the confirmed commit, with the shown method")
try store.edit { $0.prs[0].snapshot = nil; $0.prs[0].baseline = nil }
try await set([G: hub("CLEAN", ["isMergeQueueEnabled": true]), "GQL enqueue": ["data": ["enqueuePullRequest": ["mergeQueueEntry": ["position": 1]]], "_then": 0]])
expect(try await tryMerge(), .accepted, "GitHub: joins the merge queue"); expect(try await merges().last!.array[0].string, "GQL enqueue", "through the queue, not a direct merge")
try await set(["GQL enqueue": ["data": NSNull(), "errors": [["type": "UNPROCESSABLE", "message": "Pull request is already in the queue"]]]]); expect(try await tryMerge(), .stopped("GitHub didn't merge it: Pull request is already in the queue"), "GitHub: queue refusal")

// MARK: Finding pull requests
try store.edit { $0 = AppState() }
let W = "/2.0/workspaces/acme/pullrequests/%7Bme%7D"
func listed(_ repo: String, _ n: Int, _ title: String, by: String = "Dana", created: String = "2026-01-02T10:00:00.123456+00:00", _ more: [String: Any] = [:]) -> [String: Any] {
    ["title": title, "created_on": created, "author": ["display_name": by, "uuid": by == "Me" ? "{me}" : "{x}"], "links": ["html": ["href": "https://bitbucket.org/acme/\(repo)/pull-requests/\(n)"]]].merging(more) { $1 }
}
func part(_ state: Any = NSNull(), approved: Bool = false) -> [String: Any] { ["participants": [["user": ["uuid": "{other}"], "approved": true], ["user": ["uuid": "{me}"], "approved": approved, "state": state]]] }
let look2 = Search(workspaces: ["acme"], repos: ["acme/api", "acme/secret", "acme/web"])
try await set(["/2.0/user": ["uuid": "{me}"], W: ["values": [listed("api", 1, "One", by: "Me"), listed("new", 2, "Two", by: "Me", ["draft": true])]],
    "/2.0/repositories/acme/api/pullrequests": ["values": [listed("api", 11, "Look at this", part()), listed("api", 12, "Approved by me", part(approved: true)), listed("api", 13, "Sent back", part("changes_requested")), listed("api", 14, "Draft", ["draft": true]), listed("api", 15, "Mine", by: "Me")]],
    "/2.0/repositories/acme/secret/pullrequests": ["_code": 403], "/2.0/repositories/acme/web/pullrequests": ["values": [Any]()]])
var hits = try await client.discover(.bitbucket, host: "bitbucket.org", search: look2)
expect(hits.mine.map(\.title), ["One", "Two"], "my Bitbucket pull requests"); expect(hits.mine.map(\.draft), [false, true], "drafts are marked"); expect(hits.mine[0].since, Date(timeIntervalSince1970: 1767348000), "Bitbucket date")
expect(hits.reviews.map(\.title), ["Look at this", "Sent back"], "Bitbucket reviews: not approved, draft or my own"); expect(hits.reviews.map(\.changesAsked), [false, true], "whose turn it is")
let asked2 = JSONValue(data: try await URLSession.shared.data(from: URL(string: base + "/dump")!).0)
expect(asked2["query /2.0/repositories/acme/api/pullrequests"].string?.removingPercentEncoding, "q=state=\"OPEN\" AND reviewers.uuid=\"{me}\"&fields=+values.participants&pagelen=50&page=1", "only open ones that ask for me")
expect(asked2["query " + W].string, "state=OPEN&pagelen=50&page=1", "only my open ones")
try await set(["/2.0/user": ["_code": 403]])
do { _ = try await client.discover(.bitbucket, host: "bitbucket.org", search: look2); expect(true, false, "missing scope is an error") }
catch let e as ServiceError { expect(e.message(.bitbucket), "To find your pull requests, the token also needs read:user:bitbucket", "missing scope is named") }
let DD = "/rest/api/1.0/dashboard/pull-requests?state=OPEN&limit=100&role="
func dcPR(_ n: Int, _ title: String) -> [String: Any] { ["title": title, "createdDate": 1767348000000, "author": ["user": ["displayName": "Dana"]], "links": ["self": [["href": "https://git.corp.io/projects/OPS/repos/deploy/pull-requests/\(n)"]]]] }
try await set([DD + "AUTHOR": ["values": [dcPR(1, "Mine")]], DD + "REVIEWER&participantStatus=UNAPPROVED": ["values": [dcPR(2, "Look")]], DD + "REVIEWER&participantStatus=NEEDS_WORK": ["values": [dcPR(3, "Back")]]])
hits = try await client.discover(.bitbucket, host: "git.corp.io", search: Search())
expect(hits.mine.map(\.key), ["git.corp.io/projects/ops/repos/deploy/pull-requests/1"], "Data Center: mine"); expect(hits.reviews.map(\.changesAsked), [false, true], "Data Center: reviews"); expect(hits.mine[0].since, Date(timeIntervalSince1970: 1767348000), "Data Center date")

func node(_ n: Int, _ title: String, latest: String? = nil, asked: String? = nil, host: String = "github.com") -> [String: Any] {
    ["url": "https://\(host)/acme/web/pull/\(n)", "title": title, "isDraft": false, "createdAt": "2026-01-01T10:00:00Z", "author": ["login": "dana", "name": "Dana"],
     "viewerLatestReview": latest.map { ["state": $0] as Any } ?? NSNull(), "timelineItems": ["nodes": asked.map { [["createdAt": $0]] } ?? []]]
}
func found(_ mine: [[String: Any]], _ asked: [[String: Any]] = [], _ reviewed: [[String: Any]] = []) -> [String: Any] { ["data": ["mine": ["nodes": mine], "asked": ["nodes": asked], "reviewed": ["nodes": reviewed]]] }
try await set(["GQL search": found([node(1, "Mine"), node(9, "Elsewhere", host: "evil.example")], [node(2, "Look", asked: "2026-01-03T10:00:00Z"), node(3, "Asked again", latest: "CHANGES_REQUESTED")],
                                   [node(3, "Asked again", latest: "CHANGES_REQUESTED"), node(4, "Back", latest: "CHANGES_REQUESTED"), node(5, "Somebody else did", latest: "APPROVED")])])
hits = try await client.discover(.github, host: "github.com", search: Search())
expect(hits.mine.map(\.title), ["Mine"], "GitHub: mine, and only links to the server that was asked"); expect(hits.reviews.map(\.title), ["Look", "Asked again", "Back"], "GitHub: reviews"); expect(hits.reviews.map(\.changesAsked), [false, false, true], "GitHub: whose turn it is")
expect(hits.reviews[0].since, Date(timeIntervalSince1970: 1767434400), "GitHub: waits since it was asked")
let searched = JSONValue(data: try await URLSession.shared.data(from: URL(string: base + "/dump")!).0)["searched"]
expect(searched["asked"].string, "is:pr is:open archived:false draft:false review-requested:@me", "GitHub search"); expect(searched["mine"].string, "is:pr is:open archived:false author:@me", "GitHub search for mine")

// What is kept between looks
let finds = Discovery(directory: dir), github = ["github.com": Service.github]
func f(_ n: Int, changes: Bool = false) -> FoundPR { FoundPR(link: "https://github.com/acme/web/pull/\(n)", host: "github.com", title: "T\(n)", author: "Dana", since: Date(timeIntervalSince1970: Double(n)), changesAsked: changes)! }
func take(_ mine: [FoundPR], _ reviews: [FoundPR] = [], tracked: [FoundPR] = []) -> [Int] {
    finds.take(["github.com": .success(Findings(mine: mine, reviews: reviews))], services: github, tracked: Set(tracked.map(\.key)), reviewsOn: true).map(\.number)
}
finds.remember([f(1).key])
expect(take([f(1), f(2), f(3)], [f(7)], tracked: [f(1)]), [], "the first look never notifies"); expect(finds.new.map(\.number), [3, 2], "new ones, newest first")
finds.ignore([f(2).key]); expect(finds.new.map(\.number), [3], "ignored")
expect(take([f(1), f(2), f(3)], [f(7), f(8)]), [8], "a new request notifies once"); expect(finds.new.map(\.number), [3], "one that was taken out of the list isn't offered again")
expect(take([f(1), f(2), f(3)], [f(7), f(8)]), [], "not twice")
finds.hide([f(7).key]); expect(finds.waiting.map(\.number), [8], "hidden")
expect(take([f(3)], [f(7, changes: true), f(8, changes: true)]), [], "my answer is quiet"); expect(finds.waiting.count, 0, "it's the author's turn"); expect(finds.reviews.map(\.number), [8], "and shown as such")
expect(take([f(3)], [f(8)]), [8], "asked again after changes"); expect(finds.saved.hidden, [], "forgets hidden ones that are done"); expect(finds.saved.known, [], "and closed ones")
expect(finds.take(["github.com": .failure(.offline)], services: github, tracked: [], reviewsOn: true), [], "offline"); expect(finds.waiting.map(\.number), [8], "keeps what it knew"); expect(finds.problems.map(\.text), ["Can't reach GitHub"], "and says so")
expect(Discovery(directory: dir).waiting.map(\.number), [8], "survives a restart")
_ = finds.take([:], services: [:], tracked: [], reviewsOn: true); expect(finds.saved.reviews.count + finds.saved.mine.count, 0, "nothing left without an account")
expect(Discovery.events(for: [f(8)]), [ChangeEvent(key: "github.com/acme/web/pull/8", url: "https://github.com/acme/web/pull/8", title: "Review requested", subtitle: "web #8", body: "T8\nBy Dana")], "review event")
expect(Discovery.events(for: (1...5).map { f($0) }).map(\.title), ["5 pull requests need your review"], "many at once are one notification")
expect(["https://bitbucket.org/Acme/Gateway/src/main/", "acme/gateway", "https://bitbucket.org/acme/gateway.git", "bitbucket.org/acme", "https://github.com/a/b", "hello"].map { Discovery.repo(in: $0) }, ["acme/gateway", "acme/gateway", "acme/gateway", nil, nil, nil], "repository links")
finds.addRepo("other/tools"); var some = AppState(); _ = some.add(PRLink.find(in: "https://bitbucket.org/Acme/api/pull-requests/1 https://bitbucket.org/Acme/api/pull-requests/2 https://github.com/a/b/pull/1"), groupID: nil)
let plan = finds.search(for: some, host: "bitbucket.org", mine: true, reviews: true); expect(plan.repos, ["acme/api", "other/tools"], "which repositories"); expect(plan.workspaces, ["acme", "other"], "which workspaces")
expect([Discovery.interval(for: [plan]), Discovery.interval(for: [Search(repos: (1...100).map { "a/\($0)" })])], [600, 1200], "how often it looks")

// MARK: Merge order
try store.edit { $0 = AppState() }
let first = "github.com/acme/web/pull/21", second = "github.com/acme/web/pull/22", third = "github.com/acme/web/pull/23"
_ = try store.edit { s in s.add([21, 22, 23].flatMap { PRLink.find(in: "https://github.com/acme/web/pull/\($0)") }, groupID: nil) }
expect(try store.edit { $0.setAfter(second, first) }, true, "set"); expect(try store.edit { $0.setAfter(third, second) }, true, "a chain"); expect(try store.edit { $0.setAfter(first, third) }, false, "no circles"); expect(try store.edit { $0.setAfter(first, first) }, false, "not itself")
func order(_ states: [Int: [String: Any]]) async throws -> [ChangeEvent] { try await set(Dictionary(uniqueKeysWithValues: states.map { ("GQL acme/web/\($0.key)", $0.value) })); return try await refresher.run().events }
_ = try await order([21: hub("BLOCKED"), 22: hub("BLOCKED"), 23: hub("CLEAN")])
expect(try store.read().prs.map { try! store.read().isReady($0) }, [false, false, false], "ready, but waiting")
expect(try await order([22: hub("CLEAN")]).map(\.title), [], "no \"ready\" while it waits")
expect(try await refresher.merge(key: second, head: "aaa", target: "main"), .stopped("Not merged, web #21 has to be merged first"), "can't be merged early")
expect(try await order([21: hub("CLEAN")]).map(\.subtitle), ["web #21"], "the first one is announced")
let released = try await order([21: hub("CLEAN", ["state": "MERGED"])])
expect(released.map { $0.title + " " + $0.subtitle }, ["Merged web #21", "Ready to merge web #22"], "then the next one"); expect(released.last?.body, "Add search\nweb #21 is merged", "and why")
expect(try store.read().prs.map { try! store.read().isReady($0) }, [false, true, false], "one at a time"); expect(try await order([:]).count, 0, "announced once")
_ = try store.edit { $0.remove([second]) }; expect(try store.read().prs.map { try! store.read().isReady($0) }, [false, true], "taking it out of the list ends the wait")
_ = try store.edit { s in _ = s.setAfter(third, nil); return s.add(PRLink.find(in: "https://github.com/acme/web/pull/22"), groupID: nil) }
func tool(_ args: [String: Any], name: String = "wait_for") throws -> String {
    let reply = MCPServer(store: store, session: nil).handle(try JSONSerialization.data(withJSONObject: ["jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": ["name": name, "arguments": args]]))!
    return JSONValue(data: reply)["result"]["content"].array.first?["text"].string ?? ""
}
expect(JSONValue(data: Data(try tool(["link": "web#22", "after": "https://github.com/acme/web/pull/23"]).utf8))["after"].string, "https://github.com/acme/web/pull/23", "agents can set the order")
expect(try tool(["link": "web#23", "after": "web#22"]), "They would end up waiting for each other.", "but not a circle"); expect(try tool(["link": "web#99", "after": ""]), "Not tracked: web#99. Add it with add_prs first.", "or an unknown one")
expect(try tool([:], name: "list_prs").contains("\"waiting_for\" : \"https://github.com/acme/web/pull/23\""), true, "agents see what it waits for")
_ = try tool(["link": "web#22", "after": ""]); expect(try store.read().prs.last?.after, nil, "and can undo it")

// MARK: Two writers at once
try store.edit { $0 = AppState() }
DispatchQueue.concurrentPerform(iterations: 60) { i in
    try! Store(directory: dir).edit { s in _ = s.add(PRLink.find(in: "https://bitbucket.org/a/b/pull-requests/\(i)"), groupID: nil) }
}
expect(try store.read().prs.count, 60, "parallel edits are not lost")

try? FileManager.default.removeItem(at: dir)
print("\(passes) passed, \(failures) failed")
exit(failures == 0 ? 0 : 1)
