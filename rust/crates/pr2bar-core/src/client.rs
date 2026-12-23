//! The Bitbucket and GitHub clients. Not ported yet: the Swift app still does every check.
//!
//! To port, from `Sources/Core`: `PRClient.swift` (HTTP, retries), `BitbucketClient.swift`, `GitHubClient.swift`,
//! `StatusMapper.swift` (service answers to a `Snapshot`), `Refresher.swift`, `Discovery.swift`, `Changes.swift`.
//! `Tests/mock_server.py` stands in for both services, so the Swift tests can be ported unchanged.

use crate::link::PrLink;
use crate::models::Snapshot;

/// A token for one server. Bitbucket Cloud also needs the Atlassian email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub email: String,
    pub token: String,
}

/// What Bitbucket and GitHub each have to provide.
pub trait PrService {
    /// The current state of one pull request.
    fn snapshot(&self, link: &PrLink) -> Result<Snapshot, ClientError>;
}

#[derive(Debug)]
pub enum ClientError {
    /// No token for this server.
    NotConnected(String),
    /// The token was refused or lacks a permission.
    Unauthorized(String),
    NotFound,
    /// Network trouble or an answer that couldn't be read.
    Other(String),
}
