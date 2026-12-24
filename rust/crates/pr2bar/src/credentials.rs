//! Tokens, one per server, in the system's keyring: the Secret Service on Linux (GNOME Keyring, KWallet),
//! the Keychain on macOS, the Credential Manager on Windows. Never in the list's folder.
//! Which servers have one is kept next to the list, since a keyring can't be listed.

use pr2bar_core::Service;
use pr2bar_core::client::Credential;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

const SERVICE: &str = "pr2bar";

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    hosts: BTreeSet<String>,
    /// Which of those hosts are GitHub or GitLab servers, for when no pull request in the list tells.
    github_hosts: BTreeSet<String>,
    #[serde(default)] // not in files from before version 2.0
    gitlab_hosts: BTreeSet<String>,
    /// Jira sites. Not in `hosts`, so that nothing looks for pull requests there.
    #[serde(default)]
    jira: BTreeSet<String>,
}

#[derive(Clone)]
pub struct Credentials {
    file: PathBuf,
    saved: Arc<RwLock<Saved>>,
    /// Read from the keyring once, at the start.
    tokens: Arc<RwLock<HashMap<String, Credential>>>,
}

impl Credentials {
    pub fn load(directory: PathBuf) -> Credentials {
        let file = directory.join("accounts.json");
        let saved: Saved = std::fs::read(&file).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let tokens = saved
            .hosts
            .iter()
            .chain(saved.jira.iter())
            .filter_map(|h| {
                let secret = keyring::Entry::new(SERVICE, h).ok()?.get_password().ok()?;
                Some((h.clone(), serde_json::from_str(&secret).ok()?))
            })
            .collect();
        Credentials { file, saved: Arc::new(RwLock::new(saved)), tokens: Arc::new(RwLock::new(tokens)) }
    }

    pub fn get(&self, host: &str) -> Option<Credential> {
        self.tokens.read().unwrap().get(host).cloned()
    }

    pub fn hosts(&self) -> Vec<String> {
        self.saved.read().unwrap().hosts.iter().cloned().collect()
    }

    /// Which service the server ran when its token was saved.
    pub fn service(&self, host: &str) -> Service {
        let saved = self.saved.read().unwrap();
        if saved.github_hosts.contains(host) {
            Service::Github
        } else if saved.gitlab_hosts.contains(host) {
            Service::Gitlab
        } else {
            Service::Bitbucket
        }
    }

    pub fn save(&self, host: &str, credential: &Credential, service: Service) -> Result<(), String> {
        let secret = serde_json::to_string(credential).map_err(|e| e.to_string())?;
        keyring::Entry::new(SERVICE, host).and_then(|e| e.set_password(&secret)).map_err(|e| format!("The keyring refused to save the token: {e}"))?;
        self.tokens.write().unwrap().insert(host.into(), credential.clone());
        let mut saved = self.saved.write().unwrap();
        saved.hosts.insert(host.into());
        saved.github_hosts.remove(host);
        saved.gitlab_hosts.remove(host);
        match service {
            Service::Github => _ = saved.github_hosts.insert(host.into()),
            Service::Gitlab => _ = saved.gitlab_hosts.insert(host.into()),
            Service::Bitbucket => {}
        }
        self.write(&saved);
        Ok(())
    }

    pub fn jira_sites(&self) -> Vec<String> {
        self.saved.read().unwrap().jira.iter().cloned().collect()
    }

    /// A Jira site's token, in the keyring like the others.
    pub fn save_jira(&self, site: &str, credential: &Credential) -> Result<(), String> {
        let secret = serde_json::to_string(credential).map_err(|e| e.to_string())?;
        keyring::Entry::new(SERVICE, site).and_then(|e| e.set_password(&secret)).map_err(|e| format!("The keyring refused to save the token: {e}"))?;
        self.tokens.write().unwrap().insert(site.into(), credential.clone());
        let mut saved = self.saved.write().unwrap();
        saved.jira.insert(site.into());
        self.write(&saved);
        Ok(())
    }

    pub fn remove(&self, host: &str) {
        if let Ok(entry) = keyring::Entry::new(SERVICE, host) {
            let _ = entry.delete_credential();
        }
        self.tokens.write().unwrap().remove(host);
        let mut saved = self.saved.write().unwrap();
        saved.hosts.remove(host);
        saved.github_hosts.remove(host);
        saved.gitlab_hosts.remove(host);
        saved.jira.remove(host);
        self.write(&saved);
    }

    fn write(&self, saved: &Saved) {
        if let Ok(data) = serde_json::to_vec_pretty(saved) {
            let _ = std::fs::write(&self.file, data);
        }
    }
}
