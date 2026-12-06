//! A font box's Browse...: the Font dialog on the installed families, family only. OK puts the
//! pick first in the Family list, or sets the second dialog font.

use crate::SettingsApp;
use crate::pages::{FONT_BROWSE, SHELL_DLG_BROWSE};
use crate::registry::Page;
use repriseapp::fontdlg::{self, Outcome, Sample};
use repriseapp::keys::form_input;
use repriseapp::{Ctx, Event, Reply};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::fontdlg as kit;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::propsheet;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::text_px;

/// The size the sample is drawn at, in points.
const SAMPLE_PT: u32 = 10;

/// Which font setting a Browse... button picks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Family,
    ShellDlg,
}

impl Target {
    /// The setting the Browse... button `id` picks for.
    pub(crate) fn of_button(id: &str) -> Option<Target> {
        match id {
            FONT_BROWSE => Some(Target::Family),
            SHELL_DLG_BROWSE => Some(Target::ShellDlg),
            _ => None,
        }
    }

    /// The edit that holds the setting.
    fn edit(self) -> &'static str {
        match self {
            Target::Family => "font_family",
            Target::ShellDlg => "font_shell_dlg",
        }
    }
}

pub(crate) struct FontDialog {
    pub(crate) form: Form,
    target: Target,
    sample: Sample,
}

/// `listed` with `first` put first, whatever else names it (in any case) dropped.
fn put_first(listed: &str, first: &str) -> String {
    let others = (listed.split(',').map(str::trim)).filter(|f| !f.is_empty());
    std::iter::once(first)
        .chain(others.filter(|f| !f.eq_ignore_ascii_case(first)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The family the dialog opens on: the first of the comma list that `families` has, else the
/// first name written.
fn opening_family(listed: &str, families: &[String]) -> String {
    let names: Vec<&str> = listed.split(',').map(str::trim).collect();
    let has = |n: &str| families.iter().any(|f| f.eq_ignore_ascii_case(n));
    let name = names.iter().find(|n| has(n)).or(names.first()).copied();
    let name = name.unwrap_or("");
    (families.iter().find(|f| f.eq_ignore_ascii_case(name)))
        .map_or_else(|| name.to_string(), |f| f.clone())
}

impl FontDialog {
    pub(crate) fn new(target: Target, current: &str, families: &[String]) -> FontDialog {
        let family = opening_family(current, families);
        FontDialog {
            form: kit::family_form(families, &family),
            target,
            sample: Sample::new(&family),
        }
    }

    pub(crate) fn draw(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, px: u32, ctx: &Ctx) {
        c.fill_rect(c.bounds(), p.cs.button_face);
        let sample = kit::Sample {
            text: self.sample.text(),
            bold: false,
            px: text_px(kit::px(SAMPLE_PT), ctx.text_size),
        };
        kit::draw(c, text, p, &self.form, px, &sample);
    }

    pub(crate) fn access(&self, tree: &mut Tree, text: &TextRenderer, px: u32) {
        if let Some(focus) = kit::access(&self.form, tree, ROOT, text, px) {
            tree.set_focus(focus);
        }
    }
}

impl SettingsApp {
    pub(crate) fn open_font_dialog(&mut self, target: Target) {
        let current = match target {
            Target::Family => &self.want.font_family,
            Target::ShellDlg => &self.want.font_shell_dlg,
        };
        let families = reprisekit::text::families();
        self.font_dlg = Some(FontDialog::new(target, current, &families));
    }

    pub(crate) fn font_dialog_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.font_dlg.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => form::Event::Cancel,
            Event::Blink => {
                d.form.blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match form_input(&mut d.form, &ev, ctx) {
                Some(out) => out,
                None => return Reply::none(),
            },
        };
        match fontdlg::outcome(&mut d.form, &mut d.sample, out, true) {
            Outcome::None => Reply::none(),
            Outcome::Redraw | Outcome::BadSize => Reply::redraw(),
            Outcome::Cancel => {
                self.font_dlg = None;
                Reply::redraw_all()
            }
            Outcome::Accept => {
                let family = kit::family(&d.form);
                let target = d.target;
                self.font_dlg = None;
                if let Some(family) = family {
                    self.font_picked(target, &family);
                }
                Reply::redraw_all()
            }
        }
    }

    /// Writes the pick into its edit and lets the page follow as a typed edit would.
    fn font_picked(&mut self, target: Target, family: &str) {
        match target {
            Target::Family => self.want.font_family = put_first(&self.want.font_family, family),
            Target::ShellDlg => self.want.font_shell_dlg = family.to_string(),
        }
        let at = Page::FontsAndIcons.index();
        crate::pages::write_form(&mut self.sheet.pages[at], &self.want);
        let changed = form::Event::Changed(target.edit());
        self.sheet_event(propsheet::Event::Page(at, changed));
    }
}

#[cfg(test)]
mod tests {
    use super::{opening_family, put_first};

    #[test]
    fn a_picked_family_goes_first_and_the_fallbacks_stay() {
        assert_eq!(
            put_first("Verdana, DejaVu Sans", "Tahoma"),
            "Tahoma, Verdana, DejaVu Sans"
        );
        assert_eq!(
            put_first("Verdana, tahoma, DejaVu Sans", "Tahoma"),
            "Tahoma, Verdana, DejaVu Sans"
        );
        assert_eq!(put_first("", "Tahoma"), "Tahoma");
    }

    #[test]
    fn the_dialog_opens_on_the_first_family_the_machine_has() {
        let families = ["DejaVu Sans", "Verdana"].map(String::from).to_vec();
        assert_eq!(opening_family("Tahoma, verdana", &families), "Verdana");
        assert_eq!(opening_family("Tahoma, Segoe UI", &families), "Tahoma");
        assert_eq!(opening_family("", &families), "");
    }
}
