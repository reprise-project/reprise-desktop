#[cfg(test)]
reprisebus::test_session!();

mod report;

use repriseapp::about::{self, SystemFacts};
use repriseapp::asks::{Answer, Asks};
use repriseapp::keys::form_input;
use repriseapp::oneshot::{self, MsgBox};
use repriseapp::saveas::Worker;
use repriseapp::{App, Caption, Child, Ctx, Event, MAIN, Reply, WinId};
use reprisefs::props::Opening;
use reprisekit::access::Tree;
use reprisekit::controls::aboutbox::{self, System};
use reprisekit::controls::form::{self, Form};
use reprisekit::raster::Canvas;
use reprisekit::{kit_tr, tr};
use std::path::PathBuf;

reprisekit::strings!("about");

/// Saves a report as the window opens: the notice after a crash passes it.
const REPORT_FLAG: &str = "--report";

struct AboutBox {
    facts: SystemFacts,
    logo: Option<Canvas>,
    /// The icon scale the logo was fetched at.
    icons_scale: i32,
    form: Option<Form>,
    /// Until the first `Event::Heads` the window has no surface: the display lines set its height.
    heard_outputs: bool,
    /// Save a report once the displays are known.
    report: bool,
    saving: Option<Worker<(PathBuf, Opening)>>,
    /// Where the report went, with what Open starts, or why there is none.
    told: Asks<Option<Opening>>,
}

impl AboutBox {
    fn new(facts: SystemFacts, report: bool) -> Self {
        AboutBox {
            facts,
            logo: None,
            icons_scale: 0,
            form: None,
            heard_outputs: false,
            report,
            saving: None,
            told: Asks::new(WinId::named("report")),
        }
    }

    fn save_report(&mut self, ctx: &mut Ctx) {
        let (facts, percent) = (self.facts.clone(), ctx.form_units().len(100));
        let save = move || report::save(&facts, percent);
        match Worker::spawn("about-report", repriseapp::waker(), save) {
            Ok(job) => self.saving = Some(job),
            Err(e) => self.tell(Err(tr!("report-failed", why = reprisekit::ioerr::why(&e)))),
        }
        self.form(ctx).set_enabled(aboutbox::REPORT, false);
    }

    fn tell(&mut self, saved: Result<(PathBuf, Opening), String>) {
        let icon = |name| Some(repriseapp::box_icon(name));
        match saved {
            Ok((path, open)) => {
                let folder = path.parent().unwrap_or(&path);
                let folder = reprisefs::places::UserDirs::read().shown(folder);
                let name = reprisefs::names::of(&path);
                let text = tr!("report-saved", name = name, folder = folder);
                let b = MsgBox::ask(tr!("title"), text, icon(repriseapp::INFO_ICON))
                    .buttons(vec![kit_tr!("open"), kit_tr!("close")], 0);
                self.told.ask(b, Some(open));
            }
            Err(why) => {
                self.told.ask(MsgBox::warn(tr!("title"), why, icon(repriseapp::WARNING_ICON)), None)
            }
        }
    }

