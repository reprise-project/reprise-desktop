//! Image Viewer: the pictures of a folder one at a time, fitted or zoomed, turned, full screen or
//! as a slideshow, sent to the Recycle Bin or set as the desktop background.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("imageviewer");

mod cmdbar;
mod crop;
mod dialogs;
mod folder;
mod input;
mod load;
mod menu;
mod print;
mod resize;
mod save;
mod slides;
mod strip;
mod toolbar;
mod walk;
mod window;

use folder::{Folder, Step};
use load::{Job, Msg, Picture, RenderKey, Timer};
use menu::menus;
use repriseapp::about::AboutBox;
use repriseapp::asks::Asks;
use repriseapp::ctxmenu::Popup;
use repriseapp::filedlg::Host;
use repriseapp::keys::AltArm;
use repriseapp::oneshot::{MsgBox, NoticeBox};
use repriseapp::print::Printing;
use repriseapp::recent::{MenuFiles, Recent};
use repriseapp::{
    App, Child, Ctx, DropForm, Event, Extended, FileDrop, HeldKey, MAIN, Poster, Reply, WinId,
};
use repriseconf::wallpaper::{Screens, Seen, center_background, enlarges, set_background};
use reprisekit::access::Tree;
use reprisekit::controls::cropframe::Aspect;
use reprisekit::controls::filedlg::{CLIENT, FileDlg};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::imageview::ImageView;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::menubar::Bar;
use reprisekit::controls::shellview::Field;
use reprisekit::look::Paint;
use reprisekit::pointer::{DoubleClick, RowCarry};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DELETE: WinId = WinId::named("delete");

const OPEN: WinId = WinId::named("open");

/// At Medium pace, counted from when the picture opened.
const SLIDE: Duration = Duration::from_secs(3);

/// How long a slideshow holds on a picture it cannot show, at most its pace.
const SLIDE_FAILED: Duration = Duration::from_secs(1);

/// How long the picture before stays in the box while the next one opens; past it the box says that
/// it is opening.
const LINGER: Duration = Duration::from_millis(500);

/// How soon a frame is asked for again that was not decoded when it came due.
const LATE_FRAME: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Blank {
    Nothing,
    /// `refused`: a key asked for the picture before it opened.
    Loading {
        /// It has taken [`LINGER`], and the box says so.
        slow: bool,
        refused: bool,
    },
    Failed(String),
}

/// The picture before, in the box until the next one opens or [`LINGER`] passes.
struct Lingering {
    path: PathBuf,
    source: load::Source,
    canvas: Arc<Canvas>,
    /// `canvas` is the worker's copy at this size; `None` for the picture's own frame.
    scaled: Option<(i32, i32)>,
    title: Option<String>,
    until: Instant,
}

