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
    /// `projects` limits it to those project keys; empty means all.
    pub fn jira_issues(&self, site: &str, projects: &[String]) -> Result<Vec<Issue>> {
        let body = json!({
            "jql": jql(projects),
            "fields": ["summary", "status", "updated", "project"],
            "maxResults": 50,
        });
        let answer = self.jira_post(&format!("{}/rest/api/3/search/jql", self.jira_root(site)), site, &body)?;
        Ok(arr(&answer["issues"])
            .iter()
            .filter_map(|i| {
                let key = i["key"].as_str()?;
                let f = &i["fields"];
                let url = format!("https://{site}/browse/{key}");
                let project = f["project"]["name"].as_str().or(f["project"]["key"].as_str()).unwrap_or("").to_string();
                let status = f["status"]["name"].as_str().map(str::to_string);
                Some(Issue::new_from(&url, key.into(), f["summary"].as_str().unwrap_or("Untitled"), project, status, "jira", site, service_date(f["updated"].as_str())))
            })
            .collect())
    }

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
    fn jira_sites() {
        assert_eq!(jira_site("https://Acme.atlassian.net/browse/X-1").as_deref(), Some("acme.atlassian.net"));
        assert_eq!(jira_site("acme.atlassian.net/").as_deref(), Some("acme.atlassian.net"));
        assert_eq!(jira_site("acme").as_deref(), Some("acme.atlassian.net"), "the site name alone");
        assert_eq!(jira_site("jira.example.com").as_deref(), Some("jira.example.com"));
        assert_eq!(jira_site("bad host!"), None);
        assert_eq!(jira_site(""), None);
    }
}
