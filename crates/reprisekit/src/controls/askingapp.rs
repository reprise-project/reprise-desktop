//! Who asks, on every question for a permission: the name a program gives itself, which stands in
//! the question's sentence, and under that in small print the app id the system knows it by. A
//! program picks its name, so nothing it sends gets into the id's line or into small print.

use crate::controls::form::Item;
use crate::text::{Visible, escape_mnemonic, shown_exact};

pub const APP_ID: &str = "app-id";
const NAME_CHARS: usize = 40;
/// How many characters at its end an app id cut to fit its line keeps.
const ID_END: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AskingApp {
    /// "" where nothing names it.
    pub name: String,
    /// "" where the system knows none.
    pub id: String,
}

impl AskingApp {
    /// The name for a sentence: one line without direction marks, a long one ending in "...".
    pub fn said(&self) -> String {
        let mut visible = Visible::default();
        let spaced = self.name.chars().map(|c| if c.is_control() { ' ' } else { c });
        let line: String = spaced.flat_map(|c| visible.take(c)).collect();
        crate::elide::cut_to(line.trim(), NAME_CHARS).into()
    }

    /// The app id with what draws nothing escaped. None without one, and where it is the name and
    /// `sentence`, as it draws, holds it whole.
    pub(crate) fn id_under(&self, sentence: &str) -> Option<String> {
        let id = shown_exact(&self.id);
        let said = self.name == self.id && sentence.contains(&id);
        (!id.is_empty() && !said).then_some(id)
    }

    /// The small print's line under `sentence`, from (`x`, `y`) and `w` wide at 100%.
    pub fn line(&self, sentence: &str, (x, y): (i32, i32), w: i32) -> Option<Item> {
        let id = self.id_under(sentence)?;
        let line = Item::label_at(APP_ID, x, y, w, &escape_mnemonic(&id));
        Some(line.keeps(kept_end(&id)).small_print().named(id_said(&id)))
    }
}

/// The sentence a reader hears for the line of `id`: small print has no sound. Its words before the
/// id are longer than [`NAME_CHARS`], so no name holds them.
pub(crate) fn id_said(id: &str) -> String {
    tr!("askingapp-id", id = id)
}

/// The bytes at the end of `id` that a cut keeps.
pub(crate) fn kept_end(id: &str) -> usize {
    id.char_indices().nth_back(ID_END - 1).map_or(id.len(), |(at, _)| id.len() - at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::form::{Form, draw_on_face};
    use crate::interface::Interface;
    use crate::raster::Canvas;
    use crate::text::TextRenderer;

    const EVIL: &str = "com.evil.App";

    fn app(name: &str, id: &str) -> AskingApp {
        AskingApp { name: name.into(), id: id.into() }
    }

    #[test]
    fn no_name_hides_the_id_or_turns_the_sentence_round() {
        let long = format!("org.good.App.{}.evil", "a".repeat(230));
        let rows = [
            (app("Firefox", "org.mozilla.firefox"), "Firefox", Some("org.mozilla.firefox")),
            (app("A\norg.good.App\r\u{2028}", EVIL), "A org.good.App", Some(EVIL)),
            (app("\u{202e}xoferiF\u{2066}\u{200b}", EVIL), "xoferiF", Some(EVIL)),
            (app(EVIL, "com.evil.\u{200b}App"), EVIL, Some(r"com.evil.\u{200b}App")),
            (app(&format!("not {EVIL}"), EVIL), "not com.evil.App", Some(EVIL)),
            (app("\u{200b}\n", EVIL), "", Some(EVIL)),
            (app(EVIL, EVIL), EVIL, None),
            (app(&id_said(EVIL), EVIL), "The system knows this program by the...", Some(EVIL)),
            (app(&long, &long), "org.good.App.aaaaaaaaaaaaaaaaaaaaaaaa...", Some(&long)),
            (app("", ""), "", None),
        ];
        for (app, said, id) in rows {
            assert_eq!(app.said(), said, "{app:?}");
            let sentence = format!("{said} wants to see your screen.");
            assert_eq!(app.id_under(&sentence).as_deref(), id, "{app:?}");
        }
    }

    /// `app`'s line under a sentence, 200 px wide.
    fn form(app: &AskingApp) -> Form {
        let sentence = format!("{} wants your screen.", app.said());
        let line = app.line(&sentence, (6, 17), 200).expect("its line");
        Form::new(vec![Item::label_at("sentence", 6, 4, 200, &sentence), line])
    }

    #[test]
    fn a_reader_hears_the_question_and_then_the_whole_id_that_the_line_cuts_in_its_middle() {
        use crate::access::{ROOT, Tree, accesskit::Role};
        let id = format!("org.good.App.{}.evil", "a".repeat(230));
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut tree = Tree::window("T", (212, 34));
        let mut f = form(&app("Good", &id));
        f.set_question(&["sentence", APP_ID]);
        f.access(&mut tree, ROOT, &text, 11);
        let window = tree.get(ROOT).unwrap();
        let line = format!("The system knows this program by the app ID {id}.");
        assert!(tree.find(Role::Label, &line).is_some());
        assert_eq!(window.role(), Role::AlertDialog);
        let whole = format!("Good wants your screen.\n{line}");
        assert_eq!(window.description(), Some(whole.as_str()));
    }

    #[test]
    fn the_id_line_pins_its_pixels() {
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for (pct, s) in [(100, 1), (100, 2), (200, 1)] {
                let theme = crate::interfaces::theme_for(i).with_form_text(pct).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let long = format!("org.good.App.{}.evil", "a".repeat(230));
                for (what, app) in
                    [("whole", app("Firefox", "org.mozilla.firefox")), ("cut", app("Good", &long))]
                {
                    let (w, h) = theme.text.size((212, 34));
                    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                    draw_on_face(&mut c, &text, &theme.paint(), &form(&app), theme.fonts.size_px);
                    got.push((format!("{i:?} {what} {pct} x{s}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("asking_app", &got);
    }
}
