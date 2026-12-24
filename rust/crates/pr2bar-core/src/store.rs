use crate::models::AppState;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// The list on disk, shared by the app and the MCP server.
/// Every edit happens under a file lock, so the two never overwrite each other.
/// It never contains tokens: those stay in the system's keychain.
///
/// The locks are `flock` on macOS and Linux, the same as the Swift app takes, so both can share the folder.
pub struct Store {
    pub directory: PathBuf,
    /// Lock files held for as long as this store exists.
    held: Vec<File>,
}

impl Store {
    /// `PR2BAR_HOME`, or else the data folder: ~/Library/Application Support/pr2bar on macOS,
    /// ~/.local/share/pr2bar on Linux, %APPDATA%\pr2bar on Windows.
    pub fn open_default() -> io::Result<Store> {
        let dir = match std::env::var_os("PR2BAR_HOME") {
            Some(p) => PathBuf::from(p),
            None => {
                let base = dirs::data_dir().ok_or_else(|| io::Error::other("no data folder for this user"))?;
                Self::locate(&base)
            }
        };
        Self::open(dir)
    }

    pub fn open(directory: impl Into<PathBuf>) -> io::Result<Store> {
        let directory = directory.into();
        fs::create_dir_all(&directory)?;
        // The list names repositories and the folders agents work in: not for other people on the same computer.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&directory, fs::Permissions::from_mode(0o700));
        }
        Ok(Store { directory, held: Vec::new() })
    }

    /// Before version 1.3 the app was called PR Tracker. Its folder is taken over the first time,
    /// unless the old app is still running: then both use the old folder until it quits.
    pub fn locate(base: &Path) -> PathBuf {
        let new = base.join("pr2bar");
        let old = base.join("PR Tracker");
        if new.exists() || !old.exists() {
            return new;
        }
        if is_held(&old.join(".running")) {
            return old;
        }
        match fs::rename(&old, &new) {
            Ok(()) => new,
            Err(_) if new.exists() => new,
            Err(_) => old,
        }
    }

    fn file(&self) -> PathBuf {
        self.directory.join("prs.json")
    }

    fn load(&self) -> io::Result<AppState> {
        match fs::read(self.file()) {
            Ok(data) => serde_json::from_slice(&data).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(AppState::default()),
            Err(e) => Err(e),
        }
    }

    fn locked<T>(&self, body: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(self.directory.join(".lock"))?;
        lock.lock()?;
        let result = body();
        let _ = lock.unlock();
        result
    }

    pub fn read(&self) -> io::Result<AppState> {
        self.locked(|| self.load())
    }

    /// Read, change and save as one step. Nothing is saved if `change` fails.
    pub fn edit<T, E: From<io::Error>>(&self, change: impl FnOnce(&mut AppState) -> Result<T, E>) -> Result<T, E> {
        let mut outcome = None;
        self.locked(|| {
            let mut state = self.load()?;
            let result = change(&mut state);
            if result.is_ok() {
                self.save(&state)?;
            }
            outcome = Some(result);
            Ok(())
        })?;
        outcome.expect("the edit ran")
    }

    /// Pretty-printed with sorted keys, like the Swift app, and replaced in one step.
    fn save(&self, state: &AppState) -> io::Result<()> {
        let value = serde_json::to_value(state).map_err(io::Error::other)?; // a Value sorts its keys
        let data = serde_json::to_vec_pretty(&value).map_err(io::Error::other)?;
        let tmp = self.directory.join(format!(".prs.json.{}", std::process::id()));
        fs::write(&tmp, data)?;
        fs::rename(&tmp, self.file())
    }

    /// Held for as long as the app runs. Returns false if another copy already holds it.
    /// The MCP server then waits briefly for the app to check what an agent adds.
    pub fn claim_running(&mut self) -> bool {
        self.claim(".running")
    }

    /// Holds a lock file in the folder for as long as this store exists. Returns false if another process holds it.
    pub fn claim(&mut self, name: &str) -> bool {
        let Ok(file) = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(self.directory.join(name)) else {
            return true;
        };
        match file.try_lock() {
            Ok(()) => {
                self.held.push(file);
                true
            }
            Err(_) => false,
        }
    }

    pub fn app_is_running(&self) -> bool {
        is_held(&self.running_path())
    }

    fn running_path(&self) -> PathBuf {
        self.directory.join(".running")
    }
}

