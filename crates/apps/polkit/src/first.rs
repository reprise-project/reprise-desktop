//! The first prompt each user's last conversation reported, so the next box opens on it and a
//! one-time code asked ahead of the password is typed where it is asked. Kept in
//! `$XDG_STATE_HOME/reprise/polkit.toml` (0600): prompt text only, never an answer. After a start
//! that could not read the file every box opens on the password until its user's prompt is learnt.

use std::collections::BTreeMap;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::LazyLock;

use repriseconf::statefile;
use reprisexdg::worker::{WAIT, Worker};

use crate::helper::Prompt;

type Users = BTreeMap<String, Prompt>;

/// Reads and writes in turn, so the file ends on the newest memory.
static FILE: LazyLock<Worker> = LazyLock::new(|| Worker::new("polkit-first"));

pub fn path() -> PathBuf {
    statefile::path("polkit")
}

/// Without a path (the tests) nothing is read or written.
#[derive(Default)]
pub struct FirstPrompts {
    path: Option<PathBuf>,
    users: Users,
}

impl FirstPrompts {
    pub fn load(path: PathBuf) -> FirstPrompts {
        let file = path.clone();
        let read = FILE.ask(WAIT, move || statefile::load(&file));
        if read.is_none() {
            log::warn!("{} does not answer; boxes open on the password", path.display());
        }
        let users = read.and_then(Result::ok).unwrap_or_default();
        FirstPrompts { path: Some(path), users }
    }

    /// The prompt a box for `user` opens on.
    pub fn get(&self, user: &str) -> Prompt {
        self.users.get(user).cloned().unwrap_or_else(Prompt::password)
    }

    pub fn learn(&mut self, user: &str, prompt: &Prompt) {
        if self.get(user) == *prompt {
            return;
        }
        let was = self.users.clone();
        if *prompt == Prompt::password() {
            self.users.remove(user);
        } else {
            self.users.insert(user.to_string(), prompt.clone());
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let now = self.users.clone();
        // Off the UI thread: the write syncs the file and its directory.
        drop(FILE.send(move || {
            // The first write makes the file under the umask.
            if statefile::save_changes(&path, &was, &now)
                && let Err(e) = std::fs::set_permissions(&path, Permissions::from_mode(0o600))
            {
                log::warn!("{} stays open to other accounts: {e}", path.display());
            }
        }));
    }

    /// Block until the last write is done.
    #[cfg(test)]
    pub fn wait(&self) {
        FILE.send(|| ()).wait(std::time::Duration::from_secs(60)).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code() -> Prompt {
        Prompt { text: "Verification code:".into(), echo: false }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("reprise-polkit-first-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_prompt_learnt_after_a_failed_read_is_kept_beside_those_in_the_file() {
        let dir = scratch("unread");
        let path = dir.join("polkit.toml");
        let mut first = FirstPrompts::load(path.clone());
        first.learn("alice", &code());
        first.wait();
        let mode = |mode| std::fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        mode(0o000);
        let mut unread = FirstPrompts::load(path.clone());
        assert_eq!(unread.get("alice"), Prompt::password());
        mode(0o600);
        unread.learn("bob", &code());
        unread.wait();
        let again = FirstPrompts::load(path);
        assert_eq!((again.get("alice"), again.get("bob")), (code(), code()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_learned_prompt_is_read_back_per_user_from_a_private_file() {
        let dir = scratch("round");
        let path = dir.join("reprise").join("polkit.toml");
        let mut first = FirstPrompts::load(path.clone());
        assert_eq!(first.get("alice"), Prompt::password(), "nothing remembered");
        first.learn("alice", &code());
        let shown = Prompt { text: "Passcode:".into(), echo: true };
        first.learn("bob", &shown);
        first.wait();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let again = FirstPrompts::load(path.clone());
        assert_eq!(again.get("alice"), code());
        assert_eq!(again.get("bob"), shown);
        assert_eq!(again.get("carol"), Prompt::password());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stale_prompt_is_replaced_and_the_password_forgets_it() {
        let dir = scratch("stale");
        let path = dir.join("polkit.toml");
        let mut first = FirstPrompts::load(path.clone());
        first.learn("alice", &code());
        first.learn("alice", &Prompt::password());
        assert_eq!(first.get("alice"), Prompt::password());
        first.wait();
        assert_eq!(FirstPrompts::load(path.clone()).get("alice"), Prompt::password());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_broken_or_unreadable_file_remembers_nothing() {
        let dir = scratch("broken");
        let path = dir.join("polkit.toml");
        std::fs::write(&path, "[alice\ntext = 3\n\u{0}").unwrap();
        assert_eq!(FirstPrompts::load(path.clone()).get("alice"), Prompt::password());
        std::fs::write(&path, "[alice]\ntext = 3\necho = \"no\"\n").unwrap();
        assert_eq!(FirstPrompts::load(path.clone()).get("alice"), Prompt::password());
        std::fs::write(&path, [0xff, 0xfe, b'\n']).unwrap();
        assert_eq!(FirstPrompts::load(path.clone()).get("alice"), Prompt::password());
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir(&path).unwrap();
        let mut first = FirstPrompts::load(path.clone());
        assert_eq!(first.get("alice"), Prompt::password());
        first.learn("alice", &code());
        assert_eq!(first.get("alice"), code(), "kept for the agent's lifetime");
        let _ = std::fs::remove_dir_all(dir);
    }
}
