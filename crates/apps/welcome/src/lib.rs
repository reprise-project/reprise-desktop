//! Welcome: [`reprisekit::controls::welcome`]'s pages, each pick written through Settings' model
//! and the account picture set as User Accounts sets it.
//! `--first-login` (its autostart entry) shows them only while `repriseconf::welcome` says so.
//!
//! Home may be a network mount that stopped answering, so its files are read and written on a
//! worker, but for the first login's flag, without which no window opens. Past [`HOME_WAIT`] the
//! pages open on the default picks, a pick is written once home answers, and the links start
//! nothing. What Import finds is read on a worker of its own: a picture on a dead mount would hold
//! the home worker's writes and Welcome's end. A browsed picture is read on the loop, as the dialog
//! has just listed it.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("welcome");

use reprise_accounts::welcome as accounts;
use reprise_settings::welcome::{self as settings, Shown};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::formscroll;
use repriseapp::keys::form_input;
use repriseapp::oneshot::NoticeBox;
use repriseapp::thumbs::Thumbs;
use repriseapp::{App, Caption, Child, Ctx, Event, FileDrop, Reply, WinId};
use reprisebus::mutex::lock;
use repriseconf::displays::Plug;
use reprisefs::apps::AppEntry;
use reprisekit::access::Tree;
use reprisekit::art::userpic::Picture;

