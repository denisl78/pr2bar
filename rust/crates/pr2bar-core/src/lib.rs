//! The part of pr2bar that every front end shares: the list on disk, pull request links,
//! coding agent sessions, the MCP server, and the Bitbucket, GitHub and GitLab clients.

pub mod adf;
mod bitbucket;
pub mod changes;
pub mod claude;
pub mod client;
pub mod comments;
pub mod config_text;
pub mod credentials;
pub mod agent_setup;
pub mod discovery;
mod github;
mod gitlab;
pub mod issues;
pub mod jira;
pub mod json;
pub mod link;
pub mod mcp;
pub mod models;
pub mod outdated;
pub mod refresher;
pub mod session;
pub mod status;
pub mod store;
pub mod updates;
pub mod views;

pub use link::{PrLink, Service};
pub use models::{AppState, Builds, Check, CheckState, Group, Snapshot, Status, TrackedPr};
pub use session::AgentSession;
pub use store::Store;
