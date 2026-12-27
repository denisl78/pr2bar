//! Looks for a newer version among the GitHub releases. The request carries no information about the user.

use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;
use std::time::Duration;

/// Where pr2bar's releases are published.
pub const REPOSITORY: &str = "denisl78/pr2bar";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "v2.3.0"
    pub tag: String,
    /// The packages attached to the release, if any.
    pub deb: Option<String>,
    pub rpm: Option<String>,
}

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^v[0-9]+\.[0-9]+\.[0-9]+$").unwrap());

fn numbers(version: &str) -> Vec<u64> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

impl Release {
    /// Only tags like v1.2.3.
    pub fn new(tag: &str) -> Option<Release> {
        TAG.is_match(tag).then(|| Release { tag: tag.into(), deb: None, rpm: None })
    }

    /// "2.3.0"
    pub fn version(&self) -> &str {
        &self.tag[1..]
    }

    pub fn page(&self) -> String {
        format!("https://github.com/{REPOSITORY}/releases/tag/{}", self.tag)
    }

    pub fn is_newer(&self, than: &str) -> bool {
        numbers(self.version()) > numbers(than)
    }

    /// From GitHub's answer for one release. Drafts and pre-releases don't count.
    pub fn from_json(json: &Value) -> Option<Release> {
        if json["draft"].as_bool() == Some(true) || json["prerelease"].as_bool() == Some(true) {
            return None;
        }
        let mut release = Release::new(json["tag_name"].as_str()?)?;
        let asset = |ending: &str| {
            json["assets"].as_array()?.iter().find_map(|a| {
                let name = a["name"].as_str()?;
                let url = a["browser_download_url"].as_str()?;
                (name.ends_with(ending) && url.starts_with("https://github.com/")).then(|| url.to_string())
            })
        };
        release.deb = asset(".deb");
        release.rpm = asset(".rpm");
        Some(release)
    }

    /// The newest release, or None if GitHub couldn't be asked.
    pub fn latest() -> Option<Release> {
        Self::latest_from(&format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"))
    }

    pub fn latest_from(url: &str) -> Option<Release> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(concat!("pr2bar/", env!("CARGO_PKG_VERSION")))
            .build()
            .ok()?;
        let response = client.get(url).header("Accept", "application/vnd.github+json").send().ok()?;
        if !response.status().is_success() {
            return None;
        }
        Self::from_json(&response.json().ok()?)
    }

    /// The package for this computer: the .deb where dpkg is, the .rpm where rpm is.
    pub fn package_for_this_system(&self) -> Option<&str> {
        let has = |tool: &str| ["/usr/bin/", "/bin/"].iter().any(|dir| std::path::Path::new(&format!("{dir}{tool}")).exists());
        if has("dpkg") && self.deb.is_some() {
            return self.deb.as_deref();
        }
        if has("rpm") && self.rpm.is_some() {
            return self.rpm.as_deref();
        }
        None
    }

    /// The command that updates pr2bar on this computer, if it uses apt or dnf.
    pub fn update_command(&self) -> Option<String> {
        let exists = |path: &str| std::path::Path::new(path).exists();
        let has = |tool: &str| exists(&format!("/usr/bin/{tool}")) || exists(&format!("/bin/{tool}"));
        let system = if has("dpkg") && has("apt") {
            System::Apt { repository: exists("/etc/apt/sources.list.d/pr2bar.sources") }
        } else if has("dnf") {
            System::Dnf { repository: exists("/etc/yum.repos.d/pr2bar.repo") }
        } else {
            return None;
        };
        Some(update_command(system))
    }
}

#[derive(Debug, Clone, Copy)]
enum System {
    /// Whether pr2bar's package repository is set up, so that new versions come with the system's updates.
    Apt { repository: bool },
    Dnf { repository: bool },
}

/// Without the repository, the command sets it up first, so that the next versions come by themselves.
fn update_command(system: System) -> String {
    let site = "https://denisl78.github.io/pr2bar";
    match system {
        System::Apt { repository: true } => "sudo apt update && sudo apt install pr2bar".into(),
        System::Apt { repository: false } => format!("sudo wget -P /etc/apt/sources.list.d {site}/pr2bar.sources && sudo apt update && sudo apt install pr2bar"),
        System::Dnf { repository: true } => "sudo dnf upgrade --refresh pr2bar".into(),
        System::Dnf { repository: false } => format!("sudo dnf config-manager addrepo --from-repofile={site}/pr2bar.repo && sudo dnf upgrade --refresh pr2bar"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn version_order() {
        let newer: Vec<bool> = ["1.6.0", "1.6.1", "1.10.0", "2.0.0", "1.5.9"].iter().map(|v| Release::new(&format!("v{v}")).unwrap().is_newer("1.6.0")).collect();
        assert_eq!(newer, [false, true, true, true, false]);
        assert!(Release::new("v2.3.0").unwrap().is_newer("2.2.1"));
    }

    #[test]
    fn update_commands() {
        assert_eq!(update_command(System::Apt { repository: true }), "sudo apt update && sudo apt install pr2bar");
        assert!(update_command(System::Apt { repository: false }).starts_with("sudo wget -P /etc/apt/sources.list.d https://denisl78.github.io/pr2bar/pr2bar.sources && "));
        assert_eq!(update_command(System::Dnf { repository: true }), "sudo dnf upgrade --refresh pr2bar");
        assert!(update_command(System::Dnf { repository: false }).contains("addrepo --from-repofile=https://denisl78.github.io/pr2bar/pr2bar.repo && "));
    }

    #[test]
    fn odd_tags_are_refused() {
        for tag in ["1.6.0", "v1.6", "v1.6.0; rm", "v1.6.0\n", "latest"] {
            assert_eq!(Release::new(tag), None, "{tag:?}");
        }
    }

    #[test]
    fn reads_github() {
        let release = Release::from_json(&json!({"tag_name": "v2.3.0", "draft": false, "prerelease": false, "assets": [
            {"name": "pr2bar-2.3.0-1.x86_64.rpm", "browser_download_url": "https://github.com/denisl78/pr2bar/releases/download/v2.3.0/pr2bar-2.3.0-1.x86_64.rpm"},
            {"name": "pr2bar_2.3.0_amd64.deb", "browser_download_url": "https://github.com/denisl78/pr2bar/releases/download/v2.3.0/pr2bar_2.3.0_amd64.deb"},
            {"name": "evil.deb", "browser_download_url": "https://evil.example/x.deb"}]}))
        .unwrap();
        assert_eq!(release.version(), "2.3.0");
        assert!(release.deb.unwrap().ends_with("pr2bar_2.3.0_amd64.deb"), "the first .deb, and only from GitHub");
        assert!(release.rpm.unwrap().ends_with(".x86_64.rpm"));
        assert_eq!(Release::new("v2.3.0").unwrap().page(), "https://github.com/denisl78/pr2bar/releases/tag/v2.3.0");
        assert_eq!(Release::from_json(&json!({"tag_name": "v9.0.0", "prerelease": true})), None, "pre-releases don't count");
        assert_eq!(Release::from_json(&json!({"tag_name": "v9.0.0", "draft": true})), None, "drafts don't count");
    }
}
