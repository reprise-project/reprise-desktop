//! The Remote Desktop page's switch and status, polled every [`POLL`] while the page shows; the
//! switch, New Certificate and Disconnect act at once.

use crate::backuphost::Then;
use crate::registry::Page;
use crate::{Reply, SettingsApp, loginhost, pages};
use repriseapp::listjob::landed;
use reprisebus::remote::{self, Status, Stopped};
use reprisekit::controls::form::Form;
use reprisekit::tr;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_secs(2);

/// How long a switch turned on waits for the server to answer before showing what it found.
const START_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Remote {
    pub(crate) enabled: bool,
    pub(crate) status: Option<Status>,
    pub(crate) stopped: Option<Stopped>,
    pub(crate) address: Option<String>,
    pub(crate) manager: bool,
    pub(crate) machine_fingerprint: Option<pages::Prints>,
    pub(crate) logins: Option<pages::Logins>,
}

/// The state afterwards, and what to tell when the act failed.
pub(crate) struct Reading {
    pub(crate) remote: Remote,
    pub(crate) failed: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Allow(bool),
    /// The address as `Clients` lists it.
    Disconnect(String),
    NewCertificate,
}

pub(crate) fn disconnect(page: &Form, status: Option<&Status>) -> Option<Act> {
    pages::selected_client(page, status).map(|a| Act::Disconnect(a.into()))
}

fn read() -> Remote {
    let status = remote::status();
    let manager = reprisebus::login::manager_runs();
    let enabled = remote::enabled();
    let stopped =
        (enabled && status.is_none()).then(remote::failed).flatten().and_then(|e| e.why());
    let prints = manager.then(loginhost::machine_fingerprint).flatten();
    let machine = manager.then(loginhost::machine_remote).flatten();
    let logins = machine.map(|r| pages::Logins {
        enabled: r.enabled,
        port: r.port,
        running: prints.is_some(),
    });
    Remote {
        enabled,
        address: (status.is_some() || logins.is_some_and(|l| l.enabled)).then(address).flatten(),
        status,
        stopped,
        manager,
        machine_fingerprint: prints,
        logins,
    }
}

/// The source address the kernel picks on the default route, asked with a documentation address.
/// Connecting a UDP socket sends nothing.
fn address() -> Option<String> {
    let probe = |bind: &str, to: &str| {
        let socket = UdpSocket::bind(bind).ok()?;
        socket.connect(to).ok()?;
        socket.local_addr().ok().map(|a| a.ip())
    };
    probe("0.0.0.0:0", "192.0.2.1:9")
        .or_else(|| probe("[::]:0", "[2001:db8::1]:9"))
        .filter(|ip| !ip.is_loopback() && !ip.is_unspecified())
        .map(|ip| ip.to_string())
}

fn act(act: Act) -> Reading {
    let failed = match act {
        Act::Allow(on) => remote::set_enabled(on).err().map(|why| {
            if on {
                tr!("remotehost-failed-on", why = why.to_string())
            } else {
                tr!("remotehost-failed-off", why = why.to_string())
            }
        }),
        Act::Disconnect(address) => (remote::disconnect_client(&address).err())
            .map(|why| tr!("remotehost-disconnect-failed", why = why.to_string())),
        Act::NewCertificate => (remote::regenerate().err())
            .map(|why| tr!("remotehost-certificate-failed", why = why.to_string())),
    };
    let started = Instant::now();
    let mut remote = read();
    while remote.enabled && remote.status.is_none() && started.elapsed() < START_WAIT {
        std::thread::sleep(Duration::from_millis(100));
        remote = read();
    }
    Reading { remote, failed }
}

impl SettingsApp {
    pub(crate) fn ensure_remote(&mut self) {
        if self.remote_job.is_none() {
            self.read_remote(Duration::ZERO);
        }
    }

