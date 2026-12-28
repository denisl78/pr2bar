//! Bitbucket Cloud and Data Center.

use crate::client::{Answer, Client, Credential, MergeAnswer, Result, ServiceError, read_answer};
use crate::comments::Comment;
use crate::discovery::{Findings, FoundPr, Search, service_date};
use crate::json::{arr, int};
use crate::link::PrLink;
use crate::models::{BuildRun, Builds, CheckState, Snapshot};
use crate::status;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;

impl Client {
    fn cloud_base(&self, link: &PrLink) -> String {
        format!(
            "{}/2.0/repositories/{}/{}/pullrequests/{}",
            self.base_override.as_deref().unwrap_or("https://api.bitbucket.org"),
            self.escape(&link.project),
            self.escape(&link.slug),
            link.number
        )
    }

    fn server_root(&self, link: &PrLink) -> String {
        self.base_override.clone().unwrap_or_else(|| format!("https://{}{}", link.host, link.context_path))
    }

    fn server_base(&self, link: &PrLink) -> String {
        format!(
            "{}/rest/api/1.0/projects/{}/repos/{}/pull-requests/{}",
            self.server_root(link),
            self.escape(&link.project),
            self.escape(&link.slug),
            link.number
        )
    }

    // Cloud

    pub(crate) fn cloud(&self, link: &PrLink) -> Result<Snapshot> {
        let base = self.cloud_base(link);
        let pr = self.get(&base, &link.host, None)?;
        if pr["state"].is_null() {
            return Err(ServiceError::BadAnswer);
        }
        if !["OPEN", "DRAFT", "QUEUED"].contains(&pr["state"].as_str().unwrap_or("")) {
            return Ok(status::cloud(&pr, None, Builds::default()));
        }
        // One after the other: Bitbucket Cloud turns away bursts. Merge checks have a small allowance of their own:
        // running out of it is no reason to stop asking about everything else.
        let detail = |url: String| match self.optional(&url, &link.host) {
            Err(ServiceError::RateLimited(wait)) => Err(ServiceError::DetailsLimited(wait.min(120.0))),
            other => other,
        };
        let checks = detail(format!("{base}/mergeability/checks?pagelen=50"))?;
        let statuses = detail(format!("{base}/statuses?pagelen=50"))?;
        let mut builds = Builds::default();
        let mut runs = vec![];
        for item in statuses.as_ref().map(|s| arr(&s["values"])).unwrap_or(&[]) {
            let state = match item["state"].as_str().unwrap_or("") {
                "SUCCESSFUL" => {
                    builds.passed += 1;
                    CheckState::Pass
                }
                "FAILED" => {
                    builds.failed += 1;
                    CheckState::Fail
                }
                "INPROGRESS" => {
                    builds.running += 1;
                    CheckState::Pending
                }
                _ => CheckState::Skipped, // STOPPED
            };
            let name = item["name"].as_str().filter(|n| !n.is_empty()).or(item["key"].as_str()).unwrap_or("Build");
            runs.push(BuildRun::new(name, state, item["url"].as_str()));
        }
        let mergeability = checks.filter(|c| !c["values"].is_null());
        let mut snapshot = status::cloud(&pr, mergeability.as_ref(), builds);
        snapshot.build_runs = runs;
        snapshot.comments = self.cloud_comments(link, &base, &pr);
        Ok(snapshot)
    }

    fn cloud_comments(&self, link: &PrLink, base: &str, pr: &Value) -> Option<Vec<Comment>> {
        self.comments(base, int(&pr["comment_count"])?, &pr["updated_on"], || {
            let me = self.me(&link.host, || {
                let root = self.base_override.as_deref().unwrap_or("https://api.bitbucket.org");
                Ok(self.get(&format!("{root}/2.0/user"), &link.host, None)?["uuid"].as_str().map(str::to_string))
            })?;
            let answer = self.get(&format!("{base}/comments?sort=-created_on&pagelen=50"), &link.host, None).ok()?;
            let values = answer["values"].as_array()?;
            let comments = values.iter().filter_map(|c| {
                let by = &c["user"];
                let hidden = c["deleted"].as_bool() == Some(true) || c["pending"].as_bool() == Some(true);
                if hidden || by["uuid"].as_str() == Some(&me) || by["type"].as_str() == Some("app_user") {
                    return None;
                }
                let at = service_date(c["created_on"].as_str());
                let url = format!("{}/_/diff#comment-{}", link.url(), int(&c["id"])?);
                Comment::new(by["display_name"].as_str(), at, c["content"]["raw"].as_str().unwrap_or(""), url).map(|n| n.with_open(cloud_open(values, c)))
            });
            Some(comments.collect())
        })
    }

}

