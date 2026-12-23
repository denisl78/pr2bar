import Foundation

/// Connects coding agents on this Mac to pr2bar: the MCP server, instructions, and permissions where they exist.
struct AgentSetup {
    struct Status: Codable, Equatable {
        var id: String
        var name: String
        /// What is in place, and what setting it up would still add or update.
        var done: [String] = []
        var todo: [String] = []
        /// The files that setting it up would change.
        var files: [String] = []
        /// This agent has no instructions file, so they have to be pasted into its settings.
        var pasteInstructions = false
        var problem: String?
    }

    var home: String
    /// The program that agents start as the MCP server.
    var binary: String
    var instructions: String
    /// Runs the `claude` command. Claude Code rewrites its own settings while it runs, so it has to make that change.
    var claude: ([String]) -> Bool

    static let permissions = ["list_prs", "add_prs", "move_prs", "remove_prs", "link_session", "wait_for"].map { "mcp__pr2bar__" + $0 }

    // MARK: The agents

    private enum Server {
        case claudeCommand
        case json(file: String, list: String, entry: [(String, String)])
        case codex(file: String)
    }
    private struct Agent {
        var id: String, name: String
        /// The agent is on this Mac if one of these exists.
        var signs: [String]
        var server: Server
        var notes: String?
        var permissions: String?
    }

    private static let support = "Library/Application Support/"
    private static let agents = [
        Agent(id: "claude", name: "Claude Code", signs: [".claude"], server: .claudeCommand,
              notes: ".claude/CLAUDE.md", permissions: ".claude/settings.json"),
        Agent(id: "codex", name: "Codex", signs: [".codex"], server: .codex(file: ".codex/config.toml"), notes: ".codex/AGENTS.md"),
        Agent(id: "copilot", name: "GitHub Copilot", signs: [".copilot", support + "Code/User"],
              server: .json(file: ".copilot/mcp-config.json", list: "mcpServers", entry: [("type", "\"local\""), ("tools", "[\"*\"]")]),
              notes: ".copilot/copilot-instructions.md"),
        Agent(id: "cursor", name: "Cursor", signs: [".cursor"],
              server: .json(file: ".cursor/mcp.json", list: "mcpServers", entry: [])),
        Agent(id: "gemini", name: "Gemini CLI", signs: [".gemini/settings.json"],
              server: .json(file: ".gemini/settings.json", list: "mcpServers", entry: []), notes: ".gemini/GEMINI.md"),
        Agent(id: "windsurf", name: "Windsurf", signs: [".codeium/windsurf"],
              server: .json(file: ".codeium/windsurf/mcp_config.json", list: "mcpServers", entry: [])),
        Agent(id: "claude-desktop", name: "Claude desktop app", signs: [support + "Claude/claude_desktop_config.json"],
              server: .json(file: support + "Claude/claude_desktop_config.json", list: "mcpServers", entry: [])),
    ]

    // MARK: Status

    func status() -> [Status] {
        Self.agents.filter { a in a.signs.contains { FileManager.default.fileExists(atPath: path($0)) } }.map(status)
    }

    private func status(_ agent: Agent) -> Status {
        var s = Status(id: agent.id, name: agent.name, pasteInstructions: agent.notes == nil)
        func note(_ part: String, _ ready: Bool, _ file: String) {
            if ready { s.done.append(part) } else { s.todo.append(part); s.files.append("~/" + file) }
        }
        do {
            switch agent.server {
            case .claudeCommand:
                note("MCP server", try claudeServer() == binary, ".claude.json")
            case .json(let file, let list, _):
                note("MCP server", try json(file).string([list, "pr2bar", "command"]) == binary, file)
            case .codex(let file):
                note("MCP server", try codex(file).hasServer(command: binary), file)
            }
            if let file = agent.notes {
                let state = MarkedBlock.state(in: try read(file), body: instructions)
                note("instructions", state == .current || state == .ownWords, file)
            }
            if let file = agent.permissions {
                let have = try json(file).strings(["permissions", "allow"])
                note("permissions", have.contains("mcp__pr2bar") || Self.permissions.allSatisfy(have.contains), file)
            }
        } catch let error as ConfigError {
            s.problem = error.message
        } catch {
            s.problem = "Its settings can't be read."
        }
        return s
    }

    // MARK: Changes

    func setUp(_ id: String) throws { try change(id, adding: true) }
    func remove(_ id: String) throws { try change(id, adding: false) }

