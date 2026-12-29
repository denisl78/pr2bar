//! Tests of setting up agents, in a pretend home folder.

use pr2bar_core::agent_setup::{AgentSetup, ClaudeRunner};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const TOML: &str = "model = \"x\"\n\n[mcp_servers.other]\ncommand = \"npx\"\n\n[projects.\"/a\"]\ntrust_level = \"trusted\"\n";
const COMMENTED: &str = "{\n    // my servers\n    \"servers\": {\n        \"a\": { \"command\": \"x\" }, /* old */\n    },\n    \"z\": [1, -2.5e3, true, null],\n}\n";

fn write(home: &Path, file: &str, text: &str) {
    let path = home.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn text(home: &Path, file: &str) -> String {
    fs::read_to_string(home.join(file)).unwrap_or_else(|_| "none".into())
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn setting_up_agents() {
    let dir = tempfile::tempdir().unwrap();
    let home: PathBuf = dir.path().join("home with space");
    fs::create_dir_all(&home).unwrap();
    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let works = Arc::new(Mutex::new(true));
    let claude: ClaudeRunner = {
        let (calls, works, home) = (calls.clone(), works.clone(), home.clone());
        Arc::new(move |a: &[String]| {
            calls.lock().unwrap().push(a.to_vec());
            if !*works.lock().unwrap() {
                return false;
            }
            let json = if a[1] == "add" { format!("{{\"mcpServers\": {{\"pr2bar\": {{\"command\": \"{}\"}}}}}}", a[6]) } else { "{\"mcpServers\": {}}".into() };
            write(&home, ".claude.json", &json);
            true
        })
    };
    let setup = AgentSetup {
        home: home.clone(),
        binary: "/Apps/pr2bar".into(),
        instructions: "## pr2bar\nUse it.\n".into(),
        claude,
        app_settings: ".config/".into(),
    };
    let ids = |s: &AgentSetup| s.status().into_iter().map(|a| a.id).collect::<Vec<_>>();
    assert!(setup.status().is_empty(), "no agents, nothing to show");

    write(&home, ".claude/settings.json", "{\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  },\n  \"model\": \"opus\"\n}\n");
    write(&home, ".codex/config.toml", TOML);
    write(&home, "dotfiles/AGENTS.md", "# Mine\n");
    set_mode(&home.join(".codex/config.toml"), 0o600);
    std::os::unix::fs::symlink(home.join("dotfiles/AGENTS.md"), home.join(".codex/AGENTS.md")).unwrap();
    write(&home, ".copilot/config.json", "{}");
    write(&home, ".cursor/mcp.json", COMMENTED);
    write(&home, ".config/Claude/claude_desktop_config.json", "{\n  \"preferences\": {\"a\": 1}\n}\n");
    assert_eq!(ids(&setup), ["claude", "codex", "copilot", "cursor", "claude-desktop"], "finds the agents that are here");
    let first = &setup.status()[0];
    assert_eq!(first.todo, ["MCP server", "instructions", "permissions"], "says what it would add");
    assert_eq!(first.files, ["~/.claude.json", "~/.claude/CLAUDE.md", "~/.claude/settings.json"], "and where");

    let watched = [".claude/settings.json", ".codex/config.toml", ".cursor/mcp.json", "dotfiles/AGENTS.md", ".config/Claude/claude_desktop_config.json"];
    let untouched: Vec<String> = watched.iter().map(|f| text(&home, f)).collect();
    for a in setup.status() {
        setup.set_up(&a.id).unwrap();
    }
    assert!(setup.status().iter().all(|a| a.todo.is_empty()), "all are set up");
    assert_eq!(*calls.lock().unwrap(), [["mcp", "add", "--scope", "user", "pr2bar", "--", "/Apps/pr2bar", "--mcp"]], "through the claude command");
    assert!(text(&home, ".claude/settings.json").contains("\"Bash(ls)\",\n      \"mcp__pr2bar__list_prs\",\n"), "permissions join the list");
    assert!(!text(&home, ".claude/settings.json").contains("clear_merged"), "bulk tools are not allowed");
    assert_eq!(text(&home, "dotfiles/AGENTS.md"), "# Mine\n\n<!-- pr2bar:start -->\n## pr2bar\nUse it.\n<!-- pr2bar:end -->\n", "the linked file is changed");
    assert!(fs::read_link(home.join(".codex/AGENTS.md")).is_ok(), "and the link stays");
    assert_eq!(mode(&home.join(".codex/config.toml")), 0o600, "file permissions stay");
    assert_eq!(text(&home, ".codex/config.toml.pr2bar-backup"), TOML, "there is a backup");
    assert_eq!(mode(&home.join(".copilot/mcp-config.json")), 0o600, "a new file is private");
    assert!(!home.join(".copilot/mcp-config.json.pr2bar-new").exists(), "and nothing is left behind");
    let copilot: serde_json::Value = serde_json::from_str(&text(&home, ".copilot/mcp-config.json")).unwrap();
    assert_eq!(copilot["mcpServers"]["pr2bar"]["tools"].as_array().map(Vec::len), Some(1), "a new file is valid");
    let desktop: serde_json::Value = serde_json::from_str(&text(&home, ".config/Claude/claude_desktop_config.json")).unwrap();
    assert_eq!(desktop["mcpServers"]["pr2bar"]["command"], "/Apps/pr2bar", "the Claude desktop app, in its Linux folder");
    assert_eq!(desktop["preferences"]["a"], 1, "next to its own settings");

    let changed = [".claude/settings.json", ".codex/config.toml", ".cursor/mcp.json", ".copilot/mcp-config.json", ".config/Claude/claude_desktop_config.json"];
    let once: Vec<String> = changed.iter().map(|f| text(&home, f)).collect();
    for a in setup.status() {
        setup.set_up(&a.id).unwrap();
    }
    assert_eq!(changed.iter().map(|f| text(&home, f)).collect::<Vec<_>>(), once, "doing it twice changes nothing");
    assert_eq!(calls.lock().unwrap().len(), 1, "not even through claude");

    let moved = AgentSetup { binary: "/New/pr2bar".into(), instructions: "## pr2bar\nBetter.\n".into(), ..setup.clone() };
    assert_eq!(moved.status()[0].todo, ["MCP server", "instructions"], "a moved program and new instructions need an update");
    moved.set_up("claude").unwrap();
    let last_two: Vec<String> = calls.lock().unwrap().iter().rev().take(2).rev().map(|c| c[1].clone()).collect();
    assert_eq!(last_two, ["remove", "add"], "the old entry is replaced");
    assert_eq!(text(&home, ".claude/CLAUDE.md"), "<!-- pr2bar:start -->\n## pr2bar\nBetter.\n<!-- pr2bar:end -->\n", "the block is replaced");

    for a in setup.status() {
        setup.remove(&a.id).unwrap();
    }
    assert_eq!(watched.iter().map(|f| text(&home, f)).collect::<Vec<_>>(), untouched, "removing restores every file");

    write(&home, ".claude/CLAUDE.md", "## pr2bar\nMy own words.\n");
    setup.set_up("claude").unwrap();
    assert_eq!(text(&home, ".claude/CLAUDE.md"), "## pr2bar\nMy own words.\n", "your own instructions are left alone");
    setup.remove("claude").unwrap();
    *works.lock().unwrap() = false;
    assert!(setup.set_up("claude").is_err(), "a failing claude command is reported");
    assert_eq!(text(&home, ".claude/settings.json"), untouched[0], "and then nothing else changes");

    write(&home, ".cursor/mcp.json", "{ broken");
    let cursor = setup.status().into_iter().find(|a| a.id == "cursor").unwrap();
    assert_eq!(cursor.problem.as_deref(), Some("~/.cursor/mcp.json has something pr2bar can't edit safely, so nothing was changed."));
    assert!(setup.set_up("cursor").is_err(), "and refused");
    assert_eq!(text(&home, ".cursor/mcp.json"), "{ broken", "and untouched");

    write(&home, ".local/bin/claude", "#!/bin/sh\n[ \"$2\" = ok ]\n");
    set_mode(&home.join(".local/bin/claude"), 0o755);
    let real = AgentSetup::claude_runner(home.clone());
    assert!(real(&["mcp".into(), "ok".into()]), "runs the real command");
    assert!(!real(&["mcp".into(), "no".into()]), "and sees it fail");
}

#[test]
fn the_page_shows_the_instructions_the_app_uses() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let docs = fs::read_to_string(format!("{root}/docs/claude-code-instructions.md")).unwrap();
    let shipped = fs::read_to_string(format!("{root}/rust/crates/pr2bar/agent-instructions.md")).unwrap();
    assert!(docs.contains(&shipped));
}

/// The Copilot plugin of JetBrains IDEs: its own servers list, next to the user's other servers and their secrets.
#[test]
fn copilot_in_jetbrains_ides() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let claude: ClaudeRunner = Arc::new(|_: &[String]| true);
    let setup = AgentSetup { home: home.clone(), binary: "/usr/bin/pr2bar".into(), instructions: "## pr2bar\nUse it.\n".into(), claude, app_settings: ".config/".into() };
    let mcp = ".config/github-copilot/intellij/mcp.json";
    let notes = ".config/github-copilot/intellij/global-copilot-instructions.md";
    let before = "{\n  \"inputs\": [],\n  \"servers\": {\n    \"jenkins\": {\n      \"type\": \"stdio\",\n      \"command\": \"/opt/jenkins-mcp\",\n      \"args\": [],\n      \"env\": {\"TOKEN\": \"secret\"}\n    }\n  }\n}\n";
    write(&home, mcp, before);
    write(&home, notes, "Always answer in English.\n");
    let found = setup.status().into_iter().find(|a| a.id == "copilot-jetbrains").expect("found by its folder");
    assert_eq!(found.name, "Copilot in JetBrains IDEs");
    assert_eq!(found.todo, ["MCP server", "instructions"]);
    assert_eq!(found.files, [format!("~/{mcp}"), format!("~/{notes}")]);

    setup.set_up("copilot-jetbrains").unwrap();
    let after: serde_json::Value = serde_json::from_str(&text(&home, mcp)).unwrap();
    assert_eq!(after["servers"]["pr2bar"], serde_json::json!({"type": "stdio", "command": "/usr/bin/pr2bar", "args": ["--mcp"]}));
    assert_eq!(after["servers"]["jenkins"]["env"]["TOKEN"], "secret", "the other servers stay as they are");
    assert_eq!(after["inputs"], serde_json::json!([]));
    assert_eq!(text(&home, notes), "Always answer in English.\n\n<!-- pr2bar:start -->\n## pr2bar\nUse it.\n<!-- pr2bar:end -->\n", "added after the user's own");
    assert!(setup.status().into_iter().find(|a| a.id == "copilot-jetbrains").unwrap().todo.is_empty());

    setup.remove("copilot-jetbrains").unwrap();
    assert_eq!(text(&home, mcp), before, "removing restores it");
    assert_eq!(text(&home, notes), "Always answer in English.\n");
}

