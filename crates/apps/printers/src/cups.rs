//! An admin operation goes over the peer credentials first; if cupsd says no, to cups-pk-helper
//! (pkhelper.rs), else through pkexec and reprise-printers-helper (pkexec.rs), else it is
//! [`Error::NeedsHelper`].

use std::sync::Arc;
use std::time::Duration;

use reprisebus::polkit::Told;
use reprisekit::tr;

use crate::avahi;
use crate::http::{self, Server};
use crate::ipp::{self, JOB, OPERATION, PRINTER, Request, Response, Value};
use crate::pkexec;
use crate::pkhelper::{self, Call, Helper};
use crate::ppd;
use reprise_printers_helper::{Driver as HelperDriver, Verb, holds_userinfo};
pub use repriseapp::print::cups::printer_uri;
use repriseapp::print::cups::{self as print, escape};
use repriseapp::print::login_name;

const PRINT_JOB: u16 = 0x0002;
const CANCEL_JOB: u16 = 0x0008;
const GET_JOB_ATTRIBUTES: u16 = 0x0009;
const GET_JOBS: u16 = 0x000A;
const GET_PRINTER_ATTRIBUTES: u16 = 0x000B;
const HOLD_JOB: u16 = 0x000C;
const RELEASE_JOB: u16 = 0x000D;
const RESTART_JOB: u16 = 0x000E;
const PAUSE_PRINTER: u16 = 0x0010;
const RESUME_PRINTER: u16 = 0x0011;
const CANCEL_JOBS: u16 = 0x0038;
const CANCEL_MY_JOBS: u16 = 0x0039;
const CUPS_GET_DEFAULT: u16 = 0x4001;
const CUPS_GET_PRINTERS: u16 = 0x4002;
const CUPS_ADD_MODIFY_PRINTER: u16 = 0x4003;
const CUPS_DELETE_PRINTER: u16 = 0x4004;
const CUPS_ACCEPT_JOBS: u16 = 0x4008;
const CUPS_REJECT_JOBS: u16 = 0x4009;
const CUPS_SET_DEFAULT: u16 = 0x400A;
const CUPS_GET_DEVICES: u16 = 0x400B;
const CUPS_GET_PPDS: u16 = 0x400C;
const CUPS_MOVE_JOB: u16 = 0x400D;

const NOT_AUTHENTICATED: u16 = 0x0402;
const NOT_FOUND: u16 = 0x0406;
const NOT_AUTHORIZED: u16 = 0x0403;
const FORBIDDEN: u16 = 0x0401;

mod devices;
mod lpoptions;
mod model;
mod ops;
mod options;
mod setup;

pub use devices::*;
pub use lpoptions::*;
pub use model::*;
pub use ops::*;
pub use options::*;
pub use setup::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NotRunning,
    /// The print server takes encrypted connections alone.
    Encrypted,
    Denied,
    /// cupsd said no, cups-pk-helper is not installed, and pkexec cannot make the change.
    NeedsHelper,
    /// polkit refused the password, asked for by cups-pk-helper or pkexec.
    NotAuthorized,
    /// The password prompt was dismissed: nothing to tell.
    Dismissed,
    /// The password prompt was open too long, or its password was refused after a part was made.
    Prompt(Told),
    Refused(String),
    /// No answer, or none that reads: what an earlier read showed may still hold.
    NoAnswer(String),
}

impl Error {
    pub fn text(&self) -> String {
        match self {
            Error::NotRunning => repriseapp::print::cups::Error::NotRunning.text(),
            Error::Encrypted => print::Error::Encrypted.text(),
            Error::Denied => tr!("cups-denied"),
            Error::NeedsHelper => tr!("cups-needs-helper", denied = Error::Denied.text()),
            Error::NotAuthorized => tr!("cups-not-authorized"),
            Error::Prompt(told) => reprisebus::told_text!(told.clone()),
            Error::Refused(why) | Error::NoAnswer(why) => why.clone(),
            Error::Dismissed => String::new(),
        }
    }

    /// [`Told::after`]; the text of [`Error::NotAuthorized`] says that nothing was changed too.
    pub(crate) fn after(self, made: bool) -> Error {
        match self {
            Error::Prompt(told) => Error::Prompt(told.after(made)),
            Error::NotAuthorized if made => Error::Prompt(Told::NotAllowed),
            e => e,
        }
    }
}

/// Logs what an administrator would change for an [`Error::NeedsHelper`] refusal shown: the box
/// only says to ask one.
pub fn log_needs_helper() {
    log::warn!(
        "cupsd refused an admin operation, cups-pk-helper is not installed and pkexec cannot \
         make it: only the SystemGroup of /etc/cups/cups-files.conf may"
    );
}

