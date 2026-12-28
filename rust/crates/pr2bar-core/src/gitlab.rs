//! gitlab.com and self-managed GitLab.

use crate::client::{Answer, Client, Credential, MergeAnswer, Result, ServiceError, header_f64, read_answer};
use crate::comments::Comment;
use crate::discovery::{Findings, FoundPr, Search, service_date};
use crate::issues::Issue;
use crate::json::{arr, int};
use crate::link::PrLink;
use crate::models::Snapshot;
use crate::status;
use serde_json::{Value, json};
use std::time::Duration;

/// The user's own, and the ones where they are a reviewer, with how far each review is.
const SEARCH: &str = "{ currentUser { id
  mine: authoredMergeRequests(state: opened, first: 50) { nodes { webUrl title draft createdAt author { name } } }
  asked: reviewRequestedMergeRequests(state: opened, draft: false, first: 50) { nodes { webUrl title draft createdAt author { name }
    reviewers { nodes { id mergeRequestInteraction { reviewState } } } } } } }";

impl Client {
    fn gitlab_root(&self, host: &str) -> String {
        self.base_override.clone().unwrap_or_else(|| format!("https://{host}")) + "/api"
    }

    fn gitlab_url(&self, link: &PrLink) -> String {
        format!("{}/v4/projects/{}/merge_requests/{}", self.gitlab_root(&link.host), self.escape(&link.repo()), link.number)
    }

    pub(crate) fn gitlab_snapshot(&self, link: &PrLink) -> Result<Snapshot> {
        let url = self.gitlab_url(link);
        let mut mr = self.get(&url, &link.host, None)?;
        // GitLab works out whether it can be merged only when somebody asks, so the first answer is often "unchecked".
        if mr["state"].as_str() == Some("opened") && status::gitlab_undecided(&mr) {
            std::thread::sleep(self.retry_delay);
            if let Ok(second) = self.get(&url, &link.host, None) {
                mr = second;
            }
        }
        if mr["state"].as_str().is_none() {
            return Err(ServiceError::BadAnswer);
        }
        if mr["state"].as_str() != Some("opened") {
            return Ok(status::gitlab(&mr, None, None));
        }
        let approvals = self.optional(&format!("{url}/approvals"), &link.host)?;
        let reviewers = self.optional(&format!("{url}/reviewers"), &link.host)?;
        let mut snapshot = status::gitlab(&mr, approvals.as_ref(), reviewers.as_ref());
        snapshot.comments = self.gitlab_comments(link, &url, &mr);
        Ok(snapshot)
    }

    fn gitlab_comments(&self, link: &PrLink, url: &str, mr: &Value) -> Option<Vec<Comment>> {
        self.comments(url, int(&mr["user_notes_count"])?, &mr["updated_at"], || {
            let me = self.me(&link.host, || {
                let user = self.get(&format!("{}/v4/user", self.gitlab_root(&link.host)), &link.host, None)?;
                Ok(user["username"].as_str().map(str::to_string))
            })?;
            let notes = self.get(&format!("{url}/notes?order_by=created_at&sort=desc&per_page=100"), &link.host, None).ok()?;
            let notes = notes.as_array()?.iter().filter_map(|n| {
                let by = n["author"]["username"].as_str().unwrap_or("");
                // Notes such as "added 1 commit", and the users GitLab makes for project and group tokens.
                let token = (by.starts_with("project_") || by.starts_with("group_")) && by.contains("_bot");
                if n["system"].as_bool() == Some(true) || by == me || token {
                    return None;
                }
                let at = service_date(n["created_at"].as_str());
                // Notes in a thread that can be resolved tell whether it is.
                let open = (n["resolvable"].as_bool() == Some(true)).then(|| n["resolved"].as_bool() != Some(true));
                Comment::new(n["author"]["name"].as_str(), at, n["body"].as_str().unwrap_or(""), format!("{}#note_{}", link.url(), int(&n["id"])?)).map(|c| c.with_open(open))
            });
            Some(notes.collect())
        })
    }

    // Finding merge requests

