import Foundation

/// The coding agent session a pull request was added from.
struct AgentSession: Codable, Equatable {
    /// Orca's id for the terminal pane, "<tab>:<leaf>". It stays the same when Orca restarts.
    var orcaPane: String?
    var orcaWorktree: String?
    /// True for any session inside Orca, also a chat, which has no terminal pane.
    var inOrca: Bool
    /// Opens the thread in T3 Code: t3code://threads/<environment>/<thread>
    var t3Link: String?
    var claudeSession: String?
    var directory: String?

    /// Orca and Claude Code describe the session in the environment of the MCP servers they start.
    init?(environment env: [String: String], directory cwd: String) {
        func value(_ names: String...) -> String? { names.lazy.compactMap { env[$0] }.first { !$0.isEmpty } }
        orcaPane = value("ORCA_AGENT_PANE", "ORCA_PANE_KEY").flatMap { $0.split(separator: ":").count == 2 ? $0 : nil }
        orcaWorktree = value("ORCA_WORKTREE_ID")
        inOrca = orcaPane != nil || orcaWorktree != nil || value("ORCA_AGENT_SESSION_ID") != nil
        t3Link = value("T3CODE_THREAD_ID").flatMap { Self.t3Link(thread: $0, home: value("T3CODE_HOME"), env: env) }
        claudeSession = value("CLAUDE_CODE_SESSION_ID").flatMap { UUID(uuidString: $0) == nil ? nil : $0 }
        directory = value("CLAUDE_PROJECT_DIR") ?? cwd
        if appName == nil && claudeSession == nil { return nil }
    }

    /// The app that can show this session, or nil if only a terminal can.
    var appName: String? { t3Link != nil ? "T3 Code" : inOrca ? "Orca" : nil }

    /// Agents get the id of their thread. The id of this Mac, which the link also needs, is in T3 Code's folder.
    private static func t3Link(thread: String, home: String?, env: [String: String]) -> String? {
        let folder = home ?? (env["HOME"] ?? NSHomeDirectory()) + "/.t3"
        guard let machine = (try? String(contentsOfFile: folder + "/userdata/environment-id", encoding: .utf8))?
                .trimmingCharacters(in: .whitespacesAndNewlines), UUID(uuidString: machine) != nil,
              let id = thread.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~")))
        else { return nil }
        return "t3code://threads/\(machine)/\(id)"
    }

    /// Continues the conversation in any terminal.
    var resumeCommand: String? {
        guard let claudeSession else { return nil }
        guard let directory else { return "claude --resume \(claudeSession)" }
        return "cd '\(directory.replacingOccurrences(of: "'", with: "'\\''"))' && claude --resume \(claudeSession)"
    }
}

/// Shows a session in Orca, using the `orca` command that comes with it.
struct Orca {
    enum Outcome: Equatable { case opened, workspaceOnly, notFound, notRunning }

    /// Runs `orca` with these arguments and returns what it printed, or nil if it failed.
    var run: ([String]) -> JSONValue?
    var pause: (TimeInterval) -> Void = { Thread.sleep(forTimeInterval: $0) }

    /// `starting` allows time for Orca to launch first.
    func open(_ session: AgentSession, starting: Bool) -> Outcome {
        var terminals = list()
        for _ in 0..<(starting ? 30 : 0) where terminals == nil { pause(1); terminals = list() }
        guard let terminals else { return .notRunning }
        if show(session, in: terminals) { return .opened }

        // The terminal is asleep or closed. Opening its workspace wakes a sleeping one.
        let selector = session.orcaWorktree.map { "id:" + $0 } ?? session.directory.map { "path:" + $0 }
        guard let selector, run(["worktree", "activate", "--worktree", selector, "--json"]) != nil else { return .notFound }
        guard session.orcaPane != nil else { return .workspaceOnly }
        for _ in 0..<4 {
            pause(1)
            if let now = list(), show(session, in: now) { return .opened }
        }
        return .workspaceOnly
    }

    private func list() -> [JSONValue]? {
        let answer = run(["terminal", "list", "--limit", "1000", "--json"])
        return answer?["result"]["terminals"].exists == true ? answer?["result"]["terminals"].array : nil
    }

    private func show(_ session: AgentSession, in terminals: [JSONValue]) -> Bool {
        // The leaf alone: a pane moved to another tab keeps only that part.
        guard let leaf = session.orcaPane?.split(separator: ":").last.map(String.init),
              let handle = terminals.first(where: { $0["leafId"].string == leaf })?["handle"].string,
              let answer = run(["terminal", "switch", "--terminal", handle, "--json"]) else { return false }
        return answer["result"]["focus"]["navigated"].bool != false
    }

    /// Runs a real `orca` command, giving up after a while.
    static func command(at path: String, timeout: TimeInterval = 15) -> ([String]) -> JSONValue? {
        { arguments in
            let process = Process(), output = Pipe()
            process.executableURL = URL(fileURLWithPath: path)
            process.arguments = arguments
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            do { try process.run() } catch { return nil }
            let stop = DispatchWorkItem { process.terminate() }
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout, execute: stop)
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            stop.cancel()
            guard process.terminationReason == .exit, process.terminationStatus == 0 else { return nil }
            let json = JSONValue(data: data)
            return json.exists && json["ok"].bool != false ? json : nil
        }
    }
}
