//! Connects the coding agents on this computer to pr2bar: the MCP server, instructions, and permissions where they exist.
//! Other tools' files are edited as text (config_text.rs), each is copied to `<name>.pr2bar-backup` first,
//! and removing takes out only what pr2bar added.

use crate::config_text::{CodexText, ConfigError, JsonText, marked_block};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub id: String,
    pub name: String,
    /// What is in place, and what setting it up would still add or update.
    pub done: Vec<String>,
    pub todo: Vec<String>,
    /// The files that setting it up would change.
    pub files: Vec<String>,
    /// This agent has no instructions file, so they have to be pasted into its settings.
    pub paste_instructions: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Runs the `claude` command with these arguments. True if it worked.
pub type ClaudeRunner = Arc<dyn Fn(&[String]) -> bool + Send + Sync>;

#[derive(Clone)]
pub struct AgentSetup {
    pub home: PathBuf,
    /// The program that agents start as the MCP server.
    pub binary: String,
    pub instructions: String,
    /// Claude Code rewrites its own settings while it runs, so it has to make that change itself.
    pub claude: ClaudeRunner,
    /// Where desktop apps keep their settings, from the home folder: `.config/` on Linux,
    /// `Library/Application Support/` on macOS.
    pub app_settings: String,
}

pub const PERMISSIONS: [&str; 6] = [
    "mcp__pr2bar__list_prs",
    "mcp__pr2bar__add_prs",
    "mcp__pr2bar__move_prs",
    "mcp__pr2bar__remove_prs",
    "mcp__pr2bar__link_session",
    "mcp__pr2bar__wait_for",
];

enum Server {
    ClaudeCommand,
    Json { file: String, list: &'static str, entry: &'static [(&'static str, &'static str)] },
    Codex { file: String },
}

struct Agent {
    id: &'static str,
    name: &'static str,
    /// The agent is on this computer if one of these exists.
    signs: Vec<String>,
    server: Server,
    notes: Option<&'static str>,
    permissions: Option<&'static str>,
}

fn config_error(file: &str) -> ConfigError {
    ConfigError { message: format!("~/{file} has something pr2bar can't edit safely, so nothing was changed.") }
}

impl AgentSetup {
    pub fn default_app_settings() -> String {
        if cfg!(target_os = "macos") { "Library/Application Support/".into() } else { ".config/".into() }
    }

    fn agents(&self) -> Vec<Agent> {
        let support = &self.app_settings;
        let desktop = format!("{support}Claude/claude_desktop_config.json");
        vec![
            Agent {
                id: "claude",
                name: "Claude Code",
                signs: vec![".claude".into()],
                server: Server::ClaudeCommand,
                notes: Some(".claude/CLAUDE.md"),
                permissions: Some(".claude/settings.json"),
            },
            Agent {
                id: "codex",
                name: "Codex",
                signs: vec![".codex".into()],
                server: Server::Codex { file: ".codex/config.toml".into() },
                notes: Some(".codex/AGENTS.md"),
                permissions: None,
            },
            Agent {
                id: "copilot",
                name: "Copilot CLI",
                signs: vec![".copilot".into()],
                server: Server::Json { file: ".copilot/mcp-config.json".into(), list: "mcpServers", entry: &[("type", "\"local\""), ("tools", "[\"*\"]")] },
                notes: Some(".copilot/copilot-instructions.md"),
                permissions: None,
            },
            // The Copilot plugin of IntelliJ IDEA and the other JetBrains IDEs. It keeps its settings in ~/.config on
            // macOS too, not with the other apps.
            Agent {
                id: "copilot-jetbrains",
                name: "Copilot in JetBrains IDEs",
                signs: vec![".config/github-copilot/intellij".into()],
                server: Server::Json { file: ".config/github-copilot/intellij/mcp.json".into(), list: "servers", entry: &[("type", "\"stdio\"")] },
                notes: Some(".config/github-copilot/intellij/global-copilot-instructions.md"),
                permissions: None,
            },
            // VS Code's own MCP servers, for its Copilot Chat and the other extensions that use them. It has no
            // instructions file for all projects: the MCP server tells its rules itself.
            Agent {
                id: "vscode",
                name: "VS Code",
                signs: vec![format!("{support}Code/User")],
                server: Server::Json { file: format!("{support}Code/User/mcp.json"), list: "servers", entry: &[("type", "\"stdio\"")] },
                notes: None,
                permissions: None,
            },
            Agent {
                id: "cursor",
                name: "Cursor",
                signs: vec![".cursor".into()],
                server: Server::Json { file: ".cursor/mcp.json".into(), list: "mcpServers", entry: &[] },
                notes: None,
                permissions: None,
            },
            Agent {
                id: "gemini",
                name: "Gemini CLI",
                signs: vec![".gemini/settings.json".into()],
                server: Server::Json { file: ".gemini/settings.json".into(), list: "mcpServers", entry: &[] },
                notes: Some(".gemini/GEMINI.md"),
                permissions: None,
            },
            Agent {
                id: "windsurf",
                name: "Windsurf",
                signs: vec![".codeium/windsurf".into()],
                server: Server::Json { file: ".codeium/windsurf/mcp_config.json".into(), list: "mcpServers", entry: &[] },
                notes: None,
                permissions: None,
            },
            Agent {
                id: "claude-desktop",
                name: "Claude desktop app",
                signs: vec![desktop.clone()],
                server: Server::Json { file: desktop, list: "mcpServers", entry: &[] },
                notes: None,
                permissions: None,
            },
        ]
    }

