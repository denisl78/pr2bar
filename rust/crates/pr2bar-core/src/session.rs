use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The coding agent session a pull request was added from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    /// Orca's id for the terminal pane, "<tab>:<leaf>". It stays the same when Orca restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orca_pane: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orca_worktree: Option<String>,
    /// True for any session inside Orca, also a chat, which has no terminal pane.
    #[serde(default)]
    pub in_orca: bool,
    /// Opens the thread in T3 Code: t3code://threads/<environment>/<thread>
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t3_link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// What a T3 Code thread id may contain unencoded in the link.
const THREAD: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

/// Same check as Swift's `UUID(uuidString:)`: the 36-character form only.
pub(crate) fn is_uuid(s: &str) -> bool {
    s.len() == 36 && uuid::Uuid::try_parse(s).is_ok()
}

impl AgentSession {
    /// Orca and Claude Code describe the session in the environment of the MCP servers they start.
    pub fn from_env(env: &HashMap<String, String>, cwd: &str) -> Option<AgentSession> {
        let value = |names: &[&str]| names.iter().filter_map(|n| env.get(*n)).find(|v| !v.is_empty()).cloned();
        let orca_pane = value(&["ORCA_AGENT_PANE", "ORCA_PANE_KEY"]).filter(|p| p.split(':').filter(|s| !s.is_empty()).count() == 2);
        let orca_worktree = value(&["ORCA_WORKTREE_ID"]);
        let in_orca = orca_pane.is_some() || orca_worktree.is_some() || value(&["ORCA_AGENT_SESSION_ID"]).is_some();
        let t3_link = value(&["T3CODE_THREAD_ID"]).and_then(|t| Self::t3_link(&t, value(&["T3CODE_HOME"]), env));
        let claude_session = value(&["CLAUDE_CODE_SESSION_ID"]).filter(|s| is_uuid(s));
        let directory = value(&["CLAUDE_PROJECT_DIR"]).or_else(|| Some(cwd.to_string()));
        let s = AgentSession { extra: Default::default(), orca_pane, orca_worktree, in_orca, t3_link, claude_session, directory };
        (s.app_name().is_some() || s.claude_session.is_some()).then_some(s)
    }

    /// The session of this process, from its environment and current folder.
    pub fn current() -> Option<AgentSession> {
        let env: HashMap<String, String> = std::env::vars().collect();
        let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
        Self::from_env(&env, &cwd)
    }

    /// The app that can show this session, or None if only a terminal can.
    pub fn app_name(&self) -> Option<&'static str> {
        if self.t3_link.is_some() {
            Some("T3 Code")
        } else if self.in_orca {
            Some("Orca")
        } else {
            None
        }
    }

    /// Agents get the id of their thread. The id of this machine, which the link also needs, is in T3 Code's folder.
    fn t3_link(thread: &str, home: Option<String>, env: &HashMap<String, String>) -> Option<String> {
        let folder = home.unwrap_or_else(|| {
            let h = env.get("HOME").cloned().or_else(|| dirs::home_dir().map(|d| d.to_string_lossy().into_owned()));
            format!("{}/.t3", h.unwrap_or_default())
        });
        let machine = std::fs::read_to_string(format!("{folder}/userdata/environment-id")).ok()?;
        let machine = machine.trim();
        if !is_uuid(machine) {
            return None;
        }
        Some(format!("t3code://threads/{machine}/{}", utf8_percent_encode(thread, THREAD)))
    }

    /// Continues the conversation in any terminal.
    pub fn resume_command(&self) -> Option<String> {
        let id = self.claude_session.as_ref()?;
        Some(match &self.directory {
            None => format!("claude --resume {id}"),
            Some(d) => format!("cd '{}' && claude --resume {id}", d.replace('\'', r"'\''")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAF: &str = "3540ecf3-47c3-4876-b825-81bf5d6b3595";
    const CHAT: &str = "4721a313-bd20-426e-b9c5-24ebcb598a52";

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn sessions() {
        let pane = format!("tab1:{LEAF}");
        let in_orca = AgentSession::from_env(
            &env(&[("ORCA_PANE_KEY", &pane), ("ORCA_WORKTREE_ID", "repo::/w/fix it"), ("CLAUDE_CODE_SESSION_ID", CHAT)]),
            "/w/it's",
        )
        .unwrap();
        assert_eq!(in_orca.orca_pane.as_deref(), Some(pane.as_str()));
        assert!(in_orca.in_orca);
        assert_eq!(in_orca.resume_command().unwrap(), format!(r"cd '/w/it'\''s' && claude --resume {CHAT}"));
        assert_eq!(AgentSession::from_env(&env(&[]), "/w"), None, "no session outside an agent");
        assert_eq!(AgentSession::from_env(&env(&[("CLAUDE_CODE_SESSION_ID", "x; rm")]), "/w"), None, "odd ids are ignored");
        let claude = AgentSession::from_env(&env(&[("CLAUDE_CODE_SESSION_ID", CHAT)]), "/w").unwrap();
        assert!(!claude.in_orca);
        assert_eq!(claude.app_name(), None);
        assert!(AgentSession::from_env(&env(&[("ORCA_AGENT_SESSION_ID", "s")]), "/w").unwrap().in_orca, "an Orca chat");
        assert_eq!(in_orca.app_name(), Some("Orca"));
    }

    #[test]
    fn t3_code() {
        let home = tempfile::tempdir().unwrap();
        let machine = "0b9f7c1e-52a4-4c1d-9e0f-6f0f3c2a7d11";
        let home_path = home.path().to_string_lossy().into_owned();
        let e = env(&[("T3CODE_THREAD_ID", "import:claude/x y"), ("T3CODE_HOME", &home_path), ("CLAUDE_CODE_SESSION_ID", CHAT)]);
        let before = AgentSession::from_env(&e, "/w").unwrap();
        assert_eq!(before.t3_link, None, "no link without T3 Code's own id");
        assert!(before.resume_command().is_some(), "but it can still be resumed");
        std::fs::create_dir_all(home.path().join("userdata")).unwrap();
        std::fs::write(home.path().join("userdata/environment-id"), format!("{machine}\n")).unwrap();
        let in_t3 = AgentSession::from_env(&e, "/w").unwrap();
        assert_eq!(in_t3.t3_link.unwrap(), format!("t3code://threads/{machine}/import%3Aclaude%2Fx%20y"));
    }

    #[test]
    fn reads_sessions_saved_by_swift_1_4() {
        let s: AgentSession = serde_json::from_str(r#"{"inOrca":true,"orcaPane":"t:l","directory":"/w"}"#).unwrap();
        assert_eq!(s.app_name(), Some("Orca"));
    }
}
