//! github.com, GitHub Enterprise Cloud on ghe.com, and GitHub Enterprise Server.

use crate::client::{Answer, Client, Credential, MergeAnswer, Result, ServiceError, header_f64, read_answer};
use crate::comments::{self, Comment};
use crate::discovery::{Findings, FoundPr, Search, service_date};
use crate::issues::Issue;
use crate::json::{arr, int};
use crate::link::PrLink;
use crate::models::{Snapshot, now};
use crate::status;
use percent_encoding::percent_decode_str;
use reqwest::header::HeaderMap;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

const CONTEXTS: &str = r#"contexts(first: 100) { pageInfo { hasNextPage endCursor } nodes { __typename
  ... on CheckRun { name status conclusion startedAt detailsUrl isRequired(pullRequestNumber: $number) checkSuite { workflowRun { event workflow { name } } } }
  ... on StatusContext { context contextState: state createdAt targetUrl isRequired(pullRequestNumber: $number) } } }"#;

/// One request has everything: GitHub's own verdict (`mergeStateStatus`) and what explains it.
static QUERY: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"query($owner: String!, $name: String!, $number: Int!) {{
  repository(owner: $owner, name: $name) {{
    nameWithOwner viewerPermission viewerDefaultMergeMethod mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed
    pullRequest(number: $number) {{
      id title state isDraft updatedAt mergeable mergeStateStatus reviewDecision
      isInMergeQueue isMergeQueueEnabled viewerCanUpdateBranch headRefName baseRefName headRefOid
      author {{ login ... on User {{ name }} }}
      latestOpinionatedReviews(first: 50) {{ nodes {{ state author {{ login ... on User {{ name }} }} }} }}
      reviewThreads(first: 100) {{ nodes {{ isResolved }} }}
      comments(last: 30) {{ nodes {{ databaseId createdAt bodyText viewerDidAuthor isMinimized author {{ __typename login ... on User {{ name }} }} }} }}
      reviews(last: 30) {{ nodes {{ databaseId submittedAt bodyText viewerDidAuthor isMinimized author {{ __typename login ... on User {{ name }} }}
        comments(first: 1) {{ nodes {{ bodyText }} }} }} }}
      baseRef {{ refUpdateRule {{ requiredApprovingReviewCount requiredStatusCheckContexts requiresCodeOwnerReviews requiresConversationResolution requiresLinearHistory }} }}
      statusCheckRollup {{ {CONTEXTS} }}
    }}
  }}
}}"#
    )
});

/// For pull requests with more than 100 checks.
static MORE_CHECKS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "query($owner: String!, $name: String!, $number: Int!, $after: String) {{\n  repository(owner: $owner, name: $name) {{ pullRequest(number: $number) {{ statusCheckRollup {{ {} }} }} }}\n}}",
        CONTEXTS.replace("first: 100", "first: 100, after: $after")
    )
});

const FOUND: &str = r#"... on PullRequest { url title isDraft createdAt author { login ... on User { name } } viewerLatestReview { state }
  timelineItems(itemTypes: [REVIEW_REQUESTED_EVENT], last: 1) { nodes { ... on ReviewRequestedEvent { createdAt } } } }"#;

static SEARCH: LazyLock<String> = LazyLock::new(|| {
    format!(
        "query($mine: String!, $asked: String!, $reviewed: String!) {{\n  mine: search(type: ISSUE, first: 50, query: $mine) {{ nodes {{ {FOUND} }} }}\n  asked: search(type: ISSUE, first: 50, query: $asked) {{ nodes {{ {FOUND} }} }}\n  reviewed: search(type: ISSUE, first: 50, query: $reviewed) {{ nodes {{ {FOUND} }} }}\n}}"
    )
});

const ENQUEUE: &str = "mutation($id: ID!, $head: GitObjectID) { enqueuePullRequest(input: { pullRequestId: $id, expectedHeadOid: $head }) { mergeQueueEntry { position } } }";

