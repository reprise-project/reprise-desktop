//! The Network page's proxy: read from its `environment.d` file on the home worker when Settings
//! opens; Apply writes the file and, off the loop, hands the variables to the systemd user
//! manager, so programs started afterwards use them.

use crate::registry::Page;
use crate::{SettingsApp, pages, take};
use reprisefs::proxy;
use reprisekit::tr;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

/// Hands a change to the user manager's environment ([`proxy::change`]). Blocking.
pub(crate) type Publish = fn(&proxy::Change) -> Result<(), String>;

pub(crate) struct Proxy {
    pub(crate) file: PathBuf,
    /// The file's variables as last read or written.
    pub(crate) vars: Vec<(String, String)>,
    /// The variables the manager last took: what the next change unsets when it stops setting
    /// them.
    pub(crate) sent: Vec<(String, String)>,
    /// The variables the call under way hands over, `sent` once the manager takes them.
    sending: Vec<(String, String)>,
    pub(crate) loaded: proxy::Proxy,
    pub(crate) want: proxy::Proxy,
    pub(crate) publish: Publish,
    /// The manager call under way.
    pub(crate) job: Option<Receiver<Result<(), String>>>,
    /// An Apply came while the call ran: hand the manager the file again when it ends.
    pub(crate) again: bool,
    /// The sheet closes once the call ends.
    pub(crate) quit: bool,
    /// The file's read missed its wait: the rows stay greyed until it lands.
    pub(crate) unread: bool,
}

impl Proxy {
    /// The proxy `vars` set, as `file` holds them.
    pub(crate) fn with(file: PathBuf, publish: Publish, vars: Vec<(String, String)>) -> Proxy {
        let loaded = proxy::Proxy::from_vars(&vars);
        Proxy {
            file,
            sent: vars.clone(),
            sending: Vec::new(),
            vars,
            want: loaded.clone(),
            loaded,
            publish,
            job: None,
            again: false,
            quit: false,
            unread: false,
        }
    }

    /// The proxy `file` holds, read on the caller's thread.
    #[cfg(test)]
    pub(crate) fn open(file: PathBuf, publish: Publish) -> Proxy {
        let vars = proxy::read(&file);
        Proxy::with(file, publish, vars)
    }

    /// The user's file and manager, before the file is read; tests get a file that is never
    /// there and a manager that takes nothing.
    pub(crate) fn session() -> Proxy {
        if cfg!(test) {
            let file = PathBuf::from("/nonexistent/reprise-proxy.conf");
            Proxy::with(file, |_| Ok(()), Vec::new())
        } else {
            Proxy::with(proxy::path(), manager, Vec::new())
        }
    }
}

fn manager(c: &proxy::Change) -> Result<(), String> {
    reprisebus::units::set_user_environment(&c.unset, &c.set).map_err(|e| e.to_string())
}

/// The log line for a change the manager refused: the variables' names, never their values,
/// which may hold a password.
pub(crate) fn refused(c: &proxy::Change, why: &str) -> String {
    tr!(
        "proxyhost-refused",
        names = c.names().join(" "),
        why = why.to_string()
    )
}

impl SettingsApp {
    /// Reads the proxy file on the home worker. Past [`crate::homeread::HOME_WAIT`] every proxy
    /// row stays greyed until the read lands in [`SettingsApp::proxy_read`], so Apply never
    /// writes a proxy built from the defaults over the file.
    pub(crate) fn read_proxy(&mut self) {
        let file = self.proxy.file.clone();
        match self.ask_home("proxy", |l| &l.proxy, move || proxy::read(&file)) {
            Some(vars) => self.proxy_read(vars),
            None => {
                log::warn!("{} does not answer", self.proxy.file.display());
                self.proxy.unread = true;
                pages::grey_proxy(&mut self.sheet.pages[Page::Network.index()]);
            }
        }
    }

    /// Takes `vars`, the proxy file as read, as what the file holds and the manager has, and
    /// shows it. The rows were greyed until now, so no edit is lost.
    pub(crate) fn proxy_read(&mut self, vars: Vec<(String, String)>) {
        self.proxy.unread = false;
        let read = Proxy::with(self.proxy.file.clone(), self.proxy.publish, vars);
        self.proxy.loaded = read.loaded;
        self.proxy.want = read.want;
        self.proxy.sent = read.sent;
        self.proxy.vars = read.vars;
        pages::show_proxy(
            &mut self.sheet.pages[Page::Network.index()],
            &self.proxy.want,
        );
    }