    // Status

    pub fn status(&self) -> Vec<Status> {
        self.agents().iter().filter(|a| a.signs.iter().any(|s| self.path(s).exists())).map(|a| self.status_of(a)).collect()
    }

    fn status_of(&self, agent: &Agent) -> Status {
        let mut s = Status { id: agent.id.into(), name: agent.name.into(), paste_instructions: agent.notes.is_none(), ..Default::default() };
        let mut note = |part: &str, ready: bool, file: &str| {
            if ready {
                s.done.push(part.into());
            } else {
                s.todo.push(part.into());
                s.files.push(format!("~/{file}"));
            }
        };
        let mut check = || -> Result<(), ConfigError> {
            match &agent.server {
                Server::ClaudeCommand => note("MCP server", self.claude_server()?.as_deref() == Some(&self.binary), ".claude.json"),
                Server::Json { file, list, .. } => {
                    note("MCP server", self.json(file)?.string(&[list, "pr2bar", "command"])?.as_deref() == Some(&self.binary), file)
                }
                Server::Codex { file } => note("MCP server", self.codex(file)?.has_server(&self.binary), file),
            }
            if let Some(file) = agent.notes {
                let state = marked_block::state(&self.read(file)?, &self.instructions);
                note("instructions", matches!(state, marked_block::State::Current | marked_block::State::OwnWords), file);
            }
            if let Some(file) = agent.permissions {
                let have = self.json(file)?.strings(&["permissions", "allow"])?;
                let ready = have.iter().any(|p| p == "mcp__pr2bar") || PERMISSIONS.iter().all(|p| have.iter().any(|h| h == p));
                note("permissions", ready, file);
            }
            Ok(())
        };
        if let Err(e) = check() {
            s.problem = Some(e.message);
        }
        s
    }

    // Changes

    pub fn set_up(&self, id: &str) -> Result<(), ConfigError> {
        self.change(id, true)
    }

    pub fn remove(&self, id: &str) -> Result<(), ConfigError> {
        self.change(id, false)
    }

    fn change(&self, id: &str, adding: bool) -> Result<(), ConfigError> {
        let agents = self.agents();
        let Some(agent) = agents.iter().find(|a| a.id == id) else { return Ok(()) };
        // Work out every change first, so a file that can't be edited stops all of them.
        let mut edits: Vec<(String, String)> = vec![];
        if let Some(file) = agent.notes {
            let old = self.read(file)?;
            if !adding {
                edits.push((file.into(), marked_block::removing(&old)));
            } else if matches!(marked_block::state(&old, &self.instructions), marked_block::State::Missing | marked_block::State::Outdated) {
                edits.push((file.into(), marked_block::adding(&self.instructions, &old)));
            }
        }
        if let Some(file) = agent.permissions {
            let mut settings = self.json(file)?;
            let path = ["permissions", "allow"];
            if !adding {
                settings.remove_strings(&PERMISSIONS, &path).map_err(|_| config_error(file))?;
            } else if !settings.strings(&path).map_err(|_| config_error(file))?.iter().any(|p| p == "mcp__pr2bar") {
                settings.add_strings(&PERMISSIONS, &path).map_err(|_| config_error(file))?;
            }
            edits.push((file.into(), settings.text()));
        }
        match &agent.server {
            Server::ClaudeCommand => {}
            Server::Json { file, list, entry } => {
                let mut settings = self.json(file)?;
                let mut edit = || -> Result<(), ConfigError> {
                    if !adding {
                        settings.remove(&[list, "pr2bar"])?;
                        if settings.raw(&[list])?.as_deref() == Some("{}") {
                            settings.remove(&[list])?;
                        }
                    } else if settings.raw(&[list, "pr2bar"])?.is_some() {
                        settings.set(&[list, "pr2bar", "command"], &JsonText::quote(&self.binary))?;
                    } else {
                        let command = JsonText::quote(&self.binary);
                        let fields: Vec<(&str, &str)> = [("command", command.as_str()), ("args", "[\"--mcp\"]")].into_iter().chain(entry.iter().copied()).collect();
                        let body = fields.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect::<Vec<_>>().join(", ");
                        settings.set(&[list, "pr2bar"], &format!("{{{body}}}"))?;
                    }
                    JsonText::new(&settings.text())?;
                    Ok(())
                };
                edit().map_err(|_| config_error(file))?;
                edits.push((file.clone(), settings.text()));
            }
            Server::Codex { file } => {
                let mut settings = self.codex(file)?;
                if adding {
                    settings.set_server(
                        &self.binary,
                        &["args = [\"--mcp\"]", "env_vars = [\"ORCA_AGENT_PANE\", \"ORCA_PANE_KEY\", \"ORCA_WORKTREE_ID\", \"ORCA_AGENT_SESSION_ID\"]"],
                    );
                } else {
                    settings.remove_server();
                }
                edits.push((file.clone(), settings.text()));
            }
        }

        if let Server::ClaudeCommand = agent.server {
            let known = self.claude_server()?;
            let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let problem = || ConfigError { message: "The claude command didn't work. Copy it from below and run it in a terminal.".into() };
            if known.is_some() && (!adding || known.as_deref() != Some(&self.binary)) && !(self.claude)(&args(&["mcp", "remove", "--scope", "user", "pr2bar"])) {
                return Err(problem());
            }
            if adding && known.as_deref() != Some(&self.binary) && !(self.claude)(&args(&["mcp", "add", "--scope", "user", "pr2bar", "--", &self.binary, "--mcp"])) {
                return Err(problem());
            }
        }
        for (file, text) in edits {
            self.save(&text, &file)?;
        }
        Ok(())
    }