fn is_held(path: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).write(true).open(path) else { return false };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::PrLink;

    #[test]
    fn edits_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        store
            .edit(|s| {
                let g = s.group_id_named("Login");
                s.add(&PrLink::find("https://bitbucket.org/acme/api/pull-requests/1"), g.as_deref(), None);
                Ok::<_, io::Error>(())
            })
            .unwrap();
        let again = Store::open(dir.path()).unwrap().read().unwrap();
        assert_eq!(again.prs.len(), 1);
        assert_eq!(again.groups[0].name, "Login");
        let failed: Result<(), io::Error> = store.edit(|s| {
            s.prs.clear();
            Err(io::Error::other("no"))
        });
        assert!(failed.is_err());
        assert_eq!(store.read().unwrap().prs.len(), 1, "a failed edit saves nothing");
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("pr2bar");
        Store::open(&folder).unwrap();
        assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    }

    /// A newer pr2bar may write fields this one doesn't know. Saving the list must keep them, at every level.
    #[test]
    fn keeps_what_a_newer_version_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let newer = serde_json::json!({
            "version": 1, "future": {"a": 1},
            "settings": {"intervalSeconds": 120, "notifications": true, "futureSetting": "x"},
            "groups": [{"id": "g", "name": "G", "collapsed": false, "futureGroup": true}],
            "prs": [{
                "key": "github.com/a/b/pull/1", "url": "https://github.com/a/b/pull/1", "repo": "a/b", "number": 1,
                "host": "github.com", "addedAt": 1.0, "futurePr": [1, 2],
                "session": {"inOrca": false, "claudeSession": "4721a313-bd20-426e-b9c5-24ebcb598a52", "futureSession": 1},
                "snapshot": {
                    "title": "T", "author": "A", "sourceBranch": "s", "targetBranch": "t", "status": "ready", "summary": "S",
                    "checks": [{"label": "L", "state": "pass", "blocking": false, "futureCheck": "y"}],
                    "builds": {"passed": 0, "failed": 0, "running": 0}, "approvedBy": [], "changesRequestedBy": [],
                    "fetchedAt": 2.0, "futureSnapshot": {"deep": [true]},
                    "comments": [{"author": "C", "at": 3.0, "text": "hi", "url": "u", "futureComment": 0}]
                }
            }]
        });
        fs::write(dir.path().join("prs.json"), newer.to_string()).unwrap();
        let store = Store::open(dir.path()).unwrap();
        store.edit(|s| { s.prs[0].number = 1; Ok::<_, io::Error>(()) }).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(dir.path().join("prs.json")).unwrap()).unwrap();
        assert_eq!(saved, newer, "nothing is lost");
    }

    #[test]
    fn running() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Store::open(dir.path()).unwrap();
        assert!(!app.app_is_running());
        assert!(app.claim_running());
        let mut second = Store::open(dir.path()).unwrap();
        assert!(second.app_is_running());
        assert!(!second.claim_running(), "one copy at a time");
    }

    #[test]
    fn old_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Store::locate(&dir.path().join("none")).file_name().unwrap(), "pr2bar", "a new user gets the new folder");
        let mut old = Store::open(dir.path().join("PR Tracker")).unwrap();
        assert!(old.claim_running());
        assert_eq!(Store::locate(dir.path()).file_name().unwrap(), "PR Tracker", "not moved while the old app runs");
        drop(old);
        assert_eq!(Store::locate(dir.path()).file_name().unwrap(), "pr2bar", "moved once it quits");
    }

    /// A file the Swift app wrote, with every kind of field.
    #[test]
    fn reads_and_writes_the_swift_format() {
        let swift = r#"{
  "groups" : [ { "collapsed" : false, "id" : "6A1F", "name" : "Login" } ],
  "lastRefresh" : 1766500000.5,
  "prs" : [ {
    "addedAt" : 1766400000.25, "groupID" : "6A1F", "host" : "github.com",
    "key" : "github.com/acme/web/pull/7", "number" : 7, "repo" : "acme/web",
    "url" : "https://github.com/acme/web/pull/7", "baseline" : "ready",
    "session" : { "claudeSession" : "4721a313-bd20-426e-b9c5-24ebcb598a52", "directory" : "/w", "inOrca" : false },
    "snapshot" : {
      "approvedBy" : [ "sam" ], "author" : "me", "builds" : { "failed" : 0, "passed" : 2, "running" : 0 },
      "changesRequestedBy" : [ ], "checks" : [ { "blocking" : false, "label" : "Approvals", "state" : "pass" } ],
      "fetchedAt" : 1766500000.5, "head" : "abc", "mergeMethod" : "squash", "sourceBranch" : "fix",
      "status" : "ready", "summary" : "Ready to merge", "targetBranch" : "main", "title" : "Fix login"
    }
  } ],
  "settings" : { "intervalSeconds" : 120, "notifications" : true },
  "version" : 1
}"#;
        let state: AppState = serde_json::from_str(swift).unwrap();
        let back: serde_json::Value = serde_json::to_value(&state).unwrap();
        assert_eq!(back, serde_json::from_str::<serde_json::Value>(swift).unwrap(), "nothing is lost or renamed");
    }
}
