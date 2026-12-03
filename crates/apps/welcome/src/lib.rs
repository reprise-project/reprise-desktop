//! Welcome: [`reprisekit::controls::welcome`]'s pages, each pick written through Settings' model.
//! `--first-login` (its autostart entry) shows them only while `repriseconf::welcome` says so.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("welcome");

use reprise_settings::welcome as settings;
use repriseapp::keys::form_input;
use repriseapp::oneshot::NoticeBox;
use repriseapp::{App, Caption, Child, Ctx, Event, Reply, WinId};
use reprisefs::apps::AppEntry;
use reprisekit::access::Tree;

use reprisekit::controls::welcome::{self, Link, Outcome, Picks, Welcome};
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;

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
    entries: Vec<(Link, AppEntry)>,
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
}

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

impl WelcomeApp {
    fn new(config: PathBuf, entries: Vec<(Link, AppEntry)>) -> Self {
        let picks = settings::read(&read(&config));
        WelcomeApp {
            config,
            picks,
            entries,
            welcome: None,
            error: NoticeBox::default(),
            dialog: None,
            asked: welcome::CLIENT,
            session_dark: repriseapp::session_dark(),
        }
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
        let w = self.welcome.get_or_insert_with(|| {
            let sample = settings::sample(&read(&self.config), &self.picks);
            let links = self.entries.iter().map(|(l, _)| l.clone()).collect();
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
            Outcome::Close => Reply {
                quit: true,
                ..Reply::none()
            },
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

    fn open(&self, id: &str) -> Reply {
        let Some((_, e)) = self.entries.iter().find(|(l, _)| l.id == id) else {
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
        (self.dialog.as_ref())
            .and_then(|(text, forms)| self.error.child(text, forms))
            .into_iter()
            .collect()
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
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

/// Whether a `--first-login` start has anything to show: the flag is set, and is cleared here so
/// Welcome runs once.
fn first_login() -> bool {
    let state = repriseconf::state_path();
    match repriseconf::welcome::take(&state) {
        Ok(true) => true,
        Ok(false) => {
            log::info!("not a first login, nothing to show");
            false
        }
        Err(e) => {
            log::warn!("{}: {e}", state.display());
            false
        }
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    if args.iter().any(|a| a == "--first-login") && !first_login() {
        return;
    }
    let entries = links()
        .into_iter()
        .filter_map(|(l, id)| Some((l, settings::entry(id)?)))
        .collect();
    let app = WelcomeApp::new(repriseconf::config_path(), entries);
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
        let mut app = WelcomeApp::new(config.clone(), Vec::new());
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
        let mut app = WelcomeApp::new(config, Vec::new());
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
        let mut app = WelcomeApp::new(config.clone(), Vec::new());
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
            WelcomeApp::new(config.clone(), Vec::new()),
            WelcomeApp::new(config.clone(), Vec::new()),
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
        let mut app = WelcomeApp::new(scratch("size").join("config.toml"), Vec::new());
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
}