/// With a merge, not a rebase: that would rewrite commits the user has on their computer.
const UPDATE: &str = "mutation($id: ID!, $head: GitObjectID) { updatePullRequestBranch(input: { pullRequestId: $id, expectedHeadOid: $head, updateMethod: MERGE }) { pullRequest { headRefOid } } }";

const CLOSE: &str = "mutation($id: ID!) { closePullRequest(input: { pullRequestId: $id }) { pullRequest { state } } }";

impl Client {
    fn github_root(&self, host: &str, graphql: bool) -> String {
        if let Some(base) = &self.base_override {
            return format!("{base}{}", if graphql { "/graphql" } else { "" });
        }
        if host == "github.com" || host.ends_with(".ghe.com") {
            return format!("https://api.{host}{}", if graphql { "/graphql" } else { "" });
        }
        format!("https://{host}/api/{}", if graphql { "graphql" } else { "v3" })
    }

    fn github_variables(link: &PrLink) -> Value {
        let plain = |s: &str| percent_decode_str(s).decode_utf8().map(|c| c.into_owned()).unwrap_or_else(|_| s.to_string());
        json!({"owner": plain(&link.project), "name": plain(&link.slug), "number": link.number})
    }

    pub(crate) fn github_snapshot(&self, link: &PrLink) -> Result<Snapshot> {
        let (mut repo, mut hidden) = self.github_pr(link)?;
        // GitHub works out conflicts only when somebody asks, so the first answer is often "unknown".
        let pr = &repo["pullRequest"];
        if pr["state"].as_str() == Some("OPEN")
            && (pr["mergeable"].as_str() == Some("UNKNOWN") || pr["mergeStateStatus"].as_str() == Some("UNKNOWN"))
        {
            std::thread::sleep(self.retry_delay);
            if let Ok(second) = self.github_pr(link) {
                (repo, hidden) = second;
            }
        }
        let mut contexts = repo["pullRequest"]["statusCheckRollup"]["contexts"].clone();
        let mut checks: Vec<Value> = arr(&contexts["nodes"]).to_vec();
        let mut pages = 1;
        while contexts["pageInfo"]["hasNextPage"].as_bool() == Some(true) && pages < 10 {
            let Some(cursor) = contexts["pageInfo"]["endCursor"].as_str() else { break };
            let mut variables = Self::github_variables(link);
            variables["after"] = cursor.into();
            let (data, _) = self.graphql(&MORE_CHECKS, variables, &link.host, None, |_| {})?;
            contexts = data["repository"]["pullRequest"]["statusCheckRollup"]["contexts"].clone();
            checks.extend(arr(&contexts["nodes"]).iter().cloned());
            pages += 1;
        }
        let mut snapshot = status::github(&repo, &checks, hidden);
        snapshot.comments = github_comments(&repo["pullRequest"], &link.url());
        Ok(snapshot)
    }

    fn github_pr(&self, link: &PrLink) -> Result<(Value, bool)> {
        let (data, errors) = self.graphql(&QUERY, Self::github_variables(link), &link.host, None, |_| {})?;
        let repo = data["repository"].clone();
        if repo["pullRequest"]["state"].is_null() {
            return Err(github_problem(&errors));
        }
        // GitHub still answers when a token can't read some part, and lists what it left out.
        let hidden = errors.iter().any(|e| arr(&e["path"]).iter().any(|p| p.as_str() == Some("statusCheckRollup")));
        Ok((repo, hidden))
    }

    // Finding pull requests

