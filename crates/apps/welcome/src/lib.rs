//! Welcome: [`reprisekit::controls::welcome`]'s pages, each pick written through Settings' model.
//! `--first-login` (its autostart entry) shows them only while `repriseconf::welcome` says so.
//! The state file and the links' desktop entries lie under home, which may be a network mount
//! that stopped answering: they are read on a worker. Past its wait a first-login start stays
//! hidden until the flag's read lands, and the links start nothing until the entries land.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("welcome");

use reprise_settings::welcome as settings;
use repriseapp::keys::form_input;
use repriseapp::oneshot::NoticeBox;
use repriseapp::{App, Caption, Child, Ctx, Event, Reply, Start, Waker, WinId};
use reprisefs::apps::AppEntry;
use reprisekit::access::Tree;

use reprisekit::controls::welcome::{self, Link, Outcome, Picks, Welcome};
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisexdg::worker::Worker;
use std::ffi::OsString;
use std::path::PathBuf;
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

/// Each link with an installed and shown desktop entry, by link id.
type Entries = Vec<(&'static str, AppEntry)>;

/// Whether the first login's flag was set, once its read lands.
type Flag = Arc<Mutex<Option<bool>>>;

/// What a `--first-login` start found of the flag.
enum Login {
    Show,
    Skip,
    /// Not read within [`HOME_WAIT`]: Welcome waits hidden for it.
    Waiting(Flag),
}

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
                id: "import",
                label: reprisekit::tr!("link-import"),
            },
            "reprise-import.desktop",
        ),
    ]
}

struct WelcomeApp {
    config: PathBuf,
    /// The picks the config file has; the pages' own run ahead of them until a write lands.
    picks: Picks,
    /// None until the read lands; until then every link shows and starts nothing.
    entries: Option<Entries>,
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
    /// Clears the first login's flag and reads the links' entries, in order, off the loop.
    home: Worker,
    /// The loop's waker for `home`'s jobs, once the loop runs.
    home_wake: Arc<OnceLock<Waker>>,
    /// The entries read past the loop's wait, taken on a wake.
    late: Arc<Mutex<Option<Entries>>>,
    /// Close came while `home` was still out: the window is hidden and Welcome ends once it is
    /// done.
    closing: bool,
    /// While the first login's flag is not read: the window is hidden, shows once the flag
    /// lands set, and Welcome ends if it lands unset.
    login: Option<Flag>,
}

