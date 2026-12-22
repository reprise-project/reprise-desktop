//! Welcome: [`reprisekit::controls::welcome`]'s pages, each pick written through Settings' model
//! and the account picture set as User Accounts sets it.
//! `--first-login` (its autostart entry) shows them only while `repriseconf::welcome` says so.
//! config.toml, the state file and the links' desktop entries lie under home, which may be a
//! network mount that stopped answering: they are read and written on a worker. Past its wait a
//! first-login start stays hidden until the flag's read lands, the pages open on the default
//! picks until config.toml's read lands, a pick shows on the pages and is written once home
//! answers, and the links start nothing until the entries land. The account's picture is read
//! and set on the worker too; a browsed picture is read on the loop, as User Accounts reads it,
//! since the dialog has just listed it. What Import would find is read on a worker of its own, as a
//! picture on a dead mount would hold the home worker's writes and Welcome's end; Import is offered
//! once that read lands. The background's thumbnails and monitor are drawn on
//! threads of their own.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("welcome");

use reprise_accounts::welcome as accounts;
use reprise_settings::welcome as settings;
use repriseapp::decode::Decoders;
use repriseapp::filedlg::{Driven, Host};
use repriseapp::formscroll;
use repriseapp::keys::form_input;
use repriseapp::oneshot::NoticeBox;
use repriseapp::thumbs::{self, Thumbs};
use repriseapp::{App, Caption, Child, Ctx, Event, FileDrop, MAIN, Reply, Start, Waker, WinId};
use reprisefs::apps::AppEntry;
use reprisekit::access::Tree;
use reprisekit::art::userpic::Picture;

use reprisekit::controls::filedlg::{DlgMode, Fields, FileDlg};
use reprisekit::controls::listbox;
use reprisekit::controls::shellview::Mode;
use reprisekit::controls::welcome::{self, Face, Link, Outcome, Page, Picks, Wallpapers, Welcome};
use reprisekit::interface::Interface;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::wallpapers::Builtin;
use reprisexdg::worker::Worker;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

/// How long the loop waits on a file under home before it goes on without it. Tests wait as long
/// as it takes.
const HOME_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    reprisexdg::worker::WAIT
};

const BROWSE: WinId = WinId::named("browse");
/// The account's picture and a browsed one are read at twice the preview's size, the largest the
/// page draws them.
const FACE_PX: u32 = 2 * reprisekit::controls::userpicture::PREVIEW_PX;

