//! A colour button's Other...: the Color dialog on the button's colour, whose OK sets it as a
//! swatch pick would. The custom colours are kept in the state file.

use crate::SettingsApp;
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
        } else if let Some(path) = &self.state_path {
            crate::winstate::save_custom_colors(path, &custom);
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
                Reply::redraw_all()
            }
            Outcome::Ok(c) => {
                self.color_dlg = None;
                if let Some(Control::Color(b)) =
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
