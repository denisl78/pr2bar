//! The part of pr2bar that every front end shares: the list on disk, pull request links,
//! coding agent sessions, the MCP server, and (to come) the Bitbucket and GitHub clients.

pub mod client;
pub mod link;
pub mod mcp;
pub mod models;
pub mod session;
pub mod store;

pub use link::{PrLink, Service};
pub use models::{AppState, Check, CheckState, Group, Snapshot, Status, TrackedPr};
pub use session::AgentSession;
pub use store::Store;
