use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Service {
    #[default]
    Bitbucket,
    Github,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Github => "GitHub",
            Service::Bitbucket => "Bitbucket",
        }
    }
}

/// A pull request link, from Bitbucket Cloud, GitHub, or a company's own Bitbucket or GitHub server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrLink {
    pub service: Service,
    /// "bitbucket.org", "github.com" or "git.company.com"
    pub host: String,
    /// Data Center only, e.g. "/bitbucket"; usually empty
    pub context_path: String,
    /// workspace, project key, "~user", or GitHub owner
    pub project: String,
    pub slug: String,
    pub number: u64,
}

const PART: &str = r#"[^/\s<>"'|]+"#;

static CLOUD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?i)https?://(?:www\.)?bitbucket\.org/({PART})/({PART})/pull-requests/(\d+)")).unwrap()
});
static SERVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)https?://([a-z0-9.\-]+(?::\d+)?)((?:/{PART})*?)/(projects|users)/({PART})/repos/({PART})/pull-requests/(\d+)"
    ))
    .unwrap()
});
/// github.com, and GitHub Enterprise on any other address.
static GITHUB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?i)https?://(?:www\.)?([a-z0-9.\-]+(?::\d+)?)/({PART})/({PART})/pull/(\d+)")).unwrap()
});

impl PrLink {
    pub fn is_cloud(&self) -> bool {
        self.host == "bitbucket.org"
    }

    pub fn repo(&self) -> String {
        format!("{}/{}", self.project, self.slug)
    }

    pub fn url(&self) -> String {
        if self.service == Service::Github {
            return format!("https://{}/{}/{}/pull/{}", self.host, self.project, self.slug, self.number);
        }
        if self.is_cloud() {
            return format!("https://bitbucket.org/{}/{}/pull-requests/{}", self.project, self.slug, self.number);
        }
        let owner = match self.project.strip_prefix('~') {
            Some(user) => format!("users/{user}"),
            None => format!("projects/{}", self.project),
        };
        format!("https://{}{}/{}/repos/{}/pull-requests/{}", self.host, self.context_path, owner, self.slug, self.number)
    }

    pub fn key(&self) -> String {
        self.url()["https://".len()..].to_lowercase()
    }

    /// Finds every pull request link in any text, in order, without duplicates.
    pub fn find(text: &str) -> Vec<PrLink> {
        let mut hits: Vec<(usize, PrLink)> = Vec::new();

        for c in CLOUD.captures_iter(text) {
            let Ok(number) = c[3].parse() else { continue };
            hits.push((c.get(0).unwrap().start(), PrLink {
                service: Service::Bitbucket,
                host: "bitbucket.org".into(),
                context_path: String::new(),
                project: c[1].into(),
                slug: c[2].into(),
                number,
            }));
        }
        for c in SERVER.captures_iter(text) {
            let Ok(number) = c[6].parse() else { continue };
            let is_user = c[3].eq_ignore_ascii_case("users");
            let owner = &c[4];
            let project = if is_user && !owner.starts_with('~') { format!("~{owner}") } else { owner.to_string() };
            hits.push((c.get(0).unwrap().start(), PrLink {
                service: Service::Bitbucket,
                host: c[1].to_lowercase(),
                context_path: c[2].into(),
                project,
                slug: c[5].into(),
                number,
            }));
        }
        for c in GITHUB.captures_iter(text) {
            let Ok(number) = c[4].parse() else { continue };
            hits.push((c.get(0).unwrap().start(), PrLink {
                service: Service::Github,
                host: c[1].to_lowercase(),
                context_path: String::new(),
                project: c[2].into(),
                slug: c[3].into(),
                number,
            }));
        }
        hits.sort_by_key(|(at, _)| *at);
        let mut seen = HashSet::new();
        hits.into_iter().map(|(_, l)| l).filter(|l| seen.insert(l.key())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_in_text() {
        let text = r#"
Hi! please review <https://bitbucket.org/acme/payments-api/pull-requests/12/fix-login-bug|PR 12> and
https://bitbucket.org/acme/payments-api/pull-requests/12/diff#comment-1 (same one),
https://git.corp.io/projects/OPS/repos/deploy-config/pull-requests/7/overview, also
https://git.corp.io:8443/bitbucket/users/sam/repos/scratch/pull-requests/3.
and [GitHub](https://www.github.com/Acme/web.app/pull/45/files#diff-1), https://ghe.corp.io/platform/infra/pull/6.
Not one: https://bitbucket.org/acme/payments-api/src/main/ https://github.com/a/b/pull/new/fix https://github.com/a/b/issues/3
https://patch-diff.githubusercontent.com/raw/a/b/pull/3.diff
"#;
        let found = PrLink::find(text);
        assert_eq!(found.iter().map(PrLink::url).collect::<Vec<_>>(), [
            "https://bitbucket.org/acme/payments-api/pull-requests/12",
            "https://git.corp.io/projects/OPS/repos/deploy-config/pull-requests/7",
            "https://git.corp.io:8443/bitbucket/users/sam/repos/scratch/pull-requests/3",
            "https://github.com/Acme/web.app/pull/45",
            "https://ghe.corp.io/platform/infra/pull/6",
        ]);
        use Service::*;
        assert_eq!(found.iter().map(|l| l.service).collect::<Vec<_>>(), [Bitbucket, Bitbucket, Bitbucket, Github, Github]);
        assert_eq!(found[3].key(), "github.com/acme/web.app/pull/45", "one key however it is written");
        assert_eq!(found[2].project, "~sam", "personal repo");
        for l in &found {
            assert_eq!(PrLink::find(&l.url()), [l.clone()], "links survive a round trip");
        }
    }
}
