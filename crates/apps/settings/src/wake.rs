//! Background jobs and second-start requests, answered when they wake the loop.

use crate::registry::{self, Page};
use crate::{
    PAGE_ACTION, SettingsApp, backgroundpage, pages, permissions::PermissionList, take, wallpapers,
};
use reprisebus::instance;
use reprisefs::configfile;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use repriseapp::listjob::{landed, thread};
use repriseapp::{Reply, Waker};

/// Tests wait as long as it takes; one that checks a close past the wait moves `close_by` to now.
const CLOSE_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { repriseapp::CLOSE_WAIT };

/// Sets `touched`, then wakes the loop.
pub(crate) fn touching(
    waker: &Waker,
    touched: Arc<AtomicBool>,
) -> impl Fn() + Send + Sync + 'static {
    let waker = waker.clone();
    move || {
        touched.store(true, Ordering::Release);
        waker.wake();
    }
}

impl SettingsApp {
    /// Sets `touched` and wakes the loop once the file at `path` is watched and after each change
    /// to it.
    pub(crate) fn follow_file(&mut self, path: &Path, touched: Arc<AtomicBool>) {
        if let Some(waker) = &self.waker {
            self.file_watches.extend(configfile::watch(path, touching(waker, touched)));
        }
    }

    /// Whether what `page` shows is read again and again.
    pub(crate) fn polls(&self, page: Page) -> bool {
        !self.suspended && registry::open(&self.sheet) == page
    }

    /// Run `job` on a thread; `Event::Wake` fires when its result is in or the thread ended without one.
    pub(crate) fn spawn<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<T> {
        thread("settings-job", self.waker.as_ref(), job)
    }

    /// [`Self::spawn`] for a job that reaches a bus, `/proc` or another program. None under test: a
    /// test fills the slot itself.
    pub(crate) fn spawn_outside<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<Receiver<T>> {
        (!cfg!(test)).then(|| self.spawn(job))
    }

    /// Off the loop, since `call` waits on the compositor. A box tells of a failure.
    pub(crate) fn ask_desktop<E: std::fmt::Display>(
        &mut self,
        call: impl FnOnce() -> Result<(), E> + Send + 'static,
    ) -> Reply {
        self.asked = self.spawn_outside(|| call().map_err(|e| e.to_string()));
        Reply::none()
    }

    fn asked_done(&mut self) -> bool {
        let Some(Err(e)) = landed(&mut self.asked, || Ok(())) else {
            return false;
        };
        log::warn!("settings: the desktop: {e}");
        self.fail(&reprisekit::tr!("wake-no-desktop"));
        true
    }

    /// [`Self::spawn`] for a job on files or functions that a test gave: under test it runs at once.
    pub(crate) fn spawn_or_run<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<T> {
        if cfg!(test) {
            let (tx, rx) = channel();
            let _ = tx.send(job());
            return rx;
        }
        self.spawn(job)
    }

