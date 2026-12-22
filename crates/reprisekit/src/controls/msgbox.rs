//! The message box, sized to its content, laid out in client
//! coordinates for 100% text: text measured at a grown size is reserved at
//! the 100% width that grows to fit it.
//!
//! One control serves both the one-button information box and the
//! three-button "save the changes?" prompt: the button list is a `Vec`.

use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_PAD, BUTTON_W, LINE_H, SHIELD_LEAD};
use crate::controls::form::{BAND_ABOVE, Form, Item};
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::TextUnits;

mod message;
pub use message::{List, Message, Reason, cut};

/// The first button's id. A one-button box is an OK box.
pub const OK: &str = "btn0";

/// Ids are fixed strings, so they come from a fixed table.
const BUTTON_IDS: [&str; 3] = ["btn0", "btn1", "btn2"];

/// The id of button `i`. Panics past the third: a box has at most three
/// (Yes / No / Cancel).
pub fn button_id(i: usize) -> &'static str {
    BUTTON_IDS
        .get(i)
        .unwrap_or_else(|| panic!("a box has at most three buttons, not {}", i + 1))
}

// Client coordinates.

/// Right margin after the text, and the left one without an icon.
const MARGIN_X: i32 = 8;
const ICON: i32 = 32;
/// The icon's 32x32 bounding box at 100%.
const ICON_XY: (i32, i32) = (11, 15);
/// From the icon's right edge to the text's ink.
const ICON_GAP: i32 = 19;
/// The text row's top: its ink centres on the icon's own centre (y 31),
/// and a `px+4` row centred there starts at 24.
const TEXT_Y: i32 = 24;
/// The OK button's top.
const BUTTON_Y: i32 = 64;
/// The client height of a one-line box.
const CLIENT_H: i32 = 98;
const MIN_W: i32 = 162;
/// The widest client width a box's text runs to before it wraps, at 100% text size.
pub const WRAP_W: i32 = 360;

/// What the box shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fields {
    /// May embed `\n`; each line is its own `LINE_H` row.
    pub text: String,
    /// The lists in `text` ([`Message::lists`]).
    pub lists: Vec<List>,
    /// 32x32, drawn at the left. `None` closes the column.
    pub icon: Option<Canvas>,
    /// Left to right.
    pub buttons: Vec<String>,
    /// Index into `buttons` of the default button (the one Enter presses
    /// and the ring marks): the first for most boxes, No for the file
    /// dialog's "already exists" prompt. The host maps `Event::Default` to it.
    pub default: usize,
    /// A reserved text height, for a box that keeps more room for its text
    /// than the text itself needs: Confirm Folder Delete holds a 51 px text
    /// box however short the folder's name is (the compositor's
    /// `src/dialog.rs::confirm_delete` passes the same 51). `None` sizes
    /// the box to its own lines.
    pub min_text_h: Option<i32>,
    /// The narrowest client width as drawn, for a caption title wider than the text
    /// and buttons ([`crate::look::caption_fit`]); 0 sizes the box to them.
    pub min_w: i32,
    /// The widest client width as drawn that the screen leaves, 0 for no limit. The text wraps
    /// at [`WRAP_W`] at the text size, or here where that is narrower.
    pub max_w: i32,
    /// The tallest client height as drawn that the work area leaves, 0 for no limit. A box that
    /// would be taller leaves out items of its `lists` and counts them; a text still too tall
    /// after that loses rows before its last one.
    pub max_h: i32,
    /// The buttons, by index, that wear the administrator shield before their label: those
    /// whose action asks for an administrator.
    pub shield: [bool; 3],
}

/// The client width as drawn that a box's text wraps within at text size `u`: [`WRAP_W`] at that
/// size, or `max_w` where the screen leaves less.
fn wrap_w(max_w: i32, u: TextUnits) -> i32 {
    let cap = u.len(WRAP_W);
    match max_w {
        0 => cap,
        screen => screen.min(cap),
    }
}