    pub(crate) fn gitlab_discover(&self, host: &str, search: &Search) -> Result<Findings> {
        let cred = self.credentials(host)?;
        let request = self.authorized(self.write().post(format!("{}/graphql", self.gitlab_root(host))), &cred).json(&json!({"query": SEARCH}));
        let Answer { code, headers, json, .. } = read_answer(request.send().map_err(|_| ServiceError::Offline)?);
        match code {
            200..=299 => {}
            401 => return Err(ServiceError::BadCredential),
            403 => return Err(ServiceError::NoAccess),
            404 => return Err(ServiceError::NotFound),
            429 => return Err(ServiceError::RateLimited(header_f64(&headers, "Retry-After").unwrap_or(600.0).max(60.0))),
            _ => return Err(ServiceError::Server(code)),
        }
        let me = &json["data"]["currentUser"];
        let Some(id) = me["id"].as_str() else { return Err(ServiceError::BadAnswer) };
        let found = |mr: &Value, changes_asked: bool| {
            FoundPr::new(
                mr["webUrl"].as_str(),
                host,
                mr["title"].as_str(),
                mr["author"]["name"].as_str(),
                service_date(mr["createdAt"].as_str()),
                mr["draft"].as_bool().unwrap_or(false),
                changes_asked,
            )
        };
        let mut out = Findings::default();
        if search.mine {
            out.mine = arr(&me["mine"]["nodes"]).iter().filter_map(|mr| found(mr, false)).collect();
        }
        if search.reviews {
            out.reviews = arr(&me["asked"]["nodes"])
                .iter()
                .filter_map(|mr| {
                    let mine = arr(&mr["reviewers"]["nodes"]).iter().find(|r| r["id"].as_str() == Some(id));
                    // Somebody stays a reviewer after the review, until they are asked again.
                    match mine.and_then(|r| r["mergeRequestInteraction"]["reviewState"].as_str()) {
                        Some("APPROVED" | "REVIEWED") => None,
                        state => found(mr, state == Some("REQUESTED_CHANGES")),
                    }
                })
                .collect();
        }
        Ok(out)
    }

    // Merging

    /// Merges with the settings of the merge request, such as squashing and deleting the branch.
    pub(crate) fn gitlab_decline(&self, link: &PrLink) -> Result<()> {
        let mr = self.get(&self.gitlab_url(link), &link.host, None)?;
        // By number: the project may have moved since the link was made, and a change never follows a redirect.
        let id = int(&mr["project_id"]).ok_or(ServiceError::BadAnswer)?;
        let url = format!("{}/v4/projects/{id}/merge_requests/{}", self.gitlab_root(&link.host), link.number);
        let cred = self.credentials(&link.host)?;
        let request = self.authorized(self.write().put(url), &cred).timeout(Duration::from_secs(30)).json(&json!({"state_event": "close"}));
        let Ok(response) = request.send() else { return Err(ServiceError::DeclineUnclear) };
        let Answer { code, json, .. } = read_answer(response);
        match code {
            200..=299 => Ok(()),
            403 if json["error"].as_str() == Some("insufficient_scope") => Err(ServiceError::DeclineRefused("the token needs the api scope".into())),
            401 | 403 => Err(ServiceError::DeclineRefused("you may not be allowed to close it".into())),
            429 => Err(ServiceError::DeclineRefused("too many requests, try again later".into())),
            400..=499 => Err(ServiceError::DeclineRefused(json["message"].as_str().map_or_else(|| format!("error {code}"), str::to_string))),
            _ => Err(ServiceError::DeclineUnclear),
        }
    }

