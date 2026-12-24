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
    /// For Ubuntu 22.04, whose glibc is too old for the other one.
    pub deb_ubuntu_22_04: Option<String>,
    pub rpm: Option<String>,
}

static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^v[0-9]+\.[0-9]+\.[0-9]+$").unwrap());

/// How the name of the package for Ubuntu 22.04 ends. See packaging/ubuntu-22.04-deb.sh.
const UBUNTU_22_04: &str = "_ubuntu22.04_amd64.deb";

/// Whether /etc/os-release is Ubuntu 22.04's, or of a system made from it, such as Linux Mint 21.
fn is_ubuntu_22_04(os_release: &str) -> bool {
    os_release.lines().any(|line| line.trim().replace('"', "") == "UBUNTU_CODENAME=jammy")
}

fn numbers(version: &str) -> Vec<u64> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

impl Release {
    /// Only tags like v1.2.3.
    pub fn new(tag: &str) -> Option<Release> {
        TAG.is_match(tag).then(|| Release { tag: tag.into(), deb: None, deb_ubuntu_22_04: None, rpm: None })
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
        let asset = |fits: &dyn Fn(&str) -> bool| {
            json["assets"].as_array()?.iter().find_map(|a| {
                let name = a["name"].as_str()?;
                let url = a["browser_download_url"].as_str()?;
                (fits(name) && url.starts_with("https://github.com/")).then(|| url.to_string())
            })
        };
        release.deb = asset(&|name| name.ends_with(".deb") && !name.ends_with(UBUNTU_22_04));
        release.deb_ubuntu_22_04 = asset(&|name| name.ends_with(UBUNTU_22_04));
        release.rpm = asset(&|name| name.ends_with(".rpm"));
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
        if is_ubuntu_22_04(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()) {
            return self.deb_ubuntu_22_04.as_deref();
        }
        if has("dpkg") && self.deb.is_some() {
            return self.deb.as_deref();
        }
        if has("rpm") && self.rpm.is_some() {
            return self.rpm.as_deref();
        }
        None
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
    fn odd_tags_are_refused() {
        for tag in ["1.6.0", "v1.6", "v1.6.0; rm", "v1.6.0\n", "latest"] {
            assert_eq!(Release::new(tag), None, "{tag:?}");
        }
    }

    #[test]
    fn knows_ubuntu_22_04() {
        assert!(is_ubuntu_22_04("ID=ubuntu\nVERSION_ID=\"22.04\"\nUBUNTU_CODENAME=jammy\n"));
        assert!(is_ubuntu_22_04("ID=linuxmint\nVERSION_ID=\"21.3\"\nUBUNTU_CODENAME=jammy"));
        assert!(!is_ubuntu_22_04("ID=ubuntu\nVERSION_ID=\"24.04\"\nUBUNTU_CODENAME=noble\n"));
        assert!(!is_ubuntu_22_04("ID=fedora\nVERSION_ID=43\n"));
    }

    #[test]
    fn reads_github() {
        let release = Release::from_json(&json!({"tag_name": "v2.3.0", "draft": false, "prerelease": false, "assets": [
            {"name": "pr2bar-2.3.0-1.x86_64.rpm", "browser_download_url": "https://github.com/denisl78/pr2bar/releases/download/v2.3.0/pr2bar-2.3.0-1.x86_64.rpm"},
            {"name": "pr2bar_2.3.0_ubuntu22.04_amd64.deb", "browser_download_url": "https://github.com/denisl78/pr2bar/releases/download/v2.3.0/pr2bar_2.3.0_ubuntu22.04_amd64.deb"},
            {"name": "pr2bar_2.3.0_amd64.deb", "browser_download_url": "https://github.com/denisl78/pr2bar/releases/download/v2.3.0/pr2bar_2.3.0_amd64.deb"},
            {"name": "evil.deb", "browser_download_url": "https://evil.example/x.deb"}]}))
        .unwrap();
        assert_eq!(release.version(), "2.3.0");
        assert!(release.deb.unwrap().ends_with("pr2bar_2.3.0_amd64.deb"), "not the one for Ubuntu 22.04, and only from GitHub");
        assert!(release.deb_ubuntu_22_04.unwrap().ends_with("pr2bar_2.3.0_ubuntu22.04_amd64.deb"));
        assert!(release.rpm.unwrap().ends_with(".x86_64.rpm"));
        assert_eq!(Release::new("v2.3.0").unwrap().page(), "https://github.com/denisl78/pr2bar/releases/tag/v2.3.0");
        assert_eq!(Release::from_json(&json!({"tag_name": "v9.0.0", "prerelease": true})), None, "pre-releases don't count");
        assert_eq!(Release::from_json(&json!({"tag_name": "v9.0.0", "draft": true})), None, "drafts don't count");
    }
}
