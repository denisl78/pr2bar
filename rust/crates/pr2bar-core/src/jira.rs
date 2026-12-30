//! Jira Cloud for pr2bar-ui: searching by JQL, one issue with everything that can be changed on it, and the changes:
//! fields, status, comments. Reads follow a redirect only on the same server; changes are sent once and never follow
//! one. Everything comes back as Jira's own JSON, for the window to show, except where a shape is worth fixing here.

use crate::client::{Answer, Client, Result, ServiceError, read_answer};
use crate::json::arr;
use serde_json::{Value, json};
use std::time::Duration;

/// One page of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub issues: Vec<Value>,
    /// For the next page. None on the last one.
    pub next: Option<String>,
}

/// The most a file may be to load it: bigger ones open in Jira.
pub const LARGEST_FILE: u64 = 25 * 1024 * 1024;

/// A file of an issue: its type and its bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// Jira's keys are letters, digits and underscores, a dash, and a number: nothing else may reach a path.
pub fn is_key(key: &str) -> bool {
    let Some((project, number)) = key.rsplit_once('-') else { return false };
    !project.is_empty()
        && project.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// Jira's numeric ids, for comments, transitions and files.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())
}

impl Client {
    fn jira_base(&self, site: &str) -> String {
        self.base_override.clone().unwrap_or_else(|| format!("https://{site}"))
    }

    /// The person the token belongs to: accountId, displayName, emailAddress, timeZone.
    pub fn jira_myself(&self, site: &str) -> Result<Value> {
        self.get(&format!("{}/rest/api/3/myself", self.jira_base(site)), site, None)
    }

    /// Issues matching `jql`, with these fields, 50 at a time. `next` is the token of the page before.
    pub fn jira_search(&self, site: &str, jql: &str, fields: &[&str], next: Option<&str>) -> Result<Page> {
        let mut body = json!({"jql": jql, "fields": fields, "maxResults": 50});
        if let Some(token) = next {
            body["nextPageToken"] = token.into();
        }
        let answer = self.jira_send("POST", &format!("{}/rest/api/3/search/jql", self.jira_base(site)), site, Some(&body))?;
        let last = answer["isLast"].as_bool() == Some(true);
        let next = answer["nextPageToken"].as_str().filter(|_| !last).map(str::to_string);
        Ok(Page { issues: arr(&answer["issues"]).to_vec(), next })
    }

    /// Whether a JQL query is valid, and if not, what Jira says is wrong with it.
    pub fn jira_check_jql(&self, site: &str, jql: &str) -> Result<Option<String>> {
        let body = json!({"queries": [jql]});
        let answer = self.jira_send("POST", &format!("{}/rest/api/3/jql/parse?validation=strict", self.jira_base(site)), site, Some(&body))?;
        let errors: Vec<String> = arr(&answer["queries"][0]["errors"]).iter().filter_map(|e| e.as_str().map(str::to_string)).collect();
        Ok((!errors.is_empty()).then(|| errors.join(" ")))
    }

    /// Everything about one issue: all its fields with their names, what can be changed and how (editmeta), the
    /// statuses it can move to with the fields each needs, and its history.
    pub fn jira_issue(&self, site: &str, key: &str) -> Result<Value> {
        if !is_key(key) {
            return Err(ServiceError::NotFound);
        }
        let url = format!("{}/rest/api/3/issue/{key}?fields=*all&expand=names,editmeta,transitions,transitions.fields,changelog", self.jira_base(site));
        self.get(&url, site, None)
    }

    /// The comments of an issue, `start` from the newest or the oldest, 50 at a time. Their bodies are Jira's own
    /// document format (ADF).
    pub fn jira_comments(&self, site: &str, key: &str, start: u32, newest_first: bool) -> Result<Value> {
        if !is_key(key) {
            return Err(ServiceError::NotFound);
        }
        let order = if newest_first { "-created" } else { "created" };
        self.get(&format!("{}/rest/api/3/issue/{key}/comment?startAt={start}&maxResults=50&orderBy={order}", self.jira_base(site)), site, None)
    }

