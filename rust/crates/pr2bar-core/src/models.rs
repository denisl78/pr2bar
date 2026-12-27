//! The list as it is saved in `prs.json`. The field names and date format match the Swift app,
//! so both can use the same file: every field Swift requires is always written.

use crate::comments::Comment;
use crate::link::{PrLink, Service};
use crate::session::AgentSession;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970, as Swift's `.secondsSince1970` writes them.
pub type Timestamp = f64;

pub fn now() -> Timestamp {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The one status shown for a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ready,
    Running,
    Blocked,
    Conflict,
    Draft,
    Merged,
    Declined,
    Unknown,
}

impl Status {
    /// Merged, declined or closed.
    pub fn is_final(self) -> bool {
        matches!(self, Status::Merged | Status::Declined)
    }

    /// Can it be merged right now? None means the service could not say.
    pub fn mergeable(self) -> Option<bool> {
        match self {
            Status::Ready => Some(true),
            Status::Unknown => None,
            _ => Some(false),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ready => "ready",
            Status::Running => "running",
            Status::Blocked => "blocked",
            Status::Conflict => "conflict",
            Status::Draft => "draft",
            Status::Merged => "merged",
            Status::Declined => "declined",
            Status::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    Pass,
    Fail,
    Pending,
    Unknown,
    Skipped,
}

impl CheckState {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckState::Pass => "pass",
            CheckState::Fail => "fail",
            CheckState::Pending => "pending",
            CheckState::Unknown => "unknown",
            CheckState::Skipped => "skipped",
        }
    }
}

