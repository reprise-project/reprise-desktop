//! A colour button's Other...: the Color dialog on the button's colour, whose OK sets it as a
//! swatch pick would. The glass colour list's Custom... row opens it on the custom glass colour.
//! The dialog's custom colours are kept in the state file.

use crate::SettingsApp;
use crate::appearancepage::{self, GLASS_COLOR};
use crate::registry::Page;
use repriseapp::colordlg::ColorDialog;
use repriseapp::{Ctx, Event, Reply};
use reprisekit::controls::colordlg::{CUSTOM, Outcome};
use reprisekit::controls::form::{self, Control};
use reprisekit::controls::propsheet;
use reprisekit::theme::Color;

impl SettingsApp {
    /// Whether item `id` of page `p` is a colour button.
    pub(crate) fn color_button(&self, p: usize, id: &str) -> bool {
        self.sheet
            .pages
            .get(p)
            .and_then(|f| f.item(id))
            .is_some_and(|i| matches!(i.control, Control::Color(_)))
    }

    pub(crate) fn open_color(&mut self, p: usize, id: &'static str) {
        let Some(Control::Color(b)) = self.sheet.pages[p].item(id).map(|i| &i.control) else {
            return;
        };
        self.color_dlg = Some((ColorDialog::new(b.color, self.custom_colors), p, id));
    }

    /// Opens the Color dialog when `ev` leaves the glass colour list on its Custom... row chosen
    /// from the open list, or stepped onto with no custom colour to stand for: on the custom
    /// colour, else on the glass colour.
    pub(crate) fn custom_glass(&mut self, ev: &propsheet::Event) -> bool {
        let p = Page::Appearance.index();
        let page = &mut self.sheet.pages[p];
        let chosen = page.take_chosen() == Some(GLASS_COLOR);
        let stepped = *ev == propsheet::Event::Page(p, form::Event::Changed(GLASS_COLOR))
            && self.want.glass_custom.is_empty();
        let custom = match page.item(GLASS_COLOR).map(|i| &i.control) {
            Some(Control::Combo(c)) => c.selected + 1 == c.items.len(),
            _ => false,
        };
        if !custom || !(chosen || stepped) {
            return false;
        }
        let color = Color::parse(&self.want.glass_custom)
            .unwrap_or_else(|| appearancepage::glass(&self.want).color);
        self.color_dlg = Some((ColorDialog::new(color, self.custom_colors), p, GLASS_COLOR));
        true
    }

    /// Keeps the Color dialog's custom colours `custom`. Before the start's read of the state
    /// file lands they are not written: the slots edited go onto its palette once it does.
    pub(crate) fn set_custom_colors(&mut self, custom: [Color; CUSTOM]) {
        if custom == self.custom_colors {
            return;
        }
        if let Some(edits) = &mut self.state_unread {
            let slots = edits
                .colors
                .iter_mut()
                .zip(custom.iter().zip(&self.custom_colors));
            for (edited, (new, old)) in slots {
                *edited |= new != old;
            }
        } else {
            self.keep_state(|e| e.custom_colors(&custom));
        }
        self.custom_colors = custom;
    }

    pub(crate) fn color_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((d, p, id)) = &mut self.color_dlg else {
            return Reply::none();
        };
        let (p, id) = (*p, *id);
        let out = d.event(&ev, ctx);
        let custom = d.dlg.custom;
        self.set_custom_colors(custom);
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Cancel => {
                self.color_dlg = None;
                if id == GLASS_COLOR {
                    crate::pages::write_form(&mut self.sheet.pages[p], &self.want);
                }
                Reply::redraw_all()
            }
            Outcome::Ok(c) => {
                self.color_dlg = None;
                if id == GLASS_COLOR {
                    let hex = format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b);
                    if crate::model::glass_swatch(&hex).is_none() {
                        self.want.glass_custom = hex.clone();
                    }
                    self.want.glass_color = hex;
                    crate::pages::write_form(&mut self.sheet.pages[p], &self.want);
                } else if let Some(Control::Color(b)) =
                    self.sheet.pages[p].item_mut(id).map(|i| &mut i.control)
                {
                    b.color = c;
                }
                self.sheet_event(propsheet::Event::Page(p, form::Event::Changed(id)));
                Reply::redraw_all()
            }
        }
    }
}