    /// Takes in what finished jobs left; a second start opens its page unless a dialog is up.
    pub(crate) fn wake(&mut self) -> Reply {
        let mut changed = false;
        let mut activate = None;
        // Before a reread, so the reread finds the sheet's own write taken in.
        changed |= self.take_late_writes();
        if self.config_touched.swap(false, Ordering::AcqRel) {
            changed |= self.config_changed();
        }
        if self.layouts_touched.swap(false, Ordering::AcqRel) && self.reread_layouts() {
            self.layouts_landed();
            changed = true;
        }
        changed |= self.take_late_reads();
        self.permissions_due |= self.permissions_touched.swap(false, Ordering::AcqRel);
        if self.slides_touched.load(Ordering::Acquire) {
            self.want_preview();
        }
        if self.slide_moved.swap(false, Ordering::AcqRel) {
            changed |= self.follow_slide();
        }
        while let Some(req) = self.requests.as_ref().and_then(instance::Requests::next) {
            // A start while the sheet waits to end brings it back, and it stays.
            self.stay_open();
            changed |= self.request(&req);
            activate = Some((repriseapp::MAIN, req.handoff));
        }
        if let Some(found) = landed(&mut self.scan, Vec::new) {
            self.wallpapers = wallpapers::add_missing(found, &self.wallpapers);
            self.fill_wallpapers();
            changed = true;
        }
        if let Some((folder, rx)) = &self.listing {
            let found = match take(rx) {
                Ok(None) => None,
                Ok(Some(found)) => Some(found),
                Err(()) => Some(Vec::new()),
            };
            if let Some(found) = found {
                self.listed = Some((folder.clone(), found));
                self.listing = None;
                self.show_monitor();
                changed = true;
            }
        }
        if let Some(t) = landed(&mut self.thumbing, Vec::new) {
            self.thumbs = t.into_iter().map(|(b, c)| (b, Rc::new(c))).collect();
            if !backgroundpage::slideshow(&self.bg()) {
                backgroundpage::set_thumbs(
                    &mut self.sheet.pages[Page::Background.index()],
                    &self.list_rows,
                    &self.thumbs,
                );
            }
            changed = true;
        }
        changed |= self.take_picture_thumbs();
        changed |= self.take_localed();
        let unread = || PermissionList { unread: true, ..Default::default() };
        if let Some(found) = landed(&mut self.reading_permissions, unread) {
            self.show_permissions(found);
            changed = true;
        }
        if let Some(found) = landed(&mut self.clip_reading, Vec::new) {
            self.show_clip_apps(found);
            changed = true;
        }
        changed |= self.asked_done();
        changed |= self.forget_done();
        changed |= self.away_done();
        changed |= self.notify_seen_done();
        changed |= self.open_windows_done();
        changed |= self.units_done();
        changed |= self.remote_done();
        changed |= self.capture_done();
        changed |= self.reader_done();
        changed |= self.airplane_done();
        changed |= self.region_done();
        changed |= self.installed_done();
        changed |= self.sensor_done();
        changed |= self.touchscreens_done();
        changed |= self.thunderbolt_done();
        changed |= self.providers_done();
        changed |= self.login_users_done();
        changed |= self.login_poll_done();
        changed |= self.profiles_done();
        changed |= self.take_defaults_written();
        changed |= self.take_writes();
        changed |= self.backup_done();
        let mut quit = false;
        if let Some(close) = self.login_done() {
            changed = true;
            quit = close;
        }
        if let Some(close) = self.primary_done() {
            changed = true;
            quit |= close;
        }
        changed |= self.proxy_done();
        changed |= landed(&mut self.language_set, || ()).is_some();
        let quit = self.quit_now(quit || self.closed());
        if let Some(ended) = landed(&mut self.clearing, || pages::Clearing::Failed) {
            pages::show_clearing(&mut self.sheet.pages[Page::Advanced.index()], ended);
            changed = true;
        }
        let done = self.decoding.as_ref().and_then(|(path, rx)| {
            take(rx).unwrap_or_else(|()| {
                Some(backgroundpage::Picture { path: path.clone(), canvas: None, source_w: 0 })
            })
        });
        if let Some(picture) = done {
            self.decoding = None;
            if picture.canvas.is_none() {
                log::warn!("{}: not a picture this can decode", picture.path);
            }
            self.picture = Some(picture);
            self.show_monitor();
            changed = true;
        } else if self.preview_overdue() && (self.listing.is_some() || self.decoding.is_some()) {
            self.show_monitor();
            changed = true;
        }
        // A reload or an opened page may have rebuilt the Screen Capture page.
        self.show_capture();
        let mut reply = Reply::redraw_if(changed);
        // A box that is up shows what changed too.
        reply.redraw_all = changed && self.dialog_up().is_some();
        reply.activate = activate;
        reply.quit = quit;
        reply
    }

    /// Whether something holds the quit: the Login Manager's save, which keeps the sheet up, or
    /// [`SettingsApp::jobs_hold`], which hides it.
    pub(crate) fn hold_quit(&mut self) -> bool {
        if let Some(s) = &mut self.login_job {
            s.quit = true;
        } else if self.jobs_hold() {
            if self.writes_hold() && self.close_by.is_none() {
                self.close_by = Some(std::time::Instant::now() + CLOSE_WAIT);
                if let Some(waker) = &self.waker {
                    waker.wake_after(CLOSE_WAIT);
                }
            }
            self.closing = true;
        } else {
            if (self.writes_late() || self.writes.asked_out()) && !self.late_told {
                // Past the close wait, writes still out bring the sheet back once, with a box; a
                // second close quits.
                log::warn!("settings: writes on home are still out past the close wait");
                self.late_told = true;
                self.stay_open();
                self.fail(&reprisekit::tr!("apply-home-still-saving-at-close"));
                return true;
            }
            if !self.defaults_writes.is_empty() {
                log::error!("settings: quit with Default Programs writes still out");
            }
            if self.backup_job.is_some() {
                log::error!("settings: quit while the picked settings file did not answer");
            }
            if self.writes_late() {
                log::error!("settings: quit with an Apply's writes still landing");
            }
            if self.writes.pending() {
                log::error!(
                    "settings: quit with writes home did not answer: {}",
                    self.writes.pending_names()
                );
            }
            return false;
        }
        true
    }

    /// Keeps the window's size and page, then goes unless something holds it
    /// ([`SettingsApp::hold_quit`]). Whether it goes now.
    pub(crate) fn quit_now(&mut self, quit: bool) -> bool {
        if !quit {
            return false;
        }
        self.save_window();
        !self.hold_quit()
    }