/// One line of the merge check list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub label: String,
    pub state: CheckState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// True when this check is what currently prevents merging.
    pub blocking: bool,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// One build: a Bitbucket build status, a GitHub check run or status, or a GitLab pipeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildRun {
    pub name: String,
    pub state: CheckState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl BuildRun {
    /// Only web links: anything else the service sends is dropped.
    pub fn new(name: &str, state: CheckState, url: Option<&str>) -> BuildRun {
        let url = url.map(str::trim).filter(|u| (u.starts_with("https://") || u.starts_with("http://")) && !u.contains(char::is_whitespace)).map(str::to_string);
        BuildRun { name: if name.trim().is_empty() { "Build".into() } else { name.trim().into() }, state, url, extra: Default::default() }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Builds {
    #[serde(default)]
    pub passed: u32,
    #[serde(default)]
    pub failed: u32,
    #[serde(default)]
    pub running: u32,
}

impl Builds {
    pub fn total(&self) -> u32 {
        self.passed + self.failed + self.running
    }
}

/// What the service said about a pull request the last time it was checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub title: String,
    pub author: String,
    pub source_branch: String,
    pub target_branch: String,
    pub status: Status,
    pub summary: String,
    pub checks: Vec<Check>,
    pub builds: Builds,
    pub approved_by: Vec<String>,
    pub changes_requested_by: Vec<String>,
    pub fetched_at: Timestamp,
    /// When the pull request itself last changed on the service: a commit, a comment, a review or its description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
    /// The newest commit, so a merge never includes code the user hasn't seen the status of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// GitHub and GitLab: how the Merge button merges it: "merge", "squash", "rebase" or "queue".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_method: Option<String>,
    /// Set when it is behind its target branch and has to be brought up to date first, and the service can do that:
    /// "merge" puts the target branch into it, "rebase" moves its commits on top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<String>,
    /// The newest comments by other people, oldest first. None when they couldn't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<Vec<Comment>>,
    /// Each build or check run of the newest commit, with a link to it where the service gives one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub build_runs: Vec<BuildRun>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedPr {
    pub key: String,
    pub url: String,
    pub repo: String,
    pub number: u64,
    pub host: String,
    #[serde(rename = "groupID", default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    pub added_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    /// Why the last check failed. The previous snapshot is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The last definite status, so a brief "unknown" or "running" never causes a repeat notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Status>,
    /// The coding agent session it was added from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<AgentSession>,
    /// The pull request that has to be merged before this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// When the newest comment was written that a notification could tell about. None before the first look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments_told: Option<Timestamp>,
    /// When the newest comment was written that the user has read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments_seen: Option<Timestamp>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    /// Since when the service has said it isn't there: deleted, or out of the token's reach. None once it is seen again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_since: Option<Timestamp>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// How long one has to be missing before it counts as gone, like a closed one. A token that lost access for a
/// moment gets this long to get it back.
pub const GONE_AFTER: f64 = 24.0 * 3600.0;

impl TrackedPr {
    /// When it counted as gone, if it does: a day after the service first said it isn't there.
    pub fn gone_at(&self) -> Option<Timestamp> {
        self.missing_since.map(|t| t + GONE_AFTER).filter(|at| *at <= now())
    }

    /// Merged, declined, or gone.
    pub fn is_finished(&self) -> bool {
        self.status().is_some_and(Status::is_final) || self.gone_at().is_some()
    }

    /// "payments-api #12"
    pub fn label(&self) -> String {
        format!("{} #{}", self.repo.rsplit('/').next().unwrap_or(&self.repo), self.number)
    }

    pub fn service(&self) -> Service {
        PrLink::find(&self.url).first().map(|l| l.service).unwrap_or_default()
    }

    pub fn status(&self) -> Option<Status> {
        self.snapshot.as_ref().map(|s| s.status)
    }

    /// Nothing more can happen to it, so it isn't checked again. Closed ones on GitHub and GitLab can be reopened.
    pub fn is_settled(&self) -> bool {
        match self.status() {
            Some(s) if s.is_final() => s == Status::Merged || self.service() == Service::Bitbucket,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub collapsed: bool,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub interval_seconds: u32,
    pub notifications: bool,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { extra: Default::default(), interval_seconds: 120, notifications: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub version: u32,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub prs: Vec<TrackedPr>,
    #[serde(default)]
    pub settings: Settings,
    /// Set by the MCP server to ask the running app for an immediate check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_requested_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_refresh: Option<Timestamp>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for AppState {
    fn default() -> Self {
        AppState { extra: Default::default(), version: 1, groups: vec![], prs: vec![], settings: Settings::default(), refresh_requested_at: None, last_refresh: None }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Removed {
    pub groups: Vec<Group>,
    pub prs: Vec<TrackedPr>,
}

impl Removed {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.prs.is_empty()
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct AddResult {
    pub added: Vec<String>,
    pub moved: Vec<String>,
    pub unchanged: Vec<String>,
}

// Edits shared by the app and the MCP server.
impl AppState {
    pub fn add(&mut self, links: &[PrLink], group_id: Option<&str>, session: Option<&AgentSession>) -> AddResult {
        let mut result = AddResult::default();
        for link in links {
            let key = link.key();
            if let Some(pr) = self.prs.iter_mut().find(|p| p.key == key) {
                match group_id {
                    Some(g) if pr.group_id.as_deref() != Some(g) => {
                        pr.group_id = Some(g.to_string());
                        result.moved.push(key);
                    }
                    _ => result.unchanged.push(key),
                }
            } else {
                self.prs.push(TrackedPr { extra: Default::default(), missing_since: None,
                    key: key.clone(),
                    url: link.url(),
                    repo: link.repo(),
                    number: link.number,
                    host: link.host.clone(),
                    group_id: group_id.map(str::to_string),
                    added_at: now(),
                    snapshot: None,
                    error: None,
                    baseline: None,
                    session: session.cloned(),
                    after: None,
                    comments_told: None,
                    comments_seen: None,
                });
                result.added.push(key);
            }
        }
        result
    }

    pub fn move_prs(&mut self, keys: &[String], group_id: Option<&str>) {
        for pr in self.prs.iter_mut().filter(|p| keys.contains(&p.key)) {
            pr.group_id = group_id.map(str::to_string);
        }
    }

    pub fn remove(&mut self, keys: &[String]) -> Removed {
        let (gone, kept) = std::mem::take(&mut self.prs).into_iter().partition(|p| keys.contains(&p.key));
        self.prs = kept;
        Removed { groups: vec![], prs: gone }
    }

    /// Takes these finished ones out of the list, and the groups that they leave empty. Groups that were
    /// empty already stay: someone may be about to fill them.
    pub fn remove_finished(&mut self, keys: &[String]) -> Removed {
        let emptied: Vec<String> = self
            .groups
            .iter()
            .filter(|g| {
                let mut members = self.prs.iter().filter(|p| p.group_id.as_ref() == Some(&g.id)).peekable();
                members.peek().is_some() && members.all(|p| keys.contains(&p.key))
            })
            .map(|g| g.id.clone())
            .collect();
        let mut removed = self.remove(keys);
        let (gone, kept) = std::mem::take(&mut self.groups).into_iter().partition(|g| emptied.contains(&g.id));
        self.groups = kept;
        removed.groups = gone;
        removed
    }

    /// The merged and declined ones that can go. In a group they stay until each of it is merged or declined: until
    /// then they show how far it is.
    pub fn done(&self) -> Vec<String> {
        let finished = |p: &TrackedPr| p.is_finished();
        let whole = |id: &String| self.prs.iter().filter(|p| p.group_id.as_ref() == Some(id)).all(finished);
        self.prs.iter().filter(|p| finished(p) && p.group_id.as_ref().is_none_or(whole)).map(|p| p.key.clone()).collect()
    }

    /// Merged, declined and gone ones that ended before `cutoff`, in a group or not.
    pub fn finished_before(&self, cutoff: Timestamp) -> Vec<String> {
        self.prs
            .iter()
            .filter(|p| {
                // When it changed last, which for a merged or closed one is about when it ended; else when it was seen so.
                let ended = p.snapshot.as_ref().filter(|_| p.status().is_some_and(Status::is_final)).map(|s| s.updated_at.unwrap_or(s.fetched_at));
                ended.or(p.gone_at()).is_some_and(|at| at <= cutoff)
            })
            .map(|p| p.key.clone())
            .collect()
    }

    /// Removes a group. Its pull requests are removed too, or kept without a group.
    pub fn remove_group(&mut self, id: &str, keep_prs: bool) -> Removed {
        let Some(pos) = self.groups.iter().position(|g| g.id == id) else { return Removed::default() };
        let group = self.groups.remove(pos);
        if keep_prs {
            for pr in self.prs.iter_mut().filter(|p| p.group_id.as_deref() == Some(id)) {
                pr.group_id = None;
            }
            return Removed::default();
        }
        let (members, kept) = std::mem::take(&mut self.prs).into_iter().partition(|p| p.group_id.as_deref() == Some(id));
        self.prs = kept;
        Removed { groups: vec![group], prs: members }
    }

    pub fn restore(&mut self, removed: Removed) {
        for g in removed.groups {
            if !self.groups.iter().any(|x| x.id == g.id) {
                self.groups.push(g);
            }
        }
        for mut p in removed.prs {
            if self.prs.iter().any(|x| x.key == p.key) {
                continue;
            }
            if let Some(id) = &p.group_id {
                if !self.groups.iter().any(|g| &g.id == id) {
                    p.group_id = None;
                }
            }
            self.prs.push(p);
        }
    }

    // Merge order

    /// The pull request this one still waits for. Nothing once that is merged or no longer in the list.
    pub fn blocker(&self, pr: &TrackedPr) -> Option<&TrackedPr> {
        let key = pr.after.as_ref()?;
        if pr.status().is_some_and(Status::is_final) {
            return None;
        }
        self.prs.iter().find(|p| &p.key == key).filter(|first| first.status() != Some(Status::Merged))
    }

    pub fn is_ready(&self, pr: &TrackedPr) -> bool {
        pr.status() == Some(Status::Ready) && pr.missing_since.is_none() && self.blocker(pr).is_none()
    }

    /// Returns false, and changes nothing, if the two would end up waiting for each other.
    pub fn set_after(&mut self, key: &str, first: Option<&str>) -> bool {
        let Some(i) = self.prs.iter().position(|p| p.key == key) else { return false };
        let mut next = first.map(str::to_string);
        let mut seen = HashSet::new();
        while let Some(k) = next {
            if !seen.insert(k.clone()) {
                break;
            }
            if k == key {
                return false;
            }
            next = self.prs.iter().find(|p| p.key == k).and_then(|p| p.after.clone());
        }
        if let Some(f) = first {
            if !self.prs.iter().any(|p| p.key == f) {
                return false;
            }
        }
        self.prs[i].after = first.map(str::to_string);
        true
    }

    pub fn group_named(&self, name: &str) -> Option<&Group> {
        let wanted = name.trim().to_lowercase();
        self.groups.iter().find(|g| g.name.to_lowercase() == wanted)
    }

    /// Finds the group with this name, or creates it. Returns None for an empty name.
    pub fn group_id_named(&mut self, name: &str) -> Option<String> {
        let clean = name.trim();
        if clean.is_empty() {
            return None;
        }
        if let Some(found) = self.group_named(clean) {
            return Some(found.id.clone());
        }
        let id = uuid::Uuid::new_v4().to_string().to_uppercase();
        self.groups.push(Group { extra: Default::default(), id: id.clone(), name: clean.to_string(), collapsed: false });
        Some(id)
    }

    /// Accepts a link, "repo#12", "workspace/repo#12", or GitLab's "repo!12".
    pub fn keys_matching(&self, reference: &str) -> Vec<String> {
        let links = PrLink::find(reference);
        if !links.is_empty() {
            return links.iter().map(PrLink::key).filter(|k| self.prs.iter().any(|p| &p.key == k)).collect();
        }
        let r = reference.trim().to_lowercase().replacen('!', "#", 1);
        self.prs
            .iter()
            .filter(|p| {
                let full = format!("{}#{}", p.repo, p.number).to_lowercase();
                full == r || full.ends_with(&format!("/{r}"))
            })
            .map(|p| p.key.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(urls: &[&str]) -> AppState {
        let mut s = AppState::default();
        s.add(&PrLink::find(&urls.join(" ")), None, None);
        s
    }

    #[test]
    fn merge_order() {
        let mut s = state_with(&["https://github.com/acme/web/pull/21", "https://github.com/acme/web/pull/22", "https://github.com/acme/web/pull/23"]);
        let [a, b, c] = ["21", "22", "23"].map(|n| format!("github.com/acme/web/pull/{n}"));
        assert!(s.set_after(&b, Some(&a)), "set");
        assert!(s.set_after(&c, Some(&b)), "a chain");
        assert!(!s.set_after(&a, Some(&c)), "no circles");
        assert!(!s.set_after(&a, Some(&a)), "not itself");
        let pr_b = s.prs[1].clone();
        assert_eq!(s.blocker(&pr_b).map(|p| p.key.as_str()), Some(a.as_str()));
    }

    #[test]
    fn groups_and_references() {
        let mut s = AppState::default();
        let id = s.group_id_named(" Login ").unwrap();
        assert_eq!(s.group_id_named("login"), Some(id.clone()), "names ignore case");
        assert_eq!(s.group_id_named("  "), None);
        s.add(&PrLink::find("https://bitbucket.org/acme/api/pull-requests/1"), Some(&id), None);
        assert_eq!(s.keys_matching("api#1"), ["bitbucket.org/acme/api/pull-requests/1"]);
        assert_eq!(s.keys_matching("acme/api#1").len(), 1);
        assert_eq!(s.keys_matching("api!1").len(), 1, "as GitLab writes it");
        assert!(s.keys_matching("api#2").is_empty());
        let removed = s.remove_group(&id, false);
        assert!(s.prs.is_empty() && s.groups.is_empty());
        s.restore(removed);
        assert_eq!((s.prs.len(), s.groups.len()), (1, 1), "undo");
    }
}
