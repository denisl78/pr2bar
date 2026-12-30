//! Access to Bitbucket, GitHub and GitLab. Everything is a read, except `merge` and `update`, which run only after the user confirms it.
//! What each service needs is in bitbucket.rs, github.rs and gitlab.rs.

use crate::comments::Comment;
use crate::discovery::{Findings, Search};
use crate::link::{PrLink, Service};
use crate::models::Snapshot;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use reqwest::blocking::{Client as Http, RequestBuilder, Response};
use reqwest::header::HeaderMap;
use reqwest::redirect::Policy;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A token for one server.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Credential {
    /// Atlassian account email for Bitbucket Cloud; empty for every other kind of token.
    pub email: String,
    pub token: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServiceError {
    NoCredential(String),
    BadCredential,
    NoAccess,
    NotFound,
    /// Seconds to wait.
    RateLimited(f64),
    /// Only an extra detail, such as Bitbucket's merge checks, was refused for now. Seconds to wait.
    DetailsLimited(f64),
    Offline,
    Server(u16),
    BadAnswer,
    MissingScope,
    NeedsSso,
    NeedsUserScope,
    MergeNeedsScope,
    MergeRefused(String),
    MergeUnclear,
    UpdateRefused(String),
    UpdateUnclear,
    DeclineRefused(String),
    DeclineUnclear,
    /// The service refused a change, and says why.
    Refused(String),
}

impl ServiceError {
    pub fn message(&self, service: Service) -> String {
        let name = service.name();
        match self {
            Self::NoCredential(host) => format!("Add a token for {host}"),
            Self::BadCredential => format!("{name} rejected the token"),
            Self::NoAccess => "The token has no access to this pull request".into(),
            Self::NotFound => "Not found, or the token can't see it".into(),
            Self::RateLimited(_) => format!("{name}'s request limit was reached"),
            Self::DetailsLimited(_) => format!("{name} asked to slow down. Checking again in a minute"),
            Self::Offline => format!("Can't reach {name}"),
            Self::Server(code) => format!("{name} answered with error {code}"),
            Self::BadAnswer => format!("{name} sent an unexpected answer"),
            Self::MissingScope if service == Service::Gitlab => "This token is missing the api or read_api scope".into(),
            Self::MissingScope => "This token is missing the repo scope".into(),
            Self::NeedsUserScope => "To find your pull requests, the token also needs read:user:bitbucket".into(),
            Self::NeedsSso => "Authorize the token for this organization in GitHub's token settings (Configure SSO)".into(),
            Self::MergeNeedsScope => format!(
                "This token can't merge. It needs {}",
                match service {
                    Service::Github => "the repo scope",
                    Service::Gitlab => "the api scope",
                    Service::Bitbucket => "write:pullrequest:bitbucket",
                }
            ),
            Self::MergeRefused(reason) => format!("{name} didn't merge it: {reason}"),
            Self::UpdateRefused(reason) => format!("{name} didn't update it: {reason}"),
            Self::UpdateUnclear => format!("{name} didn't confirm the update. Check the pull request before trying again"),
            Self::MergeUnclear => format!("{name} didn't confirm the merge. Check the pull request before trying again"),
            Self::DeclineRefused(reason) => format!("{name} didn't {} it: {reason}", service.decline_word().to_lowercase()),
            Self::DeclineUnclear => format!("{name} didn't confirm it. Check the pull request before trying again"),
            Self::Refused(reason) => reason.clone(),
        }
    }
}

pub type Result<T> = std::result::Result<T, ServiceError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeAnswer {
    Merged,
    /// The service took it on, in a merge queue or in the background.
    Accepted,
}

pub type Credentials = Arc<dyn Fn(&str) -> Option<Credential> + Send + Sync>;

pub struct Client {
    credential: Credentials,
    /// Overridden only by the tests: every service is then asked at this address.
    pub base_override: Option<String>,
    pub retry_delay: Duration,
    /// Reads follow a redirect on the same server only: the token must never go anywhere else.
    reads: Http,
    /// Changes are sent once, and never follow a redirect.
    writes: Http,
    /// Per server: whose token it is, or None when the token may not say.
    me: Mutex<HashMap<String, (Credential, Option<String>)>>,
    /// Per pull request: what it looked like when its comments were read, so that they are read again only after a change.
    comments: Mutex<HashMap<String, (String, std::time::Instant, Vec<Comment>)>>,
}

/// What may stay unencoded in one part of an address.
const PATH_PART: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

impl Client {
    pub fn new(credential: Credentials) -> Client {
        Self::with(credential, None, Duration::from_millis(2500))
    }

    pub fn with(credential: Credentials, base_override: Option<String>, retry_delay: Duration) -> Client {
        let same_server = Policy::custom(|attempt| {
            let first = &attempt.previous()[0];
            let same = attempt.url().host_str() == first.host_str()
                && attempt.url().scheme() == first.scheme()
                && attempt.url().port_or_known_default() == first.port_or_known_default();
            if same && attempt.previous().len() < 5 { attempt.follow() } else { attempt.stop() }
        });
        let build = |policy| {
            Http::builder()
                .redirect(policy)
                .timeout(Duration::from_secs(25))
                .user_agent(concat!("pr2bar/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("an HTTP client")
        };
        Client { credential, base_override, retry_delay, reads: build(same_server), writes: build(Policy::none()), me: Mutex::default(), comments: Mutex::default() }
    }

    // What the app asks for

    pub fn snapshot(&self, link: &PrLink) -> Result<Snapshot> {
        match link.service {
            Service::Github => self.github_snapshot(link),
            Service::Gitlab => self.gitlab_snapshot(link),
            Service::Bitbucket if link.is_cloud() => self.cloud(link),
            Service::Bitbucket => self.server(link),
        }
    }

    /// Sent once and never retried. `head` is the commit the user confirmed.
    pub fn merge(&self, link: &PrLink, head: Option<&str>) -> Result<MergeAnswer> {
        match link.service {
            Service::Github => self.github_merge(link, head),
            Service::Gitlab => self.gitlab_merge(link, head),
            Service::Bitbucket => self.bitbucket_merge(link),
        }
    }

    /// Declines the pull request, or closes it on GitHub and GitLab, without merging. Sent once and never retried.
    pub fn decline(&self, link: &PrLink) -> Result<()> {
        match link.service {
            Service::Github => self.github_decline(link),
            Service::Gitlab => self.gitlab_decline(link),
            Service::Bitbucket => self.bitbucket_decline(link),
        }
    }

    /// Brings the branch up to date with its target. Sent once and never retried.
    pub fn update(&self, link: &PrLink, head: &str) -> Result<()> {
        match link.service {
            Service::Github => self.github_update(link, head),
            Service::Gitlab => self.gitlab_update(link, head),
            Service::Bitbucket => Err(ServiceError::UpdateRefused("Bitbucket has no way to ask for it".into())),
        }
    }

    /// The user's open pull requests, and the ones that ask for their review.
    pub fn discover(&self, service: Service, host: &str, search: &Search) -> Result<Findings> {
        match service {
            Service::Github => self.github_discover(host, search),
            Service::Gitlab => self.gitlab_discover(host, search),
            Service::Bitbucket if host == "bitbucket.org" => self.cloud_discover(search),
            Service::Bitbucket => self.server_discover(host, search),
        }
    }

    /// Tries a token. None means it works.
    pub fn verify(&self, service: Service, host: &str, context_path: &str, credential: &Credential) -> Option<ServiceError> {
        let result = match service {
            Service::Github => self.github_verify(host, credential),
            Service::Gitlab => self.gitlab_verify(host, credential),
            Service::Bitbucket => self.bitbucket_verify(host, context_path, credential),
        };
        result.err()
    }

    // Requests

    pub(crate) fn escape(&self, s: &str) -> String {
        let plain = percent_decode_str(s).decode_utf8().map(|c| c.into_owned()).unwrap_or_else(|_| s.to_string());
        utf8_percent_encode(&plain, PATH_PART).to_string()
    }

    pub(crate) fn credentials(&self, host: &str) -> Result<Credential> {
        (self.credential)(host).ok_or_else(|| ServiceError::NoCredential(host.to_string()))
    }

    pub(crate) fn authorized(&self, request: RequestBuilder, cred: &Credential) -> RequestBuilder {
        let request = request.header("Accept", "application/json");
        if cred.email.is_empty() { request.bearer_auth(&cred.token) } else { request.basic_auth(&cred.email, Some(&cred.token)) }
    }

    /// The status of an anonymous read, or None if it couldn't be asked. No token is sent.
    pub(crate) fn status_of(&self, url: &str) -> Option<u16> {
        self.reads.get(url).send().ok().map(|r| r.status().as_u16())
    }

    pub(crate) fn write(&self) -> &Http {
        &self.writes
    }

    /// Whose token this is, to leave out the user's own comments. Asked once per token.
    pub(crate) fn me(&self, host: &str, ask: impl FnOnce() -> Result<Option<String>>) -> Option<String> {
        let cred = self.credentials(host).ok()?;
        if let Some((_, me)) = self.me.lock().unwrap().get(host).filter(|(c, _)| *c == cred) {
            return me.clone();
        }
        let me = match ask() {
            Ok(me) => me,
            Err(ServiceError::NoAccess | ServiceError::NotFound) => None,
            Err(_) => return None, // asked again next time
        };
        self.me.lock().unwrap().insert(host.into(), (cred, me.clone()));
        me
    }

    /// Reads the comments when there are any and `stamp` changed. A failure never spoils the status: it gives None.
    /// While some are unresolved they are read again every few minutes too, as resolving one may leave `stamp` as it was.
    pub(crate) fn comments(&self, url: &str, count: i64, stamp: &Value, read: impl FnOnce() -> Option<Vec<Comment>>) -> Option<Vec<Comment>> {
        if count == 0 {
            return Some(vec![]);
        }
        let stamp = format!("{count} {stamp}");
        let fresh = |(s, at, known): &(String, std::time::Instant, Vec<Comment>)| {
            *s == stamp && (at.elapsed() < Duration::from_secs(600) || !known.iter().any(|c| c.open == Some(true)))
        };
        if let Some((_, _, known)) = self.comments.lock().unwrap().get(url).filter(|k| fresh(k)) {
            return Some(known.clone());
        }
        let new = crate::comments::newest(read()?);
        self.comments.lock().unwrap().insert(url.into(), (stamp, std::time::Instant::now(), new.clone()));
        Some(new)
    }

    pub(crate) fn get(&self, url: &str, host: &str, given: Option<&Credential>) -> Result<Value> {
        self.get_with_headers(url, host, given).map(|(json, _)| json)
    }

    pub(crate) fn get_with_headers(&self, url: &str, host: &str, given: Option<&Credential>) -> Result<(Value, HeaderMap)> {
        let cred = match given {
            Some(c) => c.clone(),
            None => self.credentials(host)?,
        };
        let response = self.authorized(self.reads.get(url), &cred).send().map_err(|_| ServiceError::Offline)?;
        let status = response.status().as_u16();
        debug_log(url, status, response.headers());
        match status {
            200..=299 => {
                let headers = response.headers().clone();
                let json: Value = response.json().map_err(|_| ServiceError::BadAnswer)?;
                if json.is_null() { Err(ServiceError::BadAnswer) } else { Ok((json, headers)) }
            }
            401 => Err(ServiceError::BadCredential),
            403 => Err(ServiceError::NoAccess),
            404 | 410 => Err(ServiceError::NotFound),
            429 => {
                let wait = header_f64(response.headers(), "Retry-After").unwrap_or(600.0);
                Err(ServiceError::RateLimited(wait.max(60.0)))
            }
            _ => Err(ServiceError::Server(status)),
        }
    }

    /// For extra details: a refusal gives None, but a bad token, rate limit or lost network still counts as a failure.
    pub(crate) fn optional(&self, url: &str, host: &str) -> Result<Option<Value>> {
        match self.get(url, host, None) {
            Ok(v) => Ok(Some(v)),
            Err(ServiceError::NoAccess | ServiceError::NotFound | ServiceError::Server(_) | ServiceError::BadAnswer) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

pub(crate) fn header_f64(headers: &HeaderMap, name: &str) -> Option<f64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

pub(crate) struct Answer {
    pub code: u16,
    pub headers: HeaderMap,
    /// `Null` if the body wasn't JSON.
    pub json: Value,
    pub text: String,
}

pub(crate) fn read_answer(response: Response) -> Answer {
    let code = response.status().as_u16();
    let headers = response.headers().clone();
    let text = response.text().unwrap_or_default();
    Answer { code, headers, json: serde_json::from_str(&text).unwrap_or(Value::Null), text }
}

/// With PR2BAR_DEBUG=1, each answer's status and rate limit headers go to stderr. Never the token.
fn debug_log(url: &str, status: u16, headers: &HeaderMap) {
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("PR2BAR_DEBUG").is_some());
    if !*ON {
        return;
    }
    let limits: Vec<String> = headers
        .iter()
        .filter(|(name, _)| {
            let n = name.as_str();
            n.contains("ratelimit") || n == "retry-after" || n.starts_with("x-ratelimit") || n.contains("rate-limit")
        })
        .map(|(name, value)| format!("{name}={}", value.to_str().unwrap_or("?")))
        .collect();
    let path = url.split('?').next().unwrap_or(url);
    eprintln!("pr2bar {:.1} {status} {path} {}", crate::models::now() % 1000.0, limits.join(" "));
}