/// A worker for the files under home, with the cell it takes the loop's waker from.
fn home() -> (Worker, Arc<OnceLock<Waker>>) {
    let wake: Arc<OnceLock<Waker>> = Arc::default();
    let waker = wake.clone();
    let worker = Worker::waking("welcome-home", move || {
        if let Some(w) = waker.get() {
            w.wake();
        }
    });
    (worker, wake)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

impl WelcomeApp {
    fn new(config: PathBuf, (home, home_wake): (Worker, Arc<OnceLock<Waker>>)) -> Self {
        let picks = settings::read(&read(&config));
        WelcomeApp {
            config,
            picks,
            entries: None,
            welcome: None,
            error: NoticeBox::default(),
            dialog: None,
            asked: welcome::CLIENT,
            session_dark: repriseapp::session_dark(),
            home,
            home_wake,
            late: Arc::default(),
            closing: false,
            login: None,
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
        let land = move |found| *lock(&late) = Some(found);
        match self.home.ask_or_leave("entries", HOME_WAIT, read, land) {
            Some(found) => self.entries = Some(found),
            None => log::warn!("the desktop entries do not answer; the links start once they do"),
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

    /// On a wake: the flag and the entries that landed past the wait; a closing Welcome ends
    /// once `home` is done.
    fn woke(&mut self, ctx: &Ctx) -> Reply {
        if self.closing {
            return self.close();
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
        let Some(found) = lock(&self.late).take() else {
            return if shown {
                Reply::redraw()
            } else {
                Reply::none()
            };
        };
        self.entries = Some(found);
        let links = self.shown_links();
        if let Some(w) = &mut self.welcome {
            w.set_links(links, &ctx.text, &ctx.forms());
        }
        Reply::redraw()
    }

    /// Quits once `home` is done; until then the window is hidden.
    fn close(&mut self) -> Reply {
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

    /// The pages, laid out again first when the text size moved or a schedule turned the session.
    fn welcome(&mut self, ctx: &Ctx) -> &mut Welcome {
        let forms = ctx.forms();
        let dark = repriseapp::session_dark();
        if dark != self.session_dark {
            self.session_dark = dark;
            self.picks.dark = settings::read(&read(&self.config)).dark;
            if let Some(w) = &mut self.welcome {
                w.picks.dark = self.picks.dark;
                w.set_sample(settings::sample(&read(&self.config), &w.picks));
                w.go(w.page, &ctx.text, &forms);
            }
        }
        let links = self.shown_links();
        let w = self.welcome.get_or_insert_with(|| {
            let sample = settings::sample(&read(&self.config), &self.picks);
            let mut w = Welcome::new(self.picks, sample, links, &ctx.text, &forms);
            w.keys = settings::ready_keys(&read(&self.config));
            w
        });
        w.follow(&ctx.text, &forms);
        w
    }

    fn dispatch(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let forms = ctx.forms();
        let w = self.welcome(ctx);
        let out = match ev {
            Event::CloseRequest => Outcome::Close,
            Event::Blink => {
                w.wizard.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            Event::Resized | Event::Focus(_) => return Reply::redraw(),
            ev => match form_input(&mut w.wizard.form, &ev, ctx) {
                Some(e) => w.event(e, &ctx.text, &forms),
                None => return Reply::none(),
            },
        };
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Picked => {
                self.picked(ctx);
                Reply::redraw()
            }
            Outcome::Open(id) => self.open(id),
            Outcome::Close => self.close(),
        }
    }

    /// Write the pages' picks into the config file and show the sample of what it now says. A
    /// failed write says why, and the next pick writes what it missed.
    fn picked(&mut self, ctx: &Ctx) {
        let picks = self.welcome(ctx).picks;
        match settings::write(&self.config, &self.picks, &picks) {
            Ok(()) => self.picks = picks,
            Err(e) => {
                log::warn!("{}: {e}", self.config.display());
                self.failed(reprisekit::tr!(
                    "write-failed",
                    path = self.config.display().to_string(),
                    error = e.to_string()
                ));
            }
        }
        let sample = settings::sample(&read(&self.config), &picks);
        self.welcome(ctx).set_sample(sample);
    }

    fn failed(&mut self, text: String) {
        self.error.show(&reprisekit::tr!("title"), text, None);
    }

    /// Starts link `id`'s program; nothing before the entries land.
    fn open(&self, id: &str) -> Reply {
        let Some((_, e)) = self.entries.iter().flatten().find(|(l, _)| *l == id) else {
            return Reply::none();
        };
        match reprisefs::apps::launch_argv(e, &repriseconf::current().terminal) {
            Ok(argv) => Reply {
                spawn: vec![argv],
                spawn_app: Some(e.id.app_id()),
                spawn_dir: e.path.clone(),
                ..Reply::redraw()
            },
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
        (self.dialog.as_ref().filter(|_| !self.closing))
            .and_then(|(text, forms)| self.error.child(text, forms))
            .into_iter()
            .collect()
    }

    fn start(&mut self, waker: Waker) -> Start {
        let _ = self.home_wake.set(waker.clone());
        let flag = (self.login.as_ref()).is_some_and(|flag| lock(flag).is_some());
        if flag || lock(&self.late).is_some() {
            waker.wake();
        }
        Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::Wake {
            return self.woke(ctx);
        }
        if self.closing {
            return Reply::none();
        }
        self.dialog = Some((ctx.text.clone(), ctx.forms()));
        if self.error.owns(win) {
            return self.error.event(win, &ev, &ctx.text, &ctx.forms());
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
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        let w = self.welcome(ctx);
        welcome::draw(c, &ctx.text, &p, w, true, forms.fonts.size_px);
    }
}

impl repriseapp::Extended for WelcomeApp {
    fn fixed(&self) -> bool {
        true
    }

    fn hidden(&self) -> bool {
        self.closing || self.login.is_some()
    }

    fn caption(&self, _win: WinId) -> Caption {
        Caption::Fixed
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let w = self.welcome.as_mut().filter(|_| !self.error.owns(win))?;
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
        self.welcome(ctx)
            .access(tree, &ctx.text, forms.fonts.size_px);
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
    let login = match args.iter().any(|a| a == "--first-login") {
        true => first_login(&home.0, repriseconf::state_path()),
        false => Login::Show,
    };
    let waiting = match login {
        Login::Show => None,
        Login::Skip => return,
        Login::Waiting(flag) => Some(flag),
    };
    let mut app = WelcomeApp::new(repriseconf::config_path(), home);
    app.login = waiting;
    app.find_entries(settings::entry);
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::interface::Interface;

    fn test_ctx(text_size: u32) -> Ctx {
        Ctx {
            theme: reprisekit::theme::Theme::default(),
            text: reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default())
                .into(),
            icons: reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            caret_on: true,
            size: (300, 300),
            maximized: false,
            origin: (0, 0),
            wake: repriseapp::Waker::noop(),
            heads: Default::default(),
            want_tick: Default::default(),
            output_size: None,
            at_pick: false,
            text_size,
        }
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
    fn a_pick_lands_in_the_config_file_and_keeps_its_comments() {
        let config = scratch("pick").join("config.toml");
        std::fs::write(&config, "# mine\nterminal = \"foot\"\n").unwrap();
        let mut app = WelcomeApp::new(config.clone(), home());
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        let text = read(&config);
        assert!(text.starts_with("# mine\nterminal = \"foot\"\n"), "{text}");
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert_eq!(app.picks.interface, Interface::Glass);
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
        let mut app = WelcomeApp::new(config, home());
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
        assert!(app.picks.dark, "the file's picks read dark too");
    }

    #[test]
    fn a_failed_write_says_why_and_the_next_pick_writes_what_it_missed() {
        let dir = scratch("failed");
        let blocker = dir.join("reprise");
        std::fs::write(&blocker, "").unwrap();
        let config = blocker.join("config.toml");
        let mut app = WelcomeApp::new(config.clone(), home());
        let ctx = test_ctx(100);
        app.welcome(&ctx).picks.interface = Interface::Glass;
        app.picked(&ctx);
        assert!(app.error.is_shown(), "the box says why");
        assert_eq!(app.picks.interface, Interface::Classic, "the file's picks");
        app.error.close();
        std::fs::remove_file(&blocker).unwrap();
        app.welcome(&ctx).picks.text_size = 150;
        app.picked(&ctx);
        assert!(!app.error.is_shown());
        let text = read(&config);
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert!(text.contains("text_size = 150"), "{text}");
        assert_eq!(app.picks.interface, Interface::Glass);
    }

    #[test]
    fn two_welcomes_on_one_file_keep_each_others_picks() {
        let config = scratch("two").join("config.toml");
        let (mut a, mut b) = (
            WelcomeApp::new(config.clone(), home()),
            WelcomeApp::new(config.clone(), home()),
        );
        let ctx = test_ctx(100);
        a.welcome(&ctx).picks.interface = Interface::Glass;
        a.picked(&ctx);
        b.welcome(&ctx).picks.text_size = 150;
        b.picked(&ctx);
        let text = read(&config);
        assert!(text.contains("interface = \"glass\""), "{text}");
        assert!(text.contains("text_size = 150"), "{text}");
    }

    #[test]
    fn the_window_follows_the_text_size() {
        let mut app = WelcomeApp::new(scratch("size").join("config.toml"), home());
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

    fn settings_entry(desktop: &str) -> Option<AppEntry> {
        let id = reprisefs::apps::DesktopId::from_file_name(desktop)?;
        let text = "[Desktop Entry]\nType=Application\nName=Settings\nExec=reprise-settings\n";
        (desktop == "reprise-settings.desktop")
            .then(|| reprisefs::apps::parse_desktop(text, &id))
            .flatten()
    }

    /// Wakes `app` until `done` says so; the reply of that wake.
    fn wake_until(app: &mut WelcomeApp, what: &str, done: impl Fn(&WelcomeApp, &Reply) -> bool) {
        let mut ctx = test_ctx(100);
        let until = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let reply = app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            if done(app, &reply) {
                return;
            }
            assert!(std::time::Instant::now() < until, "{what}");
            std::thread::yield_now();
        }
    }

    /// A Welcome started by `--first-login` on a state file whose read is held past the wait,
    /// with the flag `set`; the sender lets the read go.
    fn first_login_held(
        tag: &str,
        set: bool,
    ) -> (WelcomeApp, PathBuf, std::sync::mpsc::Sender<()>) {
        let dir = scratch(tag);
        let state = dir.join("state.toml");
        repriseconf::welcome::set(&state, set).unwrap();
        let mut app = WelcomeApp::new(dir.join("config.toml"), home());
        let go = stop(&app.home);
        let Login::Waiting(flag) = first_login(&app.home, state.clone()) else {
            panic!("the read is held past the wait");
        };
        app.login = Some(flag);
        app.start(Waker::noop());
        assert!(repriseapp::Extended::hidden(&app), "hidden until it lands");
        (app, state, go)
    }

    #[test]
    fn a_first_login_whose_flag_lands_set_past_the_wait_shows_then_and_clears_it() {
        let (mut app, state, go) = first_login_held("late-set", true);
        go.send(()).unwrap();
        wake_until(&mut app, "it never showed", |app, reply| {
            assert!(!reply.quit, "a first login does not end");
            !repriseapp::Extended::hidden(app)
        });
        assert!(
            !repriseconf::welcome::pending(&state),
            "the flag is cleared"
        );
    }

    #[test]
    fn a_login_whose_flag_lands_unset_past_the_wait_ends_without_showing() {
        let (mut app, _, go) = first_login_held("late-unset", false);
        go.send(()).unwrap();
        wake_until(&mut app, "it never ended", |app, reply| {
            assert!(repriseapp::Extended::hidden(app), "it never shows");
            reply.quit
        });
    }

    #[test]
    fn a_close_while_the_entries_are_out_hides_welcome_and_ends_once_they_land() {
        let mut app = WelcomeApp::new(scratch("close").join("config.toml"), home());
        let go = stop(&app.home);
        app.find_entries(settings_entry);
        let mut ctx = test_ctx(100);
        let reply = app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
        assert!(!reply.quit, "the entries are still out");
        assert!(repriseapp::Extended::hidden(&app), "the window is hidden");
        go.send(()).unwrap();
        wake_until(&mut app, "it never quit", |_, reply| reply.quit);
    }

    #[test]
    fn a_link_starts_nothing_until_the_entries_land_and_one_without_an_entry_goes() {
        let mut app = WelcomeApp::new(scratch("entries").join("config.toml"), home());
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
        let mut ctx = test_ctx(100);
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while app.entries.is_none() {
            assert!(
                std::time::Instant::now() < until,
                "the entries never landed"
            );
            app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            std::thread::yield_now();
        }
        assert_eq!(ids(&app), ["settings"]);
        assert_eq!(
            app.open("settings").spawn,
            [vec![OsString::from("reprise-settings")]]
        );
    }
}
