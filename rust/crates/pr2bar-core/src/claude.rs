//! Starting a new Claude session about an issue, with Claude's own links. They only fill in the prompt: the user
//! reads it and sends it.
//! https://code.claude.com/docs/en/deep-links
//! https://support.claude.com/en/articles/14729294-open-claude-desktop-with-a-link

use crate::issues::Issue;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::path::{Component, Path};

/// What stays as it is in a link's parameter.
const PARAMETER: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');
/// Far below what the links allow (5000 for Claude Code), also for a title from a service without a limit.
const LONGEST_TITLE: usize = 500;

/// Where a new session can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeApp {
    /// Claude Code, in a terminal.
    Terminal,
    DesktopCode,
    DesktopChat,
}

impl ClaudeApp {
    /// In the order of preference.
    pub const ALL: [ClaudeApp; 3] = [ClaudeApp::Terminal, ClaudeApp::DesktopCode, ClaudeApp::DesktopChat];

    /// As kept in the preferences.
    pub fn id(self) -> &'static str {
        match self {
            ClaudeApp::Terminal => "terminal",
            ClaudeApp::DesktopCode => "desktopCode",
            ClaudeApp::DesktopChat => "desktopChat",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ClaudeApp::Terminal => "Claude Code",
            ClaudeApp::DesktopCode => "Claude desktop app, Code",
            ClaudeApp::DesktopChat => "Claude desktop app, Chat",
        }
    }

    /// The kind of link it opens. It works only if a program is registered for it.
    pub fn scheme(self) -> &'static str {
        match self {
            ClaudeApp::Terminal => "claude-cli",
            ClaudeApp::DesktopCode | ClaudeApp::DesktopChat => "claude",
        }
    }

    /// A chat has no folder.
    pub fn needs_folder(self) -> bool {
        self != ClaudeApp::DesktopChat
    }

    /// The chosen one if it is installed, or else the first that is.
    pub fn choose(chosen: &str, installed: &[ClaudeApp]) -> Option<ClaudeApp> {
        installed.iter().find(|a| a.id() == chosen).or(installed.first()).copied()
    }

    /// Opens a new session with this prompt filled in.
    pub fn link(self, prompt: &str, folder: Option<&str>) -> String {
        let (start, folder_name) = match self {
            ClaudeApp::Terminal => ("claude-cli://open", "cwd"),
            ClaudeApp::DesktopCode => ("claude://code/new", "folder"),
            ClaudeApp::DesktopChat => ("claude://claude.ai/new", ""),
        };
        let mut link = format!("{start}?q={}", utf8_percent_encode(prompt, PARAMETER));
        if let Some(folder) = folder.filter(|_| self.needs_folder()) {
            link += &format!("&{folder_name}={}", utf8_percent_encode(folder, PARAMETER));
        }
        link
    }
}

/// The issue's name, title and address. Others can write the title, so it is kept to one line of visible text.
pub fn prompt(issue: &Issue) -> String {
    let name = if issue.id.starts_with('#') { format!("{}{}", issue.project, issue.id) } else { issue.id.clone() };
    let visible: String = issue.title.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !is_invisible(*c)).collect();
    let title: String = visible.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST_TITLE).collect();
    format!("Work on {name}: {title}\n{}", issue.url)
}

/// Characters that show nothing or change the direction of the text around them.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// What a folder is remembered for: a Jira project, or a GitHub or GitLab repository.
pub fn folder_key(issue: &Issue) -> String {
    format!("{}/{}", issue.host, project_label(issue))
}

/// "PROJ" for a Jira issue, "owner/repo" for the others.
pub fn project_label(issue: &Issue) -> &str {
    match issue.id.rsplit_once('-') {
        Some((project, _)) if issue.source == "jira" => project,
        _ => &issue.project,
    }
}