    pub(crate) fn github_discover(&self, host: &str, search: &Search) -> Result<Findings> {
        let open = "is:pr is:open archived:false ";
        let variables = json!({"mine": format!("{open}author:@me"), "asked": format!("{open}draft:false review-requested:@me"),
                               "reviewed": format!("{open}reviewed-by:@me review:changes_requested")});
        let (data, errors) = self.graphql(&SEARCH, variables, host, None, |_| {})?;
        if data["mine"].is_null() {
            return Err(github_problem(&errors));
        }
        let found = |list: &str, changes_asked: bool| -> Vec<FoundPr> {
            arr(&data[list]["nodes"])
                .iter()
                .filter_map(|pr| {
                    if changes_asked && pr["viewerLatestReview"]["state"].as_str() != Some("CHANGES_REQUESTED") {
                        return None; // somebody else did
                    }
                    let asked = if list == "asked" { arr(&pr["timelineItems"]["nodes"]).first().and_then(|n| n["createdAt"].as_str()) } else { None };
                    let author = pr["author"]["name"].as_str().filter(|n| !n.is_empty()).or(pr["author"]["login"].as_str());
                    FoundPr::new(
                        pr["url"].as_str(),
                        host,
                        pr["title"].as_str(),
                        author,
                        service_date(asked.or(pr["createdAt"].as_str())),
                        pr["isDraft"].as_bool().unwrap_or(false),
                        changes_asked,
                    )
                })
                .collect()
        };
        let mut out = Findings::default();
        if search.mine {
            out.mine = found("mine", false);
        }
        if search.reviews {
            // Asked again after changes: it's the user's turn.
            let asked = found("asked", false);
            let keys: Vec<String> = asked.iter().map(|p| p.key.clone()).collect();
            out.reviews = asked;
            out.reviews.extend(found("reviewed", true).into_iter().filter(|p| !keys.contains(&p.key)));
        }
        Ok(out)
    }

    // Issues

    /// Open issues assigned to the user, the most recently updated first.
    pub fn github_issues(&self, host: &str) -> Result<Vec<Issue>> {
        const QUERY: &str = "query($q: String!) { search(type: ISSUE, first: 50, query: $q) { nodes { ... on Issue { url number title updatedAt repository { nameWithOwner } } } } }";
        let (data, errors) = self.graphql(QUERY, json!({"q": "is:issue is:open archived:false assignee:@me sort:updated-desc"}), host, None, |_| {})?;
        if data["search"].is_null() {
            return Err(github_problem(&errors));
        }
        Ok(arr(&data["search"]["nodes"])
            .iter()
            .filter_map(|i| {
                let url = i["url"].as_str()?;
                let project = i["repository"]["nameWithOwner"].as_str()?.to_string();
                Some(Issue::new_from(url, format!("#{}", i["number"].as_i64()?), i["title"].as_str().unwrap_or("Untitled"), project, None, "github", host, service_date(i["updatedAt"].as_str())))
            })
            .collect())
    }

    // Merging

    /// Merges the way GitHub's own button would for this person, or joins the branch's merge queue.
    pub(crate) fn github_merge(&self, link: &PrLink, head: Option<&str>) -> Result<MergeAnswer> {
        let (repo, _) = self.github_pr(link)?;
        let (Some(head), Some(id), Some(method)) = (head, repo["pullRequest"]["id"].as_str(), status::github_merge_method(&repo)) else {
            return Err(ServiceError::BadAnswer);
        };
        if method == "queue" {
            let answer = match self.graphql(ENQUEUE, json!({"id": id, "head": head}), &link.host, None, |_| {}) {
                Err(ServiceError::Offline | ServiceError::Server(_)) => return Err(ServiceError::MergeUnclear),
                other => other?,
            };
            let Some(error) = answer.1.first() else { return Ok(MergeAnswer::Accepted) };
            if ["FORBIDDEN", "INSUFFICIENT_SCOPES"].contains(&error["type"].as_str().unwrap_or("")) {
                return Err(ServiceError::MergeNeedsScope);
            }
            return Err(ServiceError::MergeRefused(error["message"].as_str().unwrap_or("no reason given").into()));
        }
        // The repository may have been renamed since the link was made, and a merge never follows a redirect.
        let full = repo["nameWithOwner"].as_str().map(str::to_string).unwrap_or_else(|| link.repo());
        let name = full.split('/').map(|p| self.escape(p)).collect::<Vec<_>>().join("/");
        let url = format!("{}/repos/{name}/pulls/{}/merge", self.github_root(&link.host, false), link.number);
        let cred = self.credentials(&link.host)?;
        let request = self
            .github_request(self.write().put(&url), &cred)
            .timeout(Duration::from_secs(90))
            .body(json!({"sha": head, "merge_method": method}).to_string());
        let Ok(response) = request.send() else { return Err(ServiceError::MergeUnclear) };
        let Answer { code, json, .. } = read_answer(response);
        let reason = json["message"].as_str().map(str::to_string);
        match code {
            200 => Ok(if json["merged"].as_bool() == Some(true) { MergeAnswer::Merged } else { MergeAnswer::Accepted }),
            201..=299 => Ok(MergeAnswer::Accepted),
            401 => Err(ServiceError::BadCredential),
            403 if !reason.as_deref().is_some_and(|r| r.contains("not accessible")) => {
                Err(ServiceError::MergeRefused(reason.unwrap_or_else(|| "you may not have write access".into())))
            }
            403 | 404 => Err(ServiceError::MergeNeedsScope), // it could be read a moment ago
            429 => Err(ServiceError::MergeRefused("too many requests, try again later".into())),
            400..=499 => Err(ServiceError::MergeRefused(reason.unwrap_or_else(|| format!("error {code}")))),
            _ => Err(ServiceError::MergeUnclear),
        }
    }

