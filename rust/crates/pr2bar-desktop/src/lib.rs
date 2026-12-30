//! What pr2bar's desktop apps share: the tray app pr2bar and the Jira window pr2bar-ui.

#[cfg(target_os = "linux")]
pub mod desktop;
pub mod launch;
#[cfg(target_os = "linux")]
pub mod theme;