    /// Fetched again once the icon scale moved.
    fn load_logo(&mut self, ctx: &mut Ctx) {
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            let (icons, own) = (&mut ctx.icons, self.facts.pc.os.logo.as_deref());
            self.logo = own
                .and_then(|l| icons.get(l, aboutbox::LOGO))
                .or_else(|| icons.get("computer", aboutbox::LOGO));
            self.form = None;
        }
    }

    fn system(&self) -> System {
        System { logo: self.logo.clone(), groups: self.facts.groups() }
    }

    /// Rebuilt when the facts, the interface or the text size changed.
    fn form(&mut self, ctx: &Ctx) -> &mut Form {
        let interface = about::interface_name(&ctx.theme);
        if self.facts.interface != interface {
            self.facts.interface = interface.into();
            self.form = None;
        }
        let forms = ctx.forms();
        let paint = forms.paint();
        if self.form.as_ref().is_some_and(|f| f.units() != paint.text) {
            self.form = None;
        }
        let px = ctx.base_px();
        let (system, saving) = (self.system(), self.saving.is_some());
        self.form.get_or_insert_with(|| {
            let mut f = aboutbox::system_form(&system, &ctx.text, px, paint.text);
            f.set_enabled(aboutbox::REPORT, !saving);
            f.drawn_with(&paint);
            f
        })
    }

    fn answer(&mut self, ev: form::Event, ctx: &mut Ctx) -> Reply {
        match ev {
            form::Event::Default | form::Event::Cancel | form::Event::Pressed(form::OK) => {
                Reply::quit()
            }
            form::Event::Pressed(aboutbox::COPY) => {
                Reply { copy: Some(self.facts.copy_text()), redraw: true, ..Default::default() }
            }
            form::Event::Pressed(aboutbox::REPORT) => {
                self.save_report(ctx);
                Reply::redraw_all()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn dispatch(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        match ev {
            Event::Heads(heads) => {
                self.load_logo(ctx);
                self.facts.displays = about::display_lines(&heads);
                self.heard_outputs = true;
                self.form = None;
                self.form(ctx);
                if std::mem::take(&mut self.report) {
                    self.save_report(ctx);
                }
                Reply::redraw_all()
            }
            Event::Wake => {
                let Some(saved) = self.saving.as_ref().and_then(Worker::ended) else {
                    return Reply::none();
                };
                self.saving = None;
                self.form(ctx).set_enabled(aboutbox::REPORT, true);
                self.tell(saved);
                Reply::redraw_all()
            }
            Event::StartFailed { text, .. } => {
                self.tell(Err(text));
                Reply::redraw_all()
            }
            Event::CloseRequest => Reply::quit(),
            ev => match form_input(self.form(ctx), &ev, ctx) {
                Some(e) => self.answer(e, ctx),
                None => Reply::none(),
            },
        }
    }

    fn told_event(&mut self, win: WinId, ev: &Event, ctx: &Ctx) -> Reply {
        match self.told.event(win, ev, &ctx.text, &ctx.forms()) {
            Answer::Closed(Some(open), Some(0)) => Reply::open(open),
            Answer::Closed(..) => Reply::redraw_all(),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }
}

impl App for AboutBox {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.about".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(aboutbox::system_size(&self.system()))
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        self.told.child(ctx).into_iter().collect()
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.told.owns(win) {
            true => self.told_event(win, &ev, ctx),
            false => self.dispatch(ev, ctx),
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        match self.told.owns(win) {
            true => self.told.draw(c, &ctx.forms(), &ctx.text),
            false => oneshot::draw_form(c, self.form(ctx), ctx),
        }
    }
}

impl repriseapp::Extended for AboutBox {
    fn follow_scale(&mut self, win: WinId, _scale: i32, ctx: &mut Ctx) {
        if win == MAIN {
            self.load_logo(ctx);
        }
    }

    fn fixed(&self) -> bool {
        true
    }

    fn caption(&self, _win: WinId) -> Caption {
        Caption::Fixed
    }

    fn hidden(&self) -> bool {
        !self.heard_outputs
    }

    fn output_management(&self) -> bool {
        true
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        if win != MAIN {
            return None;
        }
        let form = repriseapp::DropForm { form: self.form.as_mut()?, px: None };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if self.told.owns(win) {
            return self.told.access(tree, &ctx.text, &ctx.forms());
        }
        self.form(ctx);
        repriseapp::access_form_of(self, win, tree, ctx);
    }
}

pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let report = args.iter().any(|a| a == REPORT_FLAG);
    repriseapp::run(Box::new(AboutBox::new(SystemFacts::read(), report)))
        .unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx() -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&Default::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::waker(),
        )
    }

    #[test]
    fn the_system_view_fits_its_text() {
        let mut facts = SystemFacts {
            version: "0.1.0".into(),
            running: Some("0.1.0 (c46251825)".into()),
            interface: "Classic".into(),
            renderer: Some("OpenGL ES".into()),
            software: Some("llvmpipe".into()),
            os: "Arch Linux".into(),
            model: Some("ASUS ROG Strix G16 G614JV_G614JV 1.0".into()),
            cores: Some(14),
            threads: 20,
            gpus: vec!["NVIDIA GeForce RTX 4060 Max-Q / Mobile (AD107M)".into()],
            ram_free: Some(9 << 30),
            disk: Some((1 << 40, 400 << 30)),
            login: "jo".into(),
            uptime: Some(11_520),
            displays: vec![
                "2560 x 1600, 240 Hz (Built-in display)".into(),
                "3840 x 2160, 60 Hz, 150% (DELL U2720Q)".into(),
            ],
            ..SystemFacts::default()
        };
        facts.pc.kernel = "6.17.2-arch1-1".into();
        facts.pc.arch = "x86_64".into();
        facts.pc.hostname = "desk".into();
        facts.pc.cpu = Some("13th Gen Intel(R) Core(TM) i7-13650HX".into());
        facts.pc.mhz = Some(4900.0);
        facts.pc.ram = Some(16 << 30);
        facts.pc.user = "Jo Doe".into();
        let system = System { logo: None, groups: facts.groups() };
        let over = reprisekit::interfaces::form_overflows(|_, theme, text| {
            let px = theme.text.base_px(theme.fonts.size_px);
            vec![("system".into(), aboutbox::system_form(&system, text, px, theme.text))]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn the_logo_is_fetched_again_at_a_new_scale() {
        use repriseapp::Extended;
        let mut ctx = test_ctx();
        let mut a = AboutBox::new(SystemFacts::default(), false);
        a.dispatch(Event::Heads(Vec::new()), &mut ctx);
        assert!(a.system().logo.is_none());
        ctx.icons.set_scale(2);
        let logo = Canvas::new(128, 128).at_scale(2);
        let theme = ctx.icons.theme();
        ctx.icons.put_icons(&theme, vec![("computer".into(), aboutbox::LOGO, Some(logo))]);
        a.follow_scale(MAIN, 2, &mut ctx);
        assert_eq!(a.system().logo.map(|c| c.scale()), Some(2));
    }

    #[test]
    fn the_report_of_a_crash_is_saved_as_the_window_opens_and_open_shows_it() {
        let mut ctx = test_ctx();
        let mut a = AboutBox::new(SystemFacts::default(), true);
        a.dispatch(Event::Heads(Vec::new()), &mut ctx);
        let enabled = |a: &AboutBox| {
            let form = a.form.as_ref().unwrap();
            form.enabled(aboutbox::REPORT).unwrap()
        };
        assert!(!enabled(&a), "one report at a time");
        reprisebus::testbus::until("the report is saved", || {
            a.dispatch(Event::Wake, &mut ctx);
            a.saving.is_none()
        });
        assert!(enabled(&a));
        let said = a.told.up().unwrap().0.fields.text.clone();
        let file = std::fs::read_dir(reprisefs::places::dialog_start("DOCUMENTS", "Documents"))
            .unwrap()
            .map(|e| e.unwrap())
            .find(|e| e.file_name().to_string_lossy().starts_with("Reprise report"))
            .expect("the report's file");
        assert!(said.contains(&*file.file_name().to_string_lossy()), "{said}");
        let text = std::fs::read_to_string(file.path()).unwrap();
        assert!(text.contains(&tr!("report-log")), "{text}");
        let win = a.told.win().unwrap();
        let sym = reprisekit::textedit::keysym::RETURN;
        let enter = Event::Key(repriseapp::KeyInput {
            sym,
            edit: reprisekit::textedit::key_for(sym, false, false, None),
            utf8: None,
            mods: Default::default(),
        });
        let opened = a.event(win, enter, &mut ctx).spawn_each;
        assert_eq!(opened.len(), 1);
        assert!(opened[0].0.iter().any(|arg| *arg == *file.path().as_os_str()), "{opened:?}");
        std::fs::remove_file(file.path()).unwrap();
    }
}
