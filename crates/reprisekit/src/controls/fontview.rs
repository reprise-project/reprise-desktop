//! The font viewer's window: Install or Remove, a face picker for a collection, the face's names,
//! where it is installed, and its sample ([`fontsample`]) in a well under them. The host reads the
//! file, installs it and removes it.

use crate::access::{Tree, accesskit::NodeId};
use crate::classic::widgets::BUTTON_H;
use crate::controls::fontsample;
use crate::controls::form::{Form, Item};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::fontfile::FaceNames;
use crate::text::{TextRenderer, escape_mnemonic};
use crate::theme::TextUnits;

pub const INSTALL: &str = "install";
pub const FACE: &str = "face";
pub const NAME: &str = "name";
pub const VERSION: &str = "version";
pub const COPYRIGHT: &str = "copyright";
pub const NOTE: &str = "note";

pub const CLIENT: (i32, i32) = (600, 512);

const MARGIN: i32 = 11;
const INSTALL_W: i32 = 112;
const FACE_LABEL_X: i32 = MARGIN + INSTALL_W + 16;
const FACE_X: i32 = FACE_LABEL_X + 36;
const RULE_Y: i32 = 44;
const NAME_Y: i32 = 54;
const LINE: i32 = 18;
/// The sample's well at 100%, with no [`NOTE`] over it.
const WELL: Rect = Rect {
    x: MARGIN,
    y: NAME_Y + 3 * LINE + 8,
    width: CLIENT.0 - 2 * MARGIN,
    height: CLIENT.1 - (NAME_Y + 3 * LINE + 8) - MARGIN,
};

/// Where the shown face stands with the user's fonts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// Not installed: Install is live.
    No,
    /// Being copied and cached.
    Running,
    /// In the user's fonts folder: the button removes it.
    User,
    /// Being moved to the Recycle Bin.
    Removing,
    /// In the Recycle Bin, and the file shown was the installed one.
    Removed,
    /// The removal failed, for this reason; Remove is live again.
    Kept(String),
    /// Installed for every user, under a system fonts folder.
    System,
    /// In a folder the user's fonts folder links to: another folder's file, so not removed here.
    Linked,
    /// The copy failed, for this reason; Install is live again.
    Failed(String),
}

impl Install {
    fn label(&self) -> String {
        match self {
            Install::No | Install::Failed(_) => tr!("fontview-install"),
            Install::Running => tr!("fontview-installing"),
            Install::User | Install::Kept(_) => tr!("fontview-remove"),
            Install::Removing => tr!("fontview-removing"),
            Install::Removed => tr!("fontview-removed"),
            Install::System => tr!("fontview-installed-system"),
            Install::Linked => tr!("fontview-installed-linked"),
        }
    }

    /// The line under the names, if the state has one.
    fn note(&self) -> Option<String> {
        match self {
            Install::No | Install::Running | Install::Removing => None,
            Install::User => Some(tr!("fontview-note-user")),
            Install::Removed => Some(tr!("fontview-note-removed")),
            Install::System => Some(tr!("fontview-note-system")),
            Install::Linked => Some(tr!("fontview-note-linked")),
            Install::Failed(why) => Some(tr!("fontview-failed", why = why.as_str())),
            Install::Kept(why) => Some(tr!("fontview-remove-failed", why = why.as_str())),
        }
    }

    pub fn installs(&self) -> bool {
        matches!(self, Install::No | Install::Failed(_))
    }

    pub fn removes(&self) -> bool {
        matches!(self, Install::User | Install::Kept(_))
    }
}

/// The window's form for face `picked` of `faces` (none: a file that is no font), the button as
/// `install` sets it. Remove starts with no focus, so an Enter meant for something else leaves the
/// font.
pub fn form(faces: &[FaceNames], picked: usize, install: &Install) -> Form {
    let installs = install.installs() && !faces.is_empty();
    let mut items = vec![Item::button(
        INSTALL,
        Rect::new(MARGIN, MARGIN, INSTALL_W, BUTTON_H),
        &install.label(),
        installs || install.removes(),
        installs,
    )];
    if faces.len() > 1 {
        let titles: Vec<String> = faces.iter().map(FaceNames::title).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        items.push(Item::label_at(
            "facelabel",
            FACE_LABEL_X,
            MARGIN + 5,
            34,
            &tr!("fontview-face"),
        ));
        let mut combo = Item::combo(
            FACE,
            FACE_X,
            MARGIN + 1,
            CLIENT.0 - MARGIN - FACE_X,
            &titles,
            8,
        );
        if let crate::controls::form::Control::Combo(c) = &mut combo.control {
            c.selected = picked.min(faces.len() - 1);
        }
        items.push(combo);
    }
    items.push(Item::new(
        "rule",
        Rect::new(0, RULE_Y, CLIENT.0, 2),
        crate::controls::form::Control::Separator,
    ));
    let w = CLIENT.0 - 2 * MARGIN;
    let line = |id, row: i32, text: String| {
        Item::label_at(id, MARGIN, NAME_Y + row * LINE, w, &escape_mnemonic(&text))
    };
    match faces.get(picked) {
        Some(f) => {
            items.push(line(NAME, 0, f.title()));
            items.push(line(VERSION, 1, f.version.clone()));
            items.push(line(COPYRIGHT, 2, f.copyright.clone()));
            items.extend(install.note().map(|note| line(NOTE, 3, note)));
        }
        None => items.push(line(NAME, 0, tr!("fontview-this-file-is-not-a-font"))),
    }
    let mut f = Form::new(items);
    if install.removes() {
        f.set_focus(None);
    }
    f
}

