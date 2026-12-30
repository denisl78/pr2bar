//! Starting a new Claude or Copilot session about an issue. Claude's own links only fill in the prompt, and Copilot
//! CLI opens in a terminal with the prompt on the clipboard: either way the user reads it and sends it.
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
    /// GitHub Copilot CLI, in a terminal.
    Copilot,
}

impl ClaudeApp {
    /// In the order of preference.
    pub const ALL: [ClaudeApp; 4] = [ClaudeApp::Terminal, ClaudeApp::DesktopCode, ClaudeApp::DesktopChat, ClaudeApp::Copilot];

    /// As kept in the preferences.
    pub fn id(self) -> &'static str {
        match self {
            ClaudeApp::Terminal => "terminal",
            ClaudeApp::DesktopCode => "desktopCode",
            ClaudeApp::DesktopChat => "desktopChat",
            ClaudeApp::Copilot => "copilot",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ClaudeApp::Terminal => "Claude Code",
            ClaudeApp::DesktopCode => "Claude desktop app, Code",
            ClaudeApp::DesktopChat => "Claude desktop app, Chat",
            ClaudeApp::Copilot => "Copilot CLI",
        }
    }

    /// The kind of link it opens. It works only if a program is registered for it. None for Copilot, which has none.
    pub fn scheme(self) -> Option<&'static str> {
        match self {
            ClaudeApp::Terminal => Some("claude-cli"),
            ClaudeApp::DesktopCode | ClaudeApp::DesktopChat => Some("claude"),
            ClaudeApp::Copilot => None,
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
            ClaudeApp::DesktopChat | ClaudeApp::Copilot => ("claude://claude.ai/new", ""),
        };
        let mut link = format!("{start}?q={}", utf8_percent_encode(prompt, PARAMETER));
        if let Some(folder) = folder.filter(|_| self.needs_folder()) {
            link += &format!("&{folder_name}={}", utf8_percent_encode(folder, PARAMETER));
        }
        link
    }
}

/// How to open a program in a terminal, in a folder: the terminal, and the arguments that come before the program.
/// Run without a shell, so no argument is ever read as a command.
pub fn terminal_command(desktop: &str, has: impl Fn(&str) -> bool, folder: &str) -> Option<(&'static str, Vec<String>)> {
    let dir = |flag: &str| format!("{flag}={folder}");
    let preferred: &[&str] = match desktop.to_uppercase() {
        d if d.contains("MATE") => &["mate-terminal"],
        d if d.contains("KDE") => &["konsole"],
        d if d.contains("XFCE") => &["xfce4-terminal"],
        d if d.contains("GNOME") || d.contains("UNITY") => &["gnome-terminal", "kgx", "ptyxis"],
        _ => &[],
    };
    let all = ["gnome-terminal", "mate-terminal", "konsole", "xfce4-terminal", "ptyxis", "kgx", "kitty", "alacritty", "xterm"];
    let name = preferred.iter().chain(all.iter()).copied().find(|t| has(t))?;
    let args = match name {
        "gnome-terminal" | "ptyxis" | "kgx" => vec![dir("--working-directory"), "--".into()],
        "mate-terminal" | "xfce4-terminal" => vec![dir("--working-directory"), "-x".into()],
        "konsole" => vec!["--workdir".into(), folder.into(), "-e".into()],
        "kitty" => vec!["--directory".into(), folder.into()],
        "alacritty" => vec!["--working-directory".into(), folder.into(), "-e".into()],
        _ => vec!["-e".into()], // xterm starts in the folder it is started in
    };
    Some((name, args))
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

/// A folder the user has worked in with Claude, and when, in seconds since 1970 (0 when not known).
#[derive(Debug, Clone, PartialEq)]
pub struct KnownFolder {
    pub path: String,
    pub used: f64,
}

/// The folders Claude Code (in ~/.claude.json) and the Claude desktop app's Code sessions (in its config folder) were
/// used in, the most recent first. Only their paths and times are read. The desktop app's own scratch folders, and
/// folders that are gone, are left out.
pub fn known_folders(home: &Path, desktop_config: Option<&Path>) -> Vec<KnownFolder> {
    let mut found: Vec<KnownFolder> = vec![];
    let mut add = |path: &str, used: f64| {
        if let Some(f) = found.iter_mut().find(|f| f.path == path) {
            f.used = f.used.max(used);
        } else {
            found.push(KnownFolder { path: path.to_string(), used });
        }
    };
    let read = |p: &Path| std::fs::read(p).ok().and_then(|d| serde_json::from_slice::<serde_json::Value>(&d).ok());
    if let Some(code) = read(&home.join(".claude.json")) {
        for path in code["projects"].as_object().map(|p| p.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
            // Claude Code keeps each folder's sessions in ~/.claude/projects, named after the path with dashes.
            let sessions = home.join(".claude/projects").join(path.replace(['/', '.'], "-"));
            let used = std::fs::metadata(&sessions).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64());
            add(&path, used);
        }
    }
    if let Some(sessions) = desktop_config.map(|c| c.join("claude-code-sessions")) {
        for account in std::fs::read_dir(&sessions).into_iter().flatten().flatten() {
            for org in std::fs::read_dir(account.path()).into_iter().flatten().flatten() {
                for file in std::fs::read_dir(org.path()).into_iter().flatten().flatten() {
                    let Some(record) = read(&file.path()) else { continue };
                    let used = record["lastActivityAt"].as_f64().map_or(0.0, |ms| ms / 1000.0);
                    if let Some(cwd) = record["cwd"].as_str() {
                        add(cwd, used);
                    }
                }
            }
        }
    }
    found.retain(|f| !f.path.contains("/scratch-workspaces/") && Path::new(&f.path).is_absolute() && Path::new(&f.path).is_dir());
    found.sort_by(|a, b| b.used.total_cmp(&a.used).then_with(|| a.path.cmp(&b.path)));
    found
}