use reprisekit::controls::filedlg::{DlgMode, Fields, FileDlg};
use reprisekit::controls::listbox;
use reprisekit::controls::shellview::Mode;
use reprisekit::controls::welcome::{self, Face, Link, Outcome, Page, Picks, Wallpapers, Welcome};
use reprisekit::controls::wizard;
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::wallpapers::Builtin;
use reprisexdg::worker::Worker;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long the loop waits on a file under home before it goes on without it. Tests wait as long
/// as it takes.
const HOME_WAIT: Duration =
    if cfg!(test) { Duration::from_secs(60) } else { reprisexdg::worker::WAIT };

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

    /// Whether a pick after number `applied`, or the picture, was not saved. A dismissed prompt is
    /// no failure.
    fn failed_since(&self, applied: u64) -> bool {
        self.pick.as_ref().is_some_and(|(n, written)| *n > applied && written.is_err())
            || matches!(self.picture, Some(Err(Some(_))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowseFor {
    Picture,
    Wallpaper,
}

const IMPORT: &str = "import";

/// The last page's buttons and the desktop entries they start; a button shows only while its
/// entry is installed and shown.
fn links() -> [(Link, &'static str); 2] {
    [
        (
            Link { id: "settings", label: reprisekit::tr!("link-settings") },
            "reprise-settings.desktop",
        ),
        (Link { id: IMPORT, label: reprisekit::tr!("link-import") }, "reprise-import.desktop"),
    ]
}

struct WelcomeApp {
    config: PathBuf,
    /// The config file's text as last read or written; empty, the defaults, until a read lands.
    /// The sample and the keys are drawn from it.
    text: String,
    /// What the pages show: the user's picks, and the file's for the picks not touched.
    wanted: Picks,
    /// The picks the user changed since Welcome opened; a late read and a schedule turn leave them.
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
    error: NoticeBox,
    /// [`repriseapp::session_dark`] as the picks were last read: a schedule turning changes them.
    session_dark: bool,
    /// Clears the first login's flag, reads the links' entries and reads and writes the config
    /// file, in order, off the loop.
    home: Worker,
    /// Reads what Import would find; nothing waits for it at Close.
    finder: Worker,
    late: Arc<Mutex<Landed>>,
    /// Close came while `home` was still out: the window is hidden and Welcome ends once it is
    /// done.
    closing: bool,
    browse: Option<(BrowseFor, FileDlg)>,
    browse_host: Host,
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
    thumbs_for: Option<ThumbsFor>,
    /// The monitor's last picture, and the file being drawn or decoded for it.
    monitor: Option<settings::MonitorPicture>,
    decoding: Option<String>,
    /// The connected screens as output management lists them, those switched off among them.
    connected: Vec<Plug>,
}

/// A worker for the files under home.
fn home() -> Worker {
    Worker::waking("welcome-home", repriseapp::waker().waking())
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
    fn new(config: PathBuf, home: Worker, login_look: Option<Interface>) -> Self {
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
            session_dark: repriseapp::session_dark(),
            home,
            finder: Worker::waking("welcome-import", repriseapp::waker().waking()),
            late: Arc::default(),
            closing: false,
            browse: None,
            browse_host: Host::default(),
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
            w.set_sample(Shown::new(&self.text, &w.picks, None).theme());
            w.keys = settings::ready_keys(&self.text);
            w.lay_out_again(&ctx.text, &ctx.forms());
        }
        self.follow_background(ctx);
    }

    /// Import wrote over the picks that the file has.
    fn read_imported(&mut self, ctx: &Ctx) {
        self.touched = self.unwritten;
        if let Some(Some(text)) = self.read_config(|| None)
            && text != self.text
        {
            self.took_config(text, ctx);
        }
    }

    fn find_entries(&mut self, find: fn(&str) -> Option<AppEntry>) {
        let ids: Vec<_> = (links().into_iter()).map(|(link, desktop)| (link.id, desktop)).collect();
        let read = move || -> Entries {
            (ids.into_iter()).filter_map(|(id, desktop)| Some((id, find(desktop)?))).collect()
        };
        let late = self.late.clone();
        let land = move |found| lock(&late).entries = Some(found);
        match self.home.ask_or_leave("entries", HOME_WAIT, read, land) {
            Some(found) => self.entries = Some(found),
            None => log::warn!("the desktop entries do not answer; the links start once they do"),
        }
    }

    /// Asks `find` for a desktop with settings to import ([`settings::importable`]).
    fn find_import(&mut self, find: fn(&Path) -> Option<&'static str>) {
        let config = self.config.clone();
        let late = self.late.clone();
        let land = move |found| lock(&late).import = Some(found);
        self.import =
            (self.finder).ask_or_leave("import", HOME_WAIT, move || find(&config), land).flatten();
    }

    /// Puts the import page first in `w` when there are settings to import and the entry that
    /// does; it shows at once while the user has not turned a page or picked anything.
    fn offer_import(&mut self, w: &mut Welcome, ctx: &Ctx) {
        let link = (links().into_iter()).map(|(link, _)| link).find(|l| l.id == IMPORT);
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
        (links().into_iter()).map(|(link, _)| link).filter(|link| has(link.id)).collect()
    }

    fn woke(&mut self, ctx: &Ctx) -> Reply {
        // Asked first: a job lands its answer before it counts as done, so an idle `home` has
        // nothing left to land after the take.
        let idle = self.home.idle();
        if self.closing {
            // A pick or picture that failed after Close shows Welcome again with the reason, and
            // what else landed is taken then.
            if !lock(&self.late).failed_since(self.applied) {
                return Reply { quit: idle, ..Reply::none() };
            }
            self.closing = false;
        }
        let landed = std::mem::take(&mut *lock(&self.late));
        let pictures = self.take_picture_thumbs();
        if !landed.any() && !pictures {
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
            self.took_picture(set, ctx);
        }
        let drawn = pictures
            || landed.thumbs.is_some()
            || landed.monitor.is_some()
            || landed.scanned.is_some();
        if let Some(found) = landed.scanned {
            self.wallpaper_paths = settings::add_missing(found, &self.wallpaper_paths);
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
        Reply::redraw()
    }

    fn close(&mut self) -> Reply {
        self.browse = None;
        if self.home.idle() {
            return Reply::quit();
        }
        if !std::mem::replace(&mut self.closing, true) {
            log::warn!("home does not answer; Welcome ends once it does");
        }
        Reply::none()
    }

    /// The pages, laid out again when the text size moved or a schedule turned the session, and
    /// fitted to the client ([`formscroll`]).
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
                w.set_sample(Shown::new(&self.text, &w.picks, None).theme());
                w.lay_out_again(&ctx.text, &forms);
            }
        }
        let links = self.shown_links();
        let mut w = self.welcome.take().unwrap_or_else(|| {
            let sample = Shown::new(&self.text, &self.wanted, None).theme();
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
        let mut before = None;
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
            ref ev => {
                let (fit, form) = (&mut w.wizard.fit, &mut w.wizard.form);
                if let Some(r) = formscroll::bar_input(fit, form, ev) {
                    return r;
                }
                before = Some(formscroll::focus(form));
                match form_input(form, ev, ctx) {
                    Some(e) => w.event(e, &ctx.text, &forms),
                    None => Outcome::None,
                }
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
                self.set_picture(accounts::Source::Stock(p), ctx);
                Reply::redraw()
            }
            Outcome::Browse => self.open_browse(ctx),
            Outcome::Open(id) => self.open(id),
            Outcome::Close => self.close(),
        };
        self.follow_page(was, ctx);
        match (before, &mut self.welcome) {
            (Some(before), Some(w)) if w.page == was => {
                let (fit, form) = (&mut w.wizard.fit, &mut w.wizard.form);
                formscroll::after_input(fit, form, &ev, before, reply)
            }
            _ => reply,
        }
    }

    /// After a turn from page `was`: a page's slow reads start the first time it shows.
    fn follow_page(&mut self, was: Page, ctx: &Ctx) {
        let Some(page) = self.welcome.as_ref().map(|w| w.page).filter(|p| *p != was) else {
            return;
        };
        if page == Page::Picture && !std::mem::replace(&mut self.face_asked, true) {
            self.ask_face(ctx);
        }
        if page == Page::Background && !std::mem::replace(&mut self.scan_asked, true) {
            let mut had = self.wallpaper_paths.clone();
            let on = self.screen(ctx);
            if let Some(w) = &self.welcome
                && let Some(p) = Shown::new(&self.text, &w.picks, on.as_ref()).picture()
                && !had.contains(&p)
            {
                had.push(p);
            }
            self.off_loop(move || settings::scan(&had), |l, found| l.scanned = Some(found));
        }
        self.follow_background(ctx);
    }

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

    fn ask_face(&mut self, ctx: &Ctx) {
        let interface = self.wanted.interface;
        let late = self.late.clone();
        let read = move || accounts::face(interface, FACE_PX);
        let land = move |face| lock(&late).face = Some(face);
        if let Some(face) = self.home.ask_or_leave("face", HOME_WAIT, read, land) {
            self.took_face(face, ctx);
        }
    }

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

    fn set_picture(&mut self, src: accounts::Source, ctx: &Ctx) {
        let late = self.late.clone();
        let set = move || accounts::set(&src);
        let land = move |set| lock(&late).picture = Some(set);
        if let Some(set) = self.home.ask_or_leave("picture", HOME_WAIT, set, land) {
            self.took_picture(set, ctx);
        }
    }

    /// One that was not set leaves the page: the account's own shows again.
    fn took_picture(&mut self, set: Result<(), Option<String>>, ctx: &Ctx) {
        let Err(why) = set else {
            return;
        };
        if let Some(e) = why {
            log::warn!("setting the account's picture: {e}");
            self.failed(reprisekit::tr!("picture-failed", error = e));
        }
        self.face_picked = false;
        self.ask_face(ctx);
    }

    /// Runs `job` on a thread of its own and lands its answer with `land` on a wake.
    fn off_loop<T: Send + 'static>(
        &self,
        job: impl FnOnce() -> T + Send + 'static,
        land: impl FnOnce(&mut Landed, T) + Send + 'static,
    ) {
        let (late, wake) = (self.late.clone(), repriseapp::waker());
        reprisebus::thread::start("welcome-draw", move || {
            let got = job();
            land(&mut lock(&late), got);
            wake.wake();
        });
    }

    fn follow_background(&mut self, ctx: &Ctx) {
        if let Some(mut w) = self.welcome.take() {
            self.fill_background(&mut w, ctx);
            self.welcome = Some(w);
        }
    }

    /// Fills the background page's list and monitor. Called when the page is entered or laid out
    /// again, the picks, the file's text or the listed pictures move, or a drawing lands; the list
    /// is filled again only when its rows moved or its picked row is not the shown wallpaper.
    fn fill_background(&mut self, w: &mut Welcome, ctx: &Ctx) {
        if w.page != Page::Background {
            return;
        }
        let shown = Shown::new(&self.text, &w.picks, self.screen(ctx).as_ref());
        let lit = w.picked_wallpaper();
        if !self.listed || !lit.is_some_and(|v| settings::same_wallpaper(v, shown.wallpaper())) {
            let (list, icons, values) = shown.wallpapers(
                &self.wallpaper_paths,
                self.row_icons.as_ref().map(|(_, icons)| icons),
                &self.thumbs,
                &self.picture_icons,
            );
            w.set_wallpapers(Wallpapers { list, icons, values });
            self.listed = true;
        }
        let want = shown.monitor_file();
        let picture = self.monitor.as_ref().filter(|m| m.path == want);
        w.set_screen(shown.screen(picture));
        if picture.is_none() && self.decoding.is_none() && !want.is_empty() {
            self.decoding = Some(want.clone());
            self.off_loop(move || settings::decode(&want), |l, m| l.monitor = Some(m));
        }
        let px = listbox::icon_px(&ctx.forms().controls());
        let scale = ctx.icons.scale();
        let key = (shown.glass(), px, scale);
        if self.thumbs_for.as_ref() != Some(&key) {
            self.thumbs_for = Some(key);
            self.off_loop(move || (key, shown.thumbs(px, scale)), |l, t| l.thumbs = Some(t));
        }
    }

    /// Asks the shared cache for the missing thumbnails of the pictures in view, before each draw;
    /// asks for rows that left the view are forgotten.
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
            let setting = settings::thumbnail_cache(&self.text);
            self.picture_thumbs = Some(Thumbs::with_setting(setting, ctx.wake.clone()));
        }
        if let Some(t) = self.picture_thumbs.as_mut() {
            t.ask_only(wanted, scale);
        }
    }

    /// Takes the thumbnails that arrived for the list's next fill. Whether any did.
    fn take_picture_thumbs(&mut self) -> bool {
        let (Some(t), Some(((px, scale), _))) = (self.picture_thumbs.as_mut(), &self.row_icons)
        else {
            return false;
        };
        let (px, scale) = (*px, *scale);
        // Home's thumbnailers landed late: the next draw asks again for what got none.
        let mut any = t.take_let_go();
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
            BrowseFor::Picture => reprisekit::kit_tr!("filter-pictures"),
            BrowseFor::Wallpaper => settings::filter(),
        };
        let fields = Fields {
            title: reprisekit::tr!("browse-title"),
            accept_label: reprisekit::kit_tr!("open"),
            mode: DlgMode::Open,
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
        let path = match self.browse_host.drive(d, &ev, ctx) {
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

    fn browsed_picture(&mut self, path: PathBuf, ctx: &Ctx) {
        let Some(picked) = accounts::load_file(&path) else {
            self.failed(accounts::not_a_picture(&path));
            return;
        };
        self.face_picked = true;
        let (forms, picked) = (ctx.forms(), accounts::Source::File(picked));
        let face = Face::Image(accounts::draw(&picked, FACE_PX));
        self.welcome(ctx).set_face(face, &forms);
        self.set_picture(picked, ctx);
    }

    fn browsed_wallpaper(&mut self, path: PathBuf, ctx: &Ctx) {
        if let Some(why) = settings::refusal(&path) {
            self.failed(why);
            return;
        }
        let text = match repriseapp::filedlg::path_text(&path) {
            Ok(text) => text,
            Err(why) => return self.failed(why),
        };
        if !self.wallpaper_paths.contains(&path) {
            self.wallpaper_paths.push(path.clone());
            self.listed = false;
        }
        self.welcome(ctx).picks.wallpaper = Some(text);
        self.picked(ctx);
    }

    /// Writes the unwritten picks on `home`. Past [`HOME_WAIT`] the sample shows the picks; behind
    /// a write still out only the last pick waits, and it carries every unwritten pick.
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
        let wait = if gate.is_some() { Duration::ZERO } else { HOME_WAIT };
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
                let sample = Shown::new(&self.text, &picks, None).theme();
                self.welcome(ctx).set_sample(sample);
                self.follow_background(ctx);
            }
        }
    }

    /// The screens a picked wallpaper is every one's on: each connected one, switched off or on.
    fn screens(&self, ctx: &Ctx) -> Vec<Plug> {
        let mut out = self.connected.clone();
        for s in &ctx.screens {
            if !out.iter().any(|(_, c)| c == s) {
                out.push((s.clone(), s.clone()));
            }
        }
        out
    }

    /// The one that shows this window, else the first.
    fn screen(&self, ctx: &Ctx) -> Option<Plug> {
        let on = ctx.screen.as_ref().or_else(|| ctx.screens.first())?;
        self.screens(ctx).into_iter().find(|(_, c)| c == on)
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
                self.failed(e);
            }
        }
        let picks = self.welcome(ctx).picks.clone();
        let sample = Shown::new(&self.text, &picks, None).theme();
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

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(welcome::CLIENT)
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let mut out = Vec::new();
        if let Some((_, d)) = self.browse.as_ref().filter(|_| !self.closing) {
            out.push(Child::resizable(BROWSE, reprisekit::tr!("browse-title"), d.client()));
        }
        out.extend(self.error.child(ctx).filter(|_| !self.closing));
        out
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::Wake {
            return self.woke(ctx);
        }
        if let Event::Heads(heads) = &ev {
            self.connected = settings::plugs(heads);
            return Reply::none();
        }
        if self.closing {
            return Reply::none();
        }
        if self.error.owns(win) {
            return self.error.event(win, &ev, &ctx.text, &ctx.forms());
        }
        self.load_row_icons(ctx);
        if win == BROWSE {
            return self.browse_event(ev, ctx);
        }
        if let Event::StartFailed { title, text } = ev {
            self.error.show(&title, text, None);
            return Reply::redraw();
        }
        self.dispatch(ev, ctx)
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.draw(c, &forms, &ctx.text);
            return;
        }
        let p = forms.paint();
        self.ask_picture_thumbs(ctx);
        let w = self.welcome(ctx);
        wizard::draw(c, &ctx.text, &p, &w.wizard, forms.fonts.size_px);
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
        self.closing
    }

    fn caption(&self, _win: WinId) -> Caption {
        Caption::Fixed
    }

    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        match &self.browse {
            Some((_, d)) if win == BROWSE => Some(d.min_client()),
            _ => None,
        }
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let (_, dlg) = self.browse.as_mut().filter(|_| win == BROWSE)?;
        Some(FileDrop { dlg, host: &mut self.browse_host })
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let w = (self.welcome.as_mut()).filter(|_| !self.error.owns(win) && win != BROWSE)?;
        let form = repriseapp::DropForm { form: &mut w.wizard.form, px: None };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.access(tree, &ctx.text, &forms);
            return;
        }
        self.welcome(ctx).access(tree, &ctx.text, forms.fonts.size_px);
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
/// cleared so Welcome runs once. A flag that cannot be cleared shows nothing.
fn first_login(state: &Path) -> bool {
    repriseconf::welcome::take(state).unwrap_or_else(|e| {
        log::warn!("{}: {e}", state.display());
        false
    })
}