/// VS Code: its MCP servers for all projects, in a file that may not exist yet.
#[test]
fn vs_code() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let claude: ClaudeRunner = Arc::new(|_: &[String]| true);
    let setup = AgentSetup { home: home.clone(), binary: "/usr/bin/pr2bar".into(), instructions: "## pr2bar\nUse it.\n".into(), claude, app_settings: ".config/".into() };
    write(&home, ".config/Code/User/settings.json", "{}");
    let ids: Vec<String> = setup.status().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["vscode"], "VS Code alone isn't Copilot CLI");
    let found = &setup.status()[0];
    assert_eq!((found.todo.clone(), found.paste_instructions), (vec!["MCP server".to_string()], true), "no instructions file of its own");
    setup.set_up("vscode").unwrap();
    let mcp: serde_json::Value = serde_json::from_str(&text(&home, ".config/Code/User/mcp.json")).unwrap();
    assert_eq!(mcp["servers"]["pr2bar"], serde_json::json!({"type": "stdio", "command": "/usr/bin/pr2bar", "args": ["--mcp"]}));
    assert_eq!(text(&home, ".config/Code/User/settings.json"), "{}", "its settings stay as they are");
    setup.remove("vscode").unwrap();
    let mcp: serde_json::Value = serde_json::from_str(&text(&home, ".config/Code/User/mcp.json")).unwrap();
    assert!(mcp["servers"].get("pr2bar").is_none(), "removed again");
}
