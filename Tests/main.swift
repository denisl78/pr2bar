import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// Run with Tests/run.sh. Uses the mock server, never the real Bitbucket.
var failures = 0, passes = 0
func expect<T: Equatable>(_ got: T, _ want: T, _ what: String, line: Int = #line) {
    if got == want { passes += 1 } else { failures += 1; print("FAIL line \(line): \(what)\n   got  \(got)\n   want \(want)") }
}
let base = CommandLine.arguments[1]
let dir = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("prt-" + UUID().uuidString)
let store = try Store(directory: dir)
let creds: [String: Credential] = ["bitbucket.org": Credential(email: "me@example.com", token: "good"),
                                   "git.corp.io": Credential(email: "", token: "dc")]
let client = BitbucketClient(baseOverride: base) { creds[$0] }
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
Not one: https://bitbucket.org/acme/payments-api/src/main/ https://github.com/a/b/pull/3
"""
let found = PRLink.find(in: text)
expect(found.map(\.url), ["https://bitbucket.org/acme/payments-api/pull-requests/12",
                          "https://git.corp.io/projects/OPS/repos/deploy-config/pull-requests/7",
                          "https://git.corp.io:8443/bitbucket/users/sam/repos/scratch/pull-requests/3"], "links in text")
expect(found[2].project, "~sam", "personal repo")
expect(found.map { PRLink.find(in: $0.url) == [$0] }, [true, true, true], "links survive a round trip")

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
expect(try await refresher.run().waitBeforeNext, 120, "rate limit wait")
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
expect(await client.verify(host: "bitbucket.org", contextPath: "", credential: Credential(email: "me@example.com", token: "bad"))?.message, "Bitbucket rejected the token", "bad token")
try await set(["/2.0/user": ["_code": 403]])
expect(await client.verify(host: "bitbucket.org", contextPath: "", credential: creds["bitbucket.org"]!)?.message, nil, "narrow token is accepted")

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

// MARK: Two writers at once
try store.edit { $0 = AppState() }
DispatchQueue.concurrentPerform(iterations: 60) { i in
    try! Store(directory: dir).edit { s in _ = s.add(PRLink.find(in: "https://bitbucket.org/a/b/pull-requests/\(i)"), groupID: nil) }
}
expect(try store.read().prs.count, 60, "parallel edits are not lost")

try? FileManager.default.removeItem(at: dir)
print("\(passes) passed, \(failures) failed")
exit(failures == 0 ? 0 : 1)
