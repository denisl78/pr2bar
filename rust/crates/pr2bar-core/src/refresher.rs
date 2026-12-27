//! Checks pull requests and records what changed.

use crate::changes::{self, ChangeEvent};
use crate::client::{Client, MergeAnswer, ServiceError};
use crate::comments;
use crate::link::{PrLink, Service};
use crate::models::{AppState, Snapshot, Status, TrackedPr, now};
use crate::store::Store;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::Mutex;

#[derive(Debug, Default)]
pub struct Outcome {
    pub events: Vec<ChangeEvent>,
    /// New comments, at most one event per pull request.
    pub comments: Vec<ChangeEvent>,
    /// Some were left for later because a server asked to slow down: check again this many seconds from now.
    pub check_again_in: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    Merged,
    Accepted,
    Stopped(String),
    NeedsScope(String),
}

pub struct Refresher {
    pub client: Client,
    /// Hosts whose request limit was reached, and when to ask them again. Others carry on.
    pub paused_until: Mutex<HashMap<String, f64>>,
    /// Hosts that refused only extra details, such as merge checks, and until when.
    pub details_paused_until: Mutex<HashMap<String, f64>>,
}

/// How many pull requests are checked at once.
const AT_ONCE: usize = 4;

/// Bitbucket Cloud turns away bursts with 429 long before its hourly limit, so it gets fewer at a time.
fn at_once_on(host: &str) -> usize {
    if host == "bitbucket.org" { 2 } else { AT_ONCE }
}

impl Refresher {
    pub fn new(client: Client) -> Refresher {
        Refresher { client, paused_until: Mutex::new(HashMap::new()), details_paused_until: Mutex::new(HashMap::new()) }
    }

    /// Bitbucket Cloud allows roughly 1,000 requests an hour and a check costs three per open pull request.
    /// GitHub allows 5,000 and a check costs one or two. Long lists are checked a little less often, which
    /// stays under 600 an hour for Bitbucket and 2,000 for GitHub. GitLab allows 2,000 a minute, so it needs no care.
    pub fn interval(state: &AppState) -> f64 {
        let open: Vec<&TrackedPr> = state.prs.iter().filter(|p| !p.is_settled()).collect();
        let count = |service: Service| open.iter().filter(|p| p.service() == service).count() as f64;
        let (github, bitbucket) = (count(Service::Github), count(Service::Bitbucket));
        (state.settings.interval_seconds as f64).max(bitbucket * 3.0 * 3600.0 / 600.0).max(github * 2.0 * 3600.0 / 2000.0)
    }