/// The folder a user typed, as Claude's links take it: absolute, and without "..". An error says what is wrong.
pub fn folder(text: &str, home: Option<&Path>) -> Result<String, String> {
    let text = text.trim();
    let text = text.strip_prefix(['\'', '"']).and_then(|t| t.strip_suffix(['\'', '"'])).unwrap_or(text);
    if text.is_empty() {
        return Err("Type the folder to start in.".into());
    }
    let path = match (text.strip_prefix('~'), home) {
        (Some(""), Some(home)) => home.to_path_buf(),
        (Some(rest), Some(home)) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => Path::new(text).to_path_buf(),
    };
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err("Type the full path, such as ~/src/shop.".into());
    }
    if !path.is_dir() {
        return Err("There is no such folder.".into());
    }
    // Put together again, without a slash at the end or doubled ones.
    Ok(path.components().collect::<std::path::PathBuf>().to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jira(title: &str) -> Issue {
        Issue::new_from("https://acme.atlassian.net/browse/WEB-7", "WEB-7".into(), title, "Acme Web".into(), None, "jira", "acme.atlassian.net", None)
    }
    fn github() -> Issue {
        Issue::new_from("https://github.com/acme/my-shop/issues/45", "#45".into(), "Crash", "acme/my-shop".into(), None, "github", "github.com", None)
    }

    #[test]
    fn links() {
        let text = "Fix a&b=c #1\nnow";
        assert_eq!(ClaudeApp::Terminal.link(text, Some("/w/my shop")), "claude-cli://open?q=Fix%20a%26b%3Dc%20%231%0Anow&cwd=%2Fw%2Fmy%20shop");
        assert_eq!(ClaudeApp::DesktopCode.link("é", Some("/w")), "claude://code/new?q=%C3%A9&folder=%2Fw");
        assert_eq!(ClaudeApp::DesktopChat.link("x", Some("/w")), "claude://claude.ai/new?q=x", "a chat has no folder");
    }

    #[test]
    fn prompts() {
        assert_eq!(prompt(&jira("Fix the login page")), "Work on WEB-7: Fix the login page\nhttps://acme.atlassian.net/browse/WEB-7");
        assert_eq!(prompt(&github()), "Work on acme/my-shop#45: Crash\nhttps://github.com/acme/my-shop/issues/45");
        assert_eq!(prompt(&jira("a\n\nb\u{202e}c\u{200b} \t d")).lines().next(), Some("Work on WEB-7: a bc d"), "one line, nothing hidden");
        let longest = ClaudeApp::Terminal.link(&prompt(&jira(&"x".repeat(9000))), None);
        assert!(longest.len() < 1000, "a long title is cut");
    }

    #[test]
    fn what_a_folder_is_remembered_for() {
        assert_eq!(folder_key(&jira("x")), "acme.atlassian.net/WEB");
        assert_eq!(folder_key(&github()), "github.com/acme/my-shop");
    }

    #[test]
    fn folders() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("src/my shop")).unwrap();
        std::fs::write(home.path().join("file"), "").unwrap();
        let shop = home.path().join("src/my shop").to_string_lossy().into_owned();
        let typed = |t: &str| folder(t, Some(home.path()));
        assert_eq!(typed(" ~/src/my shop/ ").as_ref(), Ok(&shop));
        assert_eq!(typed(&format!("'{shop}'")).as_ref(), Ok(&shop), "quoted, as copied from a terminal");
        assert_eq!(typed("~"), Ok(home.path().to_string_lossy().into_owned()));
        for wrong in ["", "  ", "src", "~/src/../src", "~other/src", "~/nothing", "~/file", "'"] {
            assert!(typed(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn choosing() {
        use ClaudeApp::*;
        assert_eq!(ClaudeApp::choose("desktopChat", &ClaudeApp::ALL), Some(DesktopChat));
        assert_eq!(ClaudeApp::choose("desktopChat", &[Terminal]), Some(Terminal), "the chosen one isn't installed");
        assert_eq!(ClaudeApp::choose("", &[DesktopCode, DesktopChat]), Some(DesktopCode));
        assert_eq!(ClaudeApp::choose("terminal", &[]), None);
    }
}