/// The rows the text takes: each `\n` line, wrapped at its spaces where [`wrap_w`] leaves its
/// ink too little room, and no more of them than [`Fields::max_h`] leaves room for.
fn lines(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> Vec<String> {
    let (tx, step) = text_x(f);
    let room = (wrap_w(f.max_w, u) - u.len(tx) - step - u.len(MARGIN_X)).max(1);
    let text = text.lang_of(&f.text);
    let wrapped = |body: &str| {
        let mut out = Vec::new();
        for line in body.split('\n') {
            if text.ink_reach(line, false, px) > room {
                let wrapped = crate::text::wrap(text, line, room, px);
                out.extend(wrapped.into_iter().map(String::from));
            } else {
                out.push(line.to_string());
            }
        }
        out
    };
    let most = most_rows(f, u);
    // Counting line breaks first spares measuring every name of a long list.
    let fit = |t: &str| t.split('\n').count() <= most && wrapped(t).len() <= most;
    let fewer = cut(&f.text, &f.lists, fit);
    let body = fewer.as_deref().unwrap_or(&f.text);
    let last = wrapped(last_line(body)).len();
    rows_within(wrapped(body), last, most, text, room, px)
}

/// The line that ends `body`, whose rows [`rows_within`] keeps.
pub(super) fn last_line(body: &str) -> &str {
    body.rsplit('\n').next().unwrap_or_default()
}

/// `rows` without the ones before the `last` that are past `most`, the row above the cut ending in
/// an ellipsis within `room`. The last line's rows stay: it counts what a list leaves out, asks
/// the question or gives the reason. One too tall for that keeps its last row.
pub(super) fn rows_within(
    mut rows: Vec<String>,
    last: usize,
    most: usize,
    text: &TextRenderer,
    room: i32,
    px: u32,
) -> Vec<String> {
    if rows.len() > most {
        let last = if last < most { last } else { most.min(2) - 1 };
        let kept = rows.split_off(rows.len() - last);
        rows.truncate(most - last);
        if let Some(end) = rows.last_mut() {
            *end = text.ellipsize(&format!("{end}..."), room, false, px).into();
        }
        rows.extend(kept);
    }
    rows
}

/// The most rows of text a box no taller than [`Fields::max_h`] holds, at least one.
fn most_rows(f: &Fields, u: TextUnits) -> usize {
    match f.max_h {
        0 => usize::MAX,
        h => ((u.within(h) - CLIENT_H) / LINE_H + 1).max(1) as usize,
    }
}

/// The height `n` rows of text take: one row a line, never less than `min_text_h`.
fn block_h(f: &Fields, n: usize) -> i32 {
    (n as i32 * LINE_H).max(f.min_text_h.unwrap_or(0))
}

/// How much taller than a one-line box `n` rows make it.
fn extra_h(f: &Fields, n: usize) -> i32 {
    (block_h(f, n) - LINE_H).max(0)
}

/// The text column's left edge as laid out at 100%, and how many px past it the text starts at
/// any text size: beside an icon the column starts at the icon's left edge and steps past the
/// icon and the gap, which keep their size.
fn text_x(f: &Fields) -> (i32, i32) {
    if f.icon.is_some() {
        (ICON_XY.0, ICON + ICON_GAP)
    } else {
        (MARGIN_X, 0)
    }
}

/// The 100% rect the icon is laid out at: it moves down as far as the first line's centre does.
fn icon_rect(u: TextUnits, px: u32) -> Rect {
    let row = u.base_px(px) as i32 + 4;
    let centre = |u: TextUnits| (u.len(TEXT_Y) + u.len(TEXT_Y + row)) / 2;
    let y = u.design(ICON_XY.1 + centre(u) - centre(TextUnits::ONE));
    Rect::new(ICON_XY.0, y, ICON, ICON)
}

/// Each button's width at 100%: `BUTTON_W`, or wider for a label, and its shield, that need it.
fn button_ws(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> Vec<i32> {
    (f.buttons.iter().enumerate())
        .map(|(i, l)| {
            let ink = text.measure(&l.replace('&', ""), false, px);
            let shield = i32::from(shielded(f, i)) * SHIELD_LEAD;
            BUTTON_W.max(u.design(ink) + 2 * BUTTON_PAD + shield)
        })
        .collect()
}

fn shielded(f: &Fields, i: usize) -> bool {
    f.shield.get(i).copied().unwrap_or(false)
}

/// The width of a row of buttons `ws` wide, `BUTTON_GAP` apart. `client` and
/// `form` both need this to agree, or the box's computed size and its
/// drawn layout drift apart.
fn button_row_w(ws: &[i32]) -> i32 {
    ws.iter().sum::<i32>() + (ws.len() as i32 - 1).max(0) * BUTTON_GAP
}

/// Makes the window `tree` describes an alert dialog, as a message box's is.
pub fn alert(tree: &mut crate::access::Tree) {
    if let Some(root) = tree.get_mut(crate::access::ROOT) {
        root.set_role(crate::access::accesskit::Role::AlertDialog);
    }
}

/// The client size this box needs at 100%, for text set at `px` that grows by `u`: wide enough
/// for its widest line's ink ([`TextRenderer::ink_reach`]), its button row and `min_w`, and tall enough for every line of text (one
/// line keeps `CLIENT_H`; each embedded `\n` or wrap adds one `LINE_H`, and a `min_text_h` box
/// keeps its reserved rows whatever the text is). The window is `u.size` of it.
pub fn client(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> (i32, i32) {
    let lines = lines(f, text, px, u);
    let body = text.lang_of(&f.text);
    let widest = lines
        .iter()
        .map(|l| body.ink_reach(l, false, px))
        .max()
        .unwrap_or(0);
    let (tx, step) = text_x(f);
    let msg = u.design(u.len(tx) + step + widest) + MARGIN_X;
    let row = MARGIN_X * 2 + button_row_w(&button_ws(f, text, px, u));
    (
        msg.max(row).max(MIN_W).max(u.design(f.min_w)),
        CLIENT_H + extra_h(f, lines.len()),
    )
}

/// Build the box over the size `client` reports. Panics on a fourth
/// button, through [`button_id`].
pub fn form(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> Form {
    let (w, _) = client(f, text, px, u);
    let (tx, step) = text_x(f);
    let lines = lines(f, text, px, u);
    let extra = extra_h(f, lines.len());
    let mut items = Vec::new();
    if let Some(icon) = &f.icon {
        items.push(Item::picture("icon", icon_rect(u, px), Some(icon.clone())));
    }
    // A reserved-height box top-aligns its rows, so it draws
    // through `Lines` like a multi-line message rather than through the
    // vertically centred single `Label` row.
    let text_item = if lines.len() > 1 || f.min_text_h.is_some() {
        Item::lines(
            "text",
            Rect::new(tx, TEXT_Y, w - tx - MARGIN_X, block_h(f, lines.len())),
            &lines.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    } else {
        Item::label(
            "text",
            Rect::new(tx, TEXT_Y, w - tx - MARGIN_X, u.base_px(px) as i32 + 4),
            &crate::text::escape_mnemonic(&f.text),
        )
    };
    items.push(text_item.indent_px(step));
    // The row is centred as a block, so one button sits in the middle and
    // three sit together. A taller message pushes the row down by the
    // same lines it grew by.
    let button_y = BUTTON_Y + extra;
    let ws = button_ws(f, text, px, u);
    let mut x = (w - button_row_w(&ws)) / 2;
    for (i, (label, bw)) in f.buttons.iter().zip(ws).enumerate() {
        let button = Item::button(
            button_id(i),
            Rect::new(x, button_y, bw, BUTTON_H),
            label,
            true,
            i == f.default,
        );
        items.push(match shielded(f, i) {
            true => button.shielded(),
            false => button,
        });
        x += bw + BUTTON_GAP;
    }
    // The default button has the focus, so Space presses the same button
    // Enter does.
    let mut form = Form::new(items);
    form.focus_id(button_id(f.default));
    let band_y = button_y - BAND_ABOVE;
    form.band = Some(Rect::new(0, band_y, w, CLIENT_H + extra - band_y));
    form
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::form::Control;
    use crate::raster::Canvas;
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, Theme};

    fn rend() -> (TextRenderer, u32) {
        let text = TextRenderer::load(&FontConfig::default());
        let px = Theme::default().fonts.size_px;
        (text, px)
    }
    fn notfound() -> Fields {
        Fields {
            text: "Cannot find \"zzzzq\"".into(),
            icon: Some(Canvas::new(32, 32)),
            buttons: vec!["OK".into()],
            default: 0,
            ..Default::default()
        }
    }

    #[test]
    fn a_one_line_message_shows_its_ampersand_with_no_access_key() {
        let (text, px) = rend();
        let f = form(
            &Fields {
                text: "Are you sure you want to delete 'R&D notes.txt'?".into(),
                ..notfound()
            },
            &text,
            px,
            TextUnits::ONE,
        );
        let Control::Label { text: label, .. } = &f.item("text").unwrap().control else {
            panic!("a one-line message is a label");
        };
        assert_eq!(
            crate::text::split_mnemonic(label),
            (
                "Are you sure you want to delete 'R&D notes.txt'?".to_string(),
                None
            )
        );
    }

    /// Confirm Folder Delete keeps four rows of text whatever the
    /// question is: the box grows to the reserved height rather than to
    /// its lines, and the buttons move down with it.
    #[test]
    fn a_reserved_text_height_grows_the_box_past_its_lines() {
        const FOLDER_TEXT_H: i32 = 51;
        let (text, px) = rend();
        let mut tall = notfound();
        tall.min_text_h = Some(FOLDER_TEXT_H);
        let plain_h = client(&notfound(), &text, px, TextUnits::ONE).1;
        assert_eq!(
            client(&tall, &text, px, TextUnits::ONE).1,
            plain_h + FOLDER_TEXT_H - LINE_H
        );
        let f = form(&tall, &text, px, TextUnits::ONE);
        let row = f.item("text").expect("the text row exists");
        assert_eq!(row.rect.height, FOLDER_TEXT_H);
        assert!(
            matches!(row.control, Control::Lines(_)),
            "a reserved height top-aligns its rows"
        );
        assert_eq!(
            f.item(OK).expect("the OK button exists").rect.y,
            BUTTON_Y + FOLDER_TEXT_H - LINE_H
        );
    }

    /// A program draws its box on a canvas at the output's scale, the pen on the advances it was
    /// laid out by: a line that fills its column keeps its last glyph's ink at scale 1 and 2.
    #[test]
    fn a_line_that_fills_its_column_keeps_its_ink_at_scale_1_and_2() {
        use crate::interface::Interface;
        let texts = [
            "Cannot find \"zzzzq\". Make sure you typed the name correctly.",
            "The contents of the folder will not be deleted. You can restore this icon to the \
             desktop on the Background page of Reprise Settings.",
            "Are you sure you want to delete the Documents icon from the desktop?\nTo restore \
             it later, use the Background page of Reprise Settings.",
            "Launching it can change or delete your files. Allow it only if\nyou know where it \
             came from.",
        ];
        let mut cut = Vec::new();
        for family in ["Tahoma", "DejaVu Sans"] {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.into()],
                ..FontConfig::default()
            });
            if !text.has_face(family) {
                crate::pins::skipped(&format!("no {family} installed"));
                continue;
            }
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                for pct in [100, 125, 150] {
                    let theme = crate::interfaces::theme_for(i).with_text_size(pct);
                    let (u, px) = (theme.text, theme.fonts.size_px);
                    for t in texts {
                        let f = Fields {
                            text: t.into(),
                            ..notfound()
                        };
                        let (w, h) = u.size(client(&f, &text, px, u));
                        let box_ = form(&f, &text, px, u);
                        for s in [1, 2] {
                            let mut c = Canvas::with_scale(w as u32, h as u32, s);
                            let paint = theme.paint();
                            let ((), cuts) = crate::pins::clipped_ink(|| {
                                crate::controls::form::draw(&mut c, &text, &paint, &box_, false, px)
                            });
                            cut.extend(cuts.into_iter().map(|c| {
                                format!(
                                    "{family}, {}, {pct}% @{s}: {:?} {} rows, {} cols cut",
                                    i.as_str(),
                                    c.text,
                                    c.rows,
                                    c.cols
                                )
                            }));
                        }
                    }
                }
            }
        }
        assert!(cut.is_empty(), "{}", cut.join("\n"));
    }

    #[test]
    fn the_box_lays_out_on_its_grid() {
        crate::pins::fonts();
        const EXPECTED_ICON: (i32, i32) = (11, 15);
        const EXPECTED_OK: (i32, i32, i32, i32) = (44, 64, 75, 23);
        let (text, px) = rend();
        let f = form(&notfound(), &text, px, TextUnits::ONE);
        let icon = f.item("icon").expect("the icon slot is filled").rect;
        assert_eq!((icon.x, icon.y), EXPECTED_ICON);
        assert_eq!((icon.width, icon.height), (32, 32));
        let ok = f.item(OK).expect("the OK button exists").rect;
        assert_eq!((ok.x, ok.y, ok.width, ok.height), EXPECTED_OK);
        assert_eq!(ok.width, crate::classic::widgets::BUTTON_W);
    }

    #[test]
    fn a_label_wider_than_a_button_widens_its_button_and_the_row() {
        let (text, px) = rend();
        let f = Fields {
            buttons: vec!["Log In Anyway, Then Remember".into(), "Cancel".into()],
            ..notfound()
        };
        let form = form(&f, &text, px, TextUnits::ONE);
        let long = form.item(button_id(0)).expect("the first button").rect;
        let cancel = form.item(button_id(1)).expect("the second button").rect;
        assert!(long.width > BUTTON_W, "{}", long.width);
        assert_eq!(cancel.width, BUTTON_W);
        assert_eq!(cancel.x, long.x + long.width + BUTTON_GAP);
        assert!(client(&f, &text, px, TextUnits::ONE).0 >= long.width + BUTTON_W);
    }

    /// The box sizes to its text rather than to a fixed width, which is
    /// what lets one control serve "Cannot find" and the longer
    /// "save the changes?" prompt.
    #[test]
    fn the_box_grows_with_its_text() {
        let (text, px) = rend();
        let narrow = client(&notfound(), &text, px, TextUnits::ONE);
        let mut wordy = notfound();
        wordy.text = "Cannot find \"a considerably longer search string than that\"".into();
        let wide = client(&wordy, &text, px, TextUnits::ONE);
        assert!(wide.0 > narrow.0, "a longer message makes a wider box");
        assert_eq!(wide.1, narrow.1, "one line of text keeps the same height");
    }

    /// The single OK button is the default, and it is centred.
    #[test]
    fn one_button_is_centred_and_default() {
        let (text, px) = rend();
        let f = form(&notfound(), &text, px, TextUnits::ONE);
        let (w, _) = client(&notfound(), &text, px, TextUnits::ONE);
        let ok = f.item(OK).expect("the OK button exists").rect;
        let slack = (w - ok.width) / 2;
        assert!((ok.x - slack).abs() <= 1, "the lone button is centred");
        assert_eq!(f.default_button().map(|i| f.items[i].id), Some(OK));
    }

    /// Three buttons is the save prompt's shape. They share the row, in
    /// order, BUTTON_GAP apart, and the first is the default.
    #[test]
    fn three_buttons_share_the_row_in_order() {
        let (text, px) = rend();
        let prompt = Fields {
            text: "The text in the Untitled file has changed.".into(),
            icon: Some(Canvas::new(32, 32)),
            buttons: vec!["Yes".into(), "No".into(), "Cancel".into()],
            default: 0,
            ..Default::default()
        };
        let f = form(&prompt, &text, px, TextUnits::ONE);
        let r = |i: usize| f.item(button_id(i)).expect("the button exists").rect;
        assert_eq!(r(0).y, r(1).y, "the buttons share a row");
        assert_eq!(r(1).y, r(2).y);
        assert_eq!(r(1).x - r(0).right(), crate::classic::widgets::BUTTON_GAP);
        assert_eq!(r(2).x - r(1).right(), crate::classic::widgets::BUTTON_GAP);
        assert_eq!(
            f.default_button().map(|i| f.items[i].id),
            Some(button_id(0))
        );
    }

    /// The default button has the focus, so Space and Enter press the
    /// same button even when the default is not the first.
    #[test]
    fn space_and_enter_press_the_default_button() {
        use crate::controls::form::{Event, Key};
        let (text, px) = rend();
        let replace = Fields {
            text: "a.txt already exists.".into(),
            icon: None,
            buttons: vec!["Yes".into(), "No".into()],
            default: 1,
            ..Default::default()
        };
        let mut f = form(&replace, &text, px, TextUnits::ONE);
        assert_eq!(f.focus().map(|i| f.items[i].id), Some(button_id(1)));
        assert_eq!(f.key(Key::Space), Event::Pressed(button_id(1)));
        assert_eq!(f.key(Key::Enter), Event::Pressed(button_id(1)));
    }

    #[test]
    fn y_and_n_press_yes_and_no_bare_or_with_alt_and_no_keeps_the_focus() {
        use crate::controls::form::{Event, Key};
        let (text, px) = rend();
        let replace = Fields {
            text: "a.txt already exists.".into(),
            icon: None,
            buttons: vec![crate::tr!("yes"), crate::tr!("no")],
            default: 1,
            ..Default::default()
        };
        let presses = [
            (Key::Char('y'), button_id(0)),
            (Key::Char('N'), button_id(1)),
            (Key::Access('Y'), button_id(0)),
            (Key::Access('n'), button_id(1)),
        ];
        for (key, pressed) in presses {
            let mut f = form(&replace, &text, px, TextUnits::ONE);
            assert_eq!(f.focus().map(|i| f.items[i].id), Some(button_id(1)));
            assert_eq!(f.key(key.clone()), Event::Pressed(pressed), "{key:?}");
        }
    }

    /// The save-changes prompt embeds a second line with `\n`; the box
    /// grows one `LINE_H` taller to fit it, draws it as two rows through
    /// `Control::Lines` rather than one squashed `Control::Label` row,
    /// and the button row moves down to clear it.
    #[test]
    fn a_second_line_makes_the_box_taller_and_pushes_the_buttons_down() {
        // Hardcoded rather than derived from BUTTON_Y/LINE_H, so a change to
        // either constant fails this test instead of sliding through it.
        const SECOND_LINE_DELTA: i32 = 13; // one extra text row
        const SECOND_LINE_BUTTON_Y: i32 = 77; // BUTTON_Y (64) + one row (13)
        let (text, px) = rend();
        let one = notfound();
        let one_h = client(&one, &text, px, TextUnits::ONE).1;
        let mut two = notfound();
        two.text =
            "The text in the Untitled file has changed.\nDo you want to save the changes?".into();
        let (_, two_h) = client(&two, &text, px, TextUnits::ONE);
        assert_eq!(
            two_h,
            one_h + SECOND_LINE_DELTA,
            "one extra line, one extra row of height"
        );
        let f = form(&two, &text, px, TextUnits::ONE);
        match &f.item("text").expect("the text row exists").control {
            Control::Lines(lines) => assert_eq!(
                lines,
                &vec![
                    "The text in the Untitled file has changed.".to_string(),
                    "Do you want to save the changes?".to_string(),
                ]
            ),
            other => panic!("expected Control::Lines, got {other:?}"),
        }
        let ok = f.item(OK).expect("the OK button exists").rect;
        assert_eq!(ok.y, SECOND_LINE_BUTTON_Y);
    }

    #[test]
    #[should_panic(expected = "at most three buttons")]
    fn form_refuses_a_fourth_button() {
        let (text, px) = rend();
        let mut four = notfound();
        four.buttons = vec!["A".into(), "B".into(), "C".into(), "D".into()];
        form(&four, &text, px, TextUnits::ONE);
    }

    #[test]
    #[should_panic(expected = "at most three buttons, not 4")]
    fn button_id_refuses_a_fourth_slot() {
        assert_eq!(button_id(2), "btn2");
        button_id(3);
    }

    /// No icon leaves the slot empty and pulls the text to the left
    /// margin, so a box without one is not a box with a hole in it.
    #[test]
    fn an_absent_icon_closes_its_column() {
        let (text, px) = rend();
        let with = form(&notfound(), &text, px, TextUnits::ONE);
        let mut bare = notfound();
        bare.icon = None;
        let without = form(&bare, &text, px, TextUnits::ONE);
        assert!(with.item("icon").is_some());
        assert!(without.item("icon").is_none());
        let tx = |f: &Form| f.rect("text").expect("the text row exists").x;
        assert!(
            tx(&without) < tx(&with),
            "the text moves left without an icon"
        );
    }

    /// At a grown text size the box is laid out at 100% with its text reserved at the 100%
    /// width that grows to fit it: grown, every line fits its row and the buttons stay inside.
    #[test]
    fn a_grown_box_fits_its_text_and_buttons() {
        let text = TextRenderer::load(&FontConfig::default());
        for pct in [100, 150, 200] {
            let theme = Theme::default().with_form_text(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let f = notfound();
            let (w, h) = u.size(client(&f, &text, px, u));
            let form = form(&f, &text, px, u);
            form.drawn_with(&theme.paint());
            let line = form.rect("text").unwrap();
            let measured = text.measure(&f.text, false, px);
            assert!(line.width >= measured, "{pct}%: the line fits its row");
            assert!(
                line.right() + u.len(MARGIN_X) <= w,
                "{pct}%: the line ends a margin inside {w}"
            );
            let ok = form.rect(OK).unwrap();
            assert!(
                ok.right() <= w && ok.bottom() <= h,
                "{pct}%: OK inside {w}x{h}"
            );
            assert_eq!(ok.height, u.len(64 + BUTTON_H) - u.len(64));
        }
    }

    #[test]
    fn a_line_wider_than_the_screen_allows_wraps_and_ok_stays_centred() {
        const SCREEN_W: i32 = 400;
        let text = TextRenderer::load(&FontConfig::default());
        for pct in [100, 200] {
            let theme = Theme::default().with_form_text(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let mut f = notfound();
            f.text = format!("Cannot find \"{}\"", ["needle"; 12].join(" "));
            let one_h = client(&notfound(), &text, px, u).1;
            f.max_w = SCREEN_W;
            let (w, h) = client(&f, &text, px, u);
            assert!(u.size((w, h)).0 <= SCREEN_W, "{pct}%: {w} fits the screen");
            let form = form(&f, &text, px, u);
            form.drawn_with(&theme.paint());
            let Control::Lines(lines) = &form.item("text").unwrap().control else {
                panic!("{pct}%: a wrapped message draws as lines");
            };
            assert!(lines.len() > 1, "{pct}%: the line wraps");
            assert_eq!(h, one_h + (lines.len() as i32 - 1) * LINE_H);
            let row = form.rect("text").unwrap();
            for l in lines {
                assert!(
                    text.measure(l, false, px) <= row.width,
                    "{pct}%: {l:?} fits"
                );
            }
            let ok = form.item(OK).unwrap().rect;
            assert_eq!(ok.x, (w - ok.width) / 2, "{pct}%: OK centres in the box");
        }
    }

    /// The client height a dialog of `theme` has left on a screen, over a taskbar.
    fn room(theme: &Theme, (w, h): (i32, i32)) -> (i32, i32) {
        use crate::frame::{Chrome, FrameGeometry};
        let h = h - theme.text.len(40);
        FrameGeometry::client_size_for_total(&theme.metrics, w, h, false, Chrome::DIALOG)
    }

    #[test]
    fn a_long_list_is_cut_to_the_screen_and_counts_what_it_leaves_out() {
        for (look, base) in crate::interfaces::every_look() {
            for pct in [100, 200] {
                let theme = base.with_text_size(pct);
                let (u, px) = (theme.text, theme.fonts.size_px);
                let text = TextRenderer::load(&theme.fonts);
                for screen in [(1366, 768), (1024, 600)] {
                    let (max_w, max_h) = room(&theme, screen);
                    for (long, n) in [1, 8, 64, 500].map(|n| [(false, n), (true, n)]).concat() {
                        let at = format!("{look} {pct}% on {screen:?}, {n} items, long {long}");
                        let names: Vec<String> = (0..n)
                            .map(|i| match long {
                                true => format!("#{i:03}{}", "x".repeat(251)),
                                false => format!("#{i:03}"),
                            })
                            .collect();
                        let said = Message::list(&names, 0)
                            .within(|items| format!("These items were not copied:\n\n{items}"));
                        let whole = Fields {
                            text: said.text,
                            lists: said.lists,
                            max_w,
                            ..notfound()
                        };
                        let f = Fields {
                            max_h,
                            ..whole.clone()
                        };
                        let (w, h) = u.size(client(&f, &text, px, u));
                        assert!(w <= max_w && h <= max_h, "{at}: {w}x{h} in {max_w}x{max_h}");
                        let built = form(&f, &text, px, u);
                        let all = (n < 500).then(|| lines(&whole, &text, px, u));
                        let fits = (all.as_ref())
                            .is_some_and(|all| u.len(CLIENT_H + extra_h(&f, all.len())) <= max_h);
                        assert_eq!(
                            Some(lines(&f, &text, px, u)) == all,
                            fits,
                            "{at}: a box that fits stays as it was"
                        );

                        let mut tree = crate::access::Tree::window("box", (w, h));
                        built.drawn_with(&theme.paint());
                        built.access(&mut tree, crate::access::ROOT, &text, px);
                        let said = (tree.nodes())
                            .filter_map(|(_, n)| tree.name_of(n))
                            .find(|t| t.starts_with("These items"))
                            .unwrap_or_else(|| panic!("{at}: the text has a node"));
                        let shown = said.matches('#').count();
                        assert!(shown > 0, "{at}: an item stays");
                        assert_eq!(
                            said.matches('x').count(),
                            shown * if long { 251 } else { 0 },
                            "{at}: every name shown is whole"
                        );
                        let count = match n - shown {
                            0 => None,
                            1 => Some("and 1 more item".to_string()),
                            out => Some(format!("and {out} more items")),
                        };
                        assert_eq!(count.is_none(), fits, "{at}");
                        if let Some(count) = count {
                            assert!(said.ends_with(&count), "{at}: {said}");
                        }

                        let icon = built.rect("icon").expect("the icon");
                        let ok = built.rect(OK).expect("the OK button");
                        assert!(icon.y >= 0 && icon.bottom() <= h, "{at}: the icon");
                        assert!(ok.y >= 0 && ok.bottom() <= h, "{at}: OK at {ok:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_text_too_tall_with_no_list_loses_rows_before_its_last() {
        let (text, px) = rend();
        let f = Fields {
            text: format!("It failed:{}\nGo on?", "\nwhy".repeat(40)),
            max_h: CLIENT_H + 4 * LINE_H,
            ..notfound()
        };
        assert_eq!(
            lines(&f, &text, px, TextUnits::ONE),
            ["It failed:", "why", "why", "why...", "Go on?"]
        );
        assert_eq!(client(&f, &text, px, TextUnits::ONE).1, f.max_h);
    }

    fn needles() -> String {
        format!("Cannot find \"{}\"", ["needle"; 12].join(" "))
    }

    #[test]
    fn a_long_line_wraps_at_the_cap_and_a_short_one_keeps_its_width() {
        let (text, px) = rend();
        let u = TextUnits::ONE;
        for screen in [0, 1920] {
            let short = Fields {
                max_w: screen,
                ..notfound()
            };
            let (tx, step) = text_x(&short);
            let natural = tx + step + text.measure(&short.text, false, px) + MARGIN_X;
            assert_eq!(client(&short, &text, px, u).0, natural.max(MIN_W));
            assert!(matches!(
                form(&short, &text, px, u).item("text").unwrap().control,
                Control::Label { .. }
            ));
            let long = Fields {
                text: needles(),
                max_w: screen,
                ..notfound()
            };
            let w = client(&long, &text, px, u).0;
            assert!(w <= WRAP_W, "screen {screen}: {w} wraps at {WRAP_W}");
            let laid = form(&long, &text, px, u);
            let Control::Lines(lines) = &laid.item("text").unwrap().control else {
                panic!("screen {screen}: a wrapped message draws as lines");
            };
            assert!(lines.len() > 1, "screen {screen}: the line wraps");
        }
    }

    #[test]
    fn the_cap_grows_with_the_text_size_and_a_narrow_screen_takes_less() {
        let text = TextRenderer::load(&FontConfig::default());
        for pct in [100, 200] {
            let theme = Theme::default().with_form_text(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let cap = u.len(WRAP_W);
            let mut f = Fields {
                text: needles(),
                ..notfound()
            };
            let drawn = |f: &Fields| u.size(client(f, &text, px, u)).0;
            let w = drawn(&f);
            assert!(w <= cap, "{pct}%: {w} wraps at {cap}");
            assert!(w > cap * 3 / 4, "{pct}%: {w} fills most of {cap}");
            f.max_w = cap / 2;
            let w = drawn(&f);
            assert!(
                w <= cap / 2,
                "{pct}%: {w} wraps at the screen's {}",
                cap / 2
            );
        }
    }

    /// The icon keeps 32x32 and its 19 px gap to the text at every text size; only the text
    /// column grows. The icon stays level with the first line.
    #[test]
    fn a_grown_box_keeps_its_icon_and_its_gap() {
        let text = TextRenderer::load(&FontConfig::default());
        for (pct, expected_icon) in [(100, (11, 15)), (150, (17, 32)), (200, (22, 48))] {
            let theme = Theme::default().with_form_text(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let form = form(&notfound(), &text, px, u);
            form.drawn_with(&theme.paint());
            let icon = form.rect("icon").unwrap();
            let line = form.rect("text").unwrap();
            assert_eq!((icon.x, icon.y), expected_icon, "{pct}%: the icon's place");
            assert_eq!(
                (icon.width, icon.height),
                (32, 32),
                "{pct}%: the icon's size"
            );
            assert_eq!(line.x - icon.right(), 19, "{pct}%: the icon-to-text gap");
            let (icon_mid, line_mid) = (icon.y + icon.height / 2, line.y + line.height / 2);
            assert!(
                (icon_mid - line_mid).abs() <= 1,
                "{pct}%: icon centre {icon_mid}, line centre {line_mid}"
            );
        }
    }

    fn delete_account() -> Fields {
        Fields {
            buttons: vec![
                "&Delete Files".into(),
                "&Keep Files".into(),
                "Cancel".into(),
            ],
            default: 2,
            shield: [true, true, false],
            ..notfound()
        }
    }

    #[test]
    fn a_shielded_button_widens_for_its_shield_and_the_rest_stay_plain() {
        let (text, px) = rend();
        let u = TextUnits::ONE;
        let f = form(&delete_account(), &text, px, u);
        for (i, label) in ["Delete Files", "Keep Files"].into_iter().enumerate() {
            let it = f.item(button_id(i)).expect("the button");
            assert!(it.shield, "{label} wears the shield");
            let need = text.measure(label, false, px) + 2 * BUTTON_PAD + SHIELD_LEAD;
            assert!(
                it.rect.width >= need,
                "{label}: {} holds {need}",
                it.rect.width
            );
        }
        let cancel = f.item(button_id(2)).expect("Cancel");
        assert!(!cancel.shield);
        assert_eq!(cancel.rect.width, BUTTON_W);
        let plain = Fields {
            shield: [false; 3],
            ..delete_account()
        };
        assert!(client(&delete_account(), &text, px, u).0 > client(&plain, &text, px, u).0);
    }

    #[test]
    fn a_box_with_shielded_buttons_pins_its_pixels_in_every_look() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for (name, base) in crate::interfaces::every_look() {
            for s in [1, 2] {
                let theme = base.scaled(s);
                let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
                let f = delete_account();
                let (w, h) = client(&f, &text, px, theme.text);
                let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                let built = form(&f, &text, px, theme.text);
                crate::controls::form::draw(&mut c, &text, &theme.paint(), &built, false, px);
                got.push((format!("{name} {s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/msgbox_shield", &got);
    }

    /// The light and dark Glass themes, then Classic and Blue, by name.
    fn band_themes() -> Vec<(&'static str, Theme)> {
        use crate::glass::{Mode, Settings};
        use crate::interface::Interface;
        use crate::interfaces::{theme_for, theme_with};
        let dark = Settings {
            mode: Mode::Dark,
            ..Settings::default()
        };
        vec![
            ("glass", theme_for(Interface::Glass)),
            (
                "glass dark",
                theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
            ("classic", theme_for(Interface::Classic)),
            ("blue", theme_for(Interface::Blue)),
        ]
    }

    /// Under Glass, light and dark, the text sits on the window colour over a face band that
    /// holds the buttons, under a 1 px rule [`BAND_ABOVE`] over them; Classic and Blue keep one
    /// face.
    #[test]
    fn a_glass_box_holds_its_buttons_on_a_band_under_a_rule() {
        let mut got = Vec::new();
        for (name, theme) in band_themes() {
            for s in [1, 2] {
                let theme = theme.scaled(s);
                let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
                let f = notfound();
                let (w, h) = client(&f, &text, px, theme.text);
                let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                let cs = &theme.colors;
                c.fill_rect(c.bounds(), cs.button_face);
                let built = form(&f, &text, px, theme.text);
                crate::controls::form::draw(&mut c, &text, &theme.paint(), &built, false, px);
                got.push((format!("{name} {s}"), crate::pins::hash(&c)));
                let rule = (BUTTON_Y - BAND_ABOVE) * s;
                let at = |y: i32| c.pixels[(y * w * s + 2) as usize];
                assert_eq!(at(rule + s), cs.button_face.argb(), "{name} {s}: the band");
                assert_eq!(at(h * s - 1), cs.button_face.argb(), "{name} {s}: its foot");
                match theme.look.style().and_then(|st| st.dialog_band) {
                    Some(ink) => {
                        assert_eq!(at(rule - 1), cs.window.argb(), "{name} {s}: the content");
                        assert_eq!(at(0), cs.window.argb(), "{name} {s}: from the top");
                        assert_ne!(cs.window, cs.button_face, "{name}: content and band differ");
                        for y in rule..rule + s {
                            assert_eq!(at(y), ink.argb(), "{name} {s}: the rule's row {y}");
                        }
                    }
                    None => {
                        assert!(!name.starts_with("glass"), "{name} has a band");
                        for y in [0, rule - 1, rule] {
                            assert_eq!(at(y), cs.button_face.argb(), "{name} {s}: one face");
                        }
                    }
                }
            }
        }
        crate::pins::check("controls/msgbox_band", &got);
    }
}
