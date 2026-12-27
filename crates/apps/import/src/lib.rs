//! Import from Another Desktop: [`reprisekit::controls::importsheet`] over what
//! [`reprise_settings::import`] finds, the checked rows written through Settings' model.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("import");

use reprise_settings::import::{self, Plan};
use repriseapp::detailslist;
use repriseapp::keys::{dialog_key, form_input};
use repriseapp::listjob::{OPEN_WAIT, landed, thread};
use repriseapp::oneshot::NoticeBox;
use repriseapp::{
    App, Caption, Child, Ctx, DropForm, Event, PointerInput, ReaderForm, Reply, WinId,
};
use reprisekit::access::Tree;
use reprisekit::controls::importsheet::{self, Outcome, Sheet};
use reprisekit::raster::Canvas;
use reprisekit::tr;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// With [`ImportApp::dconf_missing`].
type Found = (Vec<Plan>, Option<&'static str>);

struct ImportApp {
    config: PathBuf,
    quick: Option<PathBuf>,
    plans: Vec<Plan>,
    /// The package with the missing `dconf` program, when GNOME left settings only it reads.
    dconf_missing: Option<&'static str>,
    /// The search, while the window opened without its answer.
    looking: Option<Receiver<Found>>,
    /// Built at the first event, with the window's text renderer.
    sheet: Option<Sheet>,
    /// A refused import, over the sheet.
    error: NoticeBox,
}

impl ImportApp {
    fn new(config: PathBuf, quick: Option<PathBuf>, plans: Vec<Plan>) -> Self {
        ImportApp {
            config,
            quick,
            plans,
            dconf_missing: None,
            looking: None,
            sheet: None,
            error: NoticeBox::default(),
        }
    }

    /// Past [`OPEN_WAIT`] the window says that the search goes on, and a wake takes its answer.
    fn look(&mut self, found: Receiver<Found>) {
        match found.recv_timeout(OPEN_WAIT) {
            Ok(found) => (self.plans, self.dconf_missing) = found,
            Err(_) => self.looking = Some(found),
        }
    }

    /// Laid out again first when the text size moved.
    fn sheet(&mut self, ctx: &Ctx) -> &mut Sheet {
        let forms = ctx.forms();
        let (plans, dconf_missing) = (&self.plans, self.dconf_missing);
        let looking = self.looking.is_some();
        let s = self.sheet.get_or_insert_with(|| {
            let mut s = Sheet::new(plans.iter().map(Plan::source).collect(), &ctx.text, &forms);
            if looking {
                s.list.note = None;
                s.done(tr!("looking"), &ctx.text, &forms);
            } else if let (true, Some(package)) = (plans.is_empty(), dconf_missing) {
                s.done(tr!("no-dconf", package = package), &ctx.text, &forms);
            }
            s
        });
        s.follow(&ctx.text, &forms);
        s
    }

    fn list_input(&mut self, ev: &Event, ctx: &Ctx) -> Option<Outcome> {
        let forms = ctx.forms();
        let s = self.sheet(ctx);
        let input = match *ev {
            Event::Key(ref k) => return s.list_key(&dialog_key(k)?, &ctx.text, &forms),
            _ => detailslist::list_input(ev)?,
        };
        s.list_pointer(input, &ctx.text, &forms)
    }

    fn dispatch(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let forms = ctx.forms();
        let out = match ev {
            Event::CloseRequest => Outcome::Close,
            Event::Wake => {
                let Some(found) = landed(&mut self.looking, Default::default) else {
                    return Reply::none();
                };
                (self.plans, self.dconf_missing) = found;
                self.sheet = None;
                return Reply::redraw();
            }
            Event::Blink => {
                self.sheet(ctx).form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match self.list_input(&ev, ctx) {
                Some(out) => out,
                None => {
                    let s = self.sheet(ctx);
                    match form_input(&mut s.form, &ev, ctx) {
                        Some(e) => s.event(e, &ctx.text, &forms),
                        None => return Reply::none(),
                    }
                }
            },
        };
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Import => self.import(ctx),
            Outcome::Close => Reply::quit(),
        }
    }

    fn import(&mut self, ctx: &Ctx) -> Reply {
        let s = self.sheet(ctx);
        let (source, checked) = (s.source, s.checked());
        let Some(plan) = self.plans.get(source) else {
            return Reply::redraw();
        };
        let picked: Vec<_> = checked.iter().filter_map(|&i| plan.writes.get(i)).collect();
        if let Err(e) = import::write(&self.config, self.quick.as_deref(), &picked) {
            log::warn!("import from {}: {e}", plan.name);
            let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
            self.error.show(&tr!("title"), tr!("import-failed", error = e), icon);
            return Reply::redraw();
        }
        let line = tr!("imported", count = picked.len(), desktop = plan.name);
        let forms = ctx.forms();
        self.sheet(ctx).done(line, &ctx.text, &forms);
        Reply::redraw()
    }
}

impl App for ImportApp {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.import".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        Sheet::size(ctx.form_units())
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        self.error.child(ctx).into_iter().collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        let config = self.config.clone();
        self.look(thread("import-find", Some(&waker), move || find(&config)));
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if self.error.owns(win) {
            return self.error.event(win, &ev, &ctx.text, &ctx.forms());
        }
        let motion = match ev {
            Event::Pointer(PointerInput::Motion { x, y }) => Some((x, y)),
            _ => None,
        };
        if let (Event::Pointer(PointerInput::Leave), Some(s)) = (&ev, self.sheet.as_mut()) {
            s.list.tip = None;
        }
        let mut reply = self.dispatch(ev, ctx);
        reply.tick |= self.sheet(ctx).list.thumb.ticking();
        if let Some((x, y)) = motion {
            let shape = self.sheet(ctx).list_shape(x, y, &ctx.forms());
            reply.pointer = reply.pointer.or(shape);
            reply.redraw |= self.sheet(ctx).list_rest(x, y, &ctx.text, &ctx.forms());
        }
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            return self.error.draw(c, &forms, &ctx.text);
        }
        let p = forms.paint();
        let s = self.sheet(ctx);
        importsheet::draw(c, &ctx.text, &p, s, forms.fonts.size_px);
    }
}