    private func change(_ id: String, adding: Bool) throws {
        guard let agent = Self.agents.first(where: { $0.id == id }) else { return }
        // Work out every change first, so a file that can't be edited stops all of them.
        var edits: [(file: String, text: String)] = []
        if let file = agent.notes {
            let old = try read(file)
            if !adding { edits.append((file, MarkedBlock.removing(from: old))) }
            else if [.missing, .outdated].contains(MarkedBlock.state(in: old, body: instructions)) {
                edits.append((file, MarkedBlock.adding(instructions, to: old)))
            }
        }
        if let file = agent.permissions {
            var settings = try json(file)
            if !adding { try fix(file) { try settings.remove(Self.permissions, from: ["permissions", "allow"]) } }
            else if try !settings.strings(["permissions", "allow"]).contains("mcp__pr2bar") {
                try fix(file) { try settings.add(Self.permissions, to: ["permissions", "allow"]) }
            }
            edits.append((file, settings.text))
        }
        switch agent.server {
        case .claudeCommand: break
        case .json(let file, let list, let extra):
            var settings = try json(file)
            try fix(file) {
                if !adding {
                    try settings.remove([list, "pr2bar"])
                    if try settings.raw([list]) == "{}" { try settings.remove([list]) }
                }
                else if try settings.raw([list, "pr2bar"]) != nil {
                    try settings.set([list, "pr2bar", "command"], to: JSONText.quote(binary))
                } else {
                    let entry = [("command", JSONText.quote(binary)), ("args", "[\"--mcp\"]")] + extra
                    try settings.set([list, "pr2bar"], to: "{" + entry.map { "\"\($0.0)\": \($0.1)" }.joined(separator: ", ") + "}")
                }
                _ = try JSONText(settings.text)
            }
            edits.append((file, settings.text))
        case .codex(let file):
            var settings = try codex(file)
            if adding {
                settings.setServer(command: binary, extra: [
                    "args = [\"--mcp\"]",
                    "env_vars = [\"ORCA_AGENT_PANE\", \"ORCA_PANE_KEY\", \"ORCA_WORKTREE_ID\", \"ORCA_AGENT_SESSION_ID\"]"])
            } else { settings.removeServer() }
            edits.append((file, settings.text))
        }

        if case .claudeCommand = agent.server {
            let known = try claudeServer()
            if known != nil, !adding || known != binary, !claude(["mcp", "remove", "--scope", "user", "pr2bar"]) { throw claudeProblem(adding) }
            if adding, known != binary, !claude(["mcp", "add", "--scope", "user", "pr2bar", "--", binary, "--mcp"]) { throw claudeProblem(adding) }
        }
        for edit in edits { try save(edit.text, to: edit.file) }
    }

    private func claudeProblem(_ adding: Bool) -> ConfigError {
        ConfigError(message: "The claude command didn't work. Copy it from below and run it in Terminal.")
    }

    // MARK: Files

    private func path(_ file: String) -> String { home + "/" + file }

    private func fix(_ file: String, _ body: () throws -> Void) throws {
        do { try body() } catch is ConfigError { throw ConfigError(message: "~/\(file) has something pr2bar can't edit safely, so nothing was changed.") }
    }

    private func read(_ file: String) throws -> String {
        guard FileManager.default.fileExists(atPath: path(file)) else { return "" }
        guard let data = FileManager.default.contents(atPath: path(file)), let text = String(data: data, encoding: .utf8) else {
            throw ConfigError(message: "~/\(file) can't be read.")
        }
        return text
    }
    private func json(_ file: String) throws -> JSONText {
        let text = try read(file)
        var out: JSONText?
        try fix(file) { out = try JSONText(text) }
        return out!
    }
    private func codex(_ file: String) throws -> CodexText {
        let text = try read(file)
        var out: CodexText?
        try fix(file) { out = try CodexText(text, server: "pr2bar") }
        return out!
    }
    private func claudeServer() throws -> String? { try json(".claude.json").string(["mcpServers", "pr2bar", "command"]) }

    private func save(_ text: String, to file: String) throws {
        let old = try read(file)
        guard text != old, !(old.isEmpty && text == "{}\n") else { return }
        // Through a link to the real file, for people who keep their settings in a dotfiles folder.
        let target = URL(fileURLWithPath: path(file)).resolvingSymlinksInPath()
        let files = FileManager.default
        try files.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
        let existed = files.fileExists(atPath: target.path)
        let mode = (try? files.attributesOfItem(atPath: target.path))?[.posixPermissions] ?? 0o600
        if existed {
            let copy = target.path + ".pr2bar-backup"
            try? files.removeItem(atPath: copy)
            try files.copyItem(atPath: target.path, toPath: copy)
        }
        try Data(text.utf8).write(to: target, options: .atomic)
        try files.setAttributes([.posixPermissions: mode], ofItemAtPath: target.path)
    }

    // MARK: The claude command

    /// Finds `claude` where its installers put it, or asks the person's own shell.
    static func findClaude(home: String, shell: String = ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh") -> String? {
        let usual = [home + "/.local/bin/claude", home + "/.claude/local/claude", "/opt/homebrew/bin/claude", "/usr/local/bin/claude"]
        if let found = usual.first(where: FileManager.default.isExecutableFile) { return found }
        guard let answer = Shell.run(shell, ["-lic", "command -v claude"], timeout: 8), answer.status == 0 else { return nil }
        return String(decoding: answer.output, as: UTF8.self).split(separator: "\n").map(String.init)
            .last { $0.hasPrefix("/") && FileManager.default.isExecutableFile(atPath: $0) }
    }

    static func claudeRunner(home: String) -> ([String]) -> Bool {
        { arguments in
            guard let tool = findClaude(home: home) else { return false }
            var env = ProcessInfo.processInfo.environment
            env["HOME"] = home
            env["PATH"] = [(tool as NSString).deletingLastPathComponent, "/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]
                .joined(separator: ":")
            return Shell.run(tool, arguments, environment: env, timeout: 30)?.status == 0
        }
    }
}