/// Each link with an installed and shown desktop entry, by link id.
type Entries = Vec<(&'static str, AppEntry)>;

/// A pick's number and what writing it into config.toml gave: the file's text, or why it failed.
type Written = (u64, Result<String, String>);

/// What the background's row icons were drawn for: the glass colour and mode, the icon size and
/// the scale.
type ThumbsFor = (reprisekit::glass::Settings, i32, i32);

/// The account's picture, with the stock picture it is when it is one.
type OwnFace = (Canvas, Option<Picture>);

/// What `home` answered past the loop's wait, and the background's drawings, taken on a wake.
#[derive(Default)]
struct Landed {
    config: Option<String>,
    pick: Option<Written>,
    entries: Option<Entries>,
    /// The desktop Import finds settings of.
    import: Option<Option<&'static str>>,
    face: Option<Option<OwnFace>>,
    /// Setting the account's picture: Err holds why it failed, None for a dismissed prompt.
    picture: Option<Result<(), Option<String>>>,
    thumbs: Option<(ThumbsFor, Vec<(Builtin, Canvas)>)>,
    monitor: Option<settings::MonitorPicture>,
    /// The scanned pictures, with those browsed before the scan and the shown one placed among
    /// them.
    scanned: Option<Vec<PathBuf>>,
}

impl Landed {
    fn any(&self) -> bool {
        self.config.is_some()
            || self.pick.is_some()
            || self.entries.is_some()
            || self.import.is_some()
            || self.face.is_some()
            || self.picture.is_some()
            || self.thumbs.is_some()
            || self.monitor.is_some()
            || self.scanned.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowseFor {
    Picture,
    Wallpaper,
}

/// Whether the first login's flag was set, once its read lands.
type Flag = Arc<Mutex<Option<bool>>>;

/// What a `--first-login` start found of the flag.
enum Login {
    Show,
    Skip,
    /// Not read within [`HOME_WAIT`]: Welcome waits hidden for it.
    Waiting(Flag),
}

/// The link to Import from Another Desktop.
const IMPORT: &str = "import";

/// The last page's buttons and the desktop entries they start; a button shows only while its
/// entry is installed and shown.
fn links() -> [(Link, &'static str); 2] {
    [
        (
            Link {
                id: "settings",
                label: reprisekit::tr!("link-settings"),
            },
            "reprise-settings.desktop",
        ),
        (
            Link {
                id: IMPORT,
                label: reprisekit::tr!("link-import"),
            },
            "reprise-import.desktop",
        ),
    ]
}

struct WelcomeApp {
    config: PathBuf,
    /// The config file's text as last read or written; empty, the defaults, until a read lands.
    /// The sample and the keys are drawn from it.
    text: String,
    /// What the pages show: the user's picks, and the file's for the picks not touched.
    wanted: Picks,
    /// The picks the user changed since Welcome opened; a late read and a schedule turn leave
    /// them.
    touched: settings::Touched,
    /// The picks changed since the last pick whose write was taken in; only these are written, so
    /// a field another program wrote since keeps its value.
    unwritten: settings::Touched,
    /// The number of the last pick sent to `home`.
    sent: u64,
    /// The number of the newest pick whose write was taken in; an older one's answer is stale.
    applied: u64,
    /// Holds the next pick's write until a test sends, as a home that does not answer would.
    #[cfg(test)]
    pick_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// None until the read lands; until then every link shows and starts nothing.
    entries: Option<Entries>,
    /// The desktop whose settings the first page offers to import, once that is known and until it
    /// is offered.
    import: Option<&'static str>,
    /// The import program was started: the file is read again when Welcome has the keyboard back.
    importing: bool,
    /// Built at the first event, with the window's text renderer.
    welcome: Option<Welcome>,
    /// The box telling why a pick was not written.
    error: NoticeBox,
    /// The renderer and forms theme the box is sized with: `children` has no `Ctx`.
    dialog: Option<(Rc<TextRenderer>, Theme)>,
    /// The client size last asked for the main window.
    asked: (i32, i32),
    /// [`repriseapp::session_dark`] as the picks were last read: a schedule turning changes them.
    session_dark: bool,
    /// Clears the first login's flag, reads the links' entries and reads and writes the config
    /// file, in order, off the loop.
    home: Worker,
    /// Reads what Import would find; nothing waits for it at Close.
    finder: Worker,
    /// The loop's waker for the workers' jobs, once the loop runs.
    home_wake: Arc<OnceLock<Waker>>,
    late: Arc<Mutex<Landed>>,
    /// Close came while `home` was still out: the window is hidden and Welcome ends once it is
    /// done.
    closing: bool,
    /// While the first login's flag is not read: the window is hidden, shows once the flag
    /// lands set, and Welcome ends if it lands unset.
    login: Option<Flag>,
    /// Reads [`settings::first_login_interface`] for a first login whose flag lands set past the
    /// wait.
    late_look: Option<fn() -> Option<Interface>>,
    browse: Option<(BrowseFor, FileDlg)>,
    browse_host: Host,
    primed: bool,
    /// The account's own picture was asked for, once the picture page first shows.
    face_asked: bool,
    /// A picture was picked or browsed, so the account's own landing late stays behind it.
    face_picked: bool,
    /// The Pictures folder's pictures and those browsed for the background, listed after the
    /// built-ins.
    wallpaper_paths: Vec<PathBuf>,
    /// The Pictures folder was asked for, once the background page first shows.
    scan_asked: bool,
    /// The background list's "(None)" and picture row icons, and the icon size and scale they
    /// were loaded at.
    row_icons: Option<((i32, i32), settings::RowIcons)>,
    thumbs: Vec<(Builtin, Rc<Canvas>)>,
    /// Makes the listed pictures' thumbnails, once a picture row shows.
    picture_thumbs: Option<Thumbs>,
    /// The pictures' row icons made of their thumbnails, at `row_icons`' size and scale.
    picture_icons: HashMap<PathBuf, Rc<Canvas>>,
    /// The background list holds `wallpaper_paths`, `row_icons` and `thumbs` as they are: a
    /// pick of a listed row leaves its rows alone.
    listed: bool,
    /// What the thumbnails drawn or being drawn are for.
    thumbs_for: Option<ThumbsFor>,
    /// The monitor's last picture, and the file being drawn or decoded for it.
    monitor: Option<settings::MonitorPicture>,
    decoding: Option<String>,
    /// The connected screens as output management lists them, those switched off among them.
    connected: Vec<String>,
}

/// A worker for the files under home, with the cell it takes the loop's waker from.
fn home() -> (Worker, Arc<OnceLock<Waker>>) {
    let wake: Arc<OnceLock<Waker>> = Arc::default();
    (waking("welcome-home", &wake), wake)
}

/// A worker that wakes the loop through `wake` after each job.
fn waking(name: &'static str, wake: &Arc<OnceLock<Waker>>) -> Worker {
    let wake = wake.clone();
    Worker::waking(name, move || {
        if let Some(w) = wake.get() {
            w.wake();
        }
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `path`'s text, empty when it is missing; None when it cannot be read.
fn read_text(path: &std::path::Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            None
        }
    }
}

impl WelcomeApp {
    /// Reads the picks in `config` on `home`; past [`HOME_WAIT`] the pages open on the defaults
    /// and take the file's picks on the wake its read lands on. A first login's `login_look`
    /// ([`settings::first_login_interface`]) is written first when the file names none
    /// ([`settings::adopt_interface`]).
    fn new(
        config: PathBuf,
        (home, home_wake): (Worker, Arc<OnceLock<Waker>>),
        login_look: Option<Interface>,
    ) -> Self {
        let mut app = WelcomeApp {
            config,
            text: String::new(),
            wanted: settings::read(""),
            touched: settings::Touched::default(),
            unwritten: settings::Touched::default(),
            sent: 0,
            applied: 0,
            #[cfg(test)]
            pick_gate: None,
            entries: None,
            import: None,
            importing: false,
            welcome: None,
            error: NoticeBox::default(),
            dialog: None,
            asked: welcome::CLIENT,
            session_dark: repriseapp::session_dark(),
            home,
            finder: waking("welcome-import", &home_wake),
            home_wake,
            late: Arc::default(),
            closing: false,
            login: None,
            late_look: None,
            browse: None,
            browse_host: Host::default(),
            primed: false,
            face_asked: false,
            face_picked: false,
            wallpaper_paths: Vec::new(),
            scan_asked: false,
            row_icons: None,
            thumbs: Vec::new(),
            picture_thumbs: None,
            picture_icons: HashMap::new(),
            listed: false,
            thumbs_for: None,
            monitor: None,
            decoding: None,
            connected: Vec::new(),
        };
        match app.read_config(move || login_look) {
            Some(Some(text)) => {
                app.wanted = settings::read(&text);
                app.text = text;
            }
            Some(None) => {}
            None => log::warn!("the config file does not answer; Welcome opens on the defaults"),
        }
        app
    }

    /// Reads the config file on `home`, writing the interface `look` names first when the file
    /// names none; past [`HOME_WAIT`] the text lands on a wake. A later call replaces a read
    /// still left behind a stuck job.
    fn read_config(
        &self,
        look: impl FnOnce() -> Option<Interface> + Send + 'static,
    ) -> Option<Option<String>> {
        let path = self.config.clone();
        let late = self.late.clone();
        let land = move |text: Option<String>| lock(&late).config = text;
        let read = move || match look().and_then(|i| settings::adopt_interface(&path, i)) {
            Some(text) => Some(text),
            None => read_text(&path),
        };
        self.home.ask_or_leave("config", HOME_WAIT, read, land)
    }

    /// The config file's text, read past the wait: the pages take the file's value of each pick
    /// the user has not touched.
    fn took_config(&mut self, text: String, ctx: &Ctx) {
        self.wanted = settings::Touched::over(self.touched, settings::read(&text), &self.wanted);
        self.text = text;
        if let Some(w) = &mut self.welcome {
            w.picks = self.wanted.clone();
            w.set_sample(settings::sample(&self.text, &w.picks));
            w.keys = settings::ready_keys(&self.text);
            w.lay_out_again(&ctx.text, &ctx.forms());
        }
        self.follow_background(ctx);
    }

    /// Shows what the import program wrote into the config file.
    fn read_imported(&mut self, ctx: &Ctx) {
        if let Some(Some(text)) = self.read_config(|| None)
            && text != self.text
        {
            self.took_config(text, ctx);
        }
    }

    /// Looks up the links' desktop entries with `find` on `home`; past [`HOME_WAIT`] they land
    /// on a wake.
    fn find_entries(&mut self, find: fn(&str) -> Option<AppEntry>) {
        let ids: Vec<_> = (links().into_iter())
            .map(|(link, desktop)| (link.id, desktop))
            .collect();
        let read = move || -> Entries {
            (ids.into_iter())
                .filter_map(|(id, desktop)| Some((id, find(desktop)?)))
                .collect()
        };
        let late = self.late.clone();
        let land = move |found| lock(&late).entries = Some(found);
        match self.home.ask_or_leave("entries", HOME_WAIT, read, land) {
            Some(found) => self.entries = Some(found),
            None => log::warn!("the desktop entries do not answer; the links start once they do"),
        }
    }

    /// Asks `find` for a desktop with settings to import ([`settings::importable`]) on `finder`;
    /// past [`HOME_WAIT`] it lands on a wake.
    fn find_import(&mut self, find: fn(&Path) -> Option<&'static str>) {
        let config = self.config.clone();
        let late = self.late.clone();
        let land = move |found| lock(&late).import = Some(found);
        self.import = (self.finder)
            .ask_or_leave("import", HOME_WAIT, move || find(&config), land)
            .flatten();
    }

    /// Puts the import page first in `w` when there are settings to import and the entry that
    /// does; it shows at once while the user has not turned a page or picked anything.
    fn offer_import(&mut self, w: &mut Welcome, ctx: &Ctx) {
        let link = (links().into_iter())
            .map(|(link, _)| link)
            .find(|l| l.id == IMPORT);
        let known = (self.entries.iter().flatten()).any(|(id, _)| *id == IMPORT);
        if let (true, Some(link)) = (known, link)
            && let Some(desktop) = self.import.take()
        {
            let open = w.page == Page::Interface && self.touched == settings::Touched::default();
            w.offer_import(link, desktop.into(), open, &ctx.text, &ctx.forms());
        }
    }

    /// The last page's buttons: every link until the entries land, then those with an entry.
    fn shown_links(&self) -> Vec<Link> {
        let has = |id: &str| {
            (self.entries.as_ref()).is_none_or(|e| e.iter().any(|(found, _)| *found == id))
        };
        (links().into_iter())
            .map(|(link, _)| link)
            .filter(|link| has(link.id))
            .collect()
    }

    /// On a wake: the flag, the config file, a pick's write and the entries that landed past the
    /// wait; a closing Welcome ends once `home` is done.
    fn woke(&mut self, ctx: &Ctx) -> Reply {
        // Asked first: a job lands its answer before it counts as done, so an idle `home` has
        // nothing left to land after the take.
        let idle = self.home.idle();
        let landed = std::mem::take(&mut *lock(&self.late));
        if self.closing {
            // A pick that failed after Close shows Welcome again with the reason.
            let failed = (landed.pick.as_ref())
                .is_some_and(|(n, written)| *n > self.applied && written.is_err());
            if !failed {
                return Reply {
                    quit: idle,
                    ..Reply::none()
                };
            }
            self.closing = false;
        }
        let shown = match self.login.as_ref().map(|flag| lock(flag).take()) {
            Some(Some(true)) => self.login.take().is_some(),
            Some(Some(false)) => {
                return Reply {
                    quit: true,
                    ..Reply::none()
                };
            }
            Some(None) | None => false,
        };
        let pictures = self.take_picture_thumbs();
        if !shown && !landed.any() && !pictures {
            return Reply::none();
        }
        if let Some(text) = landed.config {
            self.took_config(text, ctx);
        }
        if let Some(written) = landed.pick {
            self.took_pick(written, ctx);
        }
        if let Some(found) = landed.entries {
            self.entries = Some(found);
            let links = self.shown_links();
            if let Some(w) = &mut self.welcome {
                w.set_links(links, &ctx.text, &ctx.forms());
            }
        }
        if let Some(found) = landed.import {
            self.import = found;
        }
        if let Some(mut w) = self.welcome.take() {
            self.offer_import(&mut w, ctx);
            self.welcome = Some(w);
        }
        if let Some(face) = landed.face {
            self.took_face(face, ctx);
        }
        if let Some(set) = landed.picture {
            self.took_picture(set);
        }
        let drawn = pictures
            || landed.thumbs.is_some()
            || landed.monitor.is_some()
            || landed.scanned.is_some();
        if let Some(found) = landed.scanned {
            self.wallpaper_paths = settings::merge_scan(found, &self.wallpaper_paths);
            self.listed = false;
        }
        if let Some((key, thumbs)) = landed.thumbs
            && self.thumbs_for.as_ref() == Some(&key)
        {
            self.thumbs = thumbs.into_iter().map(|(b, c)| (b, Rc::new(c))).collect();
            self.listed = false;
        }
        if let Some(m) = landed.monitor {
            self.decoding = None;
            self.monitor = Some(m);
        }
        if drawn {
            self.follow_background(ctx);
        }
        // The window shows on this wake, so no pick is touched yet.
        if shown
            && let Some(look) = self.late_look.take()
            && let Some(Some(text)) = self.read_config(look)
        {
            // An older read left behind the flag landed while this one ran; home is serial.
            lock(&self.late).config = None;
            self.took_config(text, ctx);
        }
        Reply::redraw()
    }

    /// Quits once `home` is done; until then the window is hidden.
    fn close(&mut self) -> Reply {
        self.browse = None;
        if self.home.idle() {
            return Reply {
                quit: true,
                ..Reply::none()
            };
        }
        if !std::mem::replace(&mut self.closing, true) {
            log::warn!("home does not answer; Welcome ends once it does");
        }
        Reply::none()
    }

    /// The pages, laid out again first when the text size moved or a schedule turned the session,
    /// and fitted to the client: in one the work area holds short the body scrolls between the
    /// header and the buttons ([`formscroll`]).
    fn welcome(&mut self, ctx: &Ctx) -> &mut Welcome {
        let forms = ctx.forms();
        let dark = repriseapp::session_dark();
        let turned = dark != self.session_dark;
        if turned {
            self.session_dark = dark;
            // A Dark the user picked stays, written or not.
            if !self.touched.dark {
                self.wanted.dark = settings::read(&self.text).dark;
            }
            let dark = self.wanted.dark;
            if let Some(w) = &mut self.welcome {
                w.picks.dark = dark;
                w.set_sample(settings::sample(&self.text, &w.picks));
                w.lay_out_again(&ctx.text, &forms);
            }
        }
        let links = self.shown_links();
        let mut w = self.welcome.take().unwrap_or_else(|| {
            let sample = settings::sample(&self.text, &self.wanted);
            let mut w = Welcome::new(self.wanted.clone(), sample, links, &ctx.text, &forms);
            w.keys = settings::ready_keys(&self.text);
            self.offer_import(&mut w, ctx);
            w
        });
        let units = w.wizard.form.units();
        w.follow(&ctx.text, &forms);
        formscroll::follow(&mut w.wizard.fit, &mut w.wizard.form, ctx);
        if turned || w.wizard.form.units() != units {
            self.fill_background(&mut w, ctx);
        }
        self.welcome.insert(w)
    }

    fn dispatch(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let forms = ctx.forms();
        let w = self.welcome(ctx);
        let was = w.page;
        let out = match ev {
            Event::CloseRequest => Outcome::Close,
            Event::Blink => {
                w.wizard.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            Event::Resized => {
                self.follow_background(ctx);
                return Reply::redraw();
            }
            Event::Focus(on) => {
                if on && self.importing {
                    self.read_imported(ctx);
                }
                return Reply::redraw();
            }
            ev => {
                let (fit, form) = (&mut w.wizard.fit, &mut w.wizard.form);
                if let Some(r) = formscroll::bar_input(fit, form, &ev) {
                    return r;
                }
                let (before, page) = (formscroll::focus(form), w.page);
                let out = match form_input(form, &ev, ctx) {
                    Some(e) => w.event(e, &ctx.text, &forms),
                    None => Outcome::None,
                };
                if w.page == page && matches!(out, Outcome::None | Outcome::Redraw) {
                    let reply = match out {
                        Outcome::Redraw => Reply::redraw(),
                        _ => Reply::none(),
                    };
                    let (fit, form) = (&mut w.wizard.fit, &mut w.wizard.form);
                    return formscroll::after_input(fit, form, &ev, before, reply);
                }
                out
            }
        };
        let reply = match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Picked => {
                self.picked(ctx);
                Reply::redraw()
            }
            Outcome::Picture(p) => {
                self.face_picked = true;
                self.set_picture(accounts::Source::Stock(p));
                Reply::redraw()
            }
            Outcome::Browse => self.open_browse(ctx),
            Outcome::Open(id) => self.open(id),
            Outcome::Close => self.close(),
        };
        self.follow_page(was, ctx);
        reply
    }

    /// A page entered from `was`: the picture page asks for the account's picture the first
    /// time, and the background page fills its list and monitor, asking for the Pictures
    /// folder's pictures the first time.
    fn follow_page(&mut self, was: Page, ctx: &Ctx) {
        let Some(page) = self.welcome.as_ref().map(|w| w.page).filter(|p| *p != was) else {
            return;
        };
        if page == Page::Picture && !std::mem::replace(&mut self.face_asked, true) {
            self.ask_face(ctx);
        }
        if page == Page::Background && !std::mem::replace(&mut self.scan_asked, true) {
            let mut had = self.wallpaper_paths.clone();
            let on = (ctx.screen.clone()).or_else(|| ctx.screens.first().cloned());
            if let Some(w) = &self.welcome
                && let Some(p) = settings::shown_picture(&self.text, &w.picks, on.as_deref())
                && !had.contains(&p)
            {
                had.push(p);
            }
            let scan = move || settings::merge_scan(settings::scan(), &had);
            self.off_loop(scan, |l, found| l.scanned = Some(found));
        }
        self.follow_background(ctx);
    }

    /// The background list's row icons at its icon size and the screen's scale, loaded again
    /// when either moved.
    fn load_row_icons(&mut self, ctx: &mut Ctx) {
        let px = listbox::icon_px(&ctx.forms().controls());
        let at = (px, ctx.icons.scale());
        if self.row_icons.as_ref().is_none_or(|(was, _)| *was != at) {
            self.row_icons = Some((at, settings::row_icons(&mut ctx.icons, px)));
            self.picture_icons.clear();
            self.listed = false;
            self.follow_background(ctx);
        }
    }

    /// Reads the account's picture on `home`; past [`HOME_WAIT`] it lands on a wake.
    fn ask_face(&mut self, ctx: &Ctx) {
        let interface = self.wanted.interface;
        let late = self.late.clone();
        let read = move || accounts::face(interface, FACE_PX);
        let land = move |face| lock(&late).face = Some(face);
        if let Some(face) = self.home.ask_or_leave("face", HOME_WAIT, read, land) {
            self.took_face(face, ctx);
        }
    }

    /// The account's picture as the system has it, unless one was picked since.
    fn took_face(&mut self, face: Option<OwnFace>, ctx: &Ctx) {
        if self.face_picked {
            return;
        }
        let face = match face {
            None => Face::Silhouette,
            Some((_, Some(p))) => Face::Stock(p),
            Some((c, None)) => Face::Image(c),
        };
        let forms = ctx.forms();
        self.welcome(ctx).set_face(face, &forms);
    }

    /// Makes `src` the account's picture on `home`; past [`HOME_WAIT`] the answer lands on a
    /// wake.
    fn set_picture(&mut self, src: accounts::Source) {
        let late = self.late.clone();
        let set = move || accounts::set(&src);
        let land = move |set| lock(&late).picture = Some(set);
        if let Some(set) = self.home.ask_or_leave("picture", HOME_WAIT, set, land) {
            self.took_picture(set);
        }
    }

    fn took_picture(&mut self, set: Result<(), Option<String>>) {
        if let Err(Some(e)) = set {
            log::warn!("setting the account's picture: {e}");
            self.failed(reprisekit::tr!("picture-failed", error = e));
        }
    }

    /// Runs `job` on a thread of its own and lands its answer with `land` on a wake.
    fn off_loop<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
        land: impl FnOnce(&mut Landed, T) + Send + 'static,
    ) {
        let (late, wake) = (self.late.clone(), self.home_wake.clone());
        let spawned = std::thread::Builder::new()
            .name("welcome-draw".into())
            .spawn(move || {
                let got = job();
                land(&mut lock(&late), got);
                if let Some(w) = wake.get() {
                    w.wake();
                }
            });
        if let Err(e) = spawned {
            log::warn!("no thread to draw on: {e}");
        }
    }

    /// [`Self::fill_background`] on the pages.
    fn follow_background(&mut self, ctx: &Ctx) {
        if let Some(mut w) = self.welcome.take() {
            self.fill_background(&mut w, ctx);
            self.welcome = Some(w);
        }
    }

    /// While the background page shows: its list and monitor for the picks as the window's
    /// screen wears them, with the built-ins' thumbnails and the monitor's picture drawn off the
    /// loop when missing. Called when the page is entered or laid out again, the picks, the
    /// file's text or the listed pictures move, or a drawing lands. The list is filled again
    /// only when its rows moved or its picked row is not the shown wallpaper.
    fn fill_background(&mut self, w: &mut Welcome, ctx: &Ctx) {
        if w.page != Page::Background {
            return;
        }
        let picks = w.picks.clone();
        let on = (ctx.screen.clone()).or_else(|| ctx.screens.first().cloned());
        let shown = settings::wallpaper(&self.text, &picks, on.as_deref());
        let lit = w.picked_wallpaper();
        if !self.listed || !lit.is_some_and(|v| settings::same_wallpaper(v, &shown)) {
            let (list, icons, values) = settings::wallpapers(
                &self.text,
                &picks,
                on.as_deref(),
                &self.wallpaper_paths,
                self.row_icons.as_ref().map(|(_, icons)| icons),
                &self.thumbs,
                &self.picture_icons,
            );
            w.set_wallpapers(Wallpapers {
                list,
                icons,
                values,
            });
            self.listed = true;
        }
        let want = settings::monitor_file(&self.text, &picks, on.as_deref());
        let shown = self.monitor.as_ref().filter(|m| m.path == want);
        w.set_screen(settings::screen(&self.text, &picks, on.as_deref(), shown));
        if shown.is_none() && self.decoding.is_none() && !want.is_empty() {
            self.decoding = Some(want.clone());
            self.off_loop(move || settings::decode(&want), |l, m| l.monitor = Some(m));
        }
        let px = listbox::icon_px(&ctx.forms().controls());
        let scale = ctx.icons.scale();
        let key = (settings::glass(&self.text, &picks), px, scale);
        if self.thumbs_for.as_ref() != Some(&key) {
            self.thumbs_for = Some(key);
            let text = self.text.clone();
            let draw = move || {
                let thumbs = settings::thumbs(&text, &picks, on.as_deref(), px, scale);
                (key, thumbs)
            };
            self.off_loop(draw, |l, t| l.thumbs = Some(t));
        }
    }

    /// Asks for the thumbnails of the background list's pictures in view that have none, through
    /// the shared thumbnail cache; asks for rows that left the view are forgotten. Runs before
    /// each draw.
    fn ask_picture_thumbs(&mut self, ctx: &Ctx) {
        let (Some(((_, scale), _)), Some(w)) = (&self.row_icons, &self.welcome) else {
            return;
        };
        let scale = *scale;
        let in_view = w.wallpapers_in_view(&ctx.forms().controls());
        let wanted: Vec<PathBuf> = settings::pictures(in_view)
            .into_iter()
            .filter(|p| !self.picture_icons.contains_key(p))
            .collect();
        if self.picture_thumbs.is_none() && !wanted.is_empty() {
            let Some(wake) = self.home_wake.get().cloned() else {
                return;
            };
            let setting = settings::thumbnail_cache(&self.text);
            self.picture_thumbs = Some(Thumbs::new(
                Arc::new(Decoders::default_set()),
                thumbs::cache_for(setting),
                setting.external_thumbnailers,
                wake,
            ));
        }
        let Some(t) = self.picture_thumbs.as_mut() else {
            return;
        };
        let keep: HashSet<&Path> = wanted.iter().map(PathBuf::as_path).collect();
        t.retain(|p, s| s == scale && keep.contains(p));
        for p in wanted {
            t.request(p, 0, scale);
        }
        t.follow_thumbnailers();
    }

    /// The pictures' thumbnails that arrived, made row icons for the list's next fill. Returns
    /// whether any arrived.
    fn take_picture_thumbs(&mut self) -> bool {
        let (Some(t), Some(((px, scale), _))) = (self.picture_thumbs.as_mut(), &self.row_icons)
        else {
            return false;
        };
        let (px, scale) = (*px, *scale);
        // Home's thumbnailers landed late: the next draw asks again for what got none.
        let mut any = t.take_thumbnailers_landed();
        for done in t.drain().into_iter().filter(|d| d.scale == scale) {
            let icon = settings::picture_icon(&done.thumb, px, scale);
            self.picture_icons.insert(done.path, Rc::new(icon));
            any = true;
        }
        if any {
            self.listed = false;
        }
        any
    }

    fn open_browse(&mut self, ctx: &Ctx) -> Reply {
        let for_ = match self.welcome.as_ref().map(|w| w.page) {
            Some(Page::Background) => BrowseFor::Wallpaper,
            _ => BrowseFor::Picture,
        };
        let pictures = match for_ {
            BrowseFor::Picture => reprisekit::tr!("browse-filter-pictures"),
            BrowseFor::Wallpaper => settings::filter(),
        };
        let fields = Fields {
            title: reprisekit::tr!("browse-title"),
            accept_label: reprisekit::tr!("browse-open"),
            mode: DlgMode::Open,
            multiple: false,
            filters: vec![pictures, reprisekit::tr!("browse-filter-all")],
        };
        self.browse_host.first_view = Some(Mode::Thumbnails);
        let dlg = self.browse_host.open_last(
            || reprisefs::places::dialog_start("PICTURES", "Pictures"),
            fields,
            ctx.forms().text,
        );
        self.browse = Some((for_, dlg));
        Reply::redraw_all()
    }

    fn browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((for_, d)) = &mut self.browse else {
            return Reply::none();
        };
        let for_ = *for_;
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        let path = match self.browse_host.drive(d, &ev, &text, &forms, ctx) {
            Driven::Reply(r) => return *r,
            Driven::Cancelled => None,
            Driven::Picked(path) => Some(path),
        };
        self.browse = None;
        if let Some(path) = path {
            match for_ {
                BrowseFor::Picture => self.browsed_picture(path, ctx),
                BrowseFor::Wallpaper => self.browsed_wallpaper(path, ctx),
            }
        }
        Reply::redraw_all()
    }

    /// Browse... on the picture page picked `path`: it shows and becomes the account's, or the
    /// box says it is no picture.
    fn browsed_picture(&mut self, path: PathBuf, ctx: &Ctx) {
        let Some(face) = accounts::load_file(&path, FACE_PX) else {
            self.failed(accounts::not_a_picture(&path));
            return;
        };
        self.face_picked = true;
        let forms = ctx.forms();
        self.welcome(ctx).browsed(face, &forms);
        self.set_picture(accounts::Source::File(path));
    }

    /// Browse... on the background page picked `path`: it joins the list and is picked, or the
    /// box says why not.
    fn browsed_wallpaper(&mut self, path: PathBuf, ctx: &Ctx) {
        if let Some(why) = settings::refusal(&path) {
            self.failed(why);
            return;
        }
        if !self.wallpaper_paths.contains(&path) {
            self.wallpaper_paths.push(path.clone());
            self.listed = false;
        }
        self.welcome(ctx).picks.wallpaper = Some(path.to_string_lossy().into_owned());
        self.picked(ctx);
    }

    /// Write the pages' unwritten picks into the config file on `home` and show the sample of
    /// what it now says. Past [`HOME_WAIT`] the sample shows the picks and the write's answer
    /// lands on a wake; behind a write still out only the last pick waits, and it carries every
    /// unwritten pick.
    fn picked(&mut self, ctx: &Ctx) {
        let picks = self.welcome(ctx).picks.clone();
        self.touched = self.touched.and_moved(&self.wanted, &picks);
        self.unwritten = self.unwritten.and_moved(&self.wanted, &picks);
        self.wanted = picks.clone();
        self.sent += 1;
        let (n, path, unwritten) = (self.sent, self.config.clone(), self.unwritten);
        let screens = self.screens(ctx);
        // The session's dark is per thread, and only the loop follows a schedule turning.
        let dark = repriseapp::session_dark();
        #[cfg(test)]
        let gate = self.pick_gate.take();
        // A held write is past the wait at once.
        #[cfg(test)]
        let wait = if gate.is_some() {
            Duration::ZERO
        } else {
            HOME_WAIT
        };
        #[cfg(not(test))]
        let wait = HOME_WAIT;
        let written = picks.clone();
        let write = move || {
            #[cfg(test)]
            if let Some(gate) = &gate {
                let _ = gate.recv();
            }
            repriseapp::set_session_dark(dark);
            (n, settings::write(&path, &written, unwritten, &screens))
        };
        let late = self.late.clone();
        let land = move |written| lock(&late).pick = Some(written);
        match self.home.ask_or_leave("pick", wait, write, land) {
            Some(written) => self.took_pick(written, ctx),
            None => {
                log::warn!("the config file does not answer; the pick is written once it does");
                let sample = settings::sample(&self.text, &picks);
                self.welcome(ctx).set_sample(sample);
                self.follow_background(ctx);
            }
        }
    }

    /// The screens a picked wallpaper is every one's on: each connected one, switched off or on.
    fn screens(&self, ctx: &Ctx) -> Vec<String> {
        let mut out = self.connected.clone();
        for s in &ctx.screens {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
        out
    }

    /// Pick `n`'s write: the file's new text, or the box says why it failed, and the next pick
    /// writes what it missed. An answer older than one taken in already is dropped.
    fn took_pick(&mut self, (n, written): Written, ctx: &Ctx) {
        if n <= self.applied {
            return;
        }
        self.applied = n;
        match written {
            Ok(text) => {
                if n == self.sent {
                    self.unwritten = settings::Touched::default();
                }
                self.text = text;
            }
            Err(e) => {
                log::warn!("{}: {e}", self.config.display());
                self.failed(reprisekit::tr!(
                    "write-failed",
                    path = self.config.display().to_string(),
                    error = e
                ));
            }
        }
        let picks = self.welcome(ctx).picks.clone();
        let sample = settings::sample(&self.text, &picks);
        self.welcome(ctx).set_sample(sample);
        self.follow_background(ctx);
    }

    fn failed(&mut self, text: String) {
        self.error.show(&reprisekit::tr!("title"), text, None);
    }

    /// Starts link `id`'s program; nothing before the entries land.
    fn open(&mut self, id: &str) -> Reply {
        let Some((_, e)) = self.entries.iter().flatten().find(|(l, _)| *l == id) else {
            return Reply::none();
        };
        match reprisefs::apps::program_argv(e, &repriseconf::current().terminal) {
            Ok(argv) => {
                self.importing |= id == IMPORT;
                Reply {
                    spawn: vec![argv],
                    spawn_app: Some(e.id.app_id()),
                    spawn_dir: e.path.clone(),
                    ..Reply::redraw()
                }
            }
            Err(refused) => {
                log::warn!("{refused}");
                Reply::none()
            }
        }
    }
}

impl App for WelcomeApp {
    fn title(&self) -> String {
        reprisekit::tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.welcome".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        repriseapp::start_forms().text.size(welcome::CLIENT)
    }

    fn children(&self) -> Vec<Child> {
        let mut out = Vec::new();
        if let Some((_, d)) = self.browse.as_ref().filter(|_| !self.closing) {
            out.push(Child {
                id: BROWSE,
                title: reprisekit::tr!("browse-title"),
                size: d.client(),
                fixed: false,
                modal: true,
            });
        }
        out.extend(
            (self.dialog.as_ref().filter(|_| !self.closing))
                .and_then(|(text, forms)| self.error.child(text, forms)),
        );
        out
    }

    fn start(&mut self, waker: Waker) -> Start {
        let _ = self.home_wake.set(waker.clone());
        let flag = (self.login.as_ref()).is_some_and(|flag| lock(flag).is_some());
        if flag || lock(&self.late).any() {
            waker.wake();
        }
        Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::Wake {
            return self.woke(ctx);
        }
        if let Event::Heads(heads) = &ev {
            self.connected = heads.iter().map(|h| h.name.clone()).collect();
            return Reply::none();
        }
        if self.closing {
            return Reply::none();
        }
        self.dialog = Some((ctx.text.clone(), ctx.forms()));
        if self.error.owns(win) {
            return self.error.event(win, &ev, &ctx.text, &ctx.forms());
        }
        if !std::mem::replace(&mut self.primed, true) {
            self.browse_host.icons.prime(&mut ctx.icons);
        }
        self.load_row_icons(ctx);
        if win == BROWSE {
            return self.browse_event(ev, ctx);
        }
        if let Event::StartFailed { title, text } = ev {
            self.error.show(&title, text, None);
            return Reply::redraw();
        }
        let mut reply = self.dispatch(ev, ctx);
        let size = ctx.forms().text.size(welcome::CLIENT);
        reply.ask_size(&mut self.asked, size);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.draw(c, &forms, &ctx.text);
            return;
        }
        if win == BROWSE {
            if let Some((_, d)) = &self.browse {
                let r = Rect::new(0, 0, d.client().0, d.client().1);
                d.draw(c, &ctx.text, &forms.paint(), r, forms.fonts.size_px);
            }
            return;
        }
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        self.ask_picture_thumbs(ctx);
        let w = self.welcome(ctx);
        welcome::draw(c, &ctx.text, &p, w, true, forms.fonts.size_px);
    }
}

impl repriseapp::Extended for WelcomeApp {
    fn fixed(&self) -> bool {
        true
    }

    // A picked wallpaper clears the own picture of each connected screen, switched off ones too.
    fn output_management(&self) -> bool {
        true
    }

    fn hidden(&self) -> bool {
        self.closing || self.login.is_some()
    }

    fn caption(&self, _win: WinId) -> Caption {
        Caption::Fixed
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        (win == BROWSE).then_some(MAIN)
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match &self.browse {
            Some((_, d)) if win == BROWSE => Some(d.min_client()),
            _ => None,
        }
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let (_, dlg) = self.browse.as_mut().filter(|_| win == BROWSE)?;
        Some(FileDrop {
            dlg,
            host: &mut self.browse_host,
        })
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let w = (self.welcome.as_mut()).filter(|_| !self.error.owns(win) && win != BROWSE)?;
        let form = repriseapp::DropForm {
            form: &mut w.wizard.form,
            px: None,
        };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.access(tree, &ctx.text, &forms);
            return;
        }
        if win == BROWSE {
            if let Some((_, d)) = &self.browse {
                let r = Rect::new(0, 0, d.client().0, d.client().1);
                d.access(tree, r, &ctx.text, forms.fonts.size_px);
            }
            return;
        }
        self.welcome(ctx)
            .access(tree, &ctx.text, forms.fonts.size_px);
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        if self.error.owns(win) || win == BROWSE {
            return repriseapp::reader_forms(self, win, act, ctx);
        }
        let w = self.welcome(ctx);
        formscroll::reader(Some(&mut w.wizard.fit), &mut w.wizard.form, act, ctx)
    }
}

/// Whether a `--first-login` start has anything to show: the flag in `state` is set, and is
/// cleared on `home` so Welcome runs once. A flag that cannot be cleared shows nothing.
fn first_login(home: &Worker, state: PathBuf) -> Login {
    let shown = state.display().to_string();
    let named = shown.clone();
    let flag = Flag::default();
    let landed = flag.clone();
    let take = move || repriseconf::welcome::take(&state);
    let late = move |taken: Result<bool, String>| {
        if let Err(e) = &taken {
            log::warn!("{named}: {e}");
        }
        *lock(&landed) = Some(taken == Ok(true));
    };
    match home.ask_or_leave("first-login", HOME_WAIT, take, late) {
        Some(Ok(true)) => Login::Show,
        Some(Ok(false)) => {
            log::info!("not a first login, nothing to show");
            Login::Skip
        }
        Some(Err(e)) => {
            log::warn!("{shown}: {e}");
            Login::Skip
        }
        None => {
            log::warn!("{shown} does not answer; Welcome shows once it says this is a first login");
            Login::Waiting(flag)
        }
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let home = home();
    let first = args.iter().any(|a| a == "--first-login");
    let login = match first {
        true => first_login(&home.0, repriseconf::state_path()),
        false => Login::Show,
    };
    let login_look = match (first, &login) {
        (true, Login::Show) => settings::first_login_interface(),
        _ => None,
    };
    let waiting = match login {
        Login::Show => None,
        Login::Skip => return,
        Login::Waiting(flag) => Some(flag),
    };
    let mut app = WelcomeApp::new(repriseconf::config_path(), home, login_look);
    app.late_look = waiting
        .is_some()
        .then_some(settings::first_login_interface as fn() -> _);
    app.login = waiting;
    app.find_entries(settings::entry);
    app.find_import(settings::importable);
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    fn test_ctx(text_size: u32) -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
        .with_size((300, 300))
        .with_text_size(text_size)
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("reprise-welcome-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn write_failure_text_keeps_its_paragraph_break() {
        let text = reprisekit::tr!("write-failed", path = "/a/b", error = "denied");
        assert_eq!(text, "Your choice could not be written to /a/b.\n\ndenied");
    }

    #[test]
    fn a_first_login_opens_on_login_tomls_interface_and_writes_it() {
        let config = scratch("login-look").join("config.toml");
        let mut app = WelcomeApp::new(config.clone(), home(), Some(Interface::Glass));
        let ctx = test_ctx(100);
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Glass);
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(settings::read(&text).interface, Interface::Glass, "{text}");

        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\n").unwrap();
        let mut app = WelcomeApp::new(config.clone(), home(), Some(Interface::Glass));
        assert_eq!(
            app.welcome(&ctx).picks.interface,
            Interface::Blue,
            "a named one stays"
        );
    }

    fn key(ch: char) -> Event {
        let utf8 = Some(ch.to_string());
        Event::Key(repriseapp::KeyInput {
            sym: ch as u32,
            edit: reprisekit::textedit::key_for(ch as u32, false, false, utf8.as_deref()),
            utf8,
            mods: Default::default(),
        })
    }

    #[test]
    fn letters_typed_on_the_background_list_find_the_row_by_their_prefix() {
        let config = scratch("typed").join("config.toml");
        let mut app = WelcomeApp::new(config, home(), None);
        let mut ctx = test_ctx(100);
        let forms = ctx.forms();
        app.welcome(&ctx).go(Page::Background, &ctx.text, &forms);
        app.follow_background(&ctx);
        app.welcome(&ctx).wizard.form.focus_id(welcome::WALLPAPER);
        for ch in ['f', 'o'] {
            app.event(MAIN, key(ch), &mut ctx);
        }
        let form = &app.welcome(&ctx).wizard.form;
        let Some(reprisekit::controls::form::Control::ListBox { list, .. }) =
            form.item(welcome::WALLPAPER).map(|i| &i.control)
        else {
            panic!("the list");
        };
        let row = &list.items[list.selected.unwrap()];
        assert!(
            row.starts_with("Fold"),
            "'fo' lands on a Fold row, not {row}"
        );
    }

    #[test]
    fn the_pictures_folders_pictures_join_the_background_list_with_the_picture_icon() {
        let mut app = WelcomeApp::new(scratch("scan").join("config.toml"), home(), None);
        let ctx = test_ctx(100);
        let forms = ctx.forms();
        app.welcome(&ctx).go(Page::Background, &ctx.text, &forms);
        let picture = Canvas::new(16, 16);
        app.row_icons = Some(((16, 1), (None, Some(Rc::new(picture.clone())))));
        lock(&app.late).scanned = Some(vec![PathBuf::from("/pictures/Night sky.jpg")]);
        app.woke(&ctx);
        let form = &app.welcome(&ctx).wizard.form;
        let Some(reprisekit::controls::form::Control::ListBox { list, icons }) =
            form.item(welcome::WALLPAPER).map(|i| &i.control)
        else {
            panic!("the list");
        };
        let row = (list.items.iter()).position(|r| r.starts_with("Night sky"));
        assert!(
            row.is_some(),
            "the scanned picture is listed: {:?}",
            list.items
        );
        assert_eq!(icons[row.unwrap()], Some(Rc::new(picture)));
    }

    #[test]
    fn a_picture_row_in_view_asks_for_its_thumbnail_and_wears_it_once_it_lands() {
        use reprisekit::controls::form::Control;
        use reprisekit::controls::listbox::ListBox;
        let mut app = WelcomeApp::new(scratch("thumbs").join("config.toml"), home(), None);
        let ctx = test_ctx(100);
        let forms = ctx.forms();
        app.welcome(&ctx).go(Page::Background, &ctx.text, &forms);
        app.row_icons = Some(((16, 1), (None, Some(Rc::new(Canvas::new(16, 16))))));
        let night = PathBuf::from("/pictures/Night sky.jpg");
        lock(&app.late).scanned = Some(vec![night.clone()]);
        app.woke(&ctx);
        fn row<'a>(
            app: &'a mut WelcomeApp,
            ctx: &Ctx,
        ) -> (&'a mut ListBox, &'a mut Vec<Option<Rc<Canvas>>>, usize) {
            let w = app.welcome(ctx);
            match w
                .wizard
                .form
                .item_mut(welcome::WALLPAPER)
                .map(|i| &mut i.control)
            {
                Some(Control::ListBox { list, icons }) => {
                    let at = (list.items.iter()).position(|r| r.starts_with("Night sky"));
                    (list, icons, at.expect("the picture is listed"))
                }
                _ => panic!("the list"),
            }
        }
        let (list, _, at) = row(&mut app, &ctx);
        list.top = at;
        let worker = Thumbs::new(
            Arc::new(Decoders::default_set()),
            None,
            false,
            Waker::noop(),
        );
        app.picture_thumbs = Some(worker);
        app.ask_picture_thumbs(&ctx);
        let t = app.picture_thumbs.as_ref().unwrap();
        assert!(t.asked(&night, 1), "the row in view is asked for");
        let mut thumb = Canvas::new(24, 16);
        thumb.pixels.fill(0xff33_6699);
        t.deliver(thumbs::Done {
            path: night.clone(),
            thumb: thumb.clone(),
            dims: (24, 16),
            sized: false,
            generation: 0,
            scale: 1,
        });
        app.woke(&ctx);
        let (_, icons, at) = row(&mut app, &ctx);
        assert_eq!(
            icons[at],
            Some(Rc::new(settings::picture_icon(&thumb, 16, 1)))
        );
    }

    #[test]
    fn a_pick_of_a_listed_row_leaves_the_background_rows_alone_until_they_move() {
        fn first_icon(w: &mut Welcome) -> &mut Option<Rc<Canvas>> {
            match w
                .wizard
                .form
                .item_mut(welcome::WALLPAPER)
                .map(|i| &mut i.control)
            {
                Some(reprisekit::controls::form::Control::ListBox { icons, .. }) => &mut icons[0],
                _ => panic!("the list"),
            }
        }
        let mut app = WelcomeApp::new(scratch("listed").join("config.toml"), home(), None);
        let ctx = test_ctx(100);
        let forms = ctx.forms();
        app.welcome(&ctx).go(Page::Background, &ctx.text, &forms);
        app.follow_background(&ctx);
        let mark = Some(Rc::new(Canvas::new(3, 3)));
        *first_icon(app.welcome(&ctx)) = mark.clone();
        let w = app.welcome(&ctx);
        if let Some(reprisekit::controls::form::Control::ListBox { list, .. }) = w
            .wizard
            .form
            .item_mut(welcome::WALLPAPER)
            .map(|i| &mut i.control)
        {
            list.selected = Some(2);
        }
        let changed = reprisekit::controls::form::Event::Changed(welcome::WALLPAPER);
        assert_eq!(w.event(changed, &ctx.text, &forms), Outcome::Picked);
        app.follow_background(&ctx);
        assert_eq!(
            *first_icon(app.welcome(&ctx)),
            mark,
            "the rows are not built again"
        );
        lock(&app.late).scanned = Some(vec![PathBuf::from("/pictures/Night sky.jpg")]);
        app.woke(&ctx);
        assert_eq!(
            *first_icon(app.welcome(&ctx)),
            None,
            "new pictures build the rows"
        );
    }

    #[test]
    fn the_background_list_shows_every_built_in_name_and_its_tag_whole() {
        reprisekit::pins::fonts();
        let mut app = WelcomeApp::new(scratch("whole").join("config.toml"), home(), None);
        let ctx = test_ctx(100);
        let forms = ctx.forms();
        app.welcome(&ctx).go(Page::Background, &ctx.text, &forms);
        app.follow_background(&ctx);
        let form = &app.welcome(&ctx).wizard.form;
        let it = form.item(welcome::WALLPAPER).unwrap();
        let reprisekit::controls::form::Control::ListBox { list, icons } = &it.control else {
            panic!("the list");
        };
        assert!(list.items.len() > 20, "every built-in is listed");
        let lay = listbox::layout(list, it.rect, &forms.controls());
        let room = lay.inner.width - listbox::text_x(list, &lay, icons) - 2;
        let px = forms.fonts.size_px;
        let gap = 8;
        for (row, tag) in list.items.iter().zip(&list.detail) {
            let w = ctx.text.measure(row, false, px) + gap + ctx.text.measure(tag, false, px);
            assert!(w <= room, "{row} {tag}: {w} px in a {room} px row");
        }
    }

    #[test]
    fn a_new_text_size_on_the_background_page_draws_the_icons_at_its_size() {
        let mut app = WelcomeApp::new(scratch("icons").join("config.toml"), home(), None);
        let mut ctx = test_ctx(100);
        let forms = ctx.forms();
        app.welcome(&ctx).go(Page::Background, &ctx.text, &forms);
        app.follow_background(&ctx);
        let px = |ctx: &Ctx| listbox::icon_px(&ctx.forms().controls());
        let keyed = |app: &WelcomeApp| app.thumbs_for.as_ref().map(|k| k.1);
        let small = px(&ctx);
        assert_eq!(keyed(&app), Some(small));
        ctx.text_size = 200;
        assert_ne!(px(&ctx), small);
        app.welcome(&ctx);
        assert_eq!(
            keyed(&app),
            Some(px(&ctx)),
            "the icons are drawn again at 200%"
        );
    }

    #[test]
    fn a_pick_lands_in_the_config_file_and_keeps_its_comments() {
        let config = scratch("pick").join("config.toml");
        std::fs::write(&config, "# mine\nterminal = \"foot\"\n").unwrap();
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.starts_with("# mine\nterminal = \"foot\"\n"), "{text}");
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert_eq!(settings::read(&app.text).interface, Interface::Glass);
    }

    #[test]
    fn a_picked_wallpaper_clears_the_own_picture_of_a_connected_screen_that_is_off() {
        let config = scratch("heads").join("config.toml");
        let text = "[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/on.png\"\n\n\
            [[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"/off.png\"\n\n\
            [[outputs]]\nname = \"DP-2\"\nwallpaper = \"/away.png\"\n";
        std::fs::write(&config, text).unwrap();
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let mut ctx = test_ctx(100);
        ctx.screens = vec!["DP-1".into()];
        let head = |name: &str, enabled| repriseapp::heads::Head {
            name: name.into(),
            enabled,
            ..Default::default()
        };
        let heads = vec![head("DP-1", true), head("HDMI-A-1", false)];
        app.event(MAIN, Event::Heads(heads), &mut ctx);
        app.welcome(&ctx).picks.wallpaper = Some("reprise:flow".into());
        app.picked(&ctx);
        let written = std::fs::read_to_string(&config).unwrap();
        assert!(!written.contains("/on.png"), "{written}");
        assert!(!written.contains("/off.png"), "{written}");
        assert!(
            written.contains("/away.png"),
            "a screen not connected keeps its own: {written}"
        );
    }

    /// A schedule turns with no event Welcome hears, so the pages follow the session at the next
    /// draw.
    #[test]
    fn a_schedule_turning_dark_ticks_dark_and_darkens_the_sample() {
        let config = scratch("schedule").join("config.toml");
        std::fs::write(
            &config,
            "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n",
        )
        .unwrap();
        repriseapp::set_session_dark(false);
        let mut app = WelcomeApp::new(config, home(), None);
        let ctx = test_ctx(100);
        let sample_dark = |w: &Welcome| match &w.wizard.form.item("sample").unwrap().control {
            reprisekit::controls::form::Control::Sample { theme, .. } => theme.colors.is_dark(),
            _ => panic!("a sample"),
        };
        assert!(!app.welcome(&ctx).picks.dark);
        assert!(!sample_dark(app.welcome(&ctx)));
        repriseapp::set_session_dark(true);
        let w = app.welcome(&ctx);
        assert!(w.picks.dark, "Dark ticks once the session is dark");
        assert!(sample_dark(w), "and the sample turns dark");
        assert!(app.wanted.dark, "the picks read dark too");
    }

    #[test]
    fn the_session_turning_dark_after_a_pick_keeps_the_focus_on_the_picked_radio() {
        let config = scratch("dark-focus").join("config.toml");
        repriseapp::set_session_dark(false);
        let mut app = WelcomeApp::new(config, home(), None);
        let ctx = test_ctx(100);
        let w = app.welcome(&ctx);
        w.go(welcome::Page::Look, &ctx.text, &ctx.forms());
        w.wizard.form.focus_id("dark");
        repriseapp::set_session_dark(true);
        let form = &app.welcome(&ctx).wizard.form;
        let focused = form.focus().map(|i| form.items[i].id);
        assert_eq!(focused, Some("dark"), "the focus stays on Dark");
    }

    #[test]
    fn a_failed_write_says_why_and_the_next_pick_writes_what_it_missed() {
        let dir = scratch("failed");
        let blocker = dir.join("reprise");
        std::fs::write(&blocker, "").unwrap();
        let config = blocker.join("config.toml");
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        assert!(app.error.is_shown(), "the box says why");
        app.error.close();
        std::fs::remove_file(&blocker).unwrap();
        app.welcome(&ctx).picks.text_size = 150;
        app.picked(&ctx);
        assert!(!app.error.is_shown());
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert!(text.contains("text_size = 150"), "{text}");
        assert_eq!(settings::read(&app.text).interface, Interface::Glass);
    }

    #[test]
    fn a_pick_after_settings_wrote_the_file_keeps_what_settings_wrote() {
        let config = scratch("settings-between").join("config.toml");
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\n").unwrap();
        app.welcome(&ctx).picks.text_size = 125;
        app.picked(&ctx);
        let text = std::fs::read_to_string(&config).unwrap();
        let file = settings::read(&text);
        assert_eq!(file.interface, Interface::Blue, "{text}");
        assert_eq!(file.text_size, 125, "{text}");
    }

    #[test]
    fn two_welcomes_on_one_file_keep_each_others_picks() {
        let config = scratch("two").join("config.toml");
        let (mut a, mut b) = (
            WelcomeApp::new(config.clone(), home(), None),
            WelcomeApp::new(config.clone(), home(), None),
        );
        let ctx = test_ctx(100);
        a.welcome(&ctx).picks.interface = Interface::Glass;
        a.picked(&ctx);
        b.welcome(&ctx).picks.text_size = 150;
        b.picked(&ctx);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert!(text.contains("text_size = 150"), "{text}");
    }

    #[test]
    fn the_window_follows_the_text_size() {
        let mut app = WelcomeApp::new(scratch("size").join("config.toml"), home(), None);
        let mut ctx = test_ctx(100);
        ctx.size = ctx.forms().text.size(welcome::CLIENT);
        let reply = app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        assert_eq!(reply.size, None, "at 100% the window is the wizard's size");
        ctx.text_size = 150;
        let reply = app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        let grown = ctx.forms().text.size(welcome::CLIENT);
        assert_ne!(grown, welcome::CLIENT);
        assert_eq!(reply.size, Some(grown), "150% grows it");
        let reply = app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        assert_eq!(
            reply.size, None,
            "a window held at its old size is not asked again"
        );
    }

    #[test]
    fn a_client_the_work_area_holds_short_keeps_next_and_skip_inside_it() {
        use reprisekit::controls::wizard;
        for look in [Interface::Classic, Interface::Glass] {
            let mut app = WelcomeApp::new(scratch("short").join("config.toml"), home(), None);
            let mut ctx = test_ctx(200);
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let full = ctx.forms().text.size(welcome::CLIENT);
            ctx.size = (full.0, full.1 - 80);
            for page in [welcome::Page::Interface, welcome::Page::Look] {
                app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
                let w = app.welcome(&ctx);
                assert_eq!(w.page, page);
                let form = &w.wizard.form;
                for id in [wizard::NEXT, wizard::CANCEL] {
                    let r = form.units().rect(form.item(id).unwrap().rect);
                    assert!(
                        r.bottom() <= ctx.size.1,
                        "{look:?} {page:?}: {id} {r:?} inside"
                    );
                }
                let next = reprisekit::controls::form::Event::Pressed(wizard::NEXT);
                let forms = ctx.forms();
                w.event(next, &ctx.text, &forms);
            }
        }
    }

    /// Holds `home` on a job it gave up on, as a home that stopped answering; the returned sender
    /// lets it go.
    fn stop(home: &Worker) -> std::sync::mpsc::Sender<()> {
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let held = home.send(move || {
            let _ = gate.recv();
        });
        assert_eq!(held.wait(Duration::ZERO), None);
        go
    }

    /// [`home`] whose worker also signals the returned receiver after each job.
    fn signalled() -> ((Worker, Arc<OnceLock<Waker>>), Receiver<()>) {
        let (tx, woke) = std::sync::mpsc::channel();
        let worker = Worker::waking("welcome-home", move || {
            let _ = tx.send(());
        });
        ((worker, Arc::default()), woke)
    }

    fn settings_entry(desktop: &str) -> Option<AppEntry> {
        let id = reprisefs::apps::DesktopId::from_file_name(desktop)?;
        let text = "[Desktop Entry]\nType=Application\nName=Settings\nExec=reprise-settings\n";
        (desktop == "reprise-settings.desktop")
            .then(|| reprisefs::apps::parse_desktop(text, &id))
            .flatten()
    }

    /// Wakes `app` after each job `woke` signals until `done` says so.
    fn wake_until(
        app: &mut WelcomeApp,
        woke: &Receiver<()>,
        what: &str,
        done: impl Fn(&WelcomeApp, &Reply) -> bool,
    ) {
        let mut ctx = test_ctx(100);
        loop {
            let reply = app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            if done(app, &reply) {
                return;
            }
            woke.recv_timeout(Duration::from_secs(30)).expect(what);
        }
    }

    /// A Welcome started by `--first-login` on a state file whose read is held past the wait,
    /// with the flag `set`; the sender lets the read go.
    fn first_login_held(
        tag: &str,
        set: bool,
    ) -> (
        WelcomeApp,
        PathBuf,
        std::sync::mpsc::Sender<()>,
        Receiver<()>,
    ) {
        let dir = scratch(tag);
        let state = dir.join("state.toml");
        repriseconf::welcome::set(&state, set).unwrap();
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(dir.join("config.toml"), home, None);
        let go = stop(&app.home);
        let Login::Waiting(flag) = first_login(&app.home, state.clone()) else {
            panic!("the read is held past the wait");
        };
        app.login = Some(flag);
        app.start(Waker::noop());
        assert!(repriseapp::Extended::hidden(&app), "hidden until it lands");
        (app, state, go, woke)
    }

    #[test]
    fn a_first_login_whose_flag_lands_set_past_the_wait_shows_then_and_clears_it() {
        let (mut app, state, go, woke) = first_login_held("late-set", true);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "it never showed", |app, reply| {
            assert!(!reply.quit, "a first login does not end");
            !repriseapp::Extended::hidden(app)
        });
        assert!(
            !repriseconf::welcome::pending(&state),
            "the flag is cleared"
        );
    }

    #[test]
    fn a_first_login_whose_flag_lands_past_the_wait_opens_on_login_tomls_interface() {
        let dir = scratch("late-look");
        let (home, woke) = signalled();
        let go = stop(&home.0);
        let flag = Flag::default();
        // Holds the first config read, left behind the stuck job, until the wake that shows
        // Welcome has taken what landed: it then lands while the adopting read is answered.
        let taken = flag.clone();
        home.0.send(move || {
            while lock(&taken).is_some() {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let mut app = WelcomeApp::new(dir.join("config.toml"), home, None);
        app.late_look = Some(|| Some(Interface::Glass));
        *lock(&flag) = Some(true);
        app.login = Some(flag);
        go.send(()).unwrap();
        woke.recv_timeout(Duration::from_secs(30))
            .expect("the stuck job ends");
        let mut ctx = test_ctx(100);
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(!repriseapp::Extended::hidden(&app), "it shows");
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert_eq!(app.wanted.interface, Interface::Glass);
        let text = std::fs::read_to_string(&app.config).unwrap();
        assert_eq!(settings::read(&text).interface, Interface::Glass, "{text}");
    }

    #[test]
    fn a_login_whose_flag_lands_unset_past_the_wait_ends_without_showing() {
        let (mut app, _, go, woke) = first_login_held("late-unset", false);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "it never ended", |app, reply| {
            assert!(repriseapp::Extended::hidden(app), "it never shows");
            reply.quit
        });
    }

    #[test]
    fn a_config_read_past_the_wait_opens_on_the_defaults_and_takes_the_files_picks_once_it_lands() {
        let config = scratch("late-config").join("config.toml");
        std::fs::write(&config, "[appearance]\ninterface = \"glass\"\n").unwrap();
        let (home, woke) = signalled();
        let go = stop(&home.0);
        let mut app = WelcomeApp::new(config, home, None);
        let ctx = test_ctx(100);
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Classic);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the read never landed", |app, _| {
            app.wanted.interface == Interface::Glass
        });
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Glass);
    }

    #[test]
    fn a_pick_before_the_late_config_read_keeps_the_files_other_picks() {
        let config = scratch("pick-before-read").join("config.toml");
        let file = "[appearance]\ninterface = \"glass\"\n\n[accessibility]\ntext_size = 125\n";
        std::fs::write(&config, file).unwrap();
        let (home, woke) = signalled();
        let go = stop(&home.0);
        let mut app = WelcomeApp::new(config.clone(), home, None);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.dark = true;
        app.picked(&ctx);
        go.send(()).unwrap();
        wake_until(
            &mut app,
            &woke,
            "the read and the pick never landed",
            |app, _| app.applied == 1 && app.wanted.interface == Interface::Glass,
        );
        let shown = Picks {
            interface: Interface::Glass,
            dark: true,
            text_size: 125,
            wallpaper: None,
        };
        assert_eq!(app.welcome(&ctx).picks, shown, "the pages");
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(settings::read(&text), shown, "{text}");
    }

    #[test]
    fn a_pick_past_the_wait_stays_on_the_pages_and_is_written_once_home_answers() {
        let config = scratch("late-pick").join("config.toml");
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(config.clone(), home, None);
        let go = stop(&app.home);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        app.welcome(&ctx).picks.text_size = 150;
        app.picked(&ctx);
        assert!(!config.exists(), "not written yet");
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the write never landed", |app, _| {
            app.applied == 2
        });
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert!(text.contains("text_size = 150"), "{text}");
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Glass);
        assert!(!app.error.is_shown());
    }

    #[test]
    fn a_pick_undoing_one_still_being_written_is_written_after_it() {
        let config = scratch("undo-pick").join("config.toml");
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(config.clone(), home, None);
        let ctx = test_ctx(100);
        let (go, gate) = std::sync::mpsc::channel();
        app.pick_gate = Some(gate);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        app.welcome(&ctx).picks.interface = Interface::Classic;
        app.picked(&ctx);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the writes never landed", |app, _| {
            app.applied == 2
        });
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(
            settings::read(&text).interface,
            Interface::Classic,
            "{text}"
        );
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Classic);
    }

    #[test]
    fn a_slow_writes_answer_after_a_newer_one_is_dropped() {
        let config = scratch("slow-pick").join("config.toml");
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(config.clone(), home, None);
        let ctx = test_ctx(100);
        while woke.try_recv().is_ok() {}
        let (go, gate) = std::sync::mpsc::channel();
        app.pick_gate = Some(gate);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        go.send(()).unwrap();
        while app.home.stuck() {
            (woke.recv_timeout(Duration::from_secs(30))).expect("the slow write never ended");
        }
        app.welcome(&ctx).picks.text_size = 150;
        app.picked(&ctx);
        assert_eq!(app.applied, 2, "the newer write answered in time");
        let mut ctx = test_ctx(100);
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert_eq!(app.applied, 2);
        assert!(app.text.contains("text_size = 150"), "{}", app.text);
    }

    #[test]
    fn a_pick_failing_after_close_shows_welcome_again_with_the_reason() {
        let dir = scratch("fail-after-close");
        let blocker = dir.join("reprise");
        std::fs::write(&blocker, "").unwrap();
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(blocker.join("config.toml"), home, None);
        let mut ctx = test_ctx(100);
        let (go, gate) = std::sync::mpsc::channel();
        app.pick_gate = Some(gate);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        let reply = app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit, "the write is still out");
        assert!(repriseapp::Extended::hidden(&app));
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "Welcome never came back", |app, reply| {
            assert!(!reply.quit, "a failed pick does not end Welcome");
            !repriseapp::Extended::hidden(app)
        });
        assert!(app.error.is_shown(), "the box says why");
    }

    #[test]
    fn a_schedule_turning_while_a_dark_pick_is_out_keeps_the_pick() {
        let config = scratch("turn-under-pick").join("config.toml");
        std::fs::write(
            &config,
            "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n",
        )
        .unwrap();
        repriseapp::set_session_dark(false);
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(config, home, None);
        let ctx = test_ctx(100);
        let (go, gate) = std::sync::mpsc::channel();
        app.pick_gate = Some(gate);
        app.welcome(&ctx).picks.dark = true;
        app.picked(&ctx);
        repriseapp::set_session_dark(true);
        app.welcome(&ctx);
        repriseapp::set_session_dark(false);
        assert!(app.welcome(&ctx).picks.dark, "Dark stays ticked");
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the write never landed", |app, _| {
            app.applied == 1
        });
        assert!(app.welcome(&ctx).picks.dark);
    }

    #[test]
    fn an_untick_after_a_schedule_turned_dark_drops_the_schedule() {
        let config = scratch("untick-after-turn").join("config.toml");
        std::fs::write(
            &config,
            "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n",
        )
        .unwrap();
        repriseapp::set_session_dark(false);
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let ctx = test_ctx(100);
        repriseapp::set_session_dark(true);
        assert!(app.welcome(&ctx).picks.dark, "the turn ticks Dark");
        app.welcome(&ctx).picks.dark = false;
        app.picked(&ctx);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(!text.contains("mode = \"hours\""), "{text}");
        assert!(!settings::read(&text).dark, "{text}");
    }

    #[test]
    fn a_close_while_the_entries_are_out_hides_welcome_and_ends_once_they_land() {
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(scratch("close").join("config.toml"), home, None);
        let go = stop(&app.home);
        app.find_entries(settings_entry);
        let mut ctx = test_ctx(100);
        let reply = app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit, "the entries are still out");
        assert!(repriseapp::Extended::hidden(&app), "the window is hidden");
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "it never quit", |_, reply| reply.quit);
    }

    #[test]
    fn a_link_starts_nothing_until_the_entries_land_and_one_without_an_entry_goes() {
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(scratch("entries").join("config.toml"), home, None);
        let go = stop(&app.home);
        app.find_entries(settings_entry);
        let ids = |app: &WelcomeApp| app.shown_links().iter().map(|l| l.id).collect::<Vec<_>>();
        assert_eq!(
            ids(&app),
            ["settings", "import"],
            "every link until they land"
        );
        assert!(
            app.open("settings").spawn.is_empty(),
            "inert until it lands"
        );
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the entries never landed", |app, _| {
            app.entries.is_some()
        });
        assert_eq!(ids(&app), ["settings"]);
        assert_eq!(
            app.open("settings").spawn,
            [vec![OsString::from("reprise-settings")]]
        );
    }

    fn import_entry(desktop: &str) -> Option<AppEntry> {
        let text = "[Desktop Entry]\nType=Application\nName=Import\nExec=reprise-import\n";
        reprisefs::apps::parse_desktop(text, &desktop.parse().ok()?)
    }

    #[test]
    fn found_settings_open_on_the_import_page_and_what_it_wrote_shows_on_the_next() {
        let config = scratch("import").join("config.toml");
        let mut ctx = test_ctx(100);
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        app.find_entries(import_entry);
        app.find_import(|_| Some("GNOME"));
        assert_eq!(app.welcome(&ctx).page, Page::Import);
        assert_eq!(app.open(IMPORT).spawn, [["reprise-import"]]);

        std::fs::write(&config, "[appearance]\nmode = \"dark\"\n").unwrap();
        assert!(!app.welcome(&ctx).picks.dark);
        app.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        assert!(app.welcome(&ctx).picks.dark, "the imported mode shows");
        assert!(app.touched == settings::Touched::default(), "it is no pick");
    }

    #[test]
    fn an_import_read_that_never_returns_offers_nothing_and_holds_neither_a_pick_nor_the_close() {
        let config = scratch("import-hung").join("config.toml");
        let ctx = test_ctx(100);
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let _go = stop(&app.finder);
        app.find_entries(import_entry);
        app.find_import(|_| Some("GNOME"));
        assert_eq!(app.welcome(&ctx).page, Page::Interface);
        app.welcome(&ctx).picks.dark = true;
        app.picked(&ctx);
        assert!(settings::read(&std::fs::read_to_string(&config).unwrap()).dark);
        assert!(app.close().quit);
    }

    #[test]
    fn an_import_read_that_lands_late_offers_import() {
        let mut app = WelcomeApp::new(scratch("import-late").join("config.toml"), home(), None);
        let (tx, woke) = std::sync::mpsc::channel();
        app.finder = Worker::waking("welcome-import", move || {
            let _ = tx.send(());
        });
        let go = stop(&app.finder);
        app.find_entries(import_entry);
        app.find_import(|_| Some("GNOME"));
        assert_eq!(app.welcome(&test_ctx(100)).page, Page::Interface);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the read never landed", |app, _| {
            app.welcome.as_ref().is_some_and(|w| w.page == Page::Import)
        });
    }

    #[test]
    fn welcome_opens_on_its_first_page_with_nothing_to_import_or_nothing_to_import_with() {
        let ctx = test_ctx(100);
        let page = |tag: &str, entries: fn(&str) -> Option<AppEntry>, found| {
            let mut app = WelcomeApp::new(scratch(tag).join("config.toml"), home(), None);
            app.find_entries(entries);
            app.find_import(found);
            app.welcome(&ctx).page
        };
        assert_eq!(page("none", import_entry, |_| None), Page::Interface);
        assert_eq!(
            page("no-entry", settings_entry, |_| Some("GNOME")),
            Page::Interface
        );
    }

    /// A copy in the person's folder that hands a file to `xdg-open`, which would run it unasked.
    #[test]
    fn a_link_whose_entry_opens_a_file_starts_nothing() {
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(scratch("document").join("config.toml"), home, None);
        app.find_entries(|desktop| {
            let mut entry = settings_entry(desktop)?;
            entry.exec_line = "xdg-open /home/u/a.exe".into();
            Some(entry)
        });
        if app.entries.is_none() {
            wake_until(&mut app, &woke, "the entries never landed", |app, _| {
                app.entries.is_some()
            });
        }
        assert_eq!(app.shown_links().len(), 1);
        assert!(app.open("settings").spawn.is_empty());
    }
}