    // Files

    fn path(&self, file: &str) -> PathBuf {
        self.home.join(file)
    }

    fn read(&self, file: &str) -> Result<String, ConfigError> {
        let path = self.path(file);
        if !path.exists() {
            return Ok(String::new());
        }
        std::fs::read_to_string(&path).map_err(|_| ConfigError { message: format!("~/{file} can't be read.") })
    }

    fn json(&self, file: &str) -> Result<JsonText, ConfigError> {
        JsonText::new(&self.read(file)?).map_err(|_| config_error(file))
    }

    fn codex(&self, file: &str) -> Result<CodexText, ConfigError> {
        CodexText::new(&self.read(file)?, "pr2bar").map_err(|_| config_error(file))
    }

    fn claude_server(&self) -> Result<Option<String>, ConfigError> {
        self.json(".claude.json")?.string(&["mcpServers", "pr2bar", "command"]).map_err(|_| config_error(".claude.json"))
    }

    fn save(&self, text: &str, file: &str) -> Result<(), ConfigError> {
        let old = self.read(file)?;
        if text == old || (old.is_empty() && text == "{}\n") {
            return Ok(());
        }
        let failed = |e: std::io::Error| ConfigError { message: format!("Couldn't save ~/{file}: {e}") };
        // Through a link to the real file, for people who keep their settings in a dotfiles folder.
        let path = self.path(file);
        let target = std::fs::canonicalize(&path).unwrap_or(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(failed)?;
        }
        let existed = target.exists();
        let permissions = std::fs::metadata(&target).ok().map(|m| m.permissions());
        if existed {
            let copy = PathBuf::from(format!("{}.pr2bar-backup", target.display()));
            let _ = std::fs::remove_file(&copy);
            std::fs::copy(&target, &copy).map_err(failed)?;
        }
        // Private from the start: these files can hold other tools' keys.
        let temporary = PathBuf::from(format!("{}.pr2bar-new", target.display()));
        write_private(&temporary, text).map_err(failed)?;
        match permissions {
            Some(p) => std::fs::set_permissions(&temporary, p).map_err(failed)?,
            None => private(&temporary),
        }
        std::fs::rename(&temporary, &target).map_err(failed)
    }

    // The claude command

    /// Finds `claude` where its installers put it, or asks the person's own shell.
    pub fn find_claude(home: &Path) -> Option<PathBuf> {
        let usual = [home.join(".local/bin/claude"), home.join(".claude/local/claude"), "/opt/homebrew/bin/claude".into(), "/usr/local/bin/claude".into(), "/usr/bin/claude".into()];
        if let Some(found) = usual.into_iter().find(|p| is_executable(p)) {
            return Some(found);
        }
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        let (status, out) = run(Path::new(&shell), &["-lic".into(), "command -v claude".into()], &[], Duration::from_secs(8))?;
        if !status {
            return None;
        }
        String::from_utf8_lossy(&out).lines().rev().map(PathBuf::from).find(|p| p.is_absolute() && is_executable(p))
    }

    pub fn claude_runner(home: PathBuf) -> ClaudeRunner {
        Arc::new(move |arguments: &[String]| {
            let Some(tool) = Self::find_claude(&home) else { return false };
            let folder = tool.parent().map(|p| p.display().to_string()).unwrap_or_default();
            let path = [folder.as_str(), "/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"].join(":");
            let env = [("HOME", home.display().to_string()), ("PATH", path)];
            run(&tool, arguments, &env, Duration::from_secs(30)).is_some_and(|(ok, _)| ok)
        })
    }
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

#[cfg(unix)]
fn private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}
#[cfg(not(unix))]
fn private(_: &Path) {}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Runs a program, giving up after `timeout`. Whether it succeeded, and what it printed; None if it couldn't run.
fn run(program: &Path, args: &[String], env: &[(&str, String)], timeout: Duration) -> Option<(bool, Vec<u8>)> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    for (k, v) in env {
        command.env(k, v);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = vec![];
        let _ = stdout.read_to_end(&mut out);
        out
    });
    let end = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().ok()? {
            break status;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Some((status.success(), reader.join().unwrap_or_default()))
}