/// The folders to offer in the folder question: the one in use now first, then the known ones, at most 15 in all.
pub fn choices(current: &str, known: &[KnownFolder]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    if !current.is_empty() {
        out.push(current.to_string());
    }
    out.extend(known.iter().map(|f| f.path.clone()).filter(|p| p != current));
    out.truncate(15);
    out
}

/// The repository a folder's code comes from, as "host/owner/repo" in lower case, from the `origin` in its git
/// config. The file is only read: git isn't run, so nothing in the folder's settings is carried out.
pub fn origin_of(folder: &Path) -> Option<String> {
    let dot_git = folder.join(".git");
    // A worktree has a file that points to its own folder in the main repository, which has the config.
    let config_dir = if dot_git.is_file() {
        let pointed = std::fs::read_to_string(&dot_git).ok()?;
        let own = folder.join(pointed.trim().strip_prefix("gitdir:")?.trim());
        let common = std::fs::read_to_string(own.join("commondir")).ok().map(|c| own.join(c.trim()));
        common.unwrap_or(own)
    } else {
        dot_git
    };
    let config = std::fs::read_to_string(config_dir.join("config")).ok()?;
    let mut in_origin = false;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line.replace(' ', "") == "[remote\"origin\"]";
        } else if in_origin {
            if let Some(url) = line.strip_prefix("url").map(str::trim_start).and_then(|l| l.strip_prefix('=')) {
                return repo_of_url(url.trim());
            }
        }
    }
    None
}

/// "git@bitbucket.org:acme/api.git", "ssh://git@host:22/acme/api" and "https://user@host/acme/api.git" all become
/// "bitbucket.org/acme/api" (with their own host).
fn repo_of_url(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    // "host:path" without a scheme, or "host:port/path" with one.
    let (host, path) = match rest.split_once(['/', ':']) {
        Some((host, path)) if url.contains("://") => (host, path.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches('/')),
        Some((host, path)) => (host, path),
        None => return None,
    };
    let path = path.trim_end_matches('/').trim_end_matches(".git").trim_matches('/');
    // ssh.github.com and ssh.bitbucket.org are the same service over another port.
    let host = host.to_lowercase();
    let host = host.strip_prefix("ssh.").unwrap_or(&host);
    (!host.is_empty() && path.contains('/')).then(|| format!("{host}/{}", path.to_lowercase()))
}

