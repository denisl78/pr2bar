//! Finds the user's own pull requests and the ones that ask for their review, on every connected server.
//! What it found and what the user chose is kept in `found.json`, which only the app uses.

use crate::changes::ChangeEvent;
use crate::client::ServiceError;
use crate::link::{PrLink, Service};
use crate::models::{AppState, Timestamp, now};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;

/// A pull request that isn't in the list: one the user opened, or one that asks for their review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundPr {
    pub key: String,
    pub url: String,
    pub repo: String,
    pub number: u64,
    pub host: String,
    pub title: String,
    pub author: String,
    /// When it was opened or, for a review on GitHub, when it was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    #[serde(default)]
    pub draft: bool,
    /// Reviews only: the user asked for changes, so it is the author's turn.
    #[serde(default)]
    pub changes_asked: bool,
}

impl FoundPr {
    /// None when the link isn't a pull request on the server that was asked.
    pub fn new(
        link: Option<&str>,
        host: &str,
        title: Option<&str>,
        author: Option<&str>,
        since: Option<Timestamp>,
        draft: bool,
        changes_asked: bool,
    ) -> Option<FoundPr> {
        let link = PrLink::find(link?).into_iter().next().filter(|l| l.host == host)?;
        Some(FoundPr {
            key: link.key(),
            url: link.url(),
            repo: link.repo(),
            number: link.number,
            host: host.into(),
            title: title.unwrap_or("Untitled").into(),
            author: author.unwrap_or("").into(),
            since,
            draft,
            changes_asked,
        })
    }
}

/// What to look for. Bitbucket Cloud can only be asked per workspace and per repository.
#[derive(Debug, Clone, PartialEq)]
pub struct Search {
    pub mine: bool,
    pub reviews: bool,
    pub workspaces: Vec<String>,
    pub repos: Vec<String>,
    /// Bitbucket Data Center only.
    pub context_path: String,
}

