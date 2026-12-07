//! A program's Font dialog: `reprisekit`'s [`fontdlg`] in a child window, the sample's renderer
//! kept in the picked family, and what the form's events mean for the host.

use crate::{Child, WinId};
use reprisekit::controls::fontdlg;
use reprisekit::controls::form::{self, Form};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{FontConfig, TextUnits};

/// What the dialog asked of its host after a form event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Cancel,
    /// OK on a valid pick: the host reads it with [`fontdlg::pick`] (or [`fontdlg::family`]).
    Accept,
    /// OK with a size that is not a whole number of points in `1..=MAX_PT`
    /// ([`fontdlg::MAX_PT`]); the size field has the keyboard.
    BadSize,
}

/// The sample's renderer and the family it was loaded for.
pub struct Sample {
    family: String,
    text: TextRenderer,
}

impl Sample {
    pub fn new(family: &str) -> Sample {
        Sample {
            family: family.to_string(),
            text: load(family),
        }
    }

    pub fn text(&self) -> &TextRenderer {
        &self.text
    }

    /// Loads the renderer again, for a face that landed late.
    pub fn reload(&mut self) {
        self.text = load(&self.family);
    }

    fn follow(&mut self, family: &str) {
        if self.family != family {
            *self = Sample::new(family);
        }
    }
}

fn load(family: &str) -> TextRenderer {
    TextRenderer::load(&FontConfig {
        family: vec![family.to_string()],
        antialias: true,
        ..FontConfig::default()
    })
}

/// The dialog's window, modal over its program's, at text size `units`.
pub fn child(id: WinId, units: TextUnits) -> Child {
    Child {
        id,
        title: reprisekit::kit_tr!("fontdlg-title"),
        size: units.size(fontdlg::CLIENT),
        fixed: true,
        modal: true,
    }
}

/// What `out`, a form event of the dialog `f`, means. A pick keeps the sample in its family; OK
/// on a dialog built by [`fontdlg::family_form`] reads only the family row.
pub fn outcome(f: &mut Form, sample: &mut Sample, out: form::Event) -> Outcome {
    let family_only = f.item(fontdlg::SIZE).is_none();
    match out {
        form::Event::Cancel | form::Event::Pressed(fontdlg::CANCEL) => Outcome::Cancel,
        form::Event::Default | form::Event::Pressed(fontdlg::OK) => {
            let picked = match family_only {
                true => fontdlg::family(f).is_some(),
                false => fontdlg::pick(f).is_some(),
            };
            match (picked, family_only || fontdlg::size(f).is_some()) {
                (true, _) => Outcome::Accept,
                (false, false) => {
                    fontdlg::retype_size(f);
                    Outcome::BadSize
                }
                (false, true) => Outcome::Redraw,
            }
        }
        form::Event::None => Outcome::None,
        ev => {
            fontdlg::follow(f, &ev);
            if let Some(family) = fontdlg::family(f) {
                sample.follow(&family);
            }
            Outcome::Redraw
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::fontdlg::{Pick, Style};

    fn families() -> Vec<String> {
        ["DejaVu Sans", "Tahoma"].map(String::from).to_vec()
    }

    fn pick(family: &str) -> Pick {
        Pick {
            family: family.into(),
            style: Style::Regular,
            size: 10,
        }
    }

    #[test]
    fn ok_with_a_bad_size_says_so_but_a_family_dialog_never_reads_it() {
        let mut sample = Sample::new("Tahoma");
        let mut f = fontdlg::form(&families(), &pick("Tahoma"));
        f.show_edit_text(fontdlg::SIZE, "");
        let ok = form::Event::Pressed(fontdlg::OK);
        assert_eq!(outcome(&mut f, &mut sample, ok), Outcome::BadSize);
        let mut only = fontdlg::family_form(&families(), "Tahoma");
        assert_eq!(outcome(&mut only, &mut sample, ok), Outcome::Accept);
        assert_eq!(fontdlg::family(&only).as_deref(), Some("Tahoma"));
    }

    #[test]
    fn a_row_picked_moves_the_sample_to_its_family() {
        let mut sample = Sample::new("Tahoma");
        let mut f = fontdlg::family_form(&families(), "Tahoma");
        f.select_list(fontdlg::FAMILY_LIST, Some(0));
        let ev = form::Event::Changed(fontdlg::FAMILY_LIST);
        assert_eq!(outcome(&mut f, &mut sample, ev), Outcome::Redraw);
        assert_eq!(sample.family, "DejaVu Sans");
        assert_eq!(
            outcome(&mut f, &mut sample, form::Event::Cancel),
            Outcome::Cancel
        );
    }
}
