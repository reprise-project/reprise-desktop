#[cfg(test)]
reprisebus::test_session!();

use repriseapp::about::{self, SystemFacts};
use repriseapp::keys::form_input;
use repriseapp::oneshot;
use repriseapp::{App, Caption, Ctx, Event, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::controls::aboutbox::{self, System};
use reprisekit::controls::form::{self, Form};
use reprisekit::raster::Canvas;
use reprisekit::tr;

reprisekit::strings!("about");

struct AboutBox {
    facts: SystemFacts,
    logo: Option<Canvas>,
    form: Option<Form>,
    /// Until the first `Event::Heads` the window has no surface: the
    /// display lines set its height.
    heard_outputs: bool,
}

impl AboutBox {
    fn new(facts: SystemFacts) -> Self {
        AboutBox { facts, logo: None, form: None, heard_outputs: false }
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
        let system = self.system();
        self.form.get_or_insert_with(|| {
            let f = aboutbox::system_form(&system, &ctx.text, px, paint.text);
            f.drawn_with(&paint);
            f
        })
    }

    fn answer(&self, ev: form::Event) -> Reply {
        match ev {
            form::Event::Default | form::Event::Cancel | form::Event::Pressed(form::OK) => {
                Reply::quit()
            }
            form::Event::Pressed(aboutbox::COPY) => {
                Reply { copy: Some(self.facts.copy_text()), redraw: true, ..Default::default() }
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn dispatch(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        match ev {
            Event::Heads(heads) => {
                if !self.heard_outputs {
                    let icons = &mut ctx.icons;
                    self.logo = self
                        .facts
                        .pc
                        .os
                        .logo
                        .as_deref()
                        .and_then(|l| icons.get(l, aboutbox::LOGO))
                        .or_else(|| icons.get("computer", aboutbox::LOGO));
                }
                self.facts.displays = about::display_lines(&heads);
                self.heard_outputs = true;
                self.form = None;
                self.form(ctx);
                Reply::redraw()
            }
            Event::CloseRequest => Reply::quit(),
            ev => form_input(self.form(ctx), &ev, ctx).map_or(Reply::none(), |e| self.answer(e)),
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

    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dispatch(ev, ctx)
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        oneshot::draw_form(c, self.form(ctx), ctx);
    }
}

impl repriseapp::Extended for AboutBox {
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

    fn reader_form(&mut self, _win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let form = repriseapp::DropForm { form: self.form.as_mut()?, px: None };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        self.form(ctx);
        repriseapp::access_form_of(self, win, tree, ctx);
    }
}

pub fn main(_args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    repriseapp::run(Box::new(AboutBox::new(SystemFacts::read()))).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
