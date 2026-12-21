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

/// Cancel every job on `name` and purge its kept aborted ones, which
/// Cancel-Jobs leaves. cups-pk-helper has no per-printer cancel, so it is
/// asked job by job. An account that may not cancel other people's jobs
/// and has no cups-pk-helper cancels and purges its own.
pub fn cancel_all(c: &Client, name: &str) -> Result<()> {
    let kept = aborted(c, Some(name)).unwrap_or_default();
    let peer = printer_op(c, CANCEL_JOBS, name);
    let by_peer = peer.is_ok();
    let all = c.admin(peer, || {
        let mut all = jobs(c, Some(name)).unwrap_or_default();
        all.extend(kept.iter().cloned());
        cancel_calls(&all)
    });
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

/// Make `name` the default: the server's, and the user's own when an
/// lpoptions names one (it would hide the server's otherwise). An
/// account that may not set the server's and has no cups-pk-helper sets
/// its own.
pub fn set_default(c: &Client, name: &str) -> Result<()> {
    let text = lpoptions_text();
    let server = c.admin(printer_op(c, CUPS_SET_DEFAULT, name), || {
        vec![Call::PrinterSetDefault(name.into())]
    });
    let has_own = own_default().is_some();
    if has_own || server == Err(Error::NeedsHelper) {
        write_lpoptions(&with_user_default(&text, name))?;
        return Ok(());
    }
    server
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

/// Whether cupsd refuses this account's own admin requests (it lets its SystemGroup through).
/// None when it gave no answer. It checks the account before it runs the request, so any other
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

/// [`Prompts`] for this account, whose admin requests cupsd refuses when `refused`
/// ([`refuses_admin`]): cups-pk-helper or pkexec, whichever is there, asks. Asks cupsd nothing.
pub fn prompts(c: &Client, refused: bool) -> Prompts {
    let helper = refused && c.helper.installed();
    Prompts {
        any: refused && (helper || c.pkexec),
        set_default: helper,
        cancel_all: refused && !helper && c.pkexec,
    }
}

/// cupsd's answer to an admin request over the peer credentials. It takes cupsd's admin limit on
/// CUPS-Get-Devices for the one on adding, changing and deleting printers, as the stock
/// cupsd.conf sets them in one `<Limit>`; a cupsd.conf that lets a group change printers but
/// keeps CUPS-Get-Devices to the admins is refused here. One that includes no backend searches
/// nothing.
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

/// Print a test page on `name`: the PDF cups-filters ships when it is
/// there, which every queue takes, else cupsd's banner page, which needs
/// a banner filter. Printing is not an admin operation: this goes out as
/// the account and never through cups-pk-helper, which cannot print.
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
        .op_attr("job-name", Value::name("Test Page"))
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