impl Default for Search {
    fn default() -> Self {
        Search { mine: true, reviews: true, workspaces: vec![], repos: vec![], context_path: String::new() }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Findings {
    pub mine: Vec<FoundPr>,
    pub reviews: Vec<FoundPr>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub mine: Vec<FoundPr>,
    pub reviews: Vec<FoundPr>,
    /// Never offered again: ones that were in the list, or that the user ignored.
    pub known: BTreeSet<String>,
    pub hidden: BTreeSet<String>,
    /// Bitbucket repositories to check besides those in the list.
    pub repos: Vec<String>,
    /// Servers whose reviews were read before. The first answer never notifies.
    pub checked: BTreeSet<String>,
    /// Issues assigned to the user that aren't done, from every connected source.
    pub issues: Vec<crate::issues::Issue>,
    /// Issues seen before, so that only newly assigned ones notify, and sources read before: their first answer never does.
    pub issues_seen: BTreeSet<String>,
    pub issues_checked: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub host: String,
    pub text: String,
    pub needs_scope: bool,
}

pub struct Discovery {
    file: PathBuf,
    pub saved: Saved,
    pub problems: Vec<Problem>,
    /// Show and tell only about ones from the last so many days. 0 for all.
    pub days: u32,
    pub issue_problems: Vec<Problem>,
}

fn by_since(a: &FoundPr) -> f64 {
    a.since.unwrap_or(f64::MIN)
}

impl Discovery {
    pub fn load(directory: impl Into<PathBuf>) -> Discovery {
        let file = directory.into().join("found.json");
        let saved = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        Discovery { file, saved, problems: vec![], days: 0, issue_problems: vec![] }
    }

    /// Older ones are still kept, so that a change of `days` shows at once and loses no choices.
    fn is_recent(&self, pr: &FoundPr) -> bool {
        self.days == 0 || pr.since.is_none_or(|t| t >= now() - f64::from(self.days) * 86400.0)
    }

    // What the page shows

    /// The user's own that aren't in the list, newest first.
    pub fn new_ones(&self) -> Vec<FoundPr> {
        let mut out: Vec<FoundPr> = self.saved.mine.iter().filter(|p| !self.saved.known.contains(&p.key) && self.is_recent(p)).cloned().collect();
        out.sort_by(|a, b| by_since(b).total_cmp(&by_since(a)));
        out
    }

    /// Longest waiting first.
    pub fn reviews(&self) -> Vec<FoundPr> {
        let mut out: Vec<FoundPr> = self.saved.reviews.iter().filter(|p| !self.saved.hidden.contains(&p.key) && self.is_recent(p)).cloned().collect();
        out.sort_by(|a, b| by_since(a).total_cmp(&by_since(b)));
        out
    }

    pub fn waiting(&self) -> Vec<FoundPr> {
        self.reviews().into_iter().filter(|p| !p.changes_asked).collect()
    }

    // What the user does

    pub fn ignore(&mut self, keys: &[String]) {
        self.change(|s| s.known.extend(keys.iter().cloned()));
    }
    pub fn offer_again(&mut self, keys: &[String]) {
        self.change(|s| keys.iter().for_each(|k| _ = s.known.remove(k)));
    }
    pub fn hide(&mut self, keys: &[String]) {
        self.change(|s| s.hidden.extend(keys.iter().cloned()));
    }
    pub fn unhide(&mut self, keys: &[String]) {
        self.change(|s| keys.iter().for_each(|k| _ = s.hidden.remove(k)));
    }
    /// Whatever is in the list now isn't offered again after the user takes it out.
    pub fn remember(&mut self, keys: &[String]) {
        if !keys.iter().all(|k| self.saved.known.contains(k)) {
            self.change(|s| s.known.extend(keys.iter().cloned()));
        }
    }
    pub fn add_repo(&mut self, repo: &str) {
        self.change(|s| {
            if !s.repos.iter().any(|r| r == repo) {
                s.repos.push(repo.into());
                s.repos.sort();
            }
        });
    }
    pub fn remove_repo(&mut self, repo: &str) {
        self.change(|s| s.repos.retain(|r| r != repo));
    }

    fn change(&mut self, body: impl FnOnce(&mut Saved)) {
        body(&mut self.saved);
        if let Ok(data) = serde_json::to_value(&self.saved).and_then(|v| serde_json::to_vec_pretty(&v)) {
            let tmp = self.file.with_extension("json.tmp");
            if std::fs::write(&tmp, data).is_ok() {
                let _ = std::fs::rename(tmp, &self.file);
            }
        }
    }

    /// "workspace/repo" from a Bitbucket link, or typed like that.
    pub fn repo_in(text: &str) -> Option<String> {
        static PATTERNS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
            let part = "([a-z0-9_.{}%-]+)";
            [
                Regex::new(&format!(r"^(?:https?://)?(?:www\.)?bitbucket\.org/{part}/{part}(?:[/?#].*)?$")).unwrap(),
                Regex::new(&format!("^{part}/{part}$")).unwrap(),
            ]
        });
        let clean = text.trim().to_lowercase();
        for pattern in PATTERNS.iter() {
            let Some(c) = pattern.captures(&clean) else { continue };
            if &c[1] == "bitbucket.org" {
                return None;
            }
            let repo = c[2].strip_suffix(".git").unwrap_or(&c[2]);
            return Some(format!("{}/{repo}", &c[1]));
        }
        None
    }

    // Looking

    /// Every repository in the list, and the ones added in Settings.
    pub fn search(&self, state: &AppState, host: &str, mine: bool, reviews: bool) -> Search {
        let here: Vec<_> = state.prs.iter().filter(|p| p.host == host).collect();
        let repos: Vec<String> = if host == "bitbucket.org" {
            here.iter().map(|p| p.repo.to_lowercase()).chain(self.saved.repos.iter().cloned()).collect::<BTreeSet<_>>().into_iter().collect()
        } else {
            vec![]
        };
        let workspaces = repos.iter().filter_map(|r| r.split('/').next().map(str::to_string)).collect::<BTreeSet<_>>().into_iter().collect();
        let context_path = here.first().and_then(|p| PrLink::find(&p.url).into_iter().next()).map(|l| l.context_path).unwrap_or_default();
        Search { mine, reviews, workspaces, repos, context_path }
    }

