//! What reprise-printers asks cupsd, as plain functions over a [`Client`], and the model types the windows read.
//! An admin operation goes over the peer credentials first; if cupsd says no, it goes to cups-pk-helper
//! (pkhelper.rs), else through pkexec and reprise-printers-helper (pkexec.rs) when it can make it,
//! else [`Error::NeedsHelper`].

use std::sync::Arc;
use std::time::Duration;

use reprisekit::tr;

use crate::avahi;
use crate::http::{self, Server};
use crate::ipp::{self, JOB, OPERATION, PRINTER, Request, Response, Value};
use crate::pkexec;
use crate::pkhelper::{self, Call, Helper};
use crate::ppd;
use reprise_printers_helper::{Driver as HelperDriver, Verb};
use repriseapp::print::cups::escape;
pub use repriseapp::print::cups::printer_uri;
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
    Denied,
    /// cupsd said no to an admin operation, cups-pk-helper, which could
    /// ask for a password instead, is not installed, and pkexec cannot make it.
    NeedsHelper,
    /// cups-pk-helper was asked and polkit refused the password.
    NotAuthorized,
    /// cups-pk-helper was asked and the password prompt was dismissed:
    /// nothing to tell.
    Dismissed,
    Refused(String),
}

impl Error {
    pub fn text(&self) -> String {
        match self {
            Error::NotRunning => tr!("cups-not-running"),
            Error::Denied => tr!("cups-denied"),
            Error::NeedsHelper => tr!("cups-needs-helper", denied = Error::Denied.text()),
            Error::NotAuthorized => tr!("cups-not-authorized"),
            Error::Refused(why) => why.clone(),
            Error::Dismissed => String::new(),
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
            http::Error::Denied => Error::Denied,
            http::Error::Io(why) => Error::Refused(without_userinfo(&why)),
            http::Error::TimedOut(_) => Error::Refused(tr!("cups-timed-out")),
            http::Error::Status(code) => Error::Refused(format!("HTTP {code}")),
            http::Error::BadReply(what) => Error::Refused(format!("bad HTTP reply: {what}")),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// cupsd's address, the login name requests go out under, the way
/// to cups-pk-helper, and whether pkexec is there when it is not.
#[derive(Clone, Debug)]
pub struct Client {
    pub server: Server,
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
            user: login_name(),
            helper: Arc::new(pkhelper::Bus::default()),
        }
    }

    /// Looks for cupsd again: its socket may have come up after this client.
    pub fn find_server(&mut self) {
        self.server = Server::find();
        self.pkexec = pkexec::available(&self.server);
    }

    /// An admin operation: `peer` is how it went over the peer
    /// credentials. When cupsd said no, `calls` go to cups-pk-helper if
    /// it is installed, else through pkexec.
    fn admin(&self, peer: Result<()>, calls: impl FnOnce() -> Vec<Call>) -> Result<()> {
        match peer {
            Err(Error::Denied) if self.helper.installed() => {
                pkhelper::run(self.helper.as_ref(), &calls())
            }
            Err(Error::Denied) if self.pkexec => pkexec::run(&calls()),
            Err(Error::Denied) => Err(Error::NeedsHelper),
            r => r,
        }
    }

    /// Send `req` to `resource` and read the answer; an IPP error status
    /// is an [`Error`].
    pub(crate) fn call(&self, resource: &str, req: Request) -> Result<Response> {
        self.call_within(resource, req, http::TIMEOUT)
    }

    /// [`Client::call`], given up after `timeout`.
    fn call_within(&self, resource: &str, req: Request, timeout: Duration) -> Result<Response> {
        let resp = self.send(resource, req, timeout)?;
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

    /// Send `req` to `resource` and read the answer, whatever its IPP status.
    fn send(&self, resource: &str, req: Request, timeout: Duration) -> Result<Response> {
        let req = req.op_attr("requesting-user-name", Value::name(&self.user));
        let head = req.encode_head();
        let parts: [&[u8]; 2] = [&head, &req.data];
        let reply = http::post_parts(&self.server, resource, &parts, &self.user, timeout)?;
        ipp::parse(&reply.body)
            .map_err(|e| Error::Refused(tr!("cups-unreadable-reply", why = e.0.to_string())))
    }
}

impl Default for Client {
    fn default() -> Client {
        Client::new()
    }
}

/// `s` with the user name and password taken out of every URL in it (`smb://user:pass@host`
/// reads `smb://host`), for the log and the message boxes.
pub fn without_userinfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("://") {
        let (head, tail) = rest.split_at(i + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| {
                matches!(c, '/' | '?' | '#' | '"' | '\'' | '>' | ')') || c.is_whitespace()
            })
            .unwrap_or(tail.len());
        let host = tail[..end].rfind('@').map_or(0, |at| at + 1);
        rest = &tail[host..];
    }
    out.push_str(rest);
    out
}

/// cupsd's messages come lowercase and unpunctuated at times; a box
/// shows a sentence.
pub fn sentence(s: &str) -> String {
    let s = without_userinfo(s.trim());
    let mut out: String = s
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .chain(s.chars().skip(1))
        .collect();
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