    /// Until [`CLOSE_WAIT`] has passed.
    fn writes_hold(&self) -> bool {
        (!self.defaults_writes.is_empty()
            || self.writes.pending()
            || self.backup_job.is_some()
            || (self.writes_late() && !self.late_told))
            && self.close_by.is_none_or(|by| std::time::Instant::now() < by)
    }

    fn jobs_hold(&self) -> bool {
        self.proxy.job.is_some()
            || self.language_set.is_some()
            || self.region_set.is_some()
            || self.thunderbolt.job.is_some()
            || self.writes_hold()
    }

    /// All jobs a held close waited on answered, and no error is left to read.
    pub(crate) fn closed(&self) -> bool {
        self.closing && !self.jobs_hold() && !self.error.is_shown()
    }

    /// Takes a close that still waits back: the sheet shows again and stays.
    pub(crate) fn stay_open(&mut self) {
        self.closing = false;
        self.close_by = None;
        self.display.quit_after_primary = false;
    }

    pub(crate) fn request(&mut self, req: &instance::Request) -> bool {
        match &req.action {
            Some((action, params))
                if action == PAGE_ACTION
                    && self.dialog_up().is_none()
                    && !self.error.is_shown() =>
            {
                let (name, focus) = match params.as_slice() {
                    [name] => (name, None),
                    [name, focus] => (name, Some(focus.as_str())),
                    _ => return false,
                };
                Page::opened_by(name).is_some_and(|p| self.open_page(p, focus))
            }
            _ => false,
        }
    }

    /// Gives control `focus` the keyboard, and keeps it pending until it is live. A query hiding
    /// the page is cleared. True when anything moved.
    pub(crate) fn open_page(&mut self, page: Page, focus: Option<&str>) -> bool {
        if self.absent.contains(&page) {
            log::warn!("{} is not installed", page.label());
            return false;
        }
        self.pending_focus = None;
        let (page, focus) = self.moved_to_login(page, focus);
        let hidden = self.search_hits.get(page.index()).is_some_and(Option::is_none);
        if hidden {
            self.sheet.row.search.clear();
            self.search("");
        }
        if self.sheet.tabs.open == page.index() && focus.is_none() {
            return hidden;
        }
        self.blur_side_lists();
        self.sheet.set_open(page.index());
        if !focus.is_some_and(|id| self.sheet.focus_control(id)) {
            self.tab_opened();
        }
        self.pending_focus = focus
            .filter(|id| self.sheet.open().item(id).is_some())
            .map(|id| PendingFocus { page, id: id.to_string(), given: false });
        true
    }

    /// The login manager sets on its own page what Remote Desktop's switch and port set without it.
    fn moved_to_login<'a>(&self, page: Page, focus: Option<&'a str>) -> (Page, Option<&'a str>) {
        let managed = pages::managed(&self.sheet.pages[Page::RemoteDesktop.index()]);
        match focus.and_then(|id| login_twin(page, id)) {
            Some(twin) if managed => (Page::LoginManager, Some(twin)),
            _ => (page, focus),
        }
    }

    /// Only while `page` is open and the keyboard has not moved off the control.
    pub(crate) fn asked_control(&self, page: Page) -> Option<String> {
        let p = self.pending_focus.as_ref().filter(|p| p.page == page)?;
        let form = &self.sheet.pages[page.index()];
        let on = form.focus().is_some_and(|i| form.items[i].id == p.id);
        (registry::open(&self.sheet) == page && (on || !p.given)).then(|| p.id.clone())
    }

    /// Gives the pending control the keyboard once it is lit on its open page. Runs after each fit
    /// to the window, as a read can light it before the window has a size; `refit` scrolls it back
    /// into view when a fit moved the page.
    pub(crate) fn take_pending_focus(&mut self, refit: bool) -> bool {
        let Some(mut p) = self.pending_focus.take() else {
            return false;
        };
        if registry::open(&self.sheet) != p.page {
            return false;
        }
        if p.given {
            let page = self.sheet.open();
            if page.focus().is_none_or(|i| page.items[i].id != p.id) {
                return false;
            }
            let moved = refit && self.sheet.reveal_focus();
            self.pending_focus = Some(p);
            return moved;
        }
        if !self.sheet.focus_control(&p.id) {
            self.pending_focus = Some(p);
            return false;
        }
        self.blur_side_lists();
        p.given = true;
        self.pending_focus = Some(p);
        true
    }
}

pub(crate) fn login_twin(page: Page, id: &str) -> Option<&'static str> {
    match (page, id) {
        (Page::RemoteDesktop, pages::REMOTE_ALLOW) => Some(pages::LOGIN_REMOTE),
        (Page::RemoteDesktop, pages::REMOTE_PORT) => Some(pages::LOGIN_PORT),
        _ => None,
    }
}

/// `given` once the control has the keyboard.
pub(crate) struct PendingFocus {
    page: Page,
    id: String,
    given: bool,
}