    /// People who can be assigned the issue, by part of their name or email.
    pub fn jira_assignable(&self, site: &str, key: &str, query: &str) -> Result<Vec<Value>> {
        if !is_key(key) {
            return Err(ServiceError::NotFound);
        }
        let query = self.escape(query);
        let answer = self.get(&format!("{}/rest/api/3/user/assignable/search?issueKey={key}&query={query}&maxResults=20", self.jira_base(site)), site, None)?;
        Ok(answer.as_array().cloned().unwrap_or_default())
    }

    /// Changes fields: `fields` is {"summary": "...", "priority": {"id": "2"}, ...}, in the shapes editmeta asks for.
    pub fn jira_edit(&self, site: &str, key: &str, fields: &Value) -> Result<()> {
        if !is_key(key) || !fields.is_object() {
            return Err(ServiceError::NotFound);
        }
        let body = json!({"fields": fields});
        self.jira_send("PUT", &format!("{}/rest/api/3/issue/{key}?notifyUsers=true", self.jira_base(site)), site, Some(&body)).map(|_| ())
    }

    /// Moves the issue through one of the transitions it offers, with the fields that step needs.
    pub fn jira_transition(&self, site: &str, key: &str, transition: &str, fields: &Value) -> Result<()> {
        if !is_key(key) || !is_id(transition) {
            return Err(ServiceError::NotFound);
        }
        let mut body = json!({"transition": {"id": transition}});
        if fields.as_object().is_some_and(|f| !f.is_empty()) {
            body["fields"] = fields.clone();
        }
        self.jira_send("POST", &format!("{}/rest/api/3/issue/{key}/transitions", self.jira_base(site)), site, Some(&body)).map(|_| ())
    }

    /// Adds a comment, its body in ADF. Returns the new comment.
    pub fn jira_add_comment(&self, site: &str, key: &str, body: &Value) -> Result<Value> {
        if !is_key(key) {
            return Err(ServiceError::NotFound);
        }
        self.jira_send("POST", &format!("{}/rest/api/3/issue/{key}/comment", self.jira_base(site)), site, Some(&json!({"body": body})))
    }

    /// Changes a comment's body (Jira lets people change only their own, unless they may change all).
    pub fn jira_edit_comment(&self, site: &str, key: &str, id: &str, body: &Value) -> Result<Value> {
        if !is_key(key) || !is_id(id) {
            return Err(ServiceError::NotFound);
        }
        self.jira_send("PUT", &format!("{}/rest/api/3/issue/{key}/comment/{id}", self.jira_base(site)), site, Some(&json!({"body": body})))
    }

    /// A file of an issue, or its thumbnail. Jira answers with a redirect to Atlassian's media server and a signed
    /// link: that one is followed by hand, without the token, and only to Atlassian. Files bigger than
    /// `LARGEST_FILE` aren't loaded.
    pub fn jira_file(&self, site: &str, id: &str, thumbnail: bool) -> Result<File> {
        if !is_id(id) {
            return Err(ServiceError::NotFound);
        }
        let kind = if thumbnail { "thumbnail" } else { "content" };
        let cred = self.credentials(site)?;
        let url = format!("{}/rest/api/3/attachment/{kind}/{id}", self.jira_base(site));
        let response = self.authorized(self.write().get(&url), &cred).timeout(Duration::from_secs(60)).send().map_err(|_| ServiceError::Offline)?;
        let code = response.status().as_u16();
        let response = match code {
            300..=399 => {
                let to = response.headers().get("location").and_then(|l| l.to_str().ok()).ok_or(ServiceError::BadAnswer)?.to_string();
                if !is_atlassian_media(&to, self.base_override.as_deref()) {
                    return Err(ServiceError::BadAnswer);
                }
                self.write().get(&to).timeout(Duration::from_secs(60)).send().map_err(|_| ServiceError::Offline)?
            }
            _ => response,
        };
        match response.status().as_u16() {
            200..=299 => {}
            401 => return Err(ServiceError::BadCredential),
            403 => return Err(ServiceError::NoAccess),
            404 => return Err(ServiceError::NotFound),
            c => return Err(ServiceError::Server(c)),
        }
        if response.content_length().is_some_and(|n| n > LARGEST_FILE) {
            return Err(ServiceError::Server(413));
        }
        let mime = response.headers().get("content-type").and_then(|t| t.to_str().ok()).unwrap_or("application/octet-stream").to_string();
        let bytes = response.bytes().map_err(|_| ServiceError::Offline)?;
        if bytes.len() as u64 > LARGEST_FILE {
            return Err(ServiceError::Server(413));
        }
        Ok(File { mime, bytes: bytes.to_vec() })
    }

