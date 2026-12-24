//! Background jobs and second-start requests, answered when they wake the loop.

use crate::registry::{self, Page};
use crate::{
    PAGE_ACTION, SettingsApp, backgroundpage, pages, permissions::PermissionList, take, wallpapers,
};
use reprisebus::instance;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};

use repriseapp::{App, Reply, Waker};

/// How long a close waits for writes on home still out. Tests wait as long as it takes; one that
/// checks a close past the wait moves `close_by` to now.
const CLOSE_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(60)
} else {
    repriseapp::CLOSE_WAIT
};

impl SettingsApp {
    /// Run `job` on a thread; `Event::Wake` fires when its result is in or the thread ended without one.
    pub(crate) fn spawn<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Receiver<T> {
        /// Wakes the loop on drop, so a panicking job wakes it too.
        struct WakeOnDrop(Option<Waker>);
        impl Drop for WakeOnDrop {
            fn drop(&mut self) {
                if let Some(w) = &self.0 {
                    w.wake();
                }
            }
        }
        let (tx, rx) = channel();
        let wake = WakeOnDrop(self.waker.clone());
        std::thread::spawn(move || {
            // Declared first, dropped last: the result is sent, or the
            // sender gone, before the loop looks.
            let _wake = wake;
            let tx = tx;
            let _ = tx.send(job());
        });
        rx
    }