    fn read_remote(&mut self, delay: Duration) {
        if self.polls(Page::RemoteDesktop) {
            self.remote_job = self.spawn_outside(move || {
                std::thread::sleep(delay);
                Reading { remote: read(), failed: None }
            });
        }
    }

    /// A poll under way is dropped, since it may have read the state from before.
    pub(crate) fn remote_act(&mut self, what: Act) {
        if self.remote_acting {
            self.show_remote(self.selected_client());
            return;
        }
        let page = &mut self.sheet.pages[Page::RemoteDesktop.index()];
        for id in [pages::REMOTE_ALLOW, pages::REMOTE_REGENERATE, pages::REMOTE_DISCONNECT] {
            page.set_enabled(id, false);
        }
        self.remote_acting = true;
        self.remote_job = self.spawn_outside(move || act(what));
    }

    pub(crate) fn remote_disconnect(&mut self) -> Reply {
        let page = &self.sheet.pages[Page::RemoteDesktop.index()];
        if let Some(act) = disconnect(page, self.remote.status.as_ref()) {
            self.remote_act(act);
        }
        Reply::redraw()
    }

    /// Off asks first while a client is connected, who may be the person at the box.
    pub(crate) fn remote_toggled(&mut self) {
        let page = &self.sheet.pages[Page::RemoteDesktop.index()];
        let on = page.checked(pages::REMOTE_ALLOW) == Some(true);
        let clients = self.remote.status.as_ref().map_or(0, |s| s.clients.len());
        if on || clients == 0 {
            return self.remote_act(Act::Allow(on));
        }
        let said = tr!("remotehost-off-question", n = clients);
        self.ask_cancel(said, tr!("remotehost-off"), Then::RemoteOff);
        // The box stays ticked until the answer.
        self.show_remote(self.selected_client());
    }

    /// True when the page changed.
    pub(crate) fn remote_done(&mut self) -> bool {
        let lost = || Reading { remote: self.remote.clone(), failed: None };
        let Some(done) = landed(&mut self.remote_job, lost) else {
            return false;
        };
        let acted = std::mem::take(&mut self.remote_acting);
        if let Some(why) = &done.failed {
            self.fail(why);
        }
        let changed = acted || done.remote != self.remote;
        let keep = self.selected_client();
        self.remote = done.remote;
        if changed {
            self.show_remote(keep);
        }
        self.read_remote(POLL);
        changed
    }

    pub(crate) fn selected_client(&self) -> Option<String> {
        let page = &self.sheet.pages[Page::RemoteDesktop.index()];
        pages::selected_client(page, self.remote.status.as_ref()).map(str::to_owned)
    }

    /// Keeps the client at `keep` selected. The page is built again when the login manager started
    /// or stopped.
    pub(crate) fn show_remote(&mut self, keep: Option<String>) {
        let at = Page::RemoteDesktop.index();
        let r = &self.remote;
        let machine = r
            .manager
            .then(|| (r.machine_fingerprint.clone()).unwrap_or_else(pages::Prints::not_running));
        if pages::managed(&self.sheet.pages[at]) != r.manager {
            let asked = self.asked_control(Page::RemoteDesktop);
            let page = pages::remote_desktop(self.area(), None, false, machine.as_ref());
            self.sheet.set_page(at, page);
            pages::write_form(&mut self.sheet.pages[at], &self.want);
            pages::follow(&mut self.sheet, &self.want);
            self.show_links();
            if let Some(id) = asked {
                self.open_page(Page::RemoteDesktop, Some(&id));
            }
        }
        let r = &self.remote;
        pages::show_remote(
            &mut self.sheet.pages[at],
            r.status.as_ref(),
            r.enabled,
            r.address.as_deref(),
            keep.as_deref(),
            machine.as_ref(),
        );
        pages::show_logins(&mut self.sheet.pages[at], r.logins, r.address.as_deref());
        if let (Some(why), None) = (r.stopped, &machine) {
            pages::show_remote_stopped(&mut self.sheet.pages[at], why);
        }
    }
}
