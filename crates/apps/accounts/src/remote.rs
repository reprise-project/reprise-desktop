//! Your Remote Desktop password through the login manager's account socket: what the Password
//! page's section reads of it, and the create, change and remove requests its dialogs send, each
//! off the loop. The same read tells whether General can set who may log on remotely.

use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use reprise_accounts_helper::remote::{REMOTE_GROUP, group};
use reprisebus::login;
use reprisekit::controls::remotepassword::{Access, Action, Answer, Facts, Manager};
use repriselogin::account::{
    ACCOUNT_SOCKET, AccountRefusal, AccountReply, AccountRequest, RemoteAccess, RemotePassword,
};
use repriselogin::frame::{read_msg, write_msg};
use repriselogin::machine::{MACHINE_CONFIG, MachineConfig};

/// How long a create, change or remove may take: past the login manager's own bound, its 5 s
/// group look-up and 25 s password check, with room for storing the password.
pub const TIMEOUT: Duration = Duration::from_secs(40);
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

/// `req` sent over one connection to the socket at `path`, and the one reply read back.
pub fn ask(path: &Path, req: &AccountRequest, timeout: Duration) -> Result<AccountReply, String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let mut s = UnixStream::connect(path).map_err(|e| at(&e))?;
    s.set_read_timeout(Some(timeout)).map_err(|e| at(&e))?;
    s.set_write_timeout(Some(timeout)).map_err(|e| at(&e))?;
    write_msg(&mut s, req).map_err(|e| at(&e))?;
    read_msg(&mut s).map_err(|e| at(&e))
}

/// Where a read looks; tests give their own.
#[derive(Clone)]
pub struct Sources {
    pub socket: PathBuf,
    pub manager: fn() -> login::Manager,
    /// Whether this computer has [`REMOTE_GROUP`]; a failed read counts as having it.
    pub has_group: fn() -> bool,
    /// The login manager's settings.
    pub config: PathBuf,
    /// How long a read waits after the login manager did not answer.
    pub retry: Duration,
}

impl Default for Sources {
    /// This computer's; under test no login manager, so nothing reaches the bus.
    fn default() -> Sources {
        Sources {
            socket: ACCOUNT_SOCKET.into(),
            manager: if cfg!(test) {
                || login::Manager::Missing
            } else {
                login::manager
            },
            has_group: || !matches!(group(REMOTE_GROUP), Ok(None)),
            config: MACHINE_CONFIG.into(),
            retry: Duration::from_secs(5),
        }
    }
}

/// Whether User Accounts can set who may log on from another computer, and what to say of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogOn {
    Ready,
    /// Remote logins are off on this computer. Who may log on can be set for when they are on.
    Off,
    /// The login manager is not the one running; as for `Off`.
    Stopped,
    /// The login manager or its group is not on this computer.
    Missing,
    /// The login manager's settings name this group instead, which could grant anything else.
    OtherGroup(String),
}

impl LogOn {
    /// The settings can set who may log on.
    pub fn settable(&self) -> bool {
        matches!(self, LogOn::Ready | LogOn::Off | LogOn::Stopped)
    }

    fn read(src: &Sources, manager: login::Manager) -> LogOn {
        if manager == login::Manager::Missing || !(src.has_group)() {
            return LogOn::Missing;
        }
        let text = std::fs::read_to_string(&src.config).unwrap_or_else(|e| {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("{}: {e}", src.config.display());
            }
            String::new()
        });
        let remote = MachineConfig::parse(&text).0.remote;
        if remote.group != REMOTE_GROUP {
            LogOn::OtherGroup(remote.group)
        } else if manager == login::Manager::Stopped {
            LogOn::Stopped
        } else if remote.enabled {
            LogOn::Ready
        } else {
            LogOn::Off
        }
    }
}

/// What one read found: everything [`Facts`] holds but whose account is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub manager: Manager,
    /// What the login manager answered; `Allowed` until it answers.
    pub access: Access,
    pub log_on: LogOn,
}

impl Found {
    pub fn silent(&self) -> bool {
        self.manager == Manager::Running(Answer::Silent)
    }
}