struct Viewer {
    folder: Folder,
    /// The order the folder goes in: the launch's, until another picture is opened.
    order: folder::Order,
    /// The pictures are the ones handed over at the launch ([`FOUND`]), and the shown picture's
    /// folder is not listed.
    found: bool,
    /// The compressed folder's pictures, when the viewer was opened on a copy out of one.
    walk: Option<walk::Walk>,
    picture: Option<Picture>,
    lingering: Option<Lingering>,
    /// The last draw had the picture at 100% or more, where no scaled copy is made.
    whole: bool,
    blank: Blank,
    /// None for a compressed folder's picture.
    watch: Option<reprisefs::folderwatch::Watch>,
    /// The folder did not list last time. One that was gone has no watch.
    unlisted: bool,
    /// The shown picture's file may have changed since it was read.
    stale: bool,
    /// The shown picture's file as it was when it was last read, also when it was no picture then.
    read: Option<load::Stamp>,
    /// Counts opens, so a decode that lands after the next open is dropped.
    generation: load::Generation,
    view: ImageView,
    /// Counts on past [`Picture::frames`] while [`Picture::ahead`] gives them.
    frame: usize,
    frame_due: Option<Instant>,
    /// Nothing of the window shows, so the frames stand still.
    suspended: bool,
    slide_due: Option<Instant>,
    /// When an open under way counts as slow.
    slow_due: Option<Instant>,
    slides: slides::Slides,
    /// A test's stopped clock; `None` reads the system's.
    clock: Option<Instant>,
    /// Launched with `--slideshow`: the slideshow starts once the main window is on an output, as
    /// full screen asked for before that leaves the window at its first width.
    slideshow_at_start: bool,
    /// The scaled copy the worker made, and the one asked for.
    rendered: Option<(RenderKey, Canvas)>,
    asked: Option<RenderKey>,
    /// The worker and its answers; without them (in tests) jobs run on the spot.
    jobs: Option<Sender<Job>>,
    msgs: Option<Receiver<Msg>>,
    timer: Option<Timer>,
    bar: Bar,
    tools: toolbar::Tools,
    commands: repriseapp::cmdbar::Bar,
    /// The part of the window with the keyboard, and the strip button it is on there.
    pane: strip::Pane,
    strip_focus: Option<reprisekit::controls::picturebar::Button>,
    /// The icons' scale and size ([`reprisekit::controls::toolbar::big_icon`]), so a new one
    /// fetches them again.
    icons_at: (i32, i32),
    /// The picture's context menu, each row the menu bar row it stands for.
    context: Option<Popup<(usize, usize)>>,
    printing: Printing,
    /// Page Setup laid the sheet the other way than the picture shown.
    sheet_picked: bool,
    /// Full screen as asked of the compositor.
    full: bool,
    /// Device px per logical px of the main window's last draw.
    scale: i32,
    /// The output's fractional scale the picture lays out at and shows in the window's layer.
    fraction: Option<f64>,
    /// The window's layer the last draw laid out: the box and a logical px around it, so the
    /// window's resampled edge pixels blend with the box's ground.
    layer_at: Option<Rect>,
    /// Wheel rows not yet a whole notch.
    wheel_rows: RowCarry,
    alt_arm: AltArm,
    clicks: DoubleClick<()>,
    /// The delete prompt, with the file it asks about, whether Yes erases it and [`Msg::Fate`]'s
    /// `seen`.
    delete: Asks<(PathBuf, bool, load::Source)>,
    held_key: HeldKey,
    /// The files of a Delete that waits for the worker.
    deleting: Vec<PathBuf>,
    error: NoticeBox,
    open: Option<FileDlg>,
    saveas: Option<save::SaveAs>,
    resize: Option<resize::Dialog>,
    crop: Option<crop::Crop>,
    crop_shape: Aspect,
    /// Save As's last JPEG quality.
    quality: u8,
    questions: Asks<save::Question>,
    /// The windows take no input while a write runs.
    saving: Option<save::Saving>,
    /// Where the viewer goes once the write or Save As ends well: set by Yes on leaving a turn, or
    /// by a close pressed meanwhile.
    then: Option<save::Leave>,
    encoder: reprisefs::pngturn::Encoder,
    /// What the status bar says in place of the picture's name until the next picture opens.
    note: Option<String>,
    /// None under test.
    host: Host,
    /// The config file Set as Desktop Background writes.
    config: PathBuf,
    about: AboutBox,
    /// Takes each picture opened once it loads, not the ones stepped to beside it.
    recent: Recent,
    menu_files: MenuFiles,
    /// The picture opened, until its decode lands.
    opening: Option<PathBuf>,
    /// An error box about a save is up.
    save_unread: bool,
    /// [`Viewer::holds_log_off`], read on the bus's thread.
    unsaved: Arc<Mutex<Option<String>>>,
    grow: Grow,
    /// The client size the viewer picks: [`window::OPENING`], or the one it grew the window to.
    pick: (i32, i32),
}

/// The window grows once, to show the picture it launched on at 100% where the screen has room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grow {
    /// Until the first picture's decode lands.
    Waiting,
    Due,
    Done,
}

impl Viewer {
    fn new(path: Option<PathBuf>) -> Viewer {
        let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
        let grow = match path {
            Some(_) => Grow::Waiting,
            None => Grow::Done,
        };
        let mut v = Viewer {
            walk: path.as_deref().and_then(walk::Walk::of),
            folder: path.map(Folder::of).unwrap_or_default(),
            order: folder::BY_NAME,
            found: false,
            picture: None,
            lingering: None,
            whole: false,
            blank: Blank::Nothing,
            watch: None,
            unlisted: false,
            stale: false,
            read: None,
            generation: load::Generation::default(),
            view: ImageView::new((0, 0)),
            frame: 0,
            frame_due: None,
            suspended: false,
            slide_due: None,
            slow_due: None,
            slides: slides::Slides::default(),
            clock: None,
            slideshow_at_start: false,
            rendered: None,
            asked: None,
            jobs: None,
            msgs: None,
            timer: None,
            bar: Bar::new(menus()),
            tools: toolbar::Tools::new(),
            commands: cmdbar::new_bar(),
            pane: strip::Pane::Picture,
            strip_focus: None,
            icons_at: (0, 0),
            context: None,
            printing: print::printing(),
            sheet_picked: false,
            full: false,
            scale: 1,
            fraction: None,
            layer_at: None,
            wheel_rows: RowCarry::default(),
            alt_arm: AltArm::default(),
            clicks: DoubleClick::default(),
            delete: Asks::new(DELETE),
            held_key: HeldKey::default(),
            deleting: Vec::new(),
            error: NoticeBox::default(),
            open: None,
            saveas: None,
            resize: None,
            crop: None,
            crop_shape: Aspect::Free,
            quality: repriseapp::saveas::DEFAULT_QUALITY,
            questions: Asks::new(save::QUESTION),
            saving: None,
            then: None,
            encoder: save::encode,
            note: None,
            host: Host::default(),
            config: repriseconf::config_path(),
            about: AboutBox::default(),
            recent: Recent::at(DESKTOP, None),
            menu_files: MenuFiles::new(menu::row::RECENT),
            opening: None,
            save_unread: false,
            unsaved: Arc::default(),
            grow,
            pick: window::OPENING,
        };
        v.sync_menus();
        v
    }