    fn paused(&self) -> std::sync::MutexGuard<'_, HashMap<String, f64>> {
        self.paused_until.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `only_new` checks just the pull requests that have never been checked.
    pub fn run(&self, store: &Store, only_new: bool) -> io::Result<Outcome> {
        let targets: Vec<TrackedPr> = store
            .read()?
            .prs
            .into_iter()
            .filter(|p| if only_new { p.snapshot.is_none() && p.error.is_none() } else { !p.is_settled() || needs_date(p) })
            .collect();
        // The ones that waited longest first, so that a server's limit never leaves the same ones out every time.
        let mut targets = targets;
        targets.sort_by(|a, b| {
            let at = |p: &TrackedPr| p.snapshot.as_ref().map_or(0.0, |s| s.fetched_at);
            at(a).total_cmp(&at(b))
        });
        let started = now();
        let mut results: HashMap<String, Result<Snapshot, ServiceError>> = HashMap::new();
        let mut waiting: VecDeque<(String, String, PrLink)> = VecDeque::new();
        for pr in &targets {
            let Some(link) = PrLink::find(&pr.url).into_iter().next() else {
                results.insert(pr.key.clone(), Err(ServiceError::BadAnswer));
                continue;
            };
            match self.paused().get(&link.host) {
                Some(until) if *until > now() => {
                    results.insert(pr.key.clone(), Err(ServiceError::RateLimited(until - now())));
                }
                _ => waiting.push_back((pr.key.clone(), pr.host.clone(), link)),
            }
        }

        // The queue, and how many are under way per host.
        let queue = Mutex::new((waiting, HashMap::<String, usize>::new()));
        let found = Mutex::new(Vec::new());
        let next = || loop {
            let mut q = queue.lock().unwrap();
            let (waiting, busy) = &mut *q;
            if waiting.is_empty() {
                return None;
            }
            let free = waiting.iter().position(|(_, host, _)| busy.get(host).copied().unwrap_or(0) < at_once_on(host));
            if let Some(i) = free {
                let item = waiting.remove(i).unwrap();
                *busy.entry(item.1.clone()).or_default() += 1;
                return Some(item);
            }
            drop(q);
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let done = |host: &str| {
            if let Some(n) = queue.lock().unwrap().1.get_mut(host) {
                *n -= 1;
            }
        };
        std::thread::scope(|s| {
            for _ in 0..AT_ONCE {
                s.spawn(|| {
                    while let Some((key, host, link)) = next() {
                        // A host may have reached its limit while this one waited.
                        if let Some(until) = self.paused().get(&host).filter(|u| **u > now()) {
                            found.lock().unwrap().push((key, Err(ServiceError::RateLimited(until - now()))));
                            done(&host);
                            continue;
                        }
                        let details = self.details_paused_until.lock().unwrap().get(&host).copied().filter(|u| *u > now());
                        if let Some(until) = details {
                            found.lock().unwrap().push((key, Err(ServiceError::DetailsLimited(until - now()))));
                            done(&host);
                            continue;
                        }
                        let result = self.client.snapshot(&link);
                        if let Err(ServiceError::RateLimited(wait)) = &result {
                            let mut paused = self.paused();
                            let until = paused.get(&host).copied().unwrap_or(0.0).max(now() + wait);
                            paused.insert(host.clone(), until);
                        }
                        if let Err(ServiceError::DetailsLimited(wait)) = &result {
                            let mut paused = self.details_paused_until.lock().unwrap();
                            let until = paused.get(&host).copied().unwrap_or(0.0).max(now() + wait.max(60.0));
                            paused.insert(host.clone(), until);
                        }
                        found.lock().unwrap().push((key, result));
                        done(&host);
                    }
                });
            }
        });
        results.extend(found.into_inner().unwrap());

        let mut outcome = Outcome::default();
        store.edit(|state| {
            let waited: HashSet<String> = state.prs.iter().filter(|p| state.blocker(p).is_some()).map(|p| p.key.clone()).collect();
            for pr in state.prs.iter_mut() {
                let Some(result) = results.remove(&pr.key) else { continue };
                // A merged or closed one, checked once for its date: nothing else about it changes.
                if pr.is_settled() {
                    if let Some(snapshot) = pr.snapshot.as_mut() {
                        snapshot.updated_at = result.ok().and_then(|new| new.updated_at).or(Some(snapshot.fetched_at));
                    }
                    continue;
                }
                // A merge finished while this check was under way: its answer is newer.
                if pr.snapshot.as_ref().is_some_and(|s| s.fetched_at > started) {
                    continue;
                }
                match result {
                    Ok(mut snapshot) => {
                        comments::keep_known(pr, &mut snapshot);
                        outcome.comments.extend(comments::event(pr, &snapshot));
                        if let Some(event) = changes::event(pr, &snapshot) {
                            outcome.events.push(event);
                        }
                        pr.baseline = changes::next_baseline(pr.baseline, snapshot.status);
                        pr.snapshot = Some(snapshot);
                        pr.error = None;
                        pr.missing_since = None;
                    }
                    // Left for the next check, soon. One that was never checked says why it has no status yet.
                    Err(ServiceError::DetailsLimited(wait)) => {
                        let soonest = outcome.check_again_in.map_or(wait.max(60.0), |w| w.min(wait.max(60.0)));
                        outcome.check_again_in = Some(soonest);
                        // One checked before keeps its last status, and no older error.
                        pr.error = pr.snapshot.is_none().then(|| ServiceError::DetailsLimited(wait).message(pr.service()));
                    }
                    Err(e) => {
                        if e == ServiceError::NotFound {
                            pr.missing_since.get_or_insert(now());
                        }
                        pr.error = Some(e.message(pr.service()));
                    }
                }
            }
            // "Ready to merge" comes only when it's its turn: when the one it waits for is merged.
            outcome.events.retain(|e| {
                !(e.title == "Ready to merge" && state.prs.iter().any(|p| p.key == e.key && state.blocker(p).is_some()))
            });
            for pr in state.prs.iter().filter(|p| waited.contains(&p.key) && state.is_ready(p)) {
                if outcome.events.iter().any(|e| e.key == pr.key) {
                    continue;
                }
                let first = state.prs.iter().find(|p| Some(&p.key) == pr.after.as_ref());
                let body = [pr.snapshot.as_ref().map(|s| s.title.clone()), first.map(|f| format!("{} is merged", f.label()))];
                outcome.events.push(ChangeEvent {
                    key: pr.key.clone(),
                    url: pr.url.clone(),
                    title: "Ready to merge".into(),
                    subtitle: pr.label(),
                    body: body.into_iter().flatten().collect::<Vec<_>>().join("\n"),
                });
            }
            // Say so once when the last pull request of a group is merged.
            let mut announced = HashSet::new();
            for e in outcome.events.iter_mut().rev() {
                let Some(pr) = state.prs.iter().find(|p| p.key == e.key) else { continue };
                if pr.status() != Some(Status::Merged) {
                    continue;
                }
                let Some(note) = group_done(state, pr) else { continue };
                if announced.insert(pr.group_id.clone().unwrap_or_default()) {
                    e.body += &format!("\n{note}");
                }
            }
            if !only_new {
                state.last_refresh = Some(now());
            }
            Ok::<_, io::Error>(())
        })?;
        Ok(outcome)
    }

    /// Merges one pull request, but only if it still is what the user confirmed:
    /// same newest commit, same target branch, and ready. Checks it again right before merging.
    pub fn merge(&self, store: &Store, key: &str, head: Option<&str>, target: &str) -> io::Result<MergeOutcome> {
        let state = store.read()?;
        let Some(pr) = state.prs.iter().find(|p| p.key == key) else { return Ok(MergeOutcome::Stopped("It is no longer in the list".into())) };
        let Some(link) = PrLink::find(&pr.url).into_iter().next() else {
            return Ok(MergeOutcome::Stopped("It is no longer in the list".into()));
        };
        if let Some(first) = state.blocker(pr) {
            return Ok(MergeOutcome::Stopped(format!("Not merged, {} has to be merged first", first.label())));
        }
        let attempt = || -> Result<Result<MergeOutcome, ServiceError>, io::Error> {
            let now = match self.client.snapshot(&link) {
                Ok(s) => s,
                Err(e) => return Ok(Err(e)),
            };
            record(store, &now, key)?;
            if now.status == Status::Merged {
                return Ok(Ok(MergeOutcome::Stopped("It was already merged".into())));
            }
            if now.status != Status::Ready {
                return Ok(Ok(MergeOutcome::Stopped(format!("Not merged, it changed: {}", now.summary))));
            }
            if now.head.as_deref() != head || now.target_branch != target {
                return Ok(Ok(MergeOutcome::Stopped("Not merged, it was updated since you last looked. Review it, then merge again".into())));
            }
            let answer = match self.client.merge(&link, now.head.as_deref()) {
                Ok(a) => a,
                Err(e) => return Ok(Err(e)),
            };
            if let Ok(after) = self.client.snapshot(&link) {
                record(store, &after, key)?;
                if after.status == Status::Merged {
                    return Ok(Ok(MergeOutcome::Merged));
                }
            }
            Ok(Ok(if answer == MergeAnswer::Merged { MergeOutcome::Merged } else { MergeOutcome::Accepted }))
        };
        match attempt()? {
            Ok(outcome) => Ok(outcome),
            Err(ServiceError::MergeNeedsScope) => Ok(MergeOutcome::NeedsScope(ServiceError::MergeNeedsScope.message(link.service))),
            Err(error) => {
                if let Ok(after) = self.client.snapshot(&link) {
                    record(store, &after, key)?;
                    if after.status == Status::Merged {
                        return Ok(MergeOutcome::Merged);
                    }
                }
                Ok(MergeOutcome::Stopped(error.message(link.service)))
            }
        }
    }

    /// Declines one pull request, or closes it on GitHub and GitLab, if it is still open. Checks it again first.
    /// None means it is declined. Otherwise, why not.
    pub fn decline(&self, store: &Store, key: &str) -> io::Result<Option<String>> {
        let state = store.read()?;
        let link = state.prs.iter().find(|p| p.key == key).and_then(|p| PrLink::find(&p.url).into_iter().next());
        let Some(link) = link else { return Ok(Some("It is no longer in the list".into())) };
        let now = match self.client.snapshot(&link) {
            Ok(s) => s,
            Err(e) => return Ok(Some(e.message(link.service))),
        };
        record(store, &now, key)?;
        if now.status.is_final() {
            return Ok(Some(format!("It was already {}", now.status.as_str())));
        }
        let problem = self.client.decline(&link).err().map(|e| e.message(link.service));
        if let Ok(after) = self.client.snapshot(&link) {
            record(store, &after, key)?;
            if after.status == Status::Declined {
                return Ok(None);
            }
        }
        Ok(problem)
    }

    /// Brings one pull request up to date with its target branch, if it still is what the user confirmed.
    /// None means the service took it on. Otherwise, why not.
    pub fn update(&self, store: &Store, key: &str, head: Option<&str>, target: &str) -> io::Result<Option<String>> {
        let state = store.read()?;
        let link = state.prs.iter().find(|p| p.key == key).and_then(|p| PrLink::find(&p.url).into_iter().next());
        let Some(link) = link else { return Ok(Some("It is no longer in the list".into())) };
        let now = match self.client.snapshot(&link) {
            Ok(s) => s,
            Err(e) => return Ok(Some(e.message(link.service))),
        };
        record(store, &now, key)?;
        let Some(head) = head.filter(|_| now.update.is_some()) else {
            return Ok(Some(format!("Not updated, it changed: {}", now.summary)));
        };
        if now.head.as_deref() != Some(head) || now.target_branch != target {
            return Ok(Some("Not updated, it changed since you last looked. Try again".into()));
        }
        let problem = self.client.update(&link, head).err().map(|e| e.message(link.service));
        if let Ok(after) = self.client.snapshot(&link) {
            record(store, &after, key)?;
        }
        Ok(problem)
    }
}

fn record(store: &Store, snapshot: &Snapshot, key: &str) -> io::Result<()> {
    store.edit(|state| {
        if let Some(pr) = state.prs.iter_mut().find(|p| p.key == key) {
            pr.baseline = changes::next_baseline(pr.baseline, snapshot.status);
            let mut snapshot = snapshot.clone();
            comments::keep_known(pr, &mut snapshot);
            pr.snapshot = Some(snapshot);
            pr.error = None;
        }
        Ok::<_, io::Error>(())
    })
}

fn group_done(state: &AppState, pr: &TrackedPr) -> Option<String> {
    let id = pr.group_id.as_ref()?;
    let group = state.groups.iter().find(|g| &g.id == id)?;
    let members: Vec<&TrackedPr> = state.prs.iter().filter(|p| p.group_id.as_ref() == Some(id)).collect();
    (members.len() > 1 && members.iter().all(|p| p.status() == Some(Status::Merged)))
        .then(|| format!("All {} in {} are merged", members.len(), group.name))
}

/// A merged or closed one that was last checked before pr2bar kept dates: checked once more, for its date.
fn needs_date(pr: &TrackedPr) -> bool {
    pr.error.is_none() && pr.snapshot.as_ref().is_some_and(|s| s.updated_at.is_none())
}