impl From<http::Error> for Error {
    fn from(e: http::Error) -> Error {
        match e {
            http::Error::Unreachable(_) => Error::NotRunning,
            http::Error::Encrypted => Error::Encrypted,
            http::Error::Denied => Error::Denied,
            http::Error::Unanswered(e) => (*e).into(),
            e => Error::NoAnswer(print::Error::from(e).text()),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug)]
pub struct Client {
    pub server: Server,
    /// The command under way was given for the printers of another server: nothing is sent.
    pub moved: bool,
    pub user: String,
    pub helper: Arc<dyn Helper>,
    pub pkexec: bool,
}

impl Client {
    pub fn new() -> Client {
        let server = Server::find();
        Client {
            pkexec: pkexec::available(&server),
            server,
            moved: false,
            user: login_name(),
            helper: Arc::new(pkhelper::Bus::default()),
        }
    }

    /// client.conf may have changed, or cupsd's socket come up, since the last look. True when the
    /// printers are another server's now.
    pub fn find_server(&mut self) -> bool {
        let was = std::mem::replace(&mut self.server, Server::find());
        self.pkexec = pkexec::available(&self.server);
        was.at != self.server.at
    }

    pub(crate) fn check_moved(&self) -> Result<()> {
        match self.moved {
            true => Err(Error::Refused(tr!("cups-server-moved"))),
            false => Ok(()),
        }
    }

    /// Whether cups-pk-helper makes what this cupsd refuses: it knows only this computer's.
    fn helped(&self) -> bool {
        self.server.own && self.helper.installed()
    }

    /// `peer` is how the operation went over the peer credentials.
    fn admin(&self, peer: Result<()>, calls: impl FnOnce() -> Vec<Call>) -> Result<()> {
        match peer {
            Err(Error::Denied) if self.helped() => {
                pkhelper::run(self.helper.as_ref(), false, &calls())
            }
            Err(Error::Denied) if self.pkexec => pkexec::run(&calls()),
            Err(Error::Denied) => Err(Error::NeedsHelper),
            r => r,
        }
    }

    /// An IPP error status is an [`Error`].
    pub(crate) fn call(&self, resource: &str, req: Request) -> Result<Response> {
        accepted(self.send(resource, req, http::TIMEOUT)?)
    }

    /// `None` when cupsd answers that it has none of what `req` asks for.
    fn find(&self, resource: &str, req: Request) -> Result<Option<Response>> {
        let resp = self.send(resource, req, http::TIMEOUT)?;
        if resp.status == NOT_FOUND {
            return Ok(None);
        }
        accepted(resp).map(Some)
    }

    /// Returns the answer whatever its IPP status.
    fn send(&self, resource: &str, req: Request, timeout: Duration) -> Result<Response> {
        self.check_moved()?;
        let mut uris = req.groups.iter().filter_map(|g| g.str("device-uri"));
        if !self.server.own && uris.any(holds_userinfo) {
            return Err(Error::Refused(tr!("cups-password-elsewhere")));
        }
        let req = req.op_attr("requesting-user-name", Value::name(&self.user));
        let head = req.encode_head();
        let (data, len) = (&mut req.data.as_slice(), req.data.len() as u64);
        let reply = http::post_read(&self.server, resource, &head, data, len, &self.user, timeout)?;
        ipp::parse(&reply.body).map_err(|e| {
            log::warn!("cupsd's reply does not read as IPP: {}", e.0);
            Error::NoAnswer(print::Error::BadReply.text())
        })
    }
}

fn accepted(resp: Response) -> Result<Response> {
    if resp.ok() {
        return Ok(resp);
    }
    Err(match resp.status {
        FORBIDDEN | NOT_AUTHENTICATED | NOT_AUTHORIZED => Error::Denied,
        code => Error::Refused(
            resp.message()
                .map(sentence)
                .unwrap_or_else(|| tr!("cups-refused-status", code = format!("{code:04x}"))),
        ),
    })
}

/// `s` with the user name and password taken out of every URL in it (`smb://user:pass@host`
/// reads `smb://host`), for the log and the message boxes.
pub fn without_userinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let url = &tail[..tail.find(char::is_whitespace).unwrap_or(tail.len())];
        let host = match holds_userinfo(&format!("://{url}")) {
            true => url.rfind('@').map_or(0, |at| at + 1),
            false => 0,
        };
        rest = &tail[host..];
    }
    out.push_str(rest);
    out
}

/// cupsd's messages come lowercase and unpunctuated at times; a box
/// shows a sentence.
pub fn sentence(s: &str) -> String {
    let s = without_userinfo(s.trim());
    let mut out: String =
        s.chars().take(1).flat_map(char::to_uppercase).chain(s.chars().skip(1)).collect();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

fn job_uri(id: i32) -> String {
    format!("ipp://localhost/jobs/{id}")
}

#[cfg(test)]
pub(crate) mod tests;