impl repriseapp::Extended for ImportApp {
    fn fixed(&self) -> bool {
        true
    }

    fn caption(&self, win: WinId) -> Caption {
        if self.error.owns(win) { Caption::Prompt } else { Caption::Fixed }
    }

    fn reader_form(&mut self, win: WinId) -> Option<ReaderForm<'_>> {
        let form = &mut self.sheet.as_mut().filter(|_| !self.error.owns(win))?.form;
        Some(ReaderForm::Form(DropForm { form, px: None }))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            return self.error.access(tree, &ctx.text, &forms);
        }
        if let Some(f) = self.sheet(ctx).access(tree, &ctx.text, &forms) {
            tree.set_focus(f);
        }
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        if self.error.owns(win) {
            return repriseapp::reader_forms(self, win, act, ctx);
        }
        let forms = ctx.forms();
        let px = forms.fonts.size_px;
        let s = self.sheet(ctx);
        match act {
            repriseapp::Reader::Reveal { row, .. } => s.reveal(row, &forms),
            repriseapp::Reader::Focus((x, y)) => s.focus_at(x, y, &ctx.text, px),
            repriseapp::Reader::Select { .. } => false,
        }
    }
}

fn find(config: &Path) -> Found {
    let text = std::fs::read_to_string(config).unwrap_or_default();
    let sys = import::Live::new();
    let found = import::find();
    let plans = (found.desktops.into_iter())
        .map(|(name, settings)| import::plan(name, &settings, &text, &sys))
        .collect();
    (plans, found.dconf_missing)
}