    fn send(&mut self, job: Job) {
        match &self.jobs {
            Some(tx) => {
                let _ = tx.send(job);
            }
            None => {
                let msg = load::run(job, &self.generation);
                self.handle(msg);
            }
        }
    }

    /// The frame of a picture under 100% does not linger: it can be far larger than the box, and
    /// the next picture's decode runs beside it.
    fn linger(&mut self, p: Picture) {
        let copy = self.rendered.take();
        let (canvas, scaled) = match (self.whole, copy) {
            (true, _) => (self.frame_of(&p).clone(), None),
            (false, Some((key, copy))) => (Arc::new(copy), Some(key.size)),
            (false, None) => return,
        };
        self.lingering = Some(Lingering {
            source: p.source(),
            path: p.path,
            canvas,
            scaled,
            title: p.title,
            until: self.now() + LINGER,
        });
    }

    fn load_current(&mut self) {
        self.generation.next();
        if let Some(p) = self.picture.take() {
            self.linger(p);
        }
        self.crop = None;
        self.stale = false;
        self.read = None;
        self.note = None;
        self.rendered = None;
        self.asked = None;
        self.frame_due = None;
        self.slow_due = None;
        if let Some(w) = &mut self.walk {
            w.leave(&mut self.folder.pictures, self.folder.at);
        }
        let Some(path) = self.folder.current().map(Path::to_path_buf) else {
            self.blank = Blank::Nothing;
            self.lingering = None;
            self.arm();
            return;
        };
        self.blank = Blank::Loading { refused: false, slow: false };
        self.slow_due = Some(self.now() + LINGER);
        self.arm();
        let generation = self.generation.get();
        match self.walk.as_ref().and_then(|w| Some((w.zip.clone(), w.entry(&path)?.clone()))) {
            Some((zip, entry)) => self.send(Job::OpenEntry { generation, zip, entry }),
            None => self.send(Job::Open { generation, path }),
        }
        if self.found {
            self.watch_folder();
        }
    }

    fn step_through(&mut self, pictures: Vec<PathBuf>) {
        let at = (pictures.iter()).position(|p| Some(p.as_path()) == self.folder.current());
        if let Some(at) = at {
            self.folder = Folder { pictures, at, ..Folder::default() };
            self.found = true;
        }
    }

    fn in_folder(&self) -> bool {
        self.walk.is_none() && !self.found
    }

    fn watch_folder(&mut self) {
        if let Some(dir) = self.folder.current().and_then(Path::parent)
            && let Some(w) = &mut self.watch
        {
            let add = w.watch(dir);
            std::thread::spawn(move || add.run());
        }
    }

    fn list_folder(&mut self) {
        if let Some(w) = &self.walk {
            let (zip, inner_dir) = (w.zip.clone(), w.inner_dir.clone());
            self.send(Job::ListArchive { zip, inner_dir });
            return;
        }
        if let Some(dir) = self.folder.current().and_then(Path::parent) {
            let dir = dir.to_path_buf();
            self.watch_folder();
            if !self.found {
                self.send(Job::List(dir, self.order));
            }
        }
    }

    /// An order that reads every picture would read them all again at each change.
    fn relist(&mut self) {
        if self.in_folder()
            && !folder::reads_pictures(self.order.0)
            && let Some(dir) = self.folder.current().and_then(Path::parent)
        {
            self.send(Job::List(dir.to_path_buf(), self.order));
        }
    }

    /// Waits out a write under way and a turn that is on screen only.
    fn reread(&mut self) {
        if !self.stale
            || self.walk.is_some()
            || self.blank_loading()
            || self.saving.is_some()
            || self.turn_unsaved()
        {
            return;
        }
        self.stale = false;
        if let Some(path) = self.folder.current().map(Path::to_path_buf) {
            self.send(Job::Reread { generation: self.generation.get(), path, was: self.read });
        }
    }