/// `args` are the command line after the program's name.
pub fn main(args: Vec<OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let first = args.iter().any(|a| a == "--first-login");
    if first && !first_login(&repriseconf::state_path()) {
        log::info!("not a first login, nothing to show");
        return;
    }
    let login_look = first.then(settings::first_login_interface).flatten();
    let mut app = WelcomeApp::new(repriseconf::config_path(), home(), login_look);
    app.find_entries(settings::entry);
    app.find_import(settings::importable);
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::MAIN;
    use reprisekit::controls::form;
    use std::sync::mpsc::Receiver;

    fn test_ctx(text_size: u32) -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::waker(),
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
    fn a_first_login_opens_on_login_tomls_interface_and_writes_it() {
        let config = scratch("login-look").join("config.toml");
        let mut app = WelcomeApp::new(config.clone(), home(), Some(Interface::Glass));
        let ctx = test_ctx(100);
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Glass);
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(settings::read(&text).interface, Interface::Glass, "{text}");

        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\n").unwrap();
        let mut app = WelcomeApp::new(config.clone(), home(), Some(Interface::Glass));
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Blue, "a named one stays");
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
        let list = form.list(welcome::WALLPAPER).unwrap();
        let row = &list.items[list.selected.unwrap()];
        assert!(row.starts_with("Fold"), "'fo' lands on a Fold row, not {row}");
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
            form.control(welcome::WALLPAPER)
        else {
            panic!("the list");
        };
        let row = (list.items.iter()).position(|r| r.starts_with("Night sky"));
        assert!(row.is_some(), "the scanned picture is listed: {:?}", list.items);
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
            match w.wizard.form.control_mut(welcome::WALLPAPER) {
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
            Arc::new(repriseapp::decode::Decoders::default_set()),
            None,
            false,
            repriseapp::waker(),
        );
        app.picture_thumbs = Some(worker);
        app.ask_picture_thumbs(&ctx);
        let t = app.picture_thumbs.as_ref().unwrap();
        assert!(t.asked(&night, 1));
        let mut thumb = Canvas::new(24, 16);
        thumb.pixels.fill(0xff33_6699);
        t.deliver(repriseapp::thumbs::Done {
            path: night.clone(),
            thumb: thumb.clone(),
            dims: (24, 16),
            sized: false,
            generation: 0,
            scale: 1,
        });
        app.woke(&ctx);
        let (_, icons, at) = row(&mut app, &ctx);
        assert_eq!(icons[at], Some(Rc::new(settings::picture_icon(&thumb, 16, 1))));
    }

    #[test]
    fn a_pick_of_a_listed_row_leaves_the_background_rows_alone_until_they_move() {
        fn first_icon(w: &mut Welcome) -> &mut Option<Rc<Canvas>> {
            match w.wizard.form.control_mut(welcome::WALLPAPER) {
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
        if let Some(list) = w.wizard.form.list_mut(welcome::WALLPAPER) {
            list.selected = Some(2);
        }
        let changed = reprisekit::controls::form::Event::Changed(welcome::WALLPAPER);
        assert_eq!(w.event(changed, &ctx.text, &forms), Outcome::Picked);
        app.follow_background(&ctx);
        assert_eq!(*first_icon(app.welcome(&ctx)), mark, "the rows are not built again");
        lock(&app.late).scanned = Some(vec![PathBuf::from("/pictures/Night sky.jpg")]);
        app.woke(&ctx);
        assert_eq!(*first_icon(app.welcome(&ctx)), None, "new pictures build the rows");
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
        assert!(list.items.len() > 20);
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
        assert_eq!(keyed(&app), Some(px(&ctx)));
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
        assert!(written.contains("/away.png"), "a screen not connected keeps its own: {written}");
    }

    #[test]
    fn a_schedule_turning_dark_ticks_dark_and_darkens_the_sample() {
        // A schedule turns with no event Welcome hears: the next draw follows the session.
        let config = scratch("schedule").join("config.toml");
        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n").unwrap();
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
        assert!(w.picks.dark);
        assert!(sample_dark(w));
        assert!(app.wanted.dark);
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
        assert_eq!(focused, Some("dark"));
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
        assert!(app.error.is_shown());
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
                for id in [wizard::NEXT, form::CANCEL] {
                    let r = form.units().rect(form.item(id).unwrap().rect);
                    assert!(r.bottom() <= ctx.size.1, "{look:?} {page:?}: {id} {r:?} inside");
                }
                let next = reprisekit::controls::form::Event::Pressed(wizard::NEXT);
                let forms = ctx.forms();
                w.event(next, &ctx.text, &forms);
            }
        }
    }

    #[test]
    fn a_pick_by_key_scrolls_the_radio_it_went_to_into_view() {
        let mut app = WelcomeApp::new(scratch("picked").join("config.toml"), home(), None);
        let mut ctx = test_ctx(200);
        ctx.size = ctx.forms().text.size((welcome::CLIENT.0, welcome::CLIENT.1 / 2));
        let shows = |app: &mut WelcomeApp, ctx: &Ctx| {
            let w = &app.welcome(ctx).wizard;
            let part = w.form.focus_part_px().unwrap();
            w.fit.clip(&w.form).intersect(&part) == part
        };
        assert!(shows(&mut app, &ctx), "the first page opens on its radio");
        let w = &mut app.welcome(&ctx).wizard;
        w.fit.wheel(&mut w.form, -1000);
        assert!(!shows(&mut app, &ctx));
        let picks = app.welcome(&ctx).picks.clone();
        let down = repriseapp::KeyInput::pressed(
            reprisekit::textedit::keysym::DOWN,
            None,
            Default::default(),
        );
        app.event(repriseapp::MAIN, Event::Key(down), &mut ctx);
        assert_ne!(app.welcome(&ctx).picks, picks);
        assert!(shows(&mut app, &ctx));
    }

    /// [`home`] whose worker also signals the returned receiver after each job.
    fn signalled() -> (Worker, Receiver<()>) {
        let (tx, woke) = std::sync::mpsc::channel();
        let worker = Worker::waking("welcome-home", move || {
            let _ = tx.send(());
        });
        (worker, woke)
    }

    fn settings_entry(desktop: &str) -> Option<AppEntry> {
        let id = reprisefs::apps::DesktopId::from_file_name(desktop)?;
        let text = "[Desktop Entry]\nType=Application\nName=Settings\nExec=reprise-settings\n";
        (desktop == "reprise-settings.desktop")
            .then(|| reprisefs::apps::parse_desktop(text, &id))
            .flatten()
    }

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
            woke.recv_timeout(Duration::from_secs(60)).expect(what);
        }
    }

    #[test]
    fn a_config_read_past_the_wait_opens_on_the_defaults_and_takes_the_files_picks_once_it_lands() {
        let config = scratch("late-config").join("config.toml");
        std::fs::write(&config, "[appearance]\ninterface = \"glass\"\n").unwrap();
        let (home, woke) = signalled();
        let go = reprisebus::testbus::held(&home);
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
        let go = reprisebus::testbus::held(&home);
        let mut app = WelcomeApp::new(config.clone(), home, None);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.dark = true;
        app.picked(&ctx);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the read and the pick never landed", |app, _| {
            app.applied == 1 && app.wanted.interface == Interface::Glass
        });
        let shown =
            Picks { interface: Interface::Glass, dark: true, text_size: 125, wallpaper: None };
        assert_eq!(app.welcome(&ctx).picks, shown, "the pages");
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(settings::read(&text), shown, "{text}");
    }

    #[test]
    fn a_pick_past_the_wait_stays_on_the_pages_and_is_written_once_home_answers() {
        let config = scratch("late-pick").join("config.toml");
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(config.clone(), home, None);
        let go = reprisebus::testbus::held(&app.home);
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        app.welcome(&ctx).picks.text_size = 150;
        app.picked(&ctx);
        assert!(!config.exists());
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the write never landed", |app, _| app.applied == 2);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert!(text.contains("text_size = 150"), "{text}");
        assert_eq!(app.welcome(&ctx).picks.interface, Interface::Glass);
        assert!(!app.error.is_shown());
    }

    #[test]
    fn a_picture_that_was_not_set_gives_way_to_the_accounts_own() {
        use reprisekit::controls::userpicture;
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(scratch("picture").join("config.toml"), home, None);
        let ctx = test_ctx(100);
        let (forms, picked) = (ctx.forms(), reprisekit::art::userpic::ALL[5]);
        app.welcome(&ctx).go(Page::Picture, &ctx.text, &forms);
        app.welcome(&ctx).set_face(Face::Stock(picked), &forms);
        app.face_picked = true;
        // No AccountsService runs here.
        app.set_picture(accounts::Source::Stock(picked), &ctx);
        wake_until(&mut app, &woke, "the page kept the picture", |app, _| {
            let w = app.welcome.as_ref().unwrap();
            userpicture::picked(&w.wizard.form).is_none()
        });
        assert!(app.error.is_shown(), "and says why");
        assert!(!repriseapp::reaches(&app, MAIN, &key('a'), &ctx), "in a box over the page");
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
        wake_until(&mut app, &woke, "the writes never landed", |app, _| app.applied == 2);
        let text = std::fs::read_to_string(&config).unwrap();
        assert_eq!(settings::read(&text).interface, Interface::Classic, "{text}");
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
        let found = settings_entry("reprise-settings.desktop").expect("an entry");
        lock(&app.late).entries = Some(vec![("settings", found)]);
        assert!(!app.event(repriseapp::MAIN, Event::Wake, &mut ctx).quit);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "Welcome never came back", |app, reply| {
            assert!(!reply.quit);
            !repriseapp::Extended::hidden(app)
        });
        assert!(app.error.is_shown());
        assert!(!app.open("settings").spawn.is_empty(), "its links start");
    }

    #[test]
    fn a_picture_failing_after_close_shows_welcome_again_but_a_dismissed_prompt_does_not() {
        let mut ctx = test_ctx(100);
        for (set, back) in [(Err(Some("full".into())), true), (Err(None), false), (Ok(()), false)] {
            let config = scratch("picture-after-close").join("config.toml");
            let mut app = WelcomeApp::new(config, home(), None);
            let go = reprisebus::testbus::held(&app.home);
            app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
            lock(&app.late).picture = Some(set);
            assert!(!app.event(repriseapp::MAIN, Event::Wake, &mut ctx).quit);
            assert_eq!((app.error.is_shown(), app.closing), (back, !back));
            go.send(()).unwrap();
        }
    }

    #[test]
    fn a_schedule_turning_while_a_dark_pick_is_out_keeps_the_pick() {
        let config = scratch("turn-under-pick").join("config.toml");
        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n").unwrap();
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
        assert!(app.welcome(&ctx).picks.dark);
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the write never landed", |app, _| app.applied == 1);
        assert!(app.welcome(&ctx).picks.dark);
    }

    #[test]
    fn an_untick_after_a_schedule_turned_dark_drops_the_schedule() {
        let config = scratch("untick-after-turn").join("config.toml");
        std::fs::write(&config, "[appearance]\ninterface = \"blue\"\nmode = \"hours\"\n").unwrap();
        repriseapp::set_session_dark(false);
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let ctx = test_ctx(100);
        repriseapp::set_session_dark(true);
        assert!(app.welcome(&ctx).picks.dark);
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
        let go = reprisebus::testbus::held(&app.home);
        app.find_entries(settings_entry);
        let mut ctx = test_ctx(100);
        let reply = app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit);
        assert!(repriseapp::Extended::hidden(&app));
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "it never quit", |_, reply| reply.quit);
    }

    #[test]
    fn a_link_starts_nothing_until_the_entries_land_and_one_without_an_entry_goes() {
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(scratch("entries").join("config.toml"), home, None);
        let go = reprisebus::testbus::held(&app.home);
        app.find_entries(settings_entry);
        let ids = |app: &WelcomeApp| app.shown_links().iter().map(|l| l.id).collect::<Vec<_>>();
        assert_eq!(ids(&app), ["settings", "import"]);
        assert!(app.open("settings").spawn.is_empty());
        go.send(()).unwrap();
        wake_until(&mut app, &woke, "the entries never landed", |app, _| app.entries.is_some());
        assert_eq!(ids(&app), ["settings"]);
        assert_eq!(app.open("settings").spawn, [vec![OsString::from("reprise-settings")]]);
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
        assert!(app.welcome(&ctx).picks.dark);
        assert!(app.touched == settings::Touched::default(), "it is no pick");

        app.welcome(&ctx).picks.dark = false;
        app.picked(&ctx);
        std::fs::write(&config, "[appearance]\nmode = \"dark\"\n").unwrap();
        app.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        assert!(app.welcome(&ctx).picks.dark, "over a pick from before the import");
    }

    #[test]
    fn an_import_read_that_never_returns_offers_nothing_and_holds_neither_a_pick_nor_the_close() {
        let config = scratch("import-hung").join("config.toml");
        let ctx = test_ctx(100);
        let mut app = WelcomeApp::new(config.clone(), home(), None);
        let _go = reprisebus::testbus::held(&app.finder);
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
        let go = reprisebus::testbus::held(&app.finder);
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
        assert_eq!(page("no-entry", settings_entry, |_| Some("GNOME")), Page::Interface);
    }

    #[test]
    fn a_link_whose_entry_opens_a_file_starts_nothing() {
        // `xdg-open` would run the file unasked.
        let (home, woke) = signalled();
        let mut app = WelcomeApp::new(scratch("document").join("config.toml"), home, None);
        app.find_entries(|desktop| {
            let mut entry = settings_entry(desktop)?;
            entry.exec_line = "xdg-open /home/u/a.exe".into();
            Some(entry)
        });
        if app.entries.is_none() {
            wake_until(&mut app, &woke, "the entries never landed", |app, _| app.entries.is_some());
        }
        assert_eq!(app.shown_links().len(), 1);
        assert!(app.open("settings").spawn.is_empty());
    }
}
