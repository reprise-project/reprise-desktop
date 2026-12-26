//! A program's Font dialog: `reprisekit`'s [`fontdlg`] in a child window.

use crate::{Child, WinId};
use reprisekit::controls::fontdlg;
use reprisekit::controls::form::{self, Form};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{FontConfig, TextUnits};
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Cancel,
    /// OK on a valid pick: the host reads it with [`fontdlg::pick`] (or [`fontdlg::family`]).
    Accept,
    /// Why OK was refused: a font that is not listed or a size out of range. Its field has the
    /// keyboard.
    Refused(String),
}

pub struct Sample {
    family: String,
    text: TextRenderer,
}

impl Sample {
    pub fn new(family: &str) -> Sample {
        Sample { family: family.to_string(), text: load(family) }
    }

    pub fn text(&self) -> &TextRenderer {
        &self.text
    }

    /// For a face that landed late.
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

pub fn child(id: WinId, units: TextUnits) -> Child {
    Child::modal(id, reprisekit::kit_tr!("fontdlg-title"), units.size(fontdlg::CLIENT))
}

/// A pick keeps the sample in its family; OK on a dialog built by [`fontdlg::family_form`] reads
/// only the family row.
pub fn outcome(f: &mut Form, sample: &mut Sample, out: form::Event) -> Outcome {
    let family_only = f.item(fontdlg::SIZE).is_none();
    match out {
        form::Event::Cancel | form::Event::Pressed(form::CANCEL) => Outcome::Cancel,
        form::Event::Default | form::Event::Pressed(form::OK) => {
            if let Some(font) = fontdlg::unlisted_family(f) {
                fontdlg::retype(f, fontdlg::FAMILY);
                return Outcome::Refused(tr!("font-not-listed", font = font));
            }
            if !family_only && fontdlg::size(f).is_none() {
                fontdlg::retype(f, fontdlg::SIZE);
                return Outcome::Refused(tr!("font-size-range", max = fontdlg::MAX_PT));
            }
            match fontdlg::family(f) {
                Some(_) => Outcome::Accept,
                None => Outcome::Redraw,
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
        Pick { family: family.into(), style: Style::Regular, size: 10 }
    }

    #[test]
    fn ok_on_a_font_that_is_not_listed_or_a_bad_size_says_so_and_a_name_begun_is_taken() {
        let mut sample = Sample::new("Tahoma");
        let mut f = fontdlg::form(&families(), &pick("Tahoma"));
        f.show_edit_text(fontdlg::SIZE, "");
        let ok = form::Event::Pressed(form::OK);
        let why = |out| match out {
            Outcome::Refused(why) => why,
            out => panic!("{out:?}"),
        };
        let said = why(outcome(&mut f, &mut sample, ok));
        assert_eq!(said, "Type a whole number of points from 1 to 400.");
        let mut only = fontdlg::family_form(&families(), "Tahoma");
        assert_eq!(outcome(&mut only, &mut sample, ok), Outcome::Accept);
        assert_eq!(fontdlg::family(&only).as_deref(), Some("Tahoma"));
        only.show_edit_text(fontdlg::FAMILY, "Tahomaz");
        let said = why(outcome(&mut only, &mut sample, ok));
        assert_eq!(said, "There is no font named Tahomaz. Pick one from the list.");
        assert_eq!(only.focus(), only.index_of(fontdlg::FAMILY));
        only.show_edit_text(fontdlg::FAMILY, " tah");
        assert_eq!(outcome(&mut only, &mut sample, ok), Outcome::Accept);
    }

    #[test]
    fn a_row_picked_moves_the_sample_to_its_family() {
        let mut sample = Sample::new("Tahoma");
        let mut f = fontdlg::family_form(&families(), "Tahoma");
        f.select_list(fontdlg::FAMILY_LIST, Some(0));
        let ev = form::Event::Changed(fontdlg::FAMILY_LIST);
        assert_eq!(outcome(&mut f, &mut sample, ev), Outcome::Redraw);
        assert_eq!(sample.family, "DejaVu Sans");
        assert_eq!(outcome(&mut f, &mut sample, form::Event::Cancel), Outcome::Cancel);
    }
}