    fn blank_loading(&self) -> bool {
        self.picture.is_none() && matches!(self.blank, Blank::Loading { .. })
    }

    /// The current picture's file, once that picture or why it cannot be shown is in the box, and
    /// what was read of it for that.
    fn on_screen(&self) -> Option<(&Path, load::Source)> {
        let path = self.folder.current()?;
        let failed = load::Source { stamp: self.read, fingerprint: None };
        let (of, source) = match (&self.picture, &self.lingering) {
            (Some(p), _) => (p.path.as_path(), p.source()),
            (None, Some(before)) => (before.path.as_path(), before.source),
            (None, None) if self.blank_loading() => return None,
            (None, None) => (path, failed),
        };
        (of == path).then_some((path, source))
    }

    /// The status bar and the empty box say that the picture is not open yet, until it is.
    fn too_early(&mut self) -> Reply {
        match &mut self.blank {
            Blank::Loading { refused, .. } if self.picture.is_none() => {
                *refused = true;
                Reply::redraw()
            }
            _ => Reply::none(),
        }
    }

    /// Keeps the zoom.
    pub(crate) fn reshow(&mut self, p: Picture) {
        self.generation.next();
        self.rendered = None;
        self.asked = None;
        self.crop = None;
        self.note = None;
        let zoom = self.view.zoom;
        self.view.reset(p.size());
        self.view.zoom = zoom;
        self.frame = 0;
        self.frame_due = p.animated().then(|| self.now() + delay(p.frames[0].1));
        self.picture = Some(p);
        self.arm();
    }

    fn show(&mut self, path: PathBuf) {
        self.opening = Some(path.clone());
        self.walk = walk::Walk::of(&path);
        self.found = false;
        self.folder = Folder::of(path);
        self.order = folder::BY_NAME;
        self.load_current();
        self.list_folder();
    }

