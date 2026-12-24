//! Format > Font as this host runs it: the families listed and what OK does to the text box.
//! The dialog is `reprisekit::controls::fontdlg`; its sample and outcomes are `repriseapp::fontdlg`.

use super::*;
use repriseapp::fontdlg::{Outcome, Sample, outcome};
use reprisekit::controls::fontdlg::{self, Pick};

impl Notepad {
    /// The font the settings name, as the dialog picks it: a font with no family named shows
    /// the face it is set in.
    fn settings_pick(&self, families: &[String]) -> Pick {
        let family = match self.settings.font.is_empty() {
            true => window::default_family(families)
                .unwrap_or_default()
                .to_string(),
            false => self.settings.font.clone(),
        };
        Pick {
            family,
            style: self.settings.style(),
            size: self.settings.size,
        }
    }

    pub(crate) fn open_font(&mut self) {
        let families = reprisekit::text::families();
        let pick = self.settings_pick(&families);
        self.font = Some(fontdlg::form(&families, &pick));
        self.font_sample = Some(Sample::new(&pick.family));
    }

    /// OK: the text box takes the pick and Notepad keeps it. The face plain text is set in by
    /// default is kept as no family named, so it stays drawn as that default draws it.
    pub(crate) fn apply_font(&mut self, pick: &Pick, ctx: &Ctx) {
        let families = reprisekit::text::families();
        let default = window::default_family(&families);
        self.settings.font = match default == Some(pick.family.as_str()) {
            true => String::new(),
            false => pick.family.clone(),
        };
        self.settings.bold = pick.style.bold();
        self.settings.italic = pick.style.italic();
        self.settings.size = pick.size;
        self.mono = edit_font(&self.settings);
        self.save_settings();
        self.follow(ctx);
        self.scroll_to_caret(ctx);
    }

    /// The text box's font and the dialog's sample loaded again, for a face that landed late.
    pub(crate) fn reload_fonts(&mut self, ctx: &Ctx) {
        self.mono = edit_font(&self.settings);
        if let Some(sample) = &mut self.font_sample {
            sample.reload();
        }
        self.follow(ctx);
    }

    pub(crate) fn font_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(form) = self.font.as_mut() else {
            return Reply::none();
        };
        match ev {
            Event::CloseRequest => {
                self.close_font();
                Reply::redraw_all()
            }
            Event::Blink => {
                form.blink(ctx.caret_on);
                Reply::redraw()
            }
            ev => match form_input(form, &ev, ctx) {
                Some(out) => self.font_outcome(out, ctx),
                None => Reply::none(),
            },
        }
    }

    fn font_outcome(&mut self, out: form::Event, ctx: &Ctx) -> Reply {
        let (Some(f), Some(sample)) = (self.font.as_mut(), self.font_sample.as_mut()) else {
            return Reply::none();
        };
        match outcome(f, sample, out) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Cancel => {
                self.close_font();
                Reply::redraw_all()
            }
            Outcome::BadSize => {
                let max = fontdlg::MAX_PT;
                self.fail(&tr!("font-size-range", max = max));
                Reply::redraw_all()
            }
            Outcome::Accept => {
                let pick = self.font.as_ref().and_then(fontdlg::pick);
                self.close_font();
                if let Some(pick) = pick {
                    self.apply_font(&pick, ctx);
                }
                Reply::redraw_all()
            }
        }
    }

    fn close_font(&mut self) {
        self.font = None;
        self.font_sample = None;
    }

    /// The dialog with its sample at the text size, as the text box would show the pick at 100%.
    pub(crate) fn draw_font(&self, c: &mut Canvas, ctx: &Ctx) {
        let (Some(f), Some(sample)) = (&self.font, &self.font_sample) else {
            return;
        };
        let p = Paint {
            s: 1,
            ..self.forms.paint()
        };
        c.fill_rect(c.bounds(), p.cs.button_face);
        let pick = fontdlg::pick(f);
        let style = pick.as_ref().map_or_else(Default::default, |p| p.style);
        let size = pick.as_ref().map_or(self.settings.size, |p| p.size);
        let face = sample.text();
        let sample = fontdlg::Sample {
            text: match style.italic() {
                true => face.italic(),
                false => face,
            },
            bold: style.bold(),
            px: reprisekit::theme::text_px(fontdlg::px(size), ctx.text_size),
        };
        let px = self.forms.fonts.size_px;
        fontdlg::draw(c, &self.dialog_text, &p, f, px, &sample);
    }

    pub(crate) fn access_font(&self, tree: &mut Tree) {
        if let Some(f) = &self.font {
            let (text, px) = (&self.dialog_text, self.forms.fonts.size_px);
            f.drawn_with(&self.forms.paint());
            if let Some(focus) = fontdlg::access(f, tree, ROOT, text, px) {
                tree.set_focus(focus);
            }
        }
    }
}