    /// A thread is done: fill the list from the scan, keep a slideshow folder's listing, or put the decode on the monitor; a later start opens its page unless a dialog is up.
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
            self.closing = false;
            self.close_by = None;
            changed |= self.request(&req);
            activate = Some((repriseapp::MAIN, req.handoff));
        }
        if let Some(rx) = &self.scan {
            let found = match take(rx) {
                Ok(None) => None,
                Ok(Some(found)) => Some(found),
                Err(()) => {
                    log::warn!("the picture scan ended without a result");
                    Some(Vec::new())
                }
            };
            if let Some(found) = found {
                self.scan = None;
                self.wallpapers = wallpapers::add_missing(found, &self.wallpapers);
                self.fill_wallpapers();
                changed = true;
            }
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
                self.want_preview();
                self.show_monitor();
                changed = true;
            }
        }
        if let Some(rx) = &self.thumbing {
            let drawn = match take(rx) {
                Ok(None) => None,
                Ok(Some(t)) => Some(t),
                Err(()) => Some(Vec::new()),
            };
            if let Some(t) = drawn {
                self.thumbing = None;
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
        }
        changed |= self.take_picture_thumbs();
        changed |= self.take_localed();
        if let Some(rx) = &self.reading_permissions {
            let found = match take(rx) {
                Ok(found) => found,
                Err(()) => {
                    log::warn!("the permission list read ended without a result");
                    Some(PermissionList::default())
                }
            };
            if let Some(found) = found {
                self.reading_permissions = None;
                self.show_permissions(found);
                changed = true;
            }
        }
        if let Some(rx) = &self.clip_reading {
            let found = match take(rx) {
                Ok(found) => found,
                Err(()) => {
                    log::warn!("the Flatpak program read ended without a result");
                    Some(Vec::new())
                }
            };
            if let Some(found) = found {
                self.clip_reading = None;
                self.show_clip_apps(found);
                changed = true;
            }
        }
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
        changed |= self.contents_done();
        changed |= self.events_done();
        changed |= self.sensor_done();
        changed |= self.thunderbolt_done();
        changed |= self.providers_done();
        changed |= self.login_users_done();
        changed |= self.login_poll_done();
        changed |= self.profiles_done();
        changed |= self.take_defaults();
        changed |= self.take_defaults_written();
        changed |= self.take_writes();
        let mut quit = false;
        if let Some(close) = self.login_done() {
            changed = true;
            quit = close;
        }
        if let Some(close) = self.primary_done() {
            changed = true;
            quit |= close;
        }
        if let Some(close) = self.proxy_done() {
            changed = true;
            quit |= close;
        }
        if let Some(close) = self.language_done() {
            changed = true;
            quit |= close;
        }
        let quit = self.quit_now(quit || self.closed());
        let cleared = match &self.clearing {
            Some(rx) => match take(rx) {
                Ok(c) => c.map(pages::Clearing::Done),
                Err(()) => {
                    log::warn!("the thumbnail cache clear ended without a result");
                    Some(pages::Clearing::Failed)
                }
            },
            None => None,
        };
        if let Some(ended) = cleared {
            self.clearing = None;
            pages::show_clearing(&mut self.sheet.pages[Page::Advanced.index()], ended);
            changed = true;
        }
        let done = match &self.decoding {
            Some((path, rx)) => match take(rx) {
                Ok(None) => None,
                Ok(Some(d)) => Some((path.clone(), d)),
                Err(()) => Some((path.clone(), None)),
            },
            None => None,
        };
        if let Some((path, d)) = done {
            self.decoding = None;
            self.picture = Some(match d {
                Some(d) => backgroundpage::Picture {
                    path,
                    canvas: Some(d.canvas),
                    source_w: d.width,
                },
                None => {
                    log::warn!("{path}: not a picture this can decode");
                    backgroundpage::Picture {
                        path,
                        canvas: None,
                        source_w: 0,
                    }
                }
            });
            self.want_preview();
            self.show_monitor();
            changed = true;
        }
        // A reload or an opened page may have rebuilt the Screen Capture page.
        self.show_capture();
        let mut reply = if changed {
            Reply::redraw()
        } else {
            Reply::none()
        };
        reply.activate = activate;
        reply.quit = quit;
        reply
    }

    /// Hand a quit to the first job the sheet waits on before it closes: a login save, the
    /// proxy's or the language's call, or localed, boltd or a write on home, which hide the sheet
    /// meanwhile. False when none runs.
    pub(crate) fn hold_quit(&mut self) -> bool {
        if let Some(s) = &mut self.login_job {
            s.quit = true;
        } else if self.proxy.job.is_some() {
            self.proxy.quit = true;
        } else if self.language_set.is_some() {
            self.quit_after_language = true;
        } else if self.region_set.is_some() || self.thunderbolt.job.is_some() || self.writes_hold()
        {
            if self.writes_hold() && self.close_by.is_none() {
                self.close_by = Some(std::time::Instant::now() + CLOSE_WAIT);
                if let Some(waker) = &self.waker {
                    waker.wake_after(CLOSE_WAIT);
                }
            }
            self.closing = true;
        } else {
            if (self.writes_late() || self.writes.asked_out()) && !self.late_told {
                // Past the close wait an Apply still landing, or a Startup Add... or reader at
                // logon write still out, brings the sheet back once, with a box; a second close
                // quits.
                log::warn!("settings: writes on home are still out past the close wait");
                self.late_told = true;
                self.closing = false;
                self.close_by = None;
                self.fail(&reprisekit::tr!("apply-home-still-saving-at-close"));
                return true;
            }
            if !self.defaults_writes.is_empty() {
                log::error!("settings: quit with Default Programs writes still out");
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

    /// A quit asked for (`quit`) keeps the window's size and page, then goes unless something
    /// holds it ([`SettingsApp::hold_quit`]). Whether it goes now.
    pub(crate) fn quit_now(&mut self, quit: bool) -> bool {
        if !quit {
            return false;
        }
        self.save_window();
        !self.hold_quit()
    }

    /// Whether writes on home still out hold a close: until [`CLOSE_WAIT`] has passed.
    fn writes_hold(&self) -> bool {
        (!self.defaults_writes.is_empty()
            || self.writes.pending()
            || (self.writes_late() && !self.late_told))
            && self
                .close_by
                .is_none_or(|by| std::time::Instant::now() < by)
    }

    /// A close held for localed, boltd or a write on home is due: all answered, and no error is
    /// left to read.
    pub(crate) fn closed(&self) -> bool {
        self.closing
            && self.region_set.is_none()
            && self.thunderbolt.job.is_none()
            && !self.writes_hold()
            && !self.error.is_shown()
    }

    pub(crate) fn request(&mut self, req: &instance::Request) -> bool {
        match &req.action {
            Some((action, params)) if action == PAGE_ACTION && self.children().is_empty() => {
                let (name, focus) = match params.as_slice() {
                    [name] => (name, None),
                    [name, focus] => (name, Some(focus.as_str())),
                    _ => return false,
                };
                Page::named(name).is_some_and(|p| self.open_page(p, focus))
            }
            _ => false,
        }
    }

    /// Open `page` with the keyboard on control `focus` when named and live, else as a page opens,
    /// `focus` kept pending; a query hiding the page is cleared. True when anything moved.
    pub(crate) fn open_page(&mut self, page: Page, focus: Option<&str>) -> bool {
        if self.absent.contains(&page) {
            log::warn!("{} is not installed", page.label());
            return false;
        }
        self.pending_focus = None;
        let (page, focus) = self.moved_to_login(page, focus);
        let hidden = self
            .search_hits
            .get(page.index())
            .is_some_and(Option::is_none);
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
            .map(|id| PendingFocus {
                page,
                id: id.to_string(),
                given: false,
            });
        true
    }

    /// Where a request for `focus` on `page` goes: the login manager sets on its own page what
    /// Remote Desktop's switch and port set without it.
    fn moved_to_login<'a>(&self, page: Page, focus: Option<&'a str>) -> (Page, Option<&'a str>) {
        let managed = pages::managed(&self.sheet.pages[Page::RemoteDesktop.index()]);
        match focus.and_then(|id| login_twin(page, id)) {
            Some(twin) if managed => (Page::LoginManager, Some(twin)),
            _ => (page, focus),
        }
    }

    /// The control a request named on `page`, while `page` is open and the keyboard has not moved
    /// off it.
    pub(crate) fn asked_control(&self, page: Page) -> Option<String> {
        let p = self.pending_focus.as_ref().filter(|p| p.page == page)?;
        let form = &self.sheet.pages[page.index()];
        let on = form.focus().is_some_and(|i| form.items[i].id == p.id);
        (registry::open(&self.sheet) == page && (on || !p.given)).then(|| p.id.clone())
    }

    /// Give the pending control the keyboard, scrolled into view, once it is lit on its open page;
    /// called after each fit to the window, as a read can light it before the window has a size.
    /// While it keeps the keyboard, a fit that moved the page (`refit`, a window maximized after
    /// it came up) scrolls it back into view.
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

/// The Login Manager page's control for what `id` on `page` sets without the login manager.
pub(crate) fn login_twin(page: Page, id: &str) -> Option<&'static str> {
    match (page, id) {
        (Page::RemoteDesktop, pages::REMOTE_ALLOW) => Some(pages::LOGIN_REMOTE),
        (Page::RemoteDesktop, pages::REMOTE_PORT) => Some(pages::LOGIN_PORT),
        _ => None,
    }
}

/// A control a page request named, on its page; `given` once it has the keyboard.
pub(crate) struct PendingFocus {
    page: Page,
    id: String,
    given: bool,
}