/// The login manager's state and, while it runs, its answer on your Remote Desktop password.
/// A failed ask logs at `failed`.
pub fn read(src: &Sources, failed: log::Level) -> Found {
    let silent = |why: String| {
        log::log!(failed, "account status: {why}");
        (Answer::Silent, Access::Allowed)
    };
    let state = (src.manager)();
    let log_on = LogOn::read(src, state);
    let idle = |manager| Found {
        manager,
        access: Access::Allowed,
        log_on: log_on.clone(),
    };
    let (answer, access) = match state {
        login::Manager::Missing => return idle(Manager::Missing),
        login::Manager::Stopped => return idle(Manager::Stopped),
        login::Manager::Running => {
            match ask(&src.socket, &AccountRequest::Status, STATUS_TIMEOUT) {
                Ok(AccountReply::Status {
                    remote_password,
                    access,
                }) => (answer_of(remote_password), access_of(access)),
                Ok(other) => silent(format!("answered {other:?}")),
                Err(e) => silent(e),
            }
        }
    };
    Found {
        manager: Manager::Running(answer),
        access,
        log_on,
    }
}

fn answer_of(held: RemotePassword) -> Answer {
    match held {
        RemotePassword::Unset => Answer::Has(false),
        RemotePassword::Set => Answer::Has(true),
        RemotePassword::TooShort => Answer::TooShort,
    }
}

fn access_of(access: RemoteAccess) -> Access {
    match access {
        RemoteAccess::Allowed => Access::Allowed,
        RemoteAccess::Off => Access::RemoteLoginsOff,
        RemoteAccess::NotInGroup { group } => Access::NotInGroup(group),
        RemoteAccess::Root => Access::Root,
    }
}

type Asked = Receiver<Result<AccountReply, String>>;

/// A create, change or remove under way, sent from the dialog of generation `from`.
pub struct Change {
    pub action: Action,
    pub from: u64,
    pub rx: Asked,
}

/// What is known of your Remote Desktop password, and the read and change under way.
#[derive(Default)]
pub struct Remote {
    pub found: Option<Found>,
    pub reading: Option<Receiver<Found>>,
    pub change: Option<Change>,
    /// The generation the next dialog opens with.
    pub opened: u64,
}

/// What a finished change did.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    Refused(AccountRefusal),
}

impl Remote {
    /// The section's facts for an account that is `yours`; `None` until the first read lands.
    pub fn facts(&self, yours: bool) -> Option<Facts> {
        let f = self.found.as_ref()?;
        Some(Facts {
            manager: f.manager,
            yours,
            access: f.access.clone(),
            busy: self.change.is_some(),
        })
    }

    /// The read, once it is in.
    pub fn read_landed(&mut self) -> Option<&Found> {
        let got = match self.reading.as_ref()?.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                self.reading = None;
                return None;
            }
        };
        self.reading = None;
        self.found = Some(got);
        self.found.as_ref()
    }

    /// The change, once its reply is in, with the dialog generation that sent it. A `Done`
    /// shows at once, a remove leaving you none and a create or change one, and outdates a read
    /// still under way.
    pub fn change_landed(&mut self) -> Option<(u64, Ended)> {
        let c = self.change.as_ref()?;
        let got = match c.rx.try_recv() {
            Ok(got) => got,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("the request ended without a reply".into()),
        };
        let Change { action, from, .. } = self.change.take()?;
        let ended = match got {
            Ok(AccountReply::Done) => {
                if let Some(Found {
                    manager: m @ Manager::Running(_),
                    ..
                }) = &mut self.found
                {
                    *m = Manager::Running(Answer::Has(action != Action::Remove));
                }
                self.reading = None;
                Ended::Done
            }
            Ok(AccountReply::Refused { reason }) => Ended::Refused(reason),
            Ok(other) => {
                log::warn!("Remote Desktop password: answered {other:?}");
                Ended::Refused(AccountRefusal::Failed)
            }
            Err(e) => {
                log::warn!("Remote Desktop password: {e}");
                Ended::Refused(AccountRefusal::Failed)
            }
        };
        Some((from, ended))
    }
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
