//! MCP servers that agents started before pr2bar was updated keep running the old program until their session restarts.
//! An old one can't read or keep what the new version saves, so the app says which agents to restart.
//! Linux only for now: it reads /proc. Elsewhere nothing is found.

use std::collections::BTreeMap;
use std::path::Path;

/// How an agent's MCP server is described to the user, from the programs above it.
pub fn agent_name(ancestors: &[(String, String)]) -> &'static str {
    for (comm, cmdline) in ancestors {
        if cmdline.contains("claude-desktop") || comm == "disclaimer" {
            return "Claude desktop app";
        }
        match comm.as_str() {
            "claude" => return "Claude Code",
            "codex" => return "Codex",
            "cursor" | "Cursor" => return "Cursor",
            "gemini" => return "Gemini CLI",
            "windsurf" | "Windsurf" => return "Windsurf",
            "code" | "Code" => return "VS Code",
            _ => {}
        }
    }
    "another agent"
}

/// Whether a running `pr2bar --mcp` is out of date: its program was replaced by an update while it ran
/// ("… (deleted)" on Linux), or it is another pr2bar than `current`.
pub fn is_outdated(cmdline: &[String], exe: &str, current: &str) -> bool {
    let is_mcp = cmdline.first().is_some_and(|p| Path::new(p).file_name().is_some_and(|n| n == "pr2bar")) && cmdline.iter().any(|a| a == "--mcp");
    is_mcp && (exe.ends_with(" (deleted)") || exe != current)
}

/// True when this program was replaced by an update while it ran.
pub fn this_one_is_outdated() -> bool {
    std::fs::read_link("/proc/self/exe").is_ok_and(|p| p.to_string_lossy().ends_with(" (deleted)"))
}

/// Out-of-date MCP servers of this user, counted by agent: {"Claude Code": 2, "Claude desktop app": 1}.
pub fn servers(current: &str) -> BTreeMap<&'static str, usize> {
    let mut found = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else { return found };
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let Some(cmdline) = cmdline(pid) else { continue };
        let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) else { continue }; // another user's: not readable
        if !is_outdated(&cmdline, &exe.to_string_lossy(), current) {
            continue;
        }
        *found.entry(agent_name(&ancestors(pid))).or_insert(0) += 1;
    }
    found
}

fn cmdline(pid: u32) -> Option<Vec<String>> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

/// Name and command line of the processes above this one, nearest first.
fn ancestors(pid: u32) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut pid = pid;
    for _ in 0..5 {
        let Some(parent) = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|stat| {
            // The name is in parentheses and may contain spaces: the parent's id is the second field after it.
            stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse::<u32>().ok()
        }) else {
            break;
        };
        if parent <= 1 {
            break;
        }
        let comm = std::fs::read_to_string(format!("/proc/{parent}/comm")).unwrap_or_default().trim().to_string();
        out.push((comm, cmdline(parent).unwrap_or_default().join(" ")));
        pid = parent;
    }
    out
}

/// "Claude Code (2) and the Claude desktop app" for a note.
pub fn describe(found: &BTreeMap<&'static str, usize>) -> String {
    let parts: Vec<String> = found
        .iter()
        .map(|(agent, n)| {
            let name = if *agent == "Claude desktop app" || *agent == "another agent" { format!("the {agent}") } else { agent.to_string() };
            let name = if *agent == "another agent" { "another agent".to_string() } else { name };
            if *n > 1 { format!("{name} ({n})") } else { name }
        })
        .collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        _ => format!("{} and {}", parts[..parts.len() - 1].join(", "), parts[parts.len() - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn which_servers_are_out_of_date() {
        let current = "/usr/bin/pr2bar";
        assert!(is_outdated(&args(&["/usr/bin/pr2bar", "--mcp"]), "/usr/bin/pr2bar (deleted)", current), "replaced by an update");
        assert!(is_outdated(&args(&["/home/a/.local/bin/pr2bar", "--mcp"]), "/home/a/.local/bin/pr2bar", current), "another copy");
        assert!(!is_outdated(&args(&["/usr/bin/pr2bar", "--mcp"]), "/usr/bin/pr2bar", current), "the same program");
        assert!(!is_outdated(&args(&["/usr/bin/pr2bar"]), "/usr/bin/pr2bar (deleted)", current), "the app itself isn't an MCP server");
        assert!(!is_outdated(&args(&["/usr/bin/vim", "--mcp"]), "/usr/bin/vim (deleted)", current), "another program");
    }

    #[test]
    fn names_the_agent() {
        let up = |a: &[(&str, &str)]| a.iter().map(|(c, l)| (c.to_string(), l.to_string())).collect::<Vec<_>>();
        assert_eq!(agent_name(&up(&[("claude", "claude")])), "Claude Code");
        assert_eq!(agent_name(&up(&[("disclaimer", "/usr/lib/claude-desktop/resources/disclaimer"), ("claude-desktop", "x")])), "Claude desktop app");
        assert_eq!(agent_name(&up(&[("node", "node server.js"), ("codex", "codex")])), "Codex", "further up");
        assert_eq!(agent_name(&up(&[("bash", "bash")])), "another agent");
        let found = BTreeMap::from([("Claude Code", 2), ("Claude desktop app", 1)]);
        assert_eq!(describe(&found), "Claude Code (2) and the Claude desktop app");
        assert_eq!(describe(&BTreeMap::from([("Codex", 1)])), "Codex");
    }

    /// On this computer, now: `cargo test -p pr2bar-core outdated::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live() {
        let found = servers("/usr/bin/pr2bar");
        println!("out of date: {found:?} -> {}", describe(&found));
    }
}