    pub(crate) fn github_decline(&self, link: &PrLink) -> Result<()> {
        let (repo, _) = self.github_pr(link)?;
        let id = repo["pullRequest"]["id"].as_str().ok_or(ServiceError::BadAnswer)?;
        match self.graphql(CLOSE, json!({"id": id}), &link.host, None, |_| {}) {
            Err(ServiceError::Offline | ServiceError::Server(_) | ServiceError::BadAnswer) => Err(ServiceError::DeclineUnclear),
            Err(e) => Err(e),
            Ok((_, errors)) => match errors.first() {
                None => Ok(()),
                Some(e) if ["FORBIDDEN", "INSUFFICIENT_SCOPES"].contains(&e["type"].as_str().unwrap_or("")) => {
                    Err(ServiceError::DeclineRefused("the token needs the repo scope, or you may not have write access".into()))
                }
                Some(e) => Err(ServiceError::DeclineRefused(e["message"].as_str().unwrap_or("no reason given").into())),
            },
        }
    }

    pub(crate) fn github_update(&self, link: &PrLink, head: &str) -> Result<()> {
        let (repo, _) = self.github_pr(link)?;
        let id = repo["pullRequest"]["id"].as_str().ok_or(ServiceError::BadAnswer)?;
        match self.graphql(UPDATE, json!({"id": id, "head": head}), &link.host, None, |_| {}) {
            Err(ServiceError::Offline | ServiceError::Server(_) | ServiceError::BadAnswer) => Err(ServiceError::UpdateUnclear),
            Err(e) => Err(e),
            Ok((_, errors)) => match errors.first() {
                None => Ok(()),
                Some(e) => Err(ServiceError::UpdateRefused(e["message"].as_str().unwrap_or("no reason given").into())),
            },
        }
    }

    // Requests

    pub(crate) fn github_verify(&self, host: &str, credential: &Credential) -> Result<()> {
        let mut scopes: Option<String> = None;
        let (data, _) = self.graphql("query { viewer { login } }", json!({}), host, Some(credential), |headers| {
            scopes = headers.get("X-OAuth-Scopes").and_then(|v| v.to_str().ok()).map(str::to_string);
        })?;
        if data["viewer"]["login"].is_null() {
            return Err(ServiceError::BadAnswer);
        }
        // Only classic tokens list their scopes. Without this one, private repositories look like they don't exist.
        if let Some(scopes) = scopes {
            if !scopes.split(',').any(|s| ["repo", "public_repo"].contains(&s.trim())) {
                return Err(ServiceError::MissingScope);
            }
        }
        Ok(())
    }

    fn github_request(&self, request: reqwest::blocking::RequestBuilder, cred: &Credential) -> reqwest::blocking::RequestBuilder {
        let token_only = Credential { email: String::new(), token: cred.token.clone() };
        self.authorized(request, &token_only)
            .header("Accept", "application/vnd.github+json")
            .header("Content-Type", "application/json")
            .header("User-Agent", "pr2bar")
    }