    /// Take `p` as the proxy the file holds and show it.
    #[cfg(test)]
    pub(crate) fn take_proxy(&mut self, p: Proxy) {
        self.proxy = p;
        let page = &mut self.sheet.pages[Page::Network.index()];
        pages::show_proxy(page, &self.proxy.want);
    }

    /// A proxy row moved: read the rows back, and grey those of the other modes.
    pub(crate) fn proxy_changed(&mut self) {
        let page = &mut self.sheet.pages[Page::Network.index()];
        self.proxy.want = pages::read_proxy(page);
        self.sync_apply();
    }

    pub(crate) fn proxy_dirty(&self) -> bool {
        self.proxy.want != self.proxy.loaded
    }

    pub(crate) fn revert_proxy(&mut self) {
        self.proxy.want = self.proxy.loaded.clone();
        let page = &mut self.sheet.pages[Page::Network.index()];
        pages::show_proxy(page, &self.proxy.want);
        if self.proxy.unread {
            pages::grey_proxy(page);
        }
    }

    /// The variables an Apply writes to the proxy file: None when the rows have not moved,
    /// the box's text when a field is wrong, which keeps the sheet dirty.
    pub(crate) fn proxy_write(&self) -> Option<Result<Vec<(&'static str, String)>, String>> {
        if !self.proxy_dirty() {
            return None;
        }
        Some(self.proxy.want.vars())
    }

    /// The proxy file's write for `want` as `vars` ended with `r`: on success start setting the
    /// manager's variables. Whether it was written.
    pub(crate) fn proxy_written(
        &mut self,
        r: std::io::Result<()>,
        want: proxy::Proxy,
        vars: Vec<(String, String)>,
    ) -> bool {
        if let Err(e) = r {
            log::warn!("write {}: {e}", self.proxy.file.display());
            self.fail(&tr!("proxyhost-the-proxy-settings-could-not-be"));
            return false;
        }
        self.proxy.vars = vars;
        self.proxy.loaded = want;
        self.publish_proxy();
        true
    }

    /// Hand the manager what changed since it last heard, unless a call is still under way.
    fn publish_proxy(&mut self) {
        if self.proxy.job.is_some() {
            self.proxy.again = true;
            return;
        }
        let new: Vec<(&str, String)> = (self.proxy.vars.iter())
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        let change = proxy::change(&self.proxy.sent, &new);
        if change.is_empty() {
            return;
        }
        self.proxy.sending = self.proxy.vars.clone();
        let publish = self.proxy.publish;
        let job = move || (publish)(&change).map_err(|e| refused(&change, &e));
        self.proxy.job = Some(self.start_publish(job));
    }

    #[cfg(not(test))]
    fn start_publish(
        &mut self,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Receiver<Result<(), String>> {
        self.spawn(job)
    }

    /// Tests run the call at once, against the `Publish` they gave.
    #[cfg(test)]
    fn start_publish(
        &mut self,
        job: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Receiver<Result<(), String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(job());
        rx
    }

    /// The manager call ended: say when it failed, and send what changed meanwhile. Some(true)
    /// when the sheet waited on it to close.
    pub(crate) fn proxy_done(&mut self) -> Option<bool> {
        let done = match take(self.proxy.job.as_ref()?) {
            Ok(None) => return None,
            Ok(Some(r)) => r,
            Err(()) => Err("the user manager call ended without a result".into()),
        };
        self.proxy.job = None;
        let sending = std::mem::take(&mut self.proxy.sending);
        if let Err(e) = done {
            log::warn!("{e}");
            if !self.proxy.quit {
                self.fail(&tr!("proxyhost-the-proxy-settings-were-saved-and"));
            }
        } else {
            self.proxy.sent = sending;
        }
        if std::mem::take(&mut self.proxy.again) {
            self.publish_proxy();
        }
        match self.proxy.job {
            Some(_) => None,
            None => Some(std::mem::take(&mut self.proxy.quit)),
        }
    }
}
