//! Pausing, cancelling and defaulting a printer, the job operations, the test page and printing a
//! file.

use super::*;
use repriseapp::print::cups as print;

const TEST_PAGES: [(&str, &str); 2] = [
    (
        "/usr/share/cups/data/default-testpage.pdf",
        "application/pdf",
    ),
    (
        "/usr/share/cups/data/testprint",
        "application/vnd.cups-banner",
    ),
];

pub(super) fn printer_op(c: &Client, op: u16, name: &str) -> Result<()> {
    let req = Request::new(op).op_attr("printer-uri", Value::uri(&printer_uri(name)));
    c.call("/admin/", req).map(drop)
}

pub fn pause(c: &Client, name: &str) -> Result<()> {
    c.admin(printer_op(c, PAUSE_PRINTER, name), || {
        vec![Call::PrinterSetEnabled(name.into(), false)]
    })
}

pub fn resume(c: &Client, name: &str) -> Result<()> {
    c.admin(printer_op(c, RESUME_PRINTER, name), || {
        vec![Call::PrinterSetEnabled(name.into(), true)]
    })
}

/// Cancel-Jobs leaves the kept aborted jobs, so they are purged as well. cups-pk-helper has no
/// per-printer cancel and is asked job by job. An account that may not cancel others' jobs, with
/// nothing to ask for a password, cancels and purges its own.
pub fn cancel_all(c: &Client, name: &str) -> Result<()> {
    let kept = aborted(c, Some(name))?;
    let peer = printer_op(c, CANCEL_JOBS, name);
    let by_peer = peer.is_ok();
    let mut one_by_one = Vec::new();
    if peer == Err(Error::Denied) && (c.helper.installed() || c.pkexec) {
        one_by_one = listed_jobs(c, Some(name), "not-completed")?;
        one_by_one.extend(kept.iter().cloned());
    }
    let all = c.admin(peer, || cancel_calls(&one_by_one));
    let purge: Vec<Job> = match all {
        Ok(()) if by_peer => kept,
        Err(Error::NeedsHelper) => {
            let req =
                Request::new(CANCEL_MY_JOBS).op_attr("printer-uri", Value::uri(&printer_uri(name)));
            c.call("/", req)?;
            kept.into_iter().filter(|j| j.owner == c.user).collect()
        }
        r => return r,
    };
    for j in purge {
        c.call("/jobs/", job_request(j.id, JobOp::Remove))?;
    }
    Ok(())
}

pub(super) fn cancel_calls(jobs: &[Job]) -> Vec<Call> {
    jobs.iter()
        .map(|j| Call::JobCancelPurge(j.id, j.state.done()))
        .collect()
}

/// Sets the server's default, and the user's own when an lpoptions names one, which would hide it.
/// Only the account's own without the right to set the server's and without cups-pk-helper.
pub fn set_default(c: &Client, name: &str) -> Result<()> {
    set_default_in(c, name, &own_lpoptions()?)
}

pub(super) fn set_default_in(c: &Client, name: &str, lpoptions: &std::path::Path) -> Result<()> {
    let text = read_lpoptions(lpoptions)?;
    let server = set_server_default(c, name);
    let has_own = own_default_in(&text, &system_lpoptions_text()).is_some();
    if has_own || server == Err(Error::NeedsHelper) {
        return edit_lpoptions(lpoptions, |text| with_user_default(text, name));
    }
    server
}

pub(super) fn set_server_default(c: &Client, name: &str) -> Result<()> {
    c.admin(printer_op(c, CUPS_SET_DEFAULT, name), || {
        vec![Call::PrinterSetDefault(name.into())]
    })
}

/// [`Error::NeedsHelper`] when this account can never change printers, answered within
/// [`print::LIST_TIMEOUT`].
pub fn may_change(c: &Client) -> Result<()> {
    c.admin(peer_admin(c), Vec::new)
}

/// Which changes go through a password prompt for this account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prompts {
    /// Adding, deleting, pausing, resuming and renaming a printer, a Properties sheet's changes and
    /// changing another account's document ([`Prompts::for_job`]).
    pub any: bool,
    /// The server's default printer: pkexec does not set it, so the account sets its own instead.
    pub set_default: bool,
    /// Cancelling every document, whoever owns them: pkexec cancels each one, cups-pk-helper asks
    /// only for other people's ([`Prompts::for_queue`]).
    pub cancel_all: bool,
}

impl Prompts {
    /// Whether pausing, resuming, restarting or cancelling `job` asks `user`: cupsd takes it for
    /// their own.
    pub fn for_job(&self, job: &Job, user: &str) -> bool {
        self.any && job.owner != user
    }

    /// These with `cancel_all` as `user` finds it for a queue holding `jobs`.
    pub fn for_queue<'a>(self, jobs: impl IntoIterator<Item = &'a Job>, user: &str) -> Prompts {
        Prompts {
            cancel_all: self.cancel_all || jobs.into_iter().any(|j| self.for_job(j, user)),
            ..self
        }
    }
}