    pub(crate) fn gitlab_merge(&self, link: &PrLink, head: Option<&str>) -> Result<MergeAnswer> {
        let mr = self.get(&self.gitlab_url(link), &link.host, None)?;
        // By number: the project may have moved since the link was made, and a merge never follows a redirect.
        let (Some(head), Some(id)) = (head, int(&mr["project_id"])) else { return Err(ServiceError::BadAnswer) };
        let project = format!("{}/v4/projects/{id}", self.gitlab_root(&link.host));
        // Older versions would merge right away here, past the ones that wait in the train.
        if self.get(&project, &link.host, None)?["merge_trains_enabled"].as_bool() == Some(true) {
            return Err(ServiceError::MergeRefused("this project uses merge trains, so add it to the train on GitLab".into()));
        }
        let cred = self.credentials(&link.host)?;
        let request = self
            .authorized(self.write().put(format!("{project}/merge_requests/{}/merge", link.number)), &cred)
            .timeout(Duration::from_secs(90))
            .json(&json!({"sha": head}));
        let Ok(response) = request.send() else { return Err(ServiceError::MergeUnclear) };
        let Answer { code, json, .. } = read_answer(response);
        let reason = json["message"].as_str().map(|m| m.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ').to_string());
        match code {
            200..=299 => Ok(if json["state"].as_str() == Some("merged") { MergeAnswer::Merged } else { MergeAnswer::Accepted }),
            403 if json["error"].as_str() == Some("insufficient_scope") => Err(ServiceError::MergeNeedsScope),
            // The same token could read it a moment ago.
            401 | 403 => Err(ServiceError::MergeRefused("you may not be allowed to merge into this branch".into())),
            405 => Err(ServiceError::MergeRefused("it can't be merged right now".into())),
            429 => Err(ServiceError::MergeRefused("too many requests, try again later".into())),
            400..=499 => Err(ServiceError::MergeRefused(reason.unwrap_or_else(|| format!("error {code}")))),
            _ => Err(ServiceError::MergeUnclear),
        }
    }

    /// GitLab can't be told which commit was confirmed, so it is compared right before.
    pub(crate) fn gitlab_update(&self, link: &PrLink, head: &str) -> Result<()> {
        let mr = self.get(&self.gitlab_url(link), &link.host, None)?;
        let id = int(&mr["project_id"]).ok_or(ServiceError::BadAnswer)?;
        if mr["sha"].as_str() != Some(head) {
            return Err(ServiceError::UpdateRefused("it has new commits".into()));
        }
        let url = format!("{}/v4/projects/{id}/merge_requests/{}/rebase", self.gitlab_root(&link.host), link.number);
        let request = self.authorized(self.write().put(url), &self.credentials(&link.host)?);
        let Ok(response) = request.send() else { return Err(ServiceError::UpdateUnclear) };
        let Answer { code, json, .. } = read_answer(response);
        let reason = json["message"].as_str().map(|m| m.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ').to_string());
        match code {
            200..=299 => Ok(()),
            403 if json["error"].as_str() == Some("insufficient_scope") => Err(ServiceError::UpdateRefused("the token needs the api scope".into())),
            429 => Err(ServiceError::UpdateRefused("too many requests, try again later".into())),
            400..=499 => Err(ServiceError::UpdateRefused(reason.unwrap_or_else(|| format!("error {code}")))),
            _ => Err(ServiceError::UpdateUnclear),
        }
    }

    pub(crate) fn gitlab_verify(&self, host: &str, credential: &Credential) -> Result<()> {
        let root = format!("{}/v4", self.gitlab_root(host));
        // Any personal, group or project token can read about itself. Older servers don't have this address.
        match self.get(&format!("{root}/personal_access_tokens/self"), host, Some(credential)) {
            Ok(token) => {
                // Fine-grained tokens have no such list.
                let scopes = arr(&token["scopes"]);
                if !scopes.is_empty() && !scopes.iter().any(|s| matches!(s.as_str(), Some("api" | "read_api"))) && token["granular_scopes"].is_null() {
                    return Err(ServiceError::MissingScope);
                }
                Ok(())
            }
            Err(ServiceError::NotFound | ServiceError::NoAccess) => match self.get(&format!("{root}/user"), host, Some(credential)) {
                Ok(me) if me["id"].is_null() => Err(ServiceError::BadAnswer),
                Err(ServiceError::NoAccess) => Err(ServiceError::MissingScope),
                other => other.map(|_| ()),
            },
            Err(e) => Err(e),
        }
    }
}

// Issues

impl Client {
    /// Open issues assigned to the user, the most recently updated first.
    pub fn gitlab_issues(&self, host: &str) -> Result<Vec<Issue>> {
        let url = format!("{}/v4/issues?scope=assigned_to_me&state=opened&order_by=updated_at&sort=desc&per_page=50", self.gitlab_root(host));
        let answer = self.get(&url, host, None)?;
        Ok(arr(&answer)
            .iter()
            .filter_map(|i| {
                let url = i["web_url"].as_str()?;
                let full = i["references"]["full"].as_str().unwrap_or("");
                let project = full.rsplit_once('#').map_or(full, |(p, _)| p).to_string();
                Some(Issue::new_from(url, format!("#{}", int(&i["iid"])?), i["title"].as_str().unwrap_or("Untitled"), project, None, "gitlab", host, service_date(i["updated_at"].as_str())))
            })
            .collect())
    }
}
