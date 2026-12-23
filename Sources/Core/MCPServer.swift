import Foundation

/// A small MCP server over stdin/stdout, started with `--mcp`.
/// It edits the shared list only. It has no access to the tokens.
final class MCPServer {
    private let store: Store
    /// Where this server was started from: the coding agent session that uses it.
    private let session: AgentSession?
    init(store: Store, session: AgentSession? = AgentSession(environment: ProcessInfo.processInfo.environment,
                                                             directory: FileManager.default.currentDirectoryPath)) {
        self.store = store
        self.session = session
    }

    func run() {
        while let line = readLine(strippingNewline: true) {
            guard !line.trimmingCharacters(in: .whitespaces).isEmpty else { continue }
            if let reply = handle(Data(line.utf8)) {
                FileHandle.standardOutput.write(reply + Data("\n".utf8))
            }
        }
    }

    func handle(_ data: Data) -> Data? {
        guard let message = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            return encode(["jsonrpc": "2.0", "id": NSNull(), "error": ["code": -32700, "message": "Parse error"]])
        }
        guard let id = message["id"], !(id is NSNull) else { return nil }   // a notification
        guard let method = message["method"] as? String else { return nil } // a reply we never asked for
        let params = message["params"] as? [String: Any] ?? [:]
        func ok(_ result: [String: Any]) -> Data? { encode(["jsonrpc": "2.0", "id": id, "result": result]) }