    /// Among the pictures being stepped through, Next and Previous keep their order.
    fn show_saved(&mut self, path: PathBuf) {
        if self.in_folder() {
            self.folder.add(&path);
        }
        let at = self.folder.pictures.iter().position(|p| *p == path);
        match at.filter(|_| self.walk.is_none()) {
            Some(at) => {
                self.folder.go(at);
                self.opening = Some(path);
                self.load_current();
                self.list_folder();
            }
            None => self.show(path),
        }
    }

    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Opened { generation, picture, copied } => {
                if generation != self.generation.get() {
                    return false;
                }
                self.lingering = None;
                self.slow_due = None;
                if let (Some(w), Some(copied)) = (&mut self.walk, copied) {
                    w.shown(&mut self.folder.pictures, self.folder.at, copied);
                }
                let opened = self.opening.take();
                if self.grow == Grow::Waiting {
                    self.grow = match picture {
                        Ok(_) => Grow::Due,
                        Err(_) => Grow::Done,
                    };
                }
                match picture {
                    Ok(p) => {
                        if let Some(path) = opened
                            && self.folder.current() == Some(path.as_path())
                        {
                            self.recent.record(&path);
                        }
                        self.read = p.stamp;
                        self.view.reset(p.size());
                        self.frame = 0;
                        self.frame_due = p.animated().then(|| self.now() + delay(p.frames[0].1));
                        self.picture = Some(p);
                    }
                    Err(e) => {
                        self.read = e.stamp;
                        self.blank = Blank::Failed(e.why);
                    }
                }
                if self.slide_due.is_some() {
                    let every = self.slides.kept.pace.every();
                    let hold = match self.picture {
                        Some(_) => every,
                        None => every.min(SLIDE_FAILED),
                    };
                    self.slide_due = Some(self.now() + hold);
                }
                self.arm();
            }
            Msg::Reread { generation, picture } => {
                if generation != self.generation.get() {
                    return false;
                }
                if self.turn_unsaved() || self.saving.is_some() {
                    self.stale = true;
                    return false;
                }
                self.read = picture.stamp;
                match &mut self.picture {
                    // A Title is kept beside the bytes.
                    Some(p) if p.fingerprint == picture.fingerprint => {
                        let changed = p.title != picture.title;
                        p.stamp = picture.stamp;
                        p.title = picture.title;
                        return changed;
                    }
                    _ => self.reshow(picture),
                }
            }
            Msg::Unread { generation, file } => {
                if generation != self.generation.get() {
                    return false;
                }
                self.read = file.stamp;
                if self.picture.is_some() {
                    return false;
                }
                self.blank = Blank::Failed(file.why);
            }
            Msg::Unchanged => return false,
            Msg::Unlisted => {
                self.unlisted = true;
                return false;
            }
            Msg::Listed { dir, order, early, pictures } => {
                // A folder listed already keeps its order until the new listing is in it too.
                let listed = self.folder.pictures.len() > 1;
                if self.walk.is_some()
                    || order != self.order
                    || early && listed
                    || self.folder.current().and_then(Path::parent) != Some(dir.as_path())
                {
                    return false;
                }
                self.unlisted = false;
                self.folder.listed(pictures);
            }
            Msg::ListedArchive { zip, inner_dir, pictures } => {
                let Some(w) =
                    self.walk.as_mut().filter(|w| (&w.zip, &w.inner_dir) == (&zip, &inner_dir))
                else {
                    return false;
                };
                let listed = w.listed(pictures);
                self.folder.listed(listed);
            }
            Msg::Rendered { key, canvas } => {
                if self.asked != Some(key) {
                    return false;
                }
                self.rendered = Some((key, canvas));
            }
            Msg::Fate { path, mode, others, seen } => self.fated(path, mode, &others, seen),
            Msg::Another(path) => self.another(&path),
            Msg::Deleted { path, result } => self.deleted(&path, result),
            Msg::Due => self.due(),
        }
        true
    }

    /// A slideshow holds on a picture turned on screen only or still opening, and pauses at the end
    /// of a round without Loop.
    fn due(&mut self) {
        let now = self.now();
        self.lingering.take_if(|k| k.until <= now);
        if self.slow_due.take_if(|at| *at <= now).is_some()
            && let Blank::Loading { slow, .. } = &mut self.blank
        {
            *slow = true;
        }
        if self.slide_due.is_some_and(|at| at <= now) {
            self.slide_due = Some(now + self.slides.kept.pace.every());
            if !self.blank_loading() && !self.asking() && !self.turn_unsaved() {
                if self.slides.advance(&mut self.folder, self.walk.as_ref(), false) {
                    self.load_current();
                } else if !self.slides.kept.looping {
                    self.slide_due = None;
                }
            }
        }
        if self.frame_due.is_some_and(|at| at <= now) {
            self.frame_due = self.next_frame().map(|shows| now + shows);
        }
        self.arm();
    }

    /// How long until the one after; `None` once its decoder has died.
    fn next_frame(&mut self) -> Option<Duration> {
        let p = self.picture.as_mut()?;
        let ms = match p.ahead.as_ref().map(Receiver::try_recv) {
            None => {
                self.frame = (self.frame + 1) % p.frames.len();
                p.frames[self.frame].1
            }
            Some(Ok(next)) => {
                self.frame += 1;
                p.frames = vec![(Arc::new(next.canvas), next.delay_ms)];
                next.delay_ms
            }
            Some(Err(e)) => return (e == TryRecvError::Empty).then_some(LATE_FRAME),
        };
        Some(delay(ms))
    }

    fn frame_of<'a>(&self, p: &'a Picture) -> &'a Arc<Canvas> {
        &p.frames[self.frame.min(p.frames.len() - 1)].0
    }

    fn now(&self) -> Instant {
        self.clock.unwrap_or_else(Instant::now)
    }

    fn arm(&self) {
        if let Some(t) = &self.timer {
            t.set(self.next_due());
        }
    }

    fn next_due(&self) -> Option<Instant> {
        let lingers = self.lingering.as_ref().map(|k| k.until);
        let frame = self.frame_due.filter(|_| !self.suspended);
        [self.slide_due, frame, self.slow_due, lingers].into_iter().flatten().min()
    }

    /// Asks first about an unsaved turn.
    fn go(&mut self, step: Step) -> Reply {
        self.leave(save::Leave::Step(step))
    }

    /// Next and Previous follow the slideshow's Shuffle and Loop while one runs.
    fn step(&mut self, step: Step) -> Reply {
        let moved = match (self.slides.on, step) {
            (true, Step::Next | Step::Previous) => {
                (self.slides).advance(&mut self.folder, self.walk.as_ref(), step == Step::Previous)
            }
            _ => self.folder.step(step),
        };
        if !moved {
            return Reply::none();
        }
        if self.slide_due.is_some() {
            self.slide_due = Some(self.now() + self.slides.kept.pace.every());
        }
        self.load_current();
        Reply::redraw()
    }

    fn full_screen(&mut self, on: bool) -> Reply {
        self.full = on;
        self.slides.held = None;
        if !on {
            self.slide_due = None;
            self.slides.on = false;
            self.arm();
        }
        self.bar.close();
        Reply { fullscreen: Some(on), ..Reply::redraw() }
    }

    /// The window went in or out of full screen without the viewer asking. A slideshow goes on
    /// when it is back full screen before the next input, as after its tab was hidden.
    fn follow_full_screen(&mut self, on: bool) -> Reply {
        let show = self.slides.on.then_some(self.slide_due.is_some());
        let held = self.slides.held.take();
        let reply = self.full_screen(on);
        if !on {
            self.slides.held = show;
        } else if let Some(plays) = held {
            self.slides.on = true;
            self.slide_due = plays.then(|| self.now() + self.slides.kept.pace.every());
            self.arm();
        }
        Reply { fullscreen: None, ..reply }
    }

    fn slideshow(&mut self, on: bool) -> Reply {
        self.slides.on = on;
        self.slides.restart();
        self.slide_due = on.then(|| self.now() + self.slides.kept.pace.every());
        self.arm();
        if on { self.full_screen(true) } else { Reply::redraw() }
    }

    /// The file on screen; None for a compressed folder's picture until it is copied out.
    fn file(&self) -> Option<&Path> {
        let (path, _) = self.on_screen()?;
        let inside = (self.walk.as_ref()).is_some_and(|w| w.address(path) == path);
        (!inside).then_some(path)
    }

    /// [`Viewer::file`] for another program, which may read it once another picture shows.
    fn given(&self) -> Option<&Path> {
        let path = self.file()?;
        if let Some(w) = &self.walk {
            w.hand_over_shown();
        }
        Some(path)
    }

    fn copy(&mut self) -> Reply {
        let Some(path) = self.given().map(Path::to_path_buf) else {
            return self.too_early();
        };
        Reply {
            copy_files: Some(reprisefs::fileclip::FileClip { paths: vec![path], cut: false }),
            ..Reply::none()
        }
    }

    /// On two or more screens a box first asks which of them take it.
    fn set_background(&mut self, ctx: &Ctx) -> Reply {
        let Some(path) = self.folder.current().map(Path::to_path_buf) else {
            return Reply::none();
        };
        match &ctx.screen {
            Some(_) if ctx.screens.len() > 1 => self.ask_screens(path),
            _ => self.background_for(path, Screens::Desktop, ctx),
        }
    }

    /// A picture that would be enlarged a lot asks first.
    pub(crate) fn background_for(&mut self, path: PathBuf, on: Screens, ctx: &Ctx) -> Reply {
        let size = self.picture.as_ref().filter(|p| p.path == path).map(|p| p.size());
        match size.zip(ctx.output_size) {
            Some((size, screen)) if enlarges(&self.config, size, screen) => {
                self.ask_small_background(path, on)
            }
            _ => self.background_on(&path, &on, false),
        }
    }

    /// `centered` at its own size, else placed as the background is.
    pub(crate) fn background_on(&mut self, path: &Path, on: &Screens, centered: bool) -> Reply {
        let (seen, gate) = (Seen::told(reprisebus::tray::desktop_shown()), Default::default());
        let set = match centered {
            true => center_background(&self.config, path, on, &seen, &gate),
            false => set_background(&self.config, path, on, &seen, &gate),
        };
        if let Err(e) = set {
            log::warn!("set {} as the background: {e}", path.display());
            self.fail(&tr!("background-failed", error = e));
            return Reply::redraw_all();
        }
        Reply::none()
    }

    fn file_dlg(&self, win: WinId) -> Option<&FileDlg> {
        match win {
            OPEN => self.open.as_ref(),
            save::SAVE_AS => self.saveas.as_ref().map(|s| &s.dlg),
            _ => None,
        }
    }

    fn drain(&mut self) -> bool {
        let Some(rx) = self.msgs.take() else {
            return false;
        };
        let mut changed = false;
        while let Ok(m) = rx.try_recv() {
            changed |= self.handle(m);
        }
        self.msgs = Some(rx);
        changed
    }
}