    /// A change, sent once. 204 (no content) is fine and gives null.
    fn jira_send(&self, method: &str, url: &str, site: &str, body: Option<&Value>) -> Result<Value> {
        let cred = self.credentials(site)?;
        let request = match method {
            "PUT" => self.write().put(url),
            _ => self.write().post(url),
        };
        let mut request = self.authorized(request, &cred).timeout(Duration::from_secs(30));
        if let Some(body) = body {
            request = request.header("Content-Type", "application/json").body(body.to_string());
        }
        let response = request.send().map_err(|_| ServiceError::Offline)?;
        let Answer { code, json, .. } = read_answer(response);
        match code {
            200..=299 => Ok(json),
            400 => Err(ServiceError::Refused(jira_problem(&json).unwrap_or_else(|| "Jira refused the change".into()))),
            401 => Err(ServiceError::BadCredential),
            403 => Err(ServiceError::NoAccess),
            404 => Err(ServiceError::NotFound),
            429 => Err(ServiceError::RateLimited(60.0)),
            _ => Err(ServiceError::Server(code)),
        }
    }
}

/// What Jira says is wrong: its error messages, and the errors of each field ("summary: is required").
pub fn jira_problem(answer: &Value) -> Option<String> {
    let mut parts: Vec<String> = arr(&answer["errorMessages"]).iter().filter_map(|m| m.as_str().map(str::to_string)).collect();
    if let Some(fields) = answer["errors"].as_object() {
        parts.extend(fields.iter().filter_map(|(field, m)| m.as_str().map(|m| format!("{field}: {m}"))));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Only Atlassian's own servers, over https: where Jira sends file downloads. In tests, the pretend server.
fn is_atlassian_media(url: &str, test_server: Option<&str>) -> bool {
    if let Some(base) = test_server {
        return url.starts_with(base);
    }
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    !host.contains('@') && (host.ends_with(".atlassian.com") || host.ends_with(".atlassian.net"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_ids() {
        for good in ["WEB-7", "OPS_2-1234", "A1-9"] {
            assert!(is_key(good), "{good}");
        }
        for bad in ["WEB", "WEB-", "-7", "WEB-7/../x", "WEB-7?x", "WE B-7", "WEB-7a", ""] {
            assert!(!is_key(bad), "{bad}");
        }
        assert!(is_id("10042") && !is_id("10042/x") && !is_id(""));
    }

    #[test]
    fn where_files_may_come_from() {
        assert!(is_atlassian_media("https://api.media.atlassian.com/file/abc/binary?token=x", None));
        assert!(is_atlassian_media("https://acme.atlassian.net/secure/attachment/1/a.png", None));
        for bad in ["http://api.media.atlassian.com/x", "https://evil.example/x", "https://atlassian.com.evil.example/x", "https://user@evil.example@x.atlassian.com/"] {
            assert!(!is_atlassian_media(bad, None), "{bad}");
        }
    }

    #[test]
    fn problems() {
        let answer = json!({"errorMessages": ["Issue does not exist"], "errors": {"summary": "You must specify a summary"}});
        assert_eq!(jira_problem(&answer).as_deref(), Some("Issue does not exist summary: You must specify a summary"));
        assert_eq!(jira_problem(&json!({})), None);
    }
}