/// Whether the thread of a Bitbucket Cloud comment is unresolved. Its first comment says, in `resolution`.
/// None when that first comment isn't among those read.
fn cloud_open(all: &[Value], comment: &Value) -> Option<bool> {
    let mut c = comment;
    for _ in 0..50 {
        let Some(parent) = int(&c["parent"]["id"]) else { return Some(c["resolution"].is_null()) };
        c = all.iter().find(|o| int(&o["id"]) == Some(parent))?;
    }
    None
}

impl Client {
    // Data Center

    pub(crate) fn server(&self, link: &PrLink) -> Result<Snapshot> {
        let root = self.server_root(link);
        let base = self.server_base(link);
        let (pr, headers) = self.get_with_headers(&base, &link.host, None)?;
        if pr["state"].is_null() {
            return Err(ServiceError::BadAnswer);
        }
        if pr["state"].as_str() != Some("OPEN") {
            return Ok(status::server(&pr, None, Builds::default()));
        }
        let (merge, list) = std::thread::scope(|s| {
            let merge = s.spawn(|| self.optional(&format!("{base}/merge"), &link.host));
            // Each build of the newest commit, with its link; the counts come from the same list.
            let list = match pr["fromRef"]["latestCommit"].as_str() {
                Some(commit) => self.optional(&format!("{root}/rest/build-status/1.0/commits/{}?limit=100", self.escape(commit)), &link.host),
                None => Ok(None),
            };
            (merge.join().unwrap_or(Err(ServiceError::Offline)), list)
        });
        let mut builds = Builds::default();
        let mut runs = vec![];
        for item in list?.as_ref().map(|l| arr(&l["values"])).unwrap_or(&[]) {
            let state = match item["state"].as_str().unwrap_or("") {
                "SUCCESSFUL" => {
                    builds.passed += 1;
                    CheckState::Pass
                }
                "FAILED" => {
                    builds.failed += 1;
                    CheckState::Fail
                }
                "INPROGRESS" => {
                    builds.running += 1;
                    CheckState::Pending
                }
                _ => CheckState::Unknown,
            };
            let name = item["name"].as_str().filter(|n| !n.is_empty()).or(item["key"].as_str()).unwrap_or("Build");
            runs.push(BuildRun::new(name, state, item["url"].as_str()));
        }
        let mut snapshot = status::server(&pr, merge?.as_ref(), builds);
        snapshot.build_runs = runs;
        // Bitbucket names the token's user in every answer.
        let me = headers.get("X-AUSERNAME").and_then(|v| v.to_str().ok()).map(|v| percent_decode_str(v).decode_utf8_lossy().into_owned());
        snapshot.comments = me.and_then(|me| self.server_comments(link, &base, &pr, &me));
        Ok(snapshot)
    }