/// How long a frame shows; a still picture's 0 never comes due.
fn delay(ms: u32) -> Duration {
    Duration::from_millis(u64::from(ms.max(1)))
}

impl App for Viewer {
    fn title(&self) -> String {
        match self.folder.current().and_then(Path::file_name) {
            Some(n) => tr!("window-title", name = n.to_string_lossy().into_owned()),
            None => tr!("name"),
        }
    }
    fn app_id(&self) -> String {
        "reprise.imageviewer".into()
    }
    fn initial_size(&self, _ctx: &Ctx) -> (i32, i32) {
        self.pick
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.watch = reprisefs::folderwatch::Watch::new(waker.waking())
            .inspect_err(|e| log::warn!("imageviewer: no folder watch: {e}"))
            .ok();
        let (post, rx) = Poster::channel(waker);
        self.jobs = Some(load::spawn(post.clone(), self.generation.clone()));
        self.timer = Some(Timer::spawn(post));
        self.msgs = Some(rx);
        self.recent.start();
        self.load_current();
        self.list_folder();
        repriseapp::Start::Continue
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let mut kids = Vec::new();
        kids.extend(self.delete.child(ctx));
        kids.extend(self.error.child(ctx));
        kids.extend(self.printing.children(ctx));
        for (id, dlg, title) in [
            (OPEN, self.open.as_ref(), tr!("title-open")),
            (save::SAVE_AS, self.file_dlg(save::SAVE_AS), reprisekit::kit_tr!("save-as")),
        ] {
            if let Some(d) = dlg {
                kids.push(Child::resizable(id, title, d.client()));
            }
        }
        if self.resize.is_some() {
            kids.push(Child::modal(
                resize::RESIZE,
                tr!("title-resize"),
                ctx.form_units().size(resize::CLIENT),
            ));
        }
        kids.extend(self.questions.child(ctx));
        kids.extend(self.about.child(ctx));
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(h) = &ev {
            self.printing.handoff(h.clone());
        }
        if let (MAIN, Event::Suspended(on)) = (win, &ev) {
            self.suspended = *on;
            self.arm();
        }
        if self.saving.is_some() && repriseapp::jobbox::is_input(&ev) {
            if (win, &ev) == (MAIN, &Event::CloseRequest) {
                self.then = Some(save::Leave::Quit);
            }
            return Reply::none();
        }
        let start_slides = win == MAIN
            && matches!(ev, Event::Output(_))
            && std::mem::take(&mut self.slideshow_at_start);
        let woke = win == MAIN && matches!(ev, Event::Wake);
        let changed = woke && (self.printing.wake() | self.recent.wake());
        let saved = woke.then(|| self.save_woke()).flatten();
        let reply = match win {
            w if self.printing.owns(w) => self.print_event(w, ev, ctx),
            w if self.delete.owns(w) => self.delete_event(w, ev, ctx),
            w if self.error.owns(w) => self.error.event(w, &ev, &ctx.text, &ctx.forms()),
            w if self.questions.owns(w) => self.question_event(w, ev, ctx),
            w if self.about.owns(w) => self.about.event(&ev, &ctx.text, &ctx.forms()),
            OPEN => self.open_event(ev, ctx),
            save::SAVE_AS => self.saveas_event(ev, ctx),
            resize::RESIZE => self.resize_event(ev, ctx),
            _ => {
                let reply = self.main_event(ev, ctx);
                Reply { size: reply.size.or_else(|| self.grown(ctx)), ..reply }
            }
        };
        if woke && self.watch.as_mut().is_some_and(|w| w.take_changed()) {
            self.stale = true;
            // Deleted and made again, the folder is another one.
            if self.watch.as_mut().is_some_and(|w| w.take_gone().is_some()) {
                self.watch_folder();
            }
            self.relist();
        }
        self.reread();
        self.sync_menus();
        self.save_unread &= self.error.is_shown();
        *reprisebus::mutex::lock(&self.unsaved) = self.holds_log_off();
        let reply = match saved {
            Some(saved) => saved.and(reply),
            None => reply,
        };
        let reply = match start_slides {
            true => reply.and(self.slideshow(true)),
            false => reply,
        };
        Reply { redraw_all: reply.redraw_all || changed, ..reply }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        match win {
            w if self.printing.owns(w) => self.printing.draw(w, c, ctx),
            w if self.delete.owns(w) => self.delete.draw(c, &ctx.forms(), &ctx.text),
            w if self.error.owns(w) => self.error.draw(c, &ctx.forms(), &ctx.text),
            w if self.questions.owns(w) => self.questions.draw(c, &ctx.forms(), &ctx.text),
            w if self.about.owns(w) => self.about.draw(c, &ctx.forms(), &ctx.text),
            resize::RESIZE => repriseapp::draw_form_of(self, win, c, ctx),
            _ => self.draw_main(c, ctx),
        }
    }
}