pub fn main(_args: Vec<OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let quick = reprisefs::quicklaunch::dir();
    let app = ImportApp::new(repriseconf::config_path(), quick, Vec::new());
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprise_settings::import::{Setting, Write};
    use reprisebus::testsession::TestDir as _;
    use reprisekit::controls::importsheet::Line;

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
        let d = std::env::temp_dir().join(format!("reprise-import-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn line(what: &str, now: &str, new: &str) -> Line {
        Line { what: what.into(), now: now.into(), new: new.into(), greyed: false, shortcut: false }
    }

    fn plan() -> Plan {
        Plan {
            name: "GNOME",
            lines: vec![line("Text size", "100%", "125%"), line("Tap to click", "On", "Off")],
            writes: vec![
                Write::Config(Setting::TextSize(125)),
                Write::Config(Setting::TapToClick(false)),
            ],
        }
    }

    #[test]
    fn import_writes_only_the_checked_rows_and_says_so() {
        let config = scratch("checked").join("config.toml");
        std::fs::write(&config, "# mine\nterminal = \"foot\"\n").unwrap();
        let mut app = ImportApp::new(config.clone(), None, vec![plan()]);
        let ctx = test_ctx(100);
        let s = app.sheet(&ctx);
        s.list.checks = Some(vec![false, true]);
        app.import(&ctx);
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.starts_with("# mine\nterminal = \"foot\"\n"), "{text}");
        assert!(text.contains("tap_to_click = false"), "{text}");
        assert!(!text.contains("text_size"), "an unchecked row writes nothing: {text}");
        let s = app.sheet(&ctx);
        assert_eq!(s.stage, importsheet::Stage::Done("Imported 1 GNOME setting.".into()));
    }

    #[test]
    fn a_refused_import_says_why_over_the_sheet_and_can_be_tried_again() {
        let config = scratch("refused").file("config.toml", "terminal = \n");
        let mut app = ImportApp::new(config.clone(), None, vec![plan()]);
        let mut ctx = test_ctx(100);
        app.sheet(&ctx).list.checks = Some(vec![false, true]);
        app.import(&ctx);
        let error = app.children(&ctx).pop().expect("the box").id;
        let said = app.error.shown().map(|b| b.fields.text.clone()).unwrap();
        assert!(said.contains("line 1"), "{said}");
        let close = app.event(error, Event::CloseRequest, &mut ctx);
        assert!(!close.quit && !app.error.is_shown());
        std::fs::write(&config, "").unwrap();
        assert_eq!(app.sheet(&ctx).checked(), [1], "the picks stay");
        app.import(&ctx);
        assert!(matches!(app.sheet(&ctx).stage, importsheet::Stage::Done(_)));
    }

    #[test]
    fn a_window_opened_before_the_search_ends_says_so_and_then_shows_what_was_found() {
        let mut app = ImportApp::new(scratch("late").join("config.toml"), None, Vec::new());
        let (tx, rx) = std::sync::mpsc::channel();
        app.look(rx);
        let mut ctx = test_ctx(100);
        let looking = importsheet::Stage::Done("Looking for settings...".into());
        assert_eq!(app.sheet(&ctx).stage, looking);
        tx.send((vec![plan()], None)).unwrap();
        assert!(app.event(repriseapp::MAIN, Event::Wake, &mut ctx).redraw);
        assert_eq!(app.sheet(&ctx).checked(), [0, 1]);
    }

    #[test]
    fn gnome_settings_unread_for_want_of_dconf_name_the_package() {
        let mut app = ImportApp::new(scratch("nodconf").join("config.toml"), None, Vec::new());
        app.dconf_missing = Some("dconf-cli");
        let s = app.sheet(&test_ctx(100));
        assert_eq!(
            s.stage,
            importsheet::Stage::Done(
                "Reprise needs the dconf program to read this account's GNOME settings. \
                 Install the dconf-cli package, then open Import from Another Desktop again."
                    .into()
            )
        );
    }

    #[test]
    fn a_held_arrow_scrolls_the_changes_on_until_the_release() {
        let lines = (0..60).map(|i| line(&format!("Setting {i}"), "On", "Off")).collect();
        let long = Plan { lines, ..plan() };
        let mut app = ImportApp::new(scratch("held").join("config.toml"), None, vec![long]);
        let mut ctx = test_ctx(100);
        let forms = ctx.forms();
        let x = Sheet::size(ctx.form_units()).0 - 20;
        let s = app.sheet(&ctx);
        let is_down = |&y: &i32| {
            let press = reprisekit::controls::listview::Input::Press(x, y);
            s.list_pointer(press, &ctx.text, &forms);
            s.list.thumb.ticking()
        };
        let y = (0..400).rev().find(is_down).expect("60 changes overflow the list");
        let top = |a: &ImportApp| a.sheet.as_ref().unwrap().list.top;
        repriseapp::hold_arrow_for_tests(&mut app, repriseapp::MAIN, (x, y), &mut ctx, top);
    }

    #[test]
    fn closing_writes_nothing() {
        let config = scratch("close").join("config.toml");
        let mut app = ImportApp::new(config.clone(), None, vec![plan()]);
        let mut ctx = test_ctx(100);
        let reply = app.event(repriseapp::MAIN, Event::CloseRequest, &mut ctx);
        assert!(reply.quit);
        assert!(!config.exists());
    }
}
