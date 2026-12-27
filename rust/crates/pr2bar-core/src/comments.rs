//! Comments by other people on the pull requests in the list: which are new, and which the user has read.
//! The user's own comments and those of bots never get this far.

use crate::changes::ChangeEvent;
use crate::models::{Snapshot, Timestamp, TrackedPr};
use serde::{Deserialize, Serialize};

/// How many of the newest are kept for each pull request.
pub const KEEP: usize = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Comment {
    pub author: String,
    pub at: Timestamp,
    /// The start of it, on one line.
    pub text: String,
    pub url: String,
    /// True while its thread is unresolved, false once it is resolved. None where the service doesn't tell,
    /// or the comment can't be resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Comment {
    pub fn new(author: Option<&str>, at: Option<Timestamp>, text: &str, url: String) -> Option<Comment> {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut short: String = line.chars().take(200).collect();
        if short.len() < line.len() {
            short.push('…');
        }
        Some(Comment { extra: Default::default(), open: None, author: author.filter(|a| !a.is_empty()).unwrap_or("Someone").into(), at: at?, text: short, url })
    }
}

impl Comment {
    pub fn with_open(self, open: Option<bool>) -> Comment {
        Comment { open, ..self }
    }
}

/// The newest ones, oldest first, and the unresolved ones however old, up to `KEEP` of them.
pub fn newest(mut all: Vec<Comment>) -> Vec<Comment> {
    all.sort_by(|a, b| a.at.total_cmp(&b.at));
    let recent = all.len().saturating_sub(KEEP);
    let mut older_open = 0;
    let mut kept: Vec<Comment> = vec![];
    for (i, c) in all.into_iter().enumerate() {
        let open = c.open == Some(true);
        if i >= recent || (open && older_open < KEEP) {
            older_open += usize::from(i < recent);
            kept.push(c);
        }
    }
    kept
}

/// Comments that couldn't be read this time stay as they were.
pub fn keep_known(pr: &TrackedPr, new: &mut Snapshot) {
    if new.comments.is_none() {
        new.comments = pr.snapshot.as_ref().and_then(|s| s.comments.clone());
    }
}

/// What to say about comments that weren't there before. Whatever is there at the first look counts as read.
pub fn event(pr: &mut TrackedPr, new: &Snapshot) -> Option<ChangeEvent> {
    let comments = new.comments.as_ref()?;
    let last = comments.last().map_or(0.0, |c| c.at);
    let Some(told) = pr.comments_told else {
        pr.comments_told = Some(last);
        pr.comments_seen = Some(last);
        return None;
    };
    pr.comments_told = Some(told.max(last));
    let fresh: Vec<_> = comments.iter().filter(|c| c.at > told).collect();
    let first = fresh.first()?;
    let title = match fresh.len() {
        1 => format!("{} commented", first.author),
        n if fresh.iter().all(|c| c.author == first.author) => format!("{} left {n} comments", first.author),
        n => format!("{n} new comments"),
    };
    let body = [new.title.as_str(), first.text.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
    Some(ChangeEvent { key: pr.key.clone(), url: first.url.clone(), title, subtitle: pr.label(), body })
}

impl TrackedPr {
    /// Comments since the user last opened it.
    pub fn unread(&self) -> &[Comment] {
        let all = self.snapshot.as_ref().and_then(|s| s.comments.as_deref()).unwrap_or(&[]);
        let seen = self.comments_seen.unwrap_or(f64::MAX);
        &all[all.partition_point(|c| c.at <= seen)..]
    }

    /// Comments whose thread is still unresolved.
    pub fn unresolved(&self) -> Vec<&Comment> {
        self.snapshot.as_ref().and_then(|s| s.comments.as_deref()).unwrap_or(&[]).iter().filter(|c| c.open == Some(true)).collect()
    }

    pub fn mark_read(&mut self) {
        if let Some(last) = self.unread().last().map(|c| c.at) {
            self.comments_seen = Some(last);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unresolved_ones_are_kept_however_old() {
        let c = |at: f64, open: Option<bool>| Comment::new(Some("Ana"), Some(at), &format!("c{at}"), String::new()).unwrap().with_open(open);
        let mut all: Vec<Comment> = (0..30).map(|i| c(f64::from(i), Some(false))).collect();
        all[2].open = Some(true);
        all[25].open = Some(true);
        let kept = newest(all);
        assert_eq!(kept.len(), KEEP + 1, "the newest 20, and the old unresolved one");
        assert_eq!(kept[0].text, "c2");
        assert!(kept.windows(2).all(|w| w[0].at <= w[1].at), "oldest first");
    }
}
