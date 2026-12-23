//! Status changes worth telling the user about.

use crate::json::names;
use crate::link::Service;
use crate::models::{Snapshot, Status, TrackedPr};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeEvent {
    pub key: String,
    pub url: String,
    /// "Ready to merge"
    pub title: String,
    /// "payments-api #12"
    pub subtitle: String,
    /// Pull request title, then the reason
    pub body: String,
}

/// Compares the previous check with the new one. At most one event per pull request per check.
pub fn event(pr: &TrackedPr, new: &Snapshot) -> Option<ChangeEvent> {
    let old = pr.snapshot.as_ref()?; // first check: nothing to compare with
    let before = pr.baseline.unwrap_or(old.status);
    let failed = match pr.service() {
        Service::Github => "Checks failed",
        Service::Gitlab => "Pipeline failed",
        Service::Bitbucket => "Build failed",
    };
    let mut headline: Option<String> = None;

    if new.status != before {
        headline = match new.status {
            Status::Merged => Some("Merged".into()),
            Status::Declined => Some(if pr.service() == Service::Bitbucket { "Declined" } else { "Closed" }.into()),
            Status::Ready => Some("Ready to merge".into()),
            Status::Conflict => Some("Merge conflict".into()),
            Status::Blocked => Some(
                if new.builds.failed > old.builds.failed {
                    failed
                } else if before == Status::Ready {
                    "No longer ready to merge"
                } else if before == Status::Conflict {
                    "Conflict resolved, still blocked"
                } else {
                    "Blocked"
                }
                .into(),
            ),
            Status::Draft => Some("Back to draft".into()),
            Status::Running | Status::Unknown => None, // in-between states
        };
    }
    if headline.is_none() && !new.status.is_final() {
        let new_changes: Vec<String> = new.changes_requested_by.iter().filter(|n| !old.changes_requested_by.contains(n)).cloned().collect();
        let new_approvals: Vec<String> = new.approved_by.iter().filter(|n| !old.approved_by.contains(n)).cloned().collect();
        if new.builds.failed > 0 && old.builds.failed == 0 {
            headline = Some(failed.into());
        } else if !new_changes.is_empty() {
            headline = Some(format!("Changes requested by {}", names(&new_changes)));
        } else if !new_approvals.is_empty() {
            headline = Some(format!("Approved by {}", names(&new_approvals)));
        }
    }
    let headline = headline?;
    let reason = Some(new.summary.clone()).filter(|r| *r != headline && !new.status.is_final());
    let body = [Some(new.title.clone()), reason].into_iter().flatten().collect::<Vec<_>>().join("\n");
    Some(ChangeEvent { key: pr.key.clone(), url: pr.url.clone(), title: headline, subtitle: pr.label(), body })
}

pub fn next_baseline(old: Option<Status>, new: Status) -> Option<Status> {
    if matches!(new, Status::Unknown | Status::Running) { old.or(Some(new)) } else { Some(new) }
}
