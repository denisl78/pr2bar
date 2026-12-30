//! Issues assigned to the user that aren't done: Jira Cloud, GitHub and GitLab. Read only.

use crate::client::{Answer, Client, Credential, Result, ServiceError, read_answer};
use crate::discovery::service_date;
use crate::json::arr;
use crate::models::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// Unique among all sources: its address without the scheme.
    pub key: String,
    pub url: String,
    /// What people call it: "PROJ-123", or "#45" with `project`.
    pub id: String,
    pub title: String,
    /// The Jira project's name, or "owner/repo".
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// "jira", "github" or "gitlab".
    pub source: String,
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<Timestamp>,
    /// Fields from a newer pr2bar, kept as they are, so that an older one never erases them.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl Issue {
    pub(crate) fn new_from(url: &str, id: String, title: &str, project: String, status: Option<String>, source: &str, host: &str, updated: Option<Timestamp>) -> Issue {
        let key = url.split_once("://").map_or(url, |(_, rest)| rest).to_lowercase();
        Issue { key, url: url.into(), id, title: title.into(), project, status, source: source.into(), host: host.into(), updated, extra: Default::default() }
    }
}

impl Issue {
    /// A Jira issue as pr2bar-ui knows it, for Start in…
    pub fn jira(site: &str, key: &str, title: &str, project: &str, status: Option<&str>) -> Issue {
        Issue::new_from(&format!("https://{site}/browse/{key}"), key.into(), title, project.into(), status.map(str::to_string), "jira", site, None)
    }
}

/// "https://acme.atlassian.net/browse/X-1", "acme.atlassian.net/" or "acme" become "acme.atlassian.net".
pub fn jira_site(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    let text = text.split_once("://").map_or(text.as_str(), |(_, rest)| rest);
    let host = text.split(['/', '?', '#']).next()?.trim();
    let host = if host.contains('.') { host.to_string() } else { format!("{host}.atlassian.net") };
    let valid = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && !host.starts_with('.');
    valid.then_some(host)
}

/// The query: assigned to the user, not done, and in these projects if any are given.
pub fn jql(projects: &[String]) -> String {
    let keys = project_keys(projects);
    // Quoted, so that a key that is also a JQL word, such as OR, stays a key.
    let quoted: Vec<String> = keys.iter().map(|k| format!("\"{k}\"")).collect();
    let within = if keys.is_empty() { String::new() } else { format!(" AND project in ({})", quoted.join(", ")) };
    format!("assignee = currentUser() AND statusCategory != Done{within} ORDER BY updated DESC")
}

/// Jira project keys from "PROJ, ops infra": letters, digits and underscores only, so that nothing else reaches the query.
pub fn project_keys(projects: &[String]) -> Vec<String> {
    projects
        .iter()
        .flat_map(|p| p.split([',', ' ', ';']))
        .map(|k| k.trim().to_uppercase())
        .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect()
}

impl Client {
    fn jira_root(&self, site: &str) -> String {
        self.base_override.clone().unwrap_or_else(|| format!("https://{site}"))
    }

    /// Open issues assigned to the user on a Jira Cloud site, the most recently updated first.
    /// `projects` limits it to those project keys; empty means all. Issues in a `hidden` status are left out.
    pub fn jira_issues(&self, site: &str, projects: &[String], hidden: &[String]) -> Result<Vec<Issue>> {
        let url = format!("{}/rest/api/3/search/jql", self.jira_root(site));
        let mut kept: Vec<Issue> = vec![];
        let mut next: Option<String> = None;
        // Finished issues that the workflow doesn't call done can fill whole pages: read a few until 50 open ones.
        for _ in 0..4 {
            let mut body = json!({
                "jql": jql(projects),
                "fields": ["summary", "status", "updated", "project", "resolution"],
                "maxResults": 50,
            });
            if let Some(token) = &next {
                body["nextPageToken"] = token.clone().into();
            }
            let answer = self.jira_post(&url, site, &body)?;
            for issue in arr(&answer["issues"]).iter().filter(|i| is_open(i, hidden)).filter_map(|i| jira_issue(site, i)) {
                if !kept.iter().any(|k| k.key == issue.key) {
                    kept.push(issue);
                }
            }
            next = answer["nextPageToken"].as_str().map(str::to_string);
            if kept.len() >= 50 || next.is_none() || answer["isLast"].as_bool() == Some(true) {
                break;
            }
        }
        kept.truncate(50);
        Ok(kept)
    }

    /// False when there is no Atlassian site at this address: its public `/_edge/tenant_info` isn't there.
    /// None when that couldn't be asked.
    pub fn jira_site_exists(&self, site: &str) -> Option<bool> {
        let status = self.status_of(&format!("{}/_edge/tenant_info", self.jira_root(site)))?;
        Some(status != 404)
    }
}