/// None when cupsd gave no answer. It checks the account before it runs the request, so any other
/// IPP error is one it let through.
pub fn refuses_admin(c: &Client) -> Option<bool> {
    match c.send("/admin/", rights_request(), print::LIST_TIMEOUT) {
        Ok(r) => Some(matches!(
            r.status,
            FORBIDDEN | NOT_AUTHENTICATED | NOT_AUTHORIZED
        )),
        Err(Error::Denied) => Some(true),
        Err(_) => None,
    }
}

/// `refused` is [`refuses_admin`]'s answer. Asks cupsd nothing.
pub fn prompts(c: &Client, refused: bool) -> Prompts {
    let helper = refused && c.helper.installed();
    Prompts {
        any: refused && (helper || c.pkexec),
        set_default: helper,
        cancel_all: refused && !helper && c.pkexec,
    }
}

/// cupsd's answer to an admin request over the peer credentials. It takes the limit on
/// CUPS-Get-Devices for the one on changing printers, as the stock cupsd.conf sets both in one
/// `<Limit>`; a cupsd.conf that keeps only CUPS-Get-Devices to the admins is refused here too.
/// The request includes no backend, so it searches nothing.
fn peer_admin(c: &Client) -> Result<()> {
    c.call_within("/admin/", rights_request(), print::LIST_TIMEOUT)
        .map(drop)
}

fn rights_request() -> Request {
    Request::new(CUPS_GET_DEVICES)
        .op_attr("timeout", Value::Int(1))
        .add(OPERATION, "include-schemes", vec![Value::name("none")])
}

pub fn delete(c: &Client, name: &str) -> Result<()> {
    c.admin(printer_op(c, CUPS_DELETE_PRINTER, name), || {
        vec![Call::PrinterDelete(name.into())]
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobOp {
    Pause,
    Resume,
    Restart,
    Cancel,
    /// Cancel-Job for a finished job: purges it with its files, the only
    /// way cupsd lets it leave the history.
    Remove,
}

pub fn job_op(c: &Client, id: i32, op: JobOp) -> Result<()> {
    c.admin(c.call("/jobs/", job_request(id, op)).map(drop), || {
        vec![job_call(id, op)]
    })
}

fn job_request(id: i32, op: JobOp) -> Request {
    let code = match op {
        JobOp::Pause => HOLD_JOB,
        JobOp::Resume => RELEASE_JOB,
        JobOp::Restart => RESTART_JOB,
        JobOp::Cancel | JobOp::Remove => CANCEL_JOB,
    };
    let mut req = Request::new(code).op_attr("job-uri", Value::uri(&job_uri(id)));
    if op == JobOp::Remove {
        req = req.op_attr("purge-job", Value::Bool(true));
    }
    req
}

/// A job operation as cups-pk-helper takes it: another user's job needs
/// a password there, the account's own does not.
pub(super) fn job_call(id: i32, op: JobOp) -> Call {
    match op {
        JobOp::Pause => Call::JobSetHoldUntil(id, "indefinite".into()),
        JobOp::Resume => Call::JobSetHoldUntil(id, "no-hold".into()),
        JobOp::Restart => Call::JobRestart(id),
        JobOp::Cancel => Call::JobCancelPurge(id, false),
        JobOp::Remove => Call::JobCancelPurge(id, true),
    }
}

/// The PDF cups-filters ships when it is there, which every queue takes, else cupsd's banner page,
/// which needs a banner filter. It goes out as the account: cups-pk-helper cannot print.
pub fn test_page(c: &Client, name: &str) -> Result<i32> {
    let (path, format) = TEST_PAGES
        .iter()
        .find(|(p, _)| std::path::Path::new(p).exists())
        .copied()
        .unwrap_or(TEST_PAGES[TEST_PAGES.len() - 1]);
    let data = std::fs::read(path).map_err(|e| {
        Error::Refused(tr!(
            "cups-test-page-unreadable",
            path = path,
            why = e.to_string()
        ))
    })?;
    let req = Request::new(PRINT_JOB)
        .op_attr("printer-uri", Value::uri(&printer_uri(name)))
        .op_attr(
            "job-name",
            Value::name(&print::ipp_name(&tr!("test-page-job"))),
        )
        .op_attr("document-format", Value::mime(format))
        .with_data(data);
    let r = c.call(&format!("/printers/{}", escape(name)), req)?;
    Ok(r.first(JOB).and_then(|g| g.int("job-id")).unwrap_or(0))
}

/// Print `data`, the file at `path` as [`print::document`] read it, on `name` as the account
/// ([`print::print_document`]), cupsd's refusals read as the other requests' are.
pub fn print_document(c: &Client, name: &str, path: &std::path::Path, data: &[u8]) -> Result<i32> {
    use print::Error as P;
    print::print_document(&c.server, &c.user, name, path, data).map_err(|e| match e {
        P::NotRunning => Error::NotRunning,
        P::Denied
        | P::Status(FORBIDDEN | NOT_AUTHENTICATED | NOT_AUTHORIZED)
        | P::Server {
            status: FORBIDDEN | NOT_AUTHENTICATED | NOT_AUTHORIZED,
            ..
        } => Error::Denied,
        P::Server { why, .. } => Error::Refused(sentence(&why)),
        P::Status(code) => Error::Refused(tr!("cups-refused-status", code = format!("{code:04x}"))),
        other => Error::Refused(other.text()),
    })
}