        switch method {
        case "initialize":
            let known = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]
            let asked = params["protocolVersion"] as? String ?? ""
            return ok(["protocolVersion": known.contains(asked) ? asked : known.last!,
                       "capabilities": ["tools": [String: Any]()],
                       "serverInfo": ["name": "pr2bar", "title": "pr2bar", "version": "1.8.1"],
                       "instructions": "The user's menu bar list of pull requests, organised into groups (one per piece of work). Bitbucket and GitHub are supported. After opening a pull request for the user, offer to add it with add_prs."])
        case "ping": return ok([:])
        case "tools/list": return ok(["tools": Self.tools])
        case "tools/call":
            let name = params["name"] as? String ?? ""
            do {
                guard let result = try call(name, params["arguments"] as? [String: Any] ?? [:]) else {
                    return encode(["jsonrpc": "2.0", "id": id, "error": ["code": -32602, "message": "Unknown tool: \(name)"]])
                }
                return ok(["content": [["type": "text", "text": text(result)]]])
            } catch let e as ToolError {
                return ok(["content": [["type": "text", "text": e.message]], "isError": true])
            } catch {
                return ok(["content": [["type": "text", "text": "Could not read or save the list: \(error.localizedDescription)"]], "isError": true])
            }
        default:
            return encode(["jsonrpc": "2.0", "id": id, "error": ["code": -32601, "message": "Method not found: \(method)"]])
        }
    }

    private struct ToolError: Error { var message: String }

    private func encode(_ object: [String: Any]) -> Data? {
        try? JSONSerialization.data(withJSONObject: object, options: [.withoutEscapingSlashes])
    }
    private func text(_ object: [String: Any]) -> String {
        (try? JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]))
            .flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
    }

    // MARK: Tools

    private static func tool(_ name: String, _ title: String, _ description: String, _ properties: [String: Any] = [:],
                             required: [String] = [], readOnly: Bool = false, destructive: Bool = false) -> [String: Any] {
        ["name": name, "title": title, "description": description,
         "inputSchema": ["type": "object", "properties": properties, "required": required, "additionalProperties": false],
         "annotations": ["title": title, "readOnlyHint": readOnly, "destructiveHint": destructive, "openWorldHint": false]]
    }
    private static let links: [String: Any] = ["type": "array", "items": ["type": "string"], "minItems": 1,
        "description": "Pull request links. For tracked ones, repo#12 also works."]
    private static func string(_ d: String) -> [String: Any] { ["type": "string", "description": d] }

    static let tools: [[String: Any]] = [
        tool("list_prs", "List pull requests",
             "List tracked pull requests by group, with status, whether each can be merged now, and which merge checks block it.",
             ["group": string("Only this group, by name."),
              "status": ["type": "string", "enum": ["ready", "running", "blocked", "conflict", "draft", "merged", "declined", "unknown"],
                         "description": "Only this status."]], readOnly: true),
        tool("add_prs", "Add pull requests",
             "Track one or more Bitbucket or GitHub pull requests, optionally in a group. The group is created if it doesn't exist. A link that is already tracked moves to the given group. New ones remember this session, so the user can jump back to it from the app.",
             ["links": ["type": "array", "items": ["type": "string"], "minItems": 1, "description": "Bitbucket or GitHub pull request links, also from a company's own server."],
              "group": string("Name of the group or piece of work, e.g. \"Checkout redesign\".")], required: ["links"]),
        tool("link_session", "Link to this session",
             "Connect tracked pull requests to this coding session, so the user can open it from the app. add_prs already does this for new ones; use this only for pull requests that were tracked before, when this session is the one that works on them.",
             ["links": links], required: ["links"]),
        tool("wait_for", "Wait for another pull request",
             "Say that one tracked pull request must be merged after another, also across repos and groups. Until the other is merged, the app shows it as waiting and offers no Merge button. Leave after empty to undo it. This never merges anything.",
             ["link": string("The pull request that has to wait."), "after": string("The pull request to merge first, or empty for no order.")], required: ["link", "after"]),
        tool("remove_prs", "Remove pull requests", "Stop tracking pull requests. Nothing changes in Bitbucket or GitHub.",
             ["links": links], required: ["links"], destructive: true),
        tool("move_prs", "Move pull requests", "Move tracked pull requests to a group, created if needed. Leave group empty to ungroup them.",
             ["links": links, "group": string("Target group name, or empty for no group.")], required: ["links", "group"]),
        tool("rename_group", "Rename group", "Rename a group.",
             ["group": string("Current name."), "new_name": string("New name.")], required: ["group", "new_name"]),
        tool("remove_group", "Remove group", "Remove a group. Its pull requests stay tracked without a group unless remove_prs is true.",
             ["group": string("Group name."), "remove_prs": ["type": "boolean", "description": "Also stop tracking its pull requests. Default false."]],
             required: ["group"], destructive: true),
        tool("clear_merged", "Clear merged", "Stop tracking every merged pull request, in one group or everywhere.",
             ["group": string("Only in this group.")], destructive: true),
        tool("refresh_prs", "Check now", "Ask the app to check all pull requests now, then list the results.", ["group": string("Only list this group.")]),
    ]

    /// nil means there is no tool with this name.
    private func call(_ name: String, _ args: [String: Any]) throws -> [String: Any]? {
        func string(_ key: String) -> String { (args[key] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines) }
        func refs() throws -> [String] {
            let list = args["links"] as? [String] ?? (args["links"] as? String).map { [$0] } ?? []
            guard !list.isEmpty else { throw ToolError(message: "Give at least one pull request link.") }
            return list
        }
        func group(_ state: AppState, _ key: String = "group") throws -> Group? {
            let wanted = string(key)
            if wanted.isEmpty { return nil }
            if let found = state.group(named: wanted) { return found }
            let known = state.groups.map(\.name).joined(separator: ", ")
            throw ToolError(message: "There is no group called \"\(wanted)\". Groups: \(known.isEmpty ? "none yet" : known)")
        }
        func tracked(_ state: AppState, _ refs: [String]) -> (keys: [String], missing: [String]) {
            var keys: [String] = [], missing: [String] = []
            for r in refs { let k = state.keys(matching: r); if k.isEmpty { missing.append(r) } else { keys += k } }
            return (keys, missing)
        }

        switch name {
        case "list_prs":
            let state = try store.read()
            return describe(state, group: try group(state), status: string("status"))

        case "add_prs":
            let given = try refs()
            let found = given.flatMap { PRLink.find(in: $0) }
            let bad = given.filter { PRLink.find(in: $0).isEmpty }
            guard !found.isEmpty else {
                throw ToolError(message: "None of these is a pull request link pr2bar supports: \(bad.joined(separator: ", ")). Expected https://github.com/<owner>/<repo>/pull/<number> or https://bitbucket.org/<workspace>/<repo>/pull-requests/<number>, or the same kind of link on a company's own server.")
            }
            let result = try store.edit { state in state.add(found, groupID: state.groupID(named: string("group")), session: session) }
            let keys = Set(found.map(\.key))
            // The app notices the change by itself; give it a moment so the reply can include the status.
            wait(seconds: 10) { state in state.prs.allSatisfy { !keys.contains($0.key) || $0.snapshot != nil || $0.error != nil } }
            let state = try store.read()
            var out = describe(state, group: nil, status: "", only: keys)
            out["added"] = result.added.count
            out["moved"] = result.moved.count
            out["already_tracked"] = result.unchanged.count
            if !bad.isEmpty { out["not_pull_request_links"] = bad }
            return out

        case "link_session":
            let given = try refs()
            guard let session else { throw ToolError(message: "This isn't a session pr2bar can open. It works in Claude Code, and in agents running inside Orca or T3 Code.") }
            return try store.edit { state in
                let (keys, missing) = tracked(state, given)
                guard !keys.isEmpty else { throw ToolError(message: "Not tracked: \(missing.joined(separator: ", "))") }
                for i in state.prs.indices where keys.contains(state.prs[i].key) { state.prs[i].session = session }
                var out: [String: Any] = ["linked": keys.count, "opens_in": session.appName ?? "a terminal, with a copied command"]
                if !missing.isEmpty { out["not_tracked"] = missing }
                return out
            }

        case "wait_for":
            return try store.edit { state in
                func one(_ key: String) throws -> String {
                    let keys = state.keys(matching: string(key))
                    guard let found = keys.first else { throw ToolError(message: "Not tracked: \(string(key)). Add it with add_prs first.") }
                    guard keys.count == 1 else { throw ToolError(message: "\(string(key)) matches more than one pull request. Give the full link.") }
                    return found
                }
                let key = try one("link"), first = string("after").isEmpty ? nil : try one("after")
                guard state.setAfter(key, first) else { throw ToolError(message: "They would end up waiting for each other.") }
                return ["link": string("link"), "after": first.map { k in state.prs.first { $0.key == k }?.url ?? k } ?? "nothing"]
            }

        case "remove_prs":
            let given = try refs()
            return try store.edit { state in
                let (keys, missing) = tracked(state, given)
                let gone = state.remove(keys)
                var out: [String: Any] = ["removed": gone.prs.map(\.url)]
                if !missing.isEmpty { out["not_tracked"] = missing }
                return out
            }

        case "move_prs":
            let given = try refs()
            return try store.edit { state in
                let (keys, missing) = tracked(state, given)
                guard !keys.isEmpty else { throw ToolError(message: "Not tracked: \(missing.joined(separator: ", "))") }
                state.move(keys, groupID: state.groupID(named: string("group")))
                var out: [String: Any] = ["moved": keys.count, "group": string("group")]
                if !missing.isEmpty { out["not_tracked"] = missing }
                return out
            }

        case "rename_group":
            let new = string("new_name")
            guard !new.isEmpty else { throw ToolError(message: "new_name is empty.") }
            return try store.edit { state in
                guard let g = try group(state) else { throw ToolError(message: "Give a group name.") }
                if let other = state.group(named: new), other.id != g.id { throw ToolError(message: "A group called \"\(other.name)\" already exists.") }
                for i in state.groups.indices where state.groups[i].id == g.id { state.groups[i].name = new }
                return ["renamed": g.name, "to": new]
            }

        case "remove_group":
            let withPRs = args["remove_prs"] as? Bool ?? false
            return try store.edit { state in
                guard let g = try group(state) else { throw ToolError(message: "Give a group name.") }
                let members = state.prs.filter { $0.groupID == g.id }.count
                _ = state.removeGroup(g.id, keepPRs: !withPRs)
                return ["removed_group": g.name, withPRs ? "removed_prs" : "ungrouped_prs": members]
            }

        case "clear_merged":
            return try store.edit { state in
                let g = try group(state)
                let keys = state.prs.filter { $0.snapshot?.status == .merged && (g == nil || $0.groupID == g?.id) }.map(\.key)
                return ["removed": state.remove(keys).prs.map(\.url)]
            }

        case "refresh_prs":
            let wanted = try store.edit { state -> Group? in
                state.refreshRequestedAt = Date()
                return try group(state)
            }
            let asked = Date()
            wait(seconds: 25) { ($0.lastRefresh ?? .distantPast) >= asked }
            return describe(try store.read(), group: wanted, status: "")

        default: return nil
        }
    }

    private func wait(seconds: Double, until done: (AppState) -> Bool) {
        guard store.appIsRunning else { return }
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            Thread.sleep(forTimeInterval: 0.3)
            if let state = try? store.read(), done(state) { return }
        }
    }

    private func describe(_ state: AppState, group: Group?, status: String, only keys: Set<String>? = nil) -> [String: Any] {
        func list(_ prs: [TrackedPR]) -> [[String: Any]] {
            prs.map { pr in
                var out: [String: Any] = ["url": pr.url, "repo": pr.repo, "number": pr.number]
                if let s = pr.snapshot {
                    out["title"] = s.title
                    out["author"] = s.author
                    out["branch"] = "\(s.sourceBranch) -> \(s.targetBranch)"
                    out["status"] = s.status.rawValue
                    out["summary"] = s.summary
                    out["can_merge"] = s.status.mergeable.map { $0 as Any } ?? NSNull()
                    if !s.checks.isEmpty {
                        out["checks"] = s.checks.map { c -> [String: Any] in
                            var item: [String: Any] = ["name": c.label, "state": c.state.rawValue, "blocking": c.blocking]
                            if let d = c.detail { item["detail"] = d }
                            return item
                        }
                    }
                } else if pr.error == nil { out["status"] = "not checked yet" }
                if let first = state.blocker(of: pr) { out["waiting_for"] = first.url; out["can_merge"] = false }
                if let e = pr.error { out["error"] = e }
                if let linked = pr.session { out["session_linked"] = linked == session ? "this session" : "another session" }
                return out
            }
        }
        let shown = state.prs.filter {
            (keys?.contains($0.key) ?? true) && (status.isEmpty || $0.snapshot?.status.rawValue == status)
        }
        var groups: [[String: Any]] = []
        for g in state.groups where group == nil || g.id == group?.id {
            let members = shown.filter { $0.groupID == g.id }
            if members.isEmpty, keys != nil || !status.isEmpty { continue }
            groups.append(["group": g.name, "prs": list(members)])
        }
        let loose = shown.filter { $0.groupID == nil }
        if group == nil, !loose.isEmpty { groups.append(["group": NSNull(), "prs": list(loose)]) }
        var out: [String: Any] = ["groups": groups]
        if !store.appIsRunning { out["note"] = "The pr2bar app isn't running, so statuses may be old. Changes are saved and checked when it opens." }
        return out
    }
}