    /// Every 10 minutes. With more than 50 Bitbucket repositories less often, to stay under 300 requests an hour.
    pub fn interval(searches: &[Search]) -> f64 {
        let most = searches.iter().map(|s| s.repos.len() + s.workspaces.len()).max().unwrap_or(0);
        (most as f64 * 3600.0 / 300.0).max(600.0)
    }

    /// Takes in the answers and returns the pull requests that newly ask for a review.
    /// A server that couldn't be reached keeps what was found before. Servers that aren't in `results` are forgotten.
    pub fn take(
        &mut self,
        results: &BTreeMap<String, Result<Findings, ServiceError>>,
        services: &BTreeMap<String, Service>,
        tracked: &BTreeSet<String>,
        reviews_on: bool,
    ) -> Vec<FoundPr> {
        let mut asked = vec![];
        self.change(|s| {
            s.mine.retain(|p| results.contains_key(&p.host));
            s.reviews.retain(|p| results.contains_key(&p.host));
            s.checked.retain(|h| results.contains_key(h));
            for (host, result) in results {
                let Ok(found) = result else { continue };
                let before: BTreeSet<&String> = s.reviews.iter().filter(|p| !p.changes_asked).map(|p| &p.key).collect();
                if reviews_on && s.checked.contains(host) {
                    asked.extend(
                        found.reviews.iter().filter(|p| !p.changes_asked && !before.contains(&p.key) && !s.hidden.contains(&p.key)).cloned(),
                    );
                }
                s.mine.retain(|p| &p.host != host);
                s.mine.extend(found.mine.iter().cloned());
                s.reviews.retain(|p| &p.host != host);
                s.reviews.extend(found.reviews.iter().cloned());
                if reviews_on {
                    s.checked.insert(host.clone());
                } else {
                    s.checked.remove(host);
                }
                // Forget the choices about pull requests that are no longer open.
                let prefix = format!("{host}/");
                let mine: BTreeSet<&String> = found.mine.iter().map(|p| &p.key).collect();
                let reviews: BTreeSet<&String> = found.reviews.iter().map(|p| &p.key).collect();
                s.known.retain(|k| !k.starts_with(&prefix) || mine.contains(k) || tracked.contains(k));
                s.hidden.retain(|k| !k.starts_with(&prefix) || reviews.contains(k));
            }
        });
        self.problems = results
            .iter()
            .filter_map(|(host, result)| {
                let error = result.as_ref().err()?;
                let needs_scope = *error == ServiceError::NeedsUserScope;
                let service = if needs_scope { Service::Bitbucket } else { services.get(host).copied().unwrap_or_default() };
                Some(Problem { host: host.clone(), text: error.message(service), needs_scope })
            })
            .collect();
        asked.retain(|p| self.is_recent(p));
        asked
    }

    /// Takes in the issues from each source and returns the newly assigned ones. A source that couldn't be reached
    /// keeps what was found before; sources that aren't in `results` are forgotten.
    pub fn take_issues(&mut self, results: &BTreeMap<String, Result<Vec<crate::issues::Issue>, ServiceError>>) -> Vec<crate::issues::Issue> {
        let mut new = vec![];
        self.change(|s| {
            s.issues.retain(|i| results.contains_key(&i.host));
            s.issues_checked.retain(|h| results.contains_key(h));
            for (host, result) in results {
                let Ok(found) = result else { continue };
                if s.issues_checked.contains(host) {
                    new.extend(found.iter().filter(|i| !s.issues_seen.contains(&i.key)).cloned());
                }
                s.issues.retain(|i| &i.host != host);
                s.issues.extend(found.iter().cloned());
                s.issues_checked.insert(host.clone());
            }
            s.issues_seen = s.issues.iter().map(|i| i.key.clone()).collect();
            s.issues.sort_by(|a, b| b.updated.unwrap_or(0.0).total_cmp(&a.updated.unwrap_or(0.0)));
        });
        self.issue_problems = results
            .iter()
            .filter_map(|(host, r)| r.as_ref().err().map(|e| Problem { host: host.clone(), text: e.message(Service::Bitbucket).replace("Bitbucket", host), needs_scope: false }))
            .collect();
        new
    }