/// The statuses left out by default: finished ones that a workflow may not count as done.
pub const HIDDEN_STATUSES: &str = "Completed, Closed, Resolved, Done, Cancelled, Canceled, Rejected, Won't Do";

/// "Completed, Closed" as a list.
pub fn statuses(text: &str) -> Vec<String> {
    text.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// Not resolved, not in the done category, and not in a status the user hides.
fn is_open(issue: &Value, hidden: &[String]) -> bool {
    let f = &issue["fields"];
    let status = f["status"]["name"].as_str().unwrap_or("");
    f["resolution"].is_null()
        && f["status"]["statusCategory"]["key"].as_str() != Some("done")
        && !hidden.iter().any(|h| h.eq_ignore_ascii_case(status))
}

fn jira_issue(site: &str, i: &Value) -> Option<Issue> {
    let key = i["key"].as_str()?;
    let f = &i["fields"];
    let url = format!("https://{site}/browse/{key}");
    let project = f["project"]["name"].as_str().or(f["project"]["key"].as_str()).unwrap_or("").to_string();
    let status = f["status"]["name"].as_str().map(str::to_string);
    Some(Issue::new_from(&url, key.into(), f["summary"].as_str().unwrap_or("Untitled"), project, status, "jira", site, service_date(f["updated"].as_str())))
}

impl Client {

    /// Tries a Jira token. None means it works.
    pub fn jira_verify(&self, site: &str, credential: &Credential) -> Option<ServiceError> {
        self.get(&format!("{}/rest/api/3/myself", self.jira_root(site)), site, Some(credential)).err()
    }

    fn jira_post(&self, url: &str, site: &str, body: &Value) -> Result<Value> {
        let cred = self.credentials(site)?;
        let request = self.authorized(self.write().post(url), &cred).timeout(Duration::from_secs(25)).header("Content-Type", "application/json").body(body.to_string());
        let response = request.send().map_err(|_| ServiceError::Offline)?;
        let Answer { code, json, .. } = read_answer(response);
        match code {
            200..=299 => Ok(json),
            401 => Err(ServiceError::BadCredential),
            403 => Err(ServiceError::NoAccess),
            404 => Err(ServiceError::NotFound),
            429 => Err(ServiceError::RateLimited(600.0)),
            _ => Err(ServiceError::Server(code)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query() {
        assert_eq!(jql(&[]), "assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC");
        assert_eq!(jql(&["proj, ops".into()]), "assignee = currentUser() AND statusCategory != Done AND project in (\"PROJ\", \"OPS\") ORDER BY updated DESC");
        // Only letters, digits and underscores get through, each one quoted: no parenthesis, quote or operator.
        assert_eq!(project_keys(&["A) OR 1=1 --".into(), "B_2".into()]), ["OR", "B_2"]);
        assert!(jql(&["A) OR 1=1 --".into()]).contains(r#"project in ("OR")"#));
    }

    #[test]
    fn hidden_statuses() {
        assert_eq!(statuses(" Completed, Won't Do ,,"), ["Completed", "Won't Do"]);
        let hidden = statuses(HIDDEN_STATUSES);
        let issue = |status: &str, category: &str, resolution: Value| json!({"fields": {"status": {"name": status, "statusCategory": {"key": category}}, "resolution": resolution}});
        assert!(is_open(&issue("In Progress", "indeterminate", Value::Null), &hidden));
        assert!(!is_open(&issue("completed", "indeterminate", Value::Null), &hidden), "by name, any case");
        assert!(!is_open(&issue("In Review", "indeterminate", json!({"name": "Fixed"})), &hidden), "resolved");
        assert!(!is_open(&issue("Shipped", "done", Value::Null), &hidden), "done category");
    }

    /// Against the real Atlassian, with a site that exists in PR2BAR_JIRA_SITE:
    /// `PR2BAR_JIRA_SITE=your-site.atlassian.net cargo test -p pr2bar-core issues::tests::sites_live -- --ignored`
    #[test]
    #[ignore]
    fn sites_live() {
        let client = Client::new(std::sync::Arc::new(|_: &str| None));
        let site = std::env::var("PR2BAR_JIRA_SITE").expect("PR2BAR_JIRA_SITE");
        assert_eq!(client.jira_site_exists(&site), Some(true));
        assert_eq!(client.jira_site_exists("pr2bar-no-such-site-7f3a9c.atlassian.net"), Some(false));
    }

    #[test]
    fn jira_sites() {
        assert_eq!(jira_site("https://Acme.atlassian.net/browse/X-1").as_deref(), Some("acme.atlassian.net"));
        assert_eq!(jira_site("acme.atlassian.net/").as_deref(), Some("acme.atlassian.net"));
        assert_eq!(jira_site("acme").as_deref(), Some("acme.atlassian.net"), "the site name alone");
        assert_eq!(jira_site("jira.example.com").as_deref(), Some("jira.example.com"));
        assert_eq!(jira_site("bad host!"), None);
        assert_eq!(jira_site(""), None);
    }
}