    fn graphql(
        &self,
        query: &str,
        variables: Value,
        host: &str,
        given: Option<&Credential>,
        inspect: impl FnOnce(&HeaderMap),
    ) -> Result<(Value, Vec<Value>)> {
        let cred = match given {
            Some(c) => c.clone(),
            None => self.credentials(host)?,
        };
        let body = json!({"query": query, "variables": variables}).to_string();
        let request = self.github_request(self.write().post(self.github_root(host, true)), &cred).body(body);
        let response = request.send().map_err(|_| ServiceError::Offline)?;
        let Answer { code, headers, json, text } = read_answer(response);
        inspect(&headers);
        let header = |name: &str| header_f64(&headers, name);
        // GitHub names either a wait or the time its limit starts again.
        let limit = || {
            let reset = (header("X-RateLimit-Remaining") == Some(0.0)).then(|| header("X-RateLimit-Reset").map(|r| r - now())).flatten();
            ServiceError::RateLimited(header("Retry-After").or(reset).unwrap_or(600.0).clamp(60.0, 3600.0))
        };
        match code {
            200..=299 => {
                let errors = arr(&json["errors"]).to_vec();
                if errors.iter().any(|e| ["RATE_LIMITED", "RATE_LIMIT"].contains(&e["type"].as_str().unwrap_or(""))) {
                    return Err(limit());
                }
                if json["data"].is_null() && errors.is_empty() {
                    return Err(ServiceError::BadAnswer);
                }
                Ok((json["data"].clone(), errors))
            }
            401 => Err(ServiceError::BadCredential),
            403 if headers.contains_key("X-GitHub-SSO") => Err(ServiceError::NeedsSso),
            403 if header("Retry-After").is_none()
                && header("X-RateLimit-Remaining") != Some(0.0)
                && !text.contains("rate limit") =>
            {
                Err(ServiceError::NoAccess)
            }
            403 | 429 => Err(limit()),
            404 => Err(ServiceError::NotFound),
            _ => Err(ServiceError::Server(code)),
        }
    }
}

/// Comments on the pull request and on its code. GitHub keeps the latter, and replies to them, in reviews.
fn github_comments(pr: &Value, url: &str) -> Option<Vec<Comment>> {
    pr["comments"]["nodes"].as_array()?;
    let read = |c: &Value, at: &str, text: &str, part: &str| {
        let by = &c["author"];
        if c["viewerDidAuthor"].as_bool() == Some(true) || c["isMinimized"].as_bool() == Some(true) || by["__typename"].as_str() == Some("Bot") {
            return None;
        }
        let link = int(&c["databaseId"]).map_or_else(|| url.to_string(), |id| format!("{url}#{part}-{id}"));
        Comment::new(by["name"].as_str().filter(|n| !n.is_empty()).or(by["login"].as_str()), service_date(c[at].as_str()), text, link)
    };
    let direct = arr(&pr["comments"]["nodes"]).iter().filter_map(|c| read(c, "createdAt", c["bodyText"].as_str().unwrap_or(""), "issuecomment"));
    let reviews = arr(&pr["reviews"]["nodes"]).iter().filter_map(|r| {
        // An approval without a word isn't a comment.
        let on_code = arr(&r["comments"]["nodes"]).first().map(|c| c["bodyText"].as_str().unwrap_or(""));
        let text = r["bodyText"].as_str().filter(|t| !t.is_empty()).or(on_code)?;
        read(r, "submittedAt", text, "pullrequestreview")
    });
    Some(comments::newest(direct.chain(reviews).collect()))
}

fn github_problem(errors: &[Value]) -> ServiceError {
    for e in errors {
        if e["extensions"]["saml_failure"].as_bool() == Some(true) || e["message"].as_str().is_some_and(|m| m.contains("SAML")) {
            return ServiceError::NeedsSso;
        }
        match e["type"].as_str() {
            Some("NOT_FOUND") => return ServiceError::NotFound,
            Some("FORBIDDEN") => return ServiceError::NoAccess,
            Some("INSUFFICIENT_SCOPES") => return ServiceError::MissingScope,
            _ => {}
        }
    }
    ServiceError::BadAnswer
}