    pub fn issue_events(assigned: &[crate::issues::Issue]) -> Vec<ChangeEvent> {
        if assigned.len() > 3 {
            return vec![ChangeEvent {
                key: "pr2bar".into(),
                url: String::new(),
                title: format!("{} issues assigned to you", assigned.len()),
                subtitle: String::new(),
                body: assigned.iter().take(3).map(|i| i.title.clone()).collect::<Vec<_>>().join("\n"),
            }];
        }
        assigned
            .iter()
            .map(|i| ChangeEvent {
                key: i.key.clone(),
                url: i.url.clone(),
                title: "Assigned to you".into(),
                subtitle: if i.id.starts_with('#') { format!("{} {}", i.project.rsplit('/').next().unwrap_or(&i.project), i.id) } else { i.id.clone() },
                body: i.title.clone(),
            })
            .collect()
    }

    pub fn events(asked: &[FoundPr]) -> Vec<ChangeEvent> {
        if asked.len() > 3 {
            return vec![ChangeEvent {
                key: "pr2bar".into(),
                url: String::new(),
                title: format!("{} pull requests need your review", asked.len()),
                subtitle: String::new(),
                body: asked.iter().take(3).map(|p| p.title.clone()).collect::<Vec<_>>().join("\n"),
            }];
        }
        asked
            .iter()
            .map(|p| ChangeEvent {
                key: p.key.clone(),
                url: p.url.clone(),
                title: "Review requested".into(),
                subtitle: format!("{} #{}", p.repo.rsplit('/').next().unwrap_or(&p.repo), p.number),
                body: if p.author.is_empty() { p.title.clone() } else { format!("{}\nBy {}", p.title, p.author) },
            })
            .collect()
    }
}

/// Bitbucket writes 2026-01-02T10:00:00.123456+00:00 and GitHub and GitLab 2026-01-02T10:00:00Z. All are in UTC.
pub fn service_date(text: Option<&str>) -> Option<Timestamp> {
    let t = text?.get(..19)?;
    let num = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || &t[4..5] != "-" || &t[10..11] != "T" {
        return None;
    }
    // Days since 1970 in the proleptic Gregorian calendar.
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + hh * 3600 + mm * 60 + ss) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(service_date(Some("2026-01-02T10:00:00.123456+00:00")), Some(1767348000.0));
        assert_eq!(service_date(Some("2026-01-03T10:00:00Z")), Some(1767434400.0));
        assert_eq!(service_date(Some("1970-01-01T00:00:00Z")), Some(0.0));
        assert_eq!(service_date(Some("2024-02-29T12:00:00Z")), Some(1709208000.0), "leap day");
        assert_eq!(service_date(Some("soon")), None);
    }

    #[test]
    fn repository_links() {
        let got: Vec<Option<String>> = ["https://bitbucket.org/Acme/Gateway/src/main/", "acme/gateway", "https://bitbucket.org/acme/gateway.git", "bitbucket.org/acme", "https://github.com/a/b", "hello"]
            .iter()
            .map(|t| Discovery::repo_in(t))
            .collect();
        let want = [Some("acme/gateway"), Some("acme/gateway"), Some("acme/gateway"), None, None, None].map(|o| o.map(String::from));
        assert_eq!(got, want);
    }
}