/// The folder with the code of a GitHub or GitLab issue's repository, among the known ones. None for Jira, which
/// doesn't say which repository it is about.
pub fn folder_for(issue: &Issue, known: &[KnownFolder]) -> Option<String> {
    if issue.source == "jira" {
        return None;
    }
    let wanted = format!("{}/{}", issue.host.to_lowercase(), issue.project.to_lowercase());
    known.iter().find(|f| origin_of(Path::new(&f.path)).as_deref() == Some(wanted.as_str())).map(|f| f.path.clone())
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
    fn repositories_of_remote_addresses() {
        for (url, repo) in [
            ("git@bitbucket.org:acme/api.git", "bitbucket.org/acme/api"),
            ("https://denis@bitbucket.org/acme/api.git", "bitbucket.org/acme/api"),
            ("https://github.com/Acme/My-Shop", "github.com/acme/my-shop"),
            ("ssh://git@gitlab.example.com:2222/acme/platform/cache.git", "gitlab.example.com/acme/platform/cache"),
            ("git@gitlab.com:acme/platform/cache.git/", "gitlab.com/acme/platform/cache"),
            ("ssh://git@ssh.github.com:443/acme/web.git", "github.com/acme/web"),
        ] {
            assert_eq!(repo_of_url(url).as_deref(), Some(repo), "{url}");
        }
        assert_eq!(repo_of_url("/srv/git/shop"), None, "a local one");
    }

    #[test]
    fn known_folders_and_their_repositories() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let shop = h.join("src/shop");
        let web = h.join("src/web");
        let tree = h.join("src/web-fix");
        for d in [&shop, &web, &tree] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::create_dir_all(shop.join(".git")).unwrap();
        std::fs::write(shop.join(".git/config"), "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = git@github.com:other/shop.git\n[remote \"origin\"]\n\turl = git@github.com:acme/my-shop.git\n").unwrap();
        // A worktree of web: its .git is a file, the config is in the main repository.
        std::fs::create_dir_all(web.join(".git/worktrees/web-fix")).unwrap();
        std::fs::write(web.join(".git/config"), "[remote \"origin\"]\n\turl = https://gitlab.com/acme/platform/web.git\n").unwrap();
        std::fs::write(web.join(".git/worktrees/web-fix/commondir"), "../..\n").unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", web.join(".git/worktrees/web-fix").display())).unwrap();
        let p = |d: &std::path::PathBuf| d.to_string_lossy().into_owned();
        std::fs::write(h.join(".claude.json"), serde_json::json!({"projects": {p(&shop): {}, p(&tree): {}, "/no/such/folder": {}}}).to_string()).unwrap();
        let desktop = h.join("Claude");
        let record = desktop.join("claude-code-sessions/a/b");
        std::fs::create_dir_all(&record).unwrap();
        std::fs::write(record.join("s1.json"), serde_json::json!({"cwd": p(&web), "lastActivityAt": 9_000_000_000_000.0}).to_string()).unwrap();
        std::fs::write(record.join("s2.json"), serde_json::json!({"cwd": format!("{}/scratch-workspaces/x", p(&desktop)), "lastActivityAt": 9_900_000_000_000.0}).to_string()).unwrap();
        let known = known_folders(h, Some(&desktop));
        assert_eq!(known[0].path, p(&web), "the most recent first; no scratch folder, nor one that is gone");
        assert_eq!(known.len(), 3);
        assert_eq!(origin_of(&shop).as_deref(), Some("github.com/acme/my-shop"), "origin, not another remote");
        assert_eq!(origin_of(&tree).as_deref(), Some("gitlab.com/acme/platform/web"), "a worktree");
        let gitlab = Issue::new_from("https://gitlab.com/acme/platform/web/-/issues/3", "#3".into(), "Slow", "acme/platform/web".into(), None, "gitlab", "gitlab.com", None);
        assert_eq!(folder_for(&github(), &known), Some(p(&shop)));
        assert!([p(&web), p(&tree)].contains(&folder_for(&gitlab, &known).unwrap()));
        assert_eq!(folder_for(&jira("x"), &known), None, "Jira doesn't say");
    }

    /// The folders on this computer: `cargo test -p pr2bar-core claude::tests::live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live() {
        let home = std::env::var("HOME").unwrap();
        let known = known_folders(Path::new(&home), Some(&Path::new(&home).join(".config/Claude")));
        println!("{} folders", known.len());
        for f in known.iter().take(12) {
            println!("{:.0} {} {:?}", f.used, f.path, origin_of(Path::new(&f.path)));
        }
    }

    #[test]
    fn terminals() {
        let only = |names: &'static [&'static str]| move |t: &str| names.contains(&t);
        assert_eq!(terminal_command("MATE", only(&["gnome-terminal", "mate-terminal"]), "/w/my shop"), Some(("mate-terminal", vec!["--working-directory=/w/my shop".into(), "-x".into()])), "the desktop's own");
        assert_eq!(terminal_command("ubuntu:GNOME", only(&["gnome-terminal"]), "/w").map(|t| t.1), Some(vec!["--working-directory=/w".into(), "--".into()]));
        assert_eq!(terminal_command("KDE", only(&["xterm"]), "/w").map(|t| t.0), Some("xterm"), "else any there is");
        assert_eq!(terminal_command("KDE", only(&[]), "/w"), None);
    }

    #[test]
    fn folders_offered() {
        let known: Vec<KnownFolder> = (0..20).map(|i| KnownFolder { path: format!("/w/{i}"), used: 0.0 }).collect();
        let offered = choices("/w/5", &known);
        assert_eq!((offered.len(), offered[0].as_str(), offered[1].as_str()), (15, "/w/5", "/w/0"), "the one in use first, once");
        assert_eq!(choices("/elsewhere", &known[..2]), ["/elsewhere", "/w/0", "/w/1"], "also one Claude wasn't used in");
        assert_eq!(choices("", &known[..1]), ["/w/0"]);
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