    fn server_comments(&self, link: &PrLink, base: &str, pr: &Value, me: &str) -> Option<Vec<Comment>> {
        // Without comments the count is left out.
        let count = int(&pr["properties"].as_object()?.get("commentCount").cloned().unwrap_or_default()).unwrap_or(0);
        self.comments(base, count, &pr["updatedDate"], || {
            let answer = self.get(&format!("{base}/activities?limit=100"), &link.host, None).ok()?;
            // Replies are inside the comment they answer, and each may also be an activity of its own.
            // Each comes with whether its thread is unresolved, which only the first comment of a thread says (Bitbucket 8.9 and later).
            let mut waiting: Vec<(&Value, Option<bool>)> =
                answer["values"].as_array()?.iter().map(|a| &a["comment"]).filter(|c| !c.is_null()).map(|c| (c, c["threadResolved"].as_bool().map(|r| !r))).collect();
            let (mut seen, mut out) = (HashSet::new(), vec![]);
            while let Some((c, open)) = waiting.pop() {
                waiting.extend(arr(&c["comments"]).iter().map(|r| (r, open)));
                let (Some(id), by) = (int(&c["id"]), &c["author"]) else { continue };
                let mine = by["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(me));
                if !seen.insert(id) || mine || by["type"].as_str() == Some("SERVICE") {
                    continue;
                }
                let at = int(&c["createdDate"]).map(|ms| ms as f64 / 1000.0);
                let url = format!("{}/overview?commentId={id}", link.url());
                out.extend(Comment::new(by["displayName"].as_str(), at, c["text"].as_str().unwrap_or(""), url).map(|n| n.with_open(open)));
            }
            Some(out)
        })
    }

    // Finding pull requests

    pub(crate) fn cloud_discover(&self, search: &Search) -> Result<Findings> {
        let host = "bitbucket.org";
        let root = format!("{}/2.0", self.base_override.as_deref().unwrap_or("https://api.bitbucket.org"));
        let me = match self.get(&format!("{root}/user"), host, None) {
            Ok(user) => user["uuid"].as_str().map(str::to_string).ok_or(ServiceError::BadAnswer)?,
            Err(ServiceError::NoAccess) => return Err(ServiceError::NeedsUserScope),
            Err(e) => return Err(e),
        };
        // A repository or workspace that this token can't read is left out.
        let pages = |url: &str| -> Result<Vec<serde_json::Value>> {
            let mut all = vec![];
            for page in 1..=4 {
                let Some(part) = self.optional(&format!("{url}&pagelen=50&page={page}"), host)? else { break };
                let items = arr(&part["values"]).to_vec();
                let full = items.len() >= 50;
                all.extend(items);
                if !full {
                    break;
                }
            }
            Ok(all)
        };
        let found = |pr: &serde_json::Value, changes_asked: bool| {
            FoundPr::new(
                pr["links"]["html"]["href"].as_str(),
                host,
                pr["title"].as_str(),
                pr["author"]["display_name"].as_str(),
                service_date(pr["created_on"].as_str()),
                pr["draft"].as_bool().unwrap_or(false),
                changes_asked,
            )
        };
        let mut out = Findings::default();
        if search.mine {
            // The workspaces of the list, and every other one the token may see. Bitbucket replaced /workspaces
            // with /user/workspaces; a token without access to it still searches the list's workspaces.
            let mut workspaces: Vec<String> = search.workspaces.clone();
            if let Some(mine) = self.optional(&format!("{root}/user/workspaces?pagelen=100"), host)? {
                for w in arr(&mine["values"]) {
                    if let Some(slug) = w["workspace"]["slug"].as_str().map(str::to_lowercase) {
                        if !workspaces.contains(&slug) {
                            workspaces.push(slug);
                        }
                    }
                }
            }
            for workspace in &workspaces {
                let url = format!("{root}/workspaces/{}/pullrequests/{}?state=OPEN", self.escape(workspace), self.escape(&me));
                out.mine.extend(pages(&url)?.iter().filter_map(|pr| found(pr, false)));
            }
        }
        if search.reviews {
            let query = self.escape(&format!("state=\"OPEN\" AND reviewers.uuid=\"{me}\""));
            for repo in &search.repos {
                let path = repo.split('/').map(|p| self.escape(p)).collect::<Vec<_>>().join("/");
                for pr in pages(&format!("{root}/repositories/{path}/pullrequests?q={query}&fields=%2Bvalues.participants"))? {
                    let mine = arr(&pr["participants"]).iter().find(|p| p["user"]["uuid"].as_str() == Some(&me));
                    if pr["draft"].as_bool() == Some(true)
                        || pr["author"]["uuid"].as_str() == Some(&me)
                        || mine.is_some_and(|m| m["approved"].as_bool() == Some(true))
                    {
                        continue;
                    }
                    let changes = mine.is_some_and(|m| m["state"].as_str() == Some("changes_requested"));
                    out.reviews.extend(found(&pr, changes));
                }
            }
        }
        Ok(out)
    }

    pub(crate) fn server_discover(&self, host: &str, search: &Search) -> Result<Findings> {
        let root = self.base_override.clone().unwrap_or_else(|| format!("https://{host}{}", search.context_path));
        let url = format!("{root}/rest/api/1.0/dashboard/pull-requests?state=OPEN&limit=100&role=");
        let list = |role: &str, changes_asked: bool| -> Result<Vec<FoundPr>> {
            let answer = self.get(&format!("{url}{role}"), host, None)?;
            Ok(arr(&answer["values"])
                .iter()
                .filter_map(|pr| {
                    FoundPr::new(
                        arr(&pr["links"]["self"]).first().and_then(|l| l["href"].as_str()),
                        host,
                        pr["title"].as_str(),
                        pr["author"]["user"]["displayName"].as_str(),
                        int(&pr["createdDate"]).map(|ms| ms as f64 / 1000.0),
                        pr["draft"].as_bool().unwrap_or(false),
                        changes_asked,
                    )
                })
                .collect())
        };
        let mut out = Findings::default();
        if search.mine {
            out.mine = list("AUTHOR", false)?;
        }
        if search.reviews {
            out.reviews = list("REVIEWER&participantStatus=UNAPPROVED", false)?;
            out.reviews.extend(list("REVIEWER&participantStatus=NEEDS_WORK", true)?);
            out.reviews.retain(|p| !p.draft);
        }
        Ok(out)
    }

    // Merging

    /// Merges with the repository's default strategy.
    pub(crate) fn bitbucket_merge(&self, link: &PrLink) -> Result<MergeAnswer> {
        let (url, body) = if link.is_cloud() {
            let base = self.cloud_base(link);
            // Without a body Bitbucket applies the repository's defaults; name the strategy when we know it.
            let pr = self.get(&base, &link.host, None)?;
            let body = pr["destination"]["branch"]["default_merge_strategy"].as_str().map(|s| json!({"merge_strategy": s}));
            (format!("{base}/merge"), body)
        } else {
            let base = self.server_base(link);
            let version = int(&self.get(&base, &link.host, None)?["version"]).ok_or(ServiceError::BadAnswer)?;
            (format!("{base}/merge?version={version}"), None)
        };
        let cred = self.credentials(&link.host)?;
        let mut request = self
            .authorized(self.write().post(&url), &cred)
            .timeout(Duration::from_secs(90))
            .header("X-Atlassian-Token", "no-check");
        if let Some(body) = &body {
            request = request.header("Content-Type", "application/json").body(body.to_string());
        }
        let Ok(response) = request.send() else { return Err(ServiceError::MergeUnclear) };
        let Answer { code, json, .. } = read_answer(response);
        let reason = json["error"]["message"].as_str().or_else(|| arr(&json["errors"]).first().and_then(|e| e["message"].as_str()));
        let reason = reason.map(str::to_string);
        match code {
            200 => Ok(if json["state"].as_str() == Some("MERGED") { MergeAnswer::Merged } else { MergeAnswer::Accepted }),
            201..=299 => Ok(MergeAnswer::Accepted),
            401 => Err(ServiceError::BadCredential),
            403 => {
                if link.is_cloud() && reason.as_deref().is_some_and(|r| r.to_lowercase().contains("scope")) {
                    return Err(ServiceError::MergeNeedsScope);
                }
                Err(ServiceError::MergeRefused(reason.unwrap_or_else(|| "you may not have merge access".into())))
            }
            429 => Err(ServiceError::MergeRefused("too many requests, try again later".into())),
            400..=499 => Err(ServiceError::MergeRefused(reason.unwrap_or_else(|| format!("error {code}")))),
            _ => Err(ServiceError::MergeUnclear), // it may still have gone through
        }
    }

    pub(crate) fn bitbucket_decline(&self, link: &PrLink) -> Result<()> {
        let url = if link.is_cloud() {
            format!("{}/decline", self.cloud_base(link))
        } else {
            // Data Center refuses it unless it is the version the user saw.
            let base = self.server_base(link);
            let version = int(&self.get(&base, &link.host, None)?["version"]).ok_or(ServiceError::BadAnswer)?;
            format!("{base}/decline?version={version}")
        };
        let cred = self.credentials(&link.host)?;
        let request = self.authorized(self.write().post(&url), &cred).timeout(Duration::from_secs(30)).header("X-Atlassian-Token", "no-check");
        let Ok(response) = request.send() else { return Err(ServiceError::DeclineUnclear) };
        let Answer { code, json, .. } = read_answer(response);
        let reason = json["error"]["message"].as_str().or_else(|| arr(&json["errors"]).first().and_then(|e| e["message"].as_str())).map(str::to_string);
        match code {
            200..=299 => Ok(()),
            401 => Err(ServiceError::BadCredential),
            403 if link.is_cloud() && reason.as_deref().is_some_and(|r| r.to_lowercase().contains("scope")) => {
                Err(ServiceError::DeclineRefused("the token needs write:pullrequest:bitbucket".into()))
            }
            403 => Err(ServiceError::DeclineRefused(reason.unwrap_or_else(|| "only its author and reviewers may".into()))),
            429 => Err(ServiceError::DeclineRefused("too many requests, try again later".into())),
            400..=499 => Err(ServiceError::DeclineRefused(reason.unwrap_or_else(|| format!("error {code}")))),
            _ => Err(ServiceError::DeclineUnclear),
        }
    }

    /// A 403 still means the token itself is valid, just narrowly scoped.
    pub(crate) fn bitbucket_verify(&self, host: &str, context_path: &str, credential: &Credential) -> Result<()> {
        let url = if host == "bitbucket.org" {
            format!("{}/2.0/user", self.base_override.as_deref().unwrap_or("https://api.bitbucket.org"))
        } else {
            let root = self.base_override.clone().unwrap_or_else(|| format!("https://{host}{context_path}"));
            format!("{root}/rest/api/1.0/profile/recent/repos?limit=1")
        };
        match self.get(&url, host, Some(credential)) {
            Ok(_) | Err(ServiceError::NoAccess) => Ok(()),
            Err(e) => Err(e),
        }
    }
}