impl Extended for Viewer {
    /// None for a copy out of a compressed folder, which is cleared away.
    fn reopen(&self, win: WinId) -> Option<String> {
        let path = self.folder.current().filter(|_| win == MAIN && self.walk.is_none())?;
        path.to_str().map(String::from)
    }

    /// A slideshow counts paused too: the talk goes on over a held picture.
    fn keeps_awake(&self) -> bool {
        self.slides.on
    }

    fn follow_fraction(&mut self, win: WinId, scale: Option<f64>) {
        if win == MAIN {
            self.fraction = scale;
        }
    }

    fn layer(&self, win: WinId) -> Option<Rect> {
        (win == MAIN).then_some(self.layer_at).flatten()
    }

    fn draw_layer(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if win == MAIN {
            self.draw_box_pixels(c, ctx);
        }
    }

    fn layer_key(&self, win: WinId, ctx: &Ctx) -> Option<u64> {
        (win == MAIN).then(|| self.box_pixels_key(ctx))
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, ctx: &mut Ctx) {
        if win == MAIN {
            self.scale = scale;
            let at = (self.scale, reprisekit::controls::toolbar::big_icon(ctx.theme.text));
            if self.icons_at != at {
                self.icons_at = at;
                self.build_toolbar(ctx);
            }
        }
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.printing.owns(win) {
            return self.printing.parent(win);
        }
        (self.questions.parent(win)).or_else(|| self.error.parent(win)).or(Some(MAIN))
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        if win == resize::RESIZE {
            return Some(DropForm { form: &mut self.resize.as_mut()?.form, px: None });
        }
        self.printing.drop_form(win)
    }