/// The sample's well under the names of form `f` grown by `u`, filling the `client` (logical px)
/// the screen gave the window down to its margins, at `s` device px per unit.
pub fn well(f: &Form, u: TextUnits, (w, h): (i32, i32), s: i32) -> Rect {
    let down = if f.item(NOTE).is_some() { LINE } else { 0 };
    let r = u.rect(Rect::new(WELL.x, WELL.y + down, WELL.width, WELL.height));
    Rect::new(r.x, r.y, (w - 2 * r.x).max(0), (h - r.y - r.x).max(0)).scaled(s)
}

/// Draw the window over all of `c`: its face, `form`, and `sample` in the well.
pub fn draw(
    c: &mut Canvas,
    p: &Paint,
    text: &TextRenderer,
    px: u32,
    f: &Form,
    sample: Option<&TextRenderer>,
) {
    let s = p.s.max(1);
    c.fill_rect(c.bounds(), p.cs.button_face);
    crate::controls::form::draw(c, text, p, f, true, px);
    if let Some(sample) = sample {
        let client = (c.width as i32 / s, c.height as i32 / s);
        fontsample::draw(c, p, text, px, sample, well(f, p.text, client, s));
    }
}

/// The window's nodes in its `client`: the form's, then the sample named for the face `title`.
/// Returns the focused node.
pub fn access(
    tree: &mut Tree,
    parent: NodeId,
    f: &Form,
    client: (i32, i32),
    text: &TextRenderer,
    px: u32,
    title: &str,
) -> Option<NodeId> {
    let focus = f.access(tree, parent, text, px);
    fontsample::access(tree, parent, title, well(f, f.units(), client, 1));
    focus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::form::{Control, Event, Key};
    use crate::interface::Interface;
    use crate::interfaces;
    use crate::theme::Theme;

    fn faces() -> Vec<FaceNames> {
        ["Regular", "Bold"]
            .iter()
            .enumerate()
            .map(|(i, style)| FaceNames {
                index: i as u32,
                family: "Tahoma".into(),
                style: style.to_string(),
                full_name: format!("Tahoma {style}"),
                postscript: format!("Tahoma-{style}"),
                version: "Version 5.00".into(),
                copyright: "Copyright & 2024 Sample".into(),
            })
            .collect()
    }

    fn button(f: &Form) -> (String, bool) {
        match &f.item(INSTALL).expect("Install").control {
            Control::Button { label, enabled, .. } => (label.clone(), *enabled),
            _ => unreachable!(),
        }
    }

    #[test]
    fn install_reads_where_the_face_stands() {
        let all = faces();
        let one = &all[..1];
        assert_eq!(
            button(&form(one, 0, &Install::No)),
            ("&Install".into(), true)
        );
        assert!(!button(&form(one, 0, &Install::Running)).1);
        assert_eq!(
            button(&form(one, 0, &Install::User)),
            ("&Remove".into(), true)
        );
        assert!(!button(&form(one, 0, &Install::Removing)).1);
        assert_eq!(
            button(&form(one, 0, &Install::Removed)),
            ("Removed".into(), false)
        );
        assert_eq!(
            button(&form(one, 0, &Install::System)),
            ("Installed (system)".into(), false)
        );
        assert_eq!(
            button(&form(one, 0, &Install::Linked)),
            ("Installed (linked)".into(), false)
        );
        let failed = form(one, 0, &Install::Failed("disk full".into()));
        assert!(button(&failed).1);
        let note = |f: &Form| match &f.item(NOTE).expect("a note").control {
            Control::Label { text, .. } => text.clone(),
            _ => unreachable!(),
        };
        assert!(note(&failed).ends_with("disk full"));
        let kept = form(one, 0, &Install::Kept("no Recycle Bin".into()));
        assert_eq!(button(&kept), ("&Remove".into(), true));
        assert!(note(&kept).ends_with("no Recycle Bin"));
        assert!(note(&form(one, 0, &Install::System)).contains("package"));
        assert!(note(&form(one, 0, &Install::Linked)).contains("links to"));
        assert!(
            !button(&form(&[], 0, &Install::No)).1,
            "no font, no Install"
        );
    }

    #[test]
    fn enter_installs_at_once_and_removes_only_from_the_focused_button() {
        let enter = |install| form(&faces()[..1], 0, &install).key(Key::Enter);
        assert_eq!(enter(Install::No), Event::Pressed(INSTALL));
        assert_eq!(enter(Install::User), Event::Default, "no button focused");
        let mut f = form(&faces()[..1], 0, &Install::User);
        f.key(Key::Tab { back: false });
        assert_eq!(f.key(Key::Enter), Event::Pressed(INSTALL));
    }

    #[test]
    fn a_collection_picks_its_face_and_a_single_face_has_no_picker() {
        let all = faces();
        let f = form(&all, 1, &Install::No);
        assert_eq!(f.combo_selected(FACE), Some(1));
        assert!(matches!(
            &f.item(NAME).unwrap().control,
            Control::Label { text, .. } if text == "Tahoma Bold"
        ));
        assert!(form(&all[..1], 0, &Install::No).item(FACE).is_none());
        assert!(matches!(
            &f.item(COPYRIGHT).unwrap().control,
            Control::Label { text, .. } if text == "Copyright && 2024 Sample"
        ));
    }

    #[test]
    fn a_cut_copyright_tips_its_whole_text() {
        let long = "Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved. Copyright (c) 2006 \
                    by Tavmjong Bah. All Rights Reserved. DejaVu changes are in public domain";
        let mut all = faces();
        all[0].copyright = long.into();
        let mut f = form(&all[..1], 0, &Install::No);
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(&mut c, &theme.paint(), &text, theme.fonts.size_px, &f, None);
        f.motion(MARGIN + 20, NAME_Y + 2 * LINE + 6, None);
        assert!(f.tip_tick(), "the cut copyright tips");
        assert_eq!(f.label_tip().as_deref(), Some(long));
    }

    #[test]
    fn the_window_fits_its_text_under_every_interface() {
        let over = interfaces::form_overflows(|_, _, _| {
            let states = [
                Install::System,
                Install::Linked,
                Install::User,
                Install::Removing,
                Install::Removed,
            ];
            (states.iter())
                .map(|i| (format!("Font {i:?}"), form(&faces(), 0, i)))
                .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    use crate::pins::fnv;

    fn looks() -> Vec<(String, Theme)> {
        let mut out = vec![
            ("Classic".to_string(), Theme::default()),
            (
                "Blue".to_string(),
                interfaces::blue_theme(crate::blue::Variant::ALL[0]),
            ),
        ];
        for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
            let g = crate::glass::Settings {
                mode,
                ..Default::default()
            };
            let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            out.push((format!("Glass {mode:?}"), t));
        }
        out
    }

    #[test]
    fn font_viewer_pins_at_scale_1_and_2() {
        let dir = crate::pins::fonts();
        let sample = TextRenderer::from_file(&dir.join("tahoma.ttf"), 0).expect("Tahoma");
        let all = faces();
        let states = [
            ("installable", form(&all[..1], 0, &Install::No)),
            ("collection system", form(&all, 1, &Install::System)),
            ("removable", form(&all[..1], 0, &Install::User)),
        ];
        let mut got = Vec::new();
        for (name, base) in looks() {
            for (state, f) in &states {
                for s in [1, 2] {
                    let theme = base.scaled(s);
                    let text = TextRenderer::load(&theme.fonts);
                    let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
                    draw(
                        &mut c,
                        &theme.paint(),
                        &text,
                        theme.fonts.size_px,
                        f,
                        Some(&sample),
                    );
                    got.push((format!("{name} {state} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("font_viewer", &got);
    }

    #[test]
    fn at_200_percent_in_a_client_the_screen_holds_short_the_sample_box_ends_inside_it() {
        let dir = crate::pins::fonts();
        let sample = TextRenderer::from_file(&dir.join("tahoma.ttf"), 0).expect("Tahoma");
        let theme = Theme::default().with_form_text(200);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let f = form(&faces()[..1], 0, &Install::No);
        let (w, h) = (1100, 812);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(&mut c, &p, &text, theme.fonts.size_px, &f, Some(&sample));
        let face = p.cs.button_face.argb();
        let margin = theme.text.len(MARGIN);
        let row_is_face = |y: i32| (0..w).all(|x| c.get(x, y) == face);
        let top = theme.text.len(WELL.y);
        let col_is_face = |x: i32| (top..h).all(|y| c.get(x, y) == face);
        assert!(
            (h - margin..h).all(row_is_face) && (w - margin..w).all(col_is_face),
            "a {margin} px margin under and right of the box"
        );
        assert!(!row_is_face(h - margin - 1), "the box's bottom edge shows");
        assert!(!col_is_face(w - margin - 1), "the box's right edge shows");
    }
}