    fn min_size(&self, win: WinId, ctx: &Ctx) -> Option<(i32, i32)> {
        match win {
            MAIN => (self.crop.as_ref()).map(|_| ctx.form_units().size(window::CROP_MIN)),
            OPEN | save::SAVE_AS => Some(self.file_dlg(win).map_or(CLIENT, FileDlg::min_client)),
            _ => None,
        }
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return repriseapp::reader_popup(self, win, ctx);
        }
        if self.bar.open.is_some() {
            return Some(Box::new(&mut self.bar));
        }
        self.context.as_ref()?;
        Some(Box::new(&mut self.context))
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let dlg = match win {
            OPEN => self.open.as_mut()?,
            save::SAVE_AS => &mut self.saveas.as_mut()?.dlg,
            _ => return None,
        };
        Some(FileDrop { dlg, host: &mut self.host })
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        match win {
            w if self.printing.owns(w) => self.printing.access(w, tree, ctx),
            w if self.delete.owns(w) => self.delete.access(tree, &ctx.text, &ctx.forms()),
            w if self.error.owns(w) => self.error.access(tree, &ctx.text, &ctx.forms()),
            w if self.questions.owns(w) => self.questions.access(tree, &ctx.text, &ctx.forms()),
            w if self.about.owns(w) => self.about.access(tree, &ctx.text, &ctx.forms()),
            resize::RESIZE => repriseapp::access_form_of(self, win, tree, ctx),
            _ => self.access_main(tree, ctx),
        }
    }
}

const DESKTOP: &str = "reprise-imageviewer.desktop";

const SLIDESHOW: &str = "--slideshow";

/// Precedes the pictures that a search found or a slide show was asked of, stepped through in this
/// order in place of the folder's.
const FOUND: &str = "--found";

#[derive(Debug, PartialEq)]
struct Launch {
    path: Option<PathBuf>,
    /// The sort Explorer names ([`Field::from_sort_arg`]), else by name.
    order: folder::Order,
    slideshow: bool,
    found: Vec<PathBuf>,
}

fn launch(mut args: Vec<std::ffi::OsString>) -> Launch {
    let found = match args.iter().position(|a| a == FOUND) {
        Some(at) => args.split_off(at).into_iter().skip(1).map(PathBuf::from).collect(),
        None => Vec::new(),
    };
    let sort = |a: &std::ffi::OsString| a.to_str().and_then(Field::from_sort_arg);
    let order = args.iter().find_map(sort).unwrap_or(folder::BY_NAME);
    let slideshow = args.iter().any(|a| a == SLIDESHOW);
    let path = (args.into_iter()).find(|a| sort(a).is_none() && a != SLIDESHOW);
    Launch { path: path.map(PathBuf::from), order, slideshow, found }
}

pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let launch = launch(args);
    let mut viewer = Viewer::new(launch.path);
    viewer.order = launch.order;
    viewer.slideshow_at_start = launch.slideshow;
    viewer.step_through(launch.found);
    let state = repriseconf::statefile::path("imageviewer");
    viewer.slides.restore(state);
    viewer.recent = Recent::new(DESKTOP);
    viewer.opening = viewer.folder.current().map(PathBuf::from);
    let unsaved = viewer.unsaved.clone();
    reprisebus::inhibit::on_query_end(move || reprisebus::mutex::lock(&unsaved).clone());
    repriseapp::run(Box::new(viewer)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
