use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{self, Control, Event, Form, Item};
use crate::controls::listbox::{self, ListBox};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::TextUnits;

pub const END_NOW: &str = "end_now";
pub const CANCEL: &str = "cancel";
pub const LIST: &str = "list";
const INTRO: &str = "intro";
const OUTRO: &str = "outro";
/// The outro of a box listing programs the host could not check ([`Fields::unchecked`]).
const OUTRO_UNCHECKED: &str = "outro-unchecked";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    LogOff,
    TurnOff,
    Restart,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub reason: String,
}

/// Whether programs have closed because the session end asked them to, and what Cancel does for
/// them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Closed {
    #[default]
    None,
    /// Cancel starts those again that it can.
    Return,
    Stay,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    pub goal: Goal,
    pub rows: Vec<Row>,
    pub icon: Option<Canvas>,
    /// A critical battery ends the programs whatever the answer: Cancel is greyed and the text
    /// says so.
    pub critical: bool,
    /// The host could not check whether the programs have unsaved work, and End Now asks them to
    /// close: the text says so.
    pub unchecked: bool,
    pub closed: Closed,
    /// The client height at 100% the prompt must fit in, on a short screen: its list gives up
    /// rows for it, down to [`MIN_ROWS`], and scrolls.
    pub room: Option<i32>,
}

impl Fields {
    pub fn title(&self) -> String {
        match self.goal {
            Goal::LogOff => tr!("endsession-title-log-off"),
            Goal::TurnOff => tr!("endsession-title-turn-off"),
            Goal::Restart => tr!("endsession-title-restart"),
        }
    }

    fn intro(&self) -> String {
        let goal = match self.goal {
            Goal::LogOff => "log-off",
            Goal::TurnOff => "turn-off",
            Goal::Restart => "restart",
        };
        if self.unchecked {
            return tr!("endsession-intro-unchecked", goal = goal);
        }
        match self.goal {
            Goal::LogOff => tr!("endsession-intro-log-off"),
            Goal::TurnOff => tr!("endsession-intro-turn-off"),
            Goal::Restart => tr!("endsession-intro-restart"),
        }
    }

    fn outro(&self) -> String {
        match (self.critical, self.unchecked) {
            (true, _) => tr!("endsession-outro-critical"),
            (false, true) => tr!("endsession-outro-unchecked"),
            (false, false) => match self.closed {
                Closed::None => tr!("endsession-outro"),
                Closed::Return => tr!("endsession-outro-closed", back = "yes"),
                Closed::Stay => tr!("endsession-outro-closed", back = "no"),
            },
        }
    }

    fn outro_id(&self) -> &'static str {
        match self.unchecked && !self.critical {
            true => OUTRO_UNCHECKED,
            false => OUTRO,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    EndNow,
    Cancel,
    /// Row `n` was double-clicked or took Enter: the host brings up what it lists, and the box
    /// stays.
    Show(usize),
}

/// Enter and Escape press Cancel, the default, but for Enter on the list ([`key`]); the host
/// sends the frame's close box as `Event::Cancel`.
pub fn choice(ev: &Event) -> Option<Choice> {
    match ev {
        Event::Pressed(END_NOW) => Some(Choice::EndNow),
        Event::Default | Event::Cancel | Event::Pressed(CANCEL) => Some(Choice::Cancel),
        _ => None,
    }
}

/// The second press of a double click on `hit`: on a row of the list it picks the row and
/// answers [`Choice::Show`]; anywhere else None, for [`Form::double_click`].
pub fn double_click(form: &mut Form, hit: Option<form::Hit>) -> Option<Choice> {
    let h = hit.filter(|h| matches!(h.part, form::Part::List(listbox::Hit::Row(_))))?;
    (form.items.get(h.item)?.id == LIST).then_some(())?;
    form.click(Some(h));
    match &form.item(LIST)?.control {
        Control::ListBox { list, .. } => list.selected.map(Choice::Show),
        _ => None,
    }
}

/// Enter while the list has the focus picks the row with the focus mark (the selected one, else
/// the first) and answers [`Choice::Show`], as a double click does; None for any other key or
/// focus, for [`Form::key`].
pub fn key(form: &mut Form, key: form::Key) -> Option<Choice> {
    (key == form::Key::Enter).then_some(())?;
    let focus = form.focus()?;
    let item = form.items.get_mut(focus)?;
    (item.id == LIST).then_some(())?;
    let Control::ListBox { list, .. } = &mut item.control else {
        return None;
    };
    (!list.items.is_empty()).then_some(())?;
    Some(Choice::Show(*list.selected.get_or_insert(0)))
}

// Client coordinates.
const W: i32 = 400;
const ICON: i32 = 32;
const ICON_XY: (i32, i32) = (14, 14);
const TEXT_X: i32 = 62;
const TEXT_Y: i32 = 16;
const MARGIN: i32 = 11;
const GAP: i32 = 10;
const LIST_ROWS: i32 = 6;
pub const MIN_ROWS: i32 = 2;
const BUTTON_GAP_Y: i32 = 12;

fn list_h(rows: i32) -> i32 {
    rows * listbox::ROW_H + 4
}

struct Plan {
    intro: Vec<String>,
    list_y: i32,
    list_h: i32,
    outro: Vec<String>,
    outro_y: i32,
    button_y: i32,
}

/// The prompt at 100% for text set at `px`, which grows by `u`: each paragraph wraps at the
/// width its column grows to.
fn plan(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> Plan {
    let wrap = |body: &str, w| {
        crate::text::wrap(text, body, w, px)
            .into_iter()
            .map(String::from)
    };
    let intro: Vec<String> = wrap(&f.intro(), u.len(W - TEXT_X - MARGIN)).collect();
    let intro_end = TEXT_Y + intro.len() as i32 * LINE_H;
    let list_y = intro_end.max(ICON_XY.1 + ICON) + GAP;
    let outro: Vec<String> = wrap(&f.outro(), u.len(W - 2 * MARGIN)).collect();
    let below_list = GAP + outro.len() as i32 * LINE_H + BUTTON_GAP_Y + BUTTON_H + MARGIN;
    let over = f
        .room
        .map_or(0, |room| list_y + list_h(LIST_ROWS) + below_list - room);
    let rows = (LIST_ROWS - (over.max(0) + listbox::ROW_H - 1) / listbox::ROW_H).max(MIN_ROWS);
    let list_h = list_h(rows);
    let outro_y = list_y + list_h + GAP;
    let button_y = outro_y + outro.len() as i32 * LINE_H + BUTTON_GAP_Y;
    Plan {
        intro,
        list_y,
        list_h,
        outro,
        outro_y,
        button_y,
    }
}

/// The client size the prompt needs. It depends on no row, so refilling the list never moves the
/// frame.
pub fn client(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> (i32, i32) {
    (W, plan(f, text, px, u).button_y + BUTTON_H + MARGIN)
}

fn list(rows: &[Row]) -> ListBox {
    let mut lb = ListBox::new(rows.iter().map(|r| r.name.clone()).collect(), None);
    lb.detail = rows.iter().map(|r| r.reason.clone()).collect();
    lb
}

/// The box's form, a consent form ([`Form::set_consent`]): it takes the keyboard on its own, so
/// no bare letter presses End Now. Alt+N, a click and a reader's press do. A critical box has no
/// default button, so its Enter answers Cancel, which the host ignores there.
pub fn form(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> Form {
    let p = plan(f, text, px, u);
    let mut items = Vec::new();
    if let Some(icon) = &f.icon {
        items.push(Item::picture(
            "icon",
            Rect::new(ICON_XY.0, ICON_XY.1, ICON, ICON),
            Some(icon.clone()),
        ));
    }
    let intro: Vec<&str> = p.intro.iter().map(String::as_str).collect();
    items.push(Item::lines(
        INTRO,
        Rect::new(
            TEXT_X,
            TEXT_Y,
            W - TEXT_X - MARGIN,
            intro.len() as i32 * LINE_H,
        ),
        &intro,
    ));
    items.push(Item::new(
        LIST,
        Rect::new(MARGIN, p.list_y, W - 2 * MARGIN, p.list_h),
        Control::ListBox {
            list: list(&f.rows),
            icons: Vec::new(),
        },
    ));
    let outro: Vec<&str> = p.outro.iter().map(String::as_str).collect();
    items.push(Item::lines(
        f.outro_id(),
        Rect::new(
            MARGIN,
            p.outro_y,
            W - 2 * MARGIN,
            outro.len() as i32 * LINE_H,
        ),
        &outro,
    ));
    let cancel_x = W - MARGIN - BUTTON_W;
    let end_x = cancel_x - BUTTON_GAP - BUTTON_W;
    items.push(Item::button(
        END_NOW,
        Rect::new(end_x, p.button_y, BUTTON_W, BUTTON_H),
        &tr!("endsession-end-now"),
        true,
        false,
    ));
    items.push(Item::button(
        CANCEL,
        Rect::new(cancel_x, p.button_y, BUTTON_W, BUTTON_H),
        &tr!("cancel"),
        !f.critical,
        !f.critical,
    ));
    let mut form = Form::new(items);
    form.focus_id(if f.critical { LIST } else { CANCEL });
    form.set_consent();
    form
}

/// Whether `form` was built for programs the host could not check ([`Fields::unchecked`]).
pub fn unchecked(form: &Form) -> bool {
    form.item(OUTRO_UNCHECKED).is_some()
}

/// Whether `form` was built for a critical battery ([`Fields::critical`]).
pub fn critical(form: &Form) -> bool {
    matches!(
        form.item(CANCEL).map(|i| &i.control),
        Some(Control::Button { enabled: false, .. })
    )
}

/// The rows a list framed in `rect` shows whole.
fn shown(rect: Rect) -> usize {
    ((rect.height - 4) / listbox::ROW_H).max(1) as usize
}

/// Keeps the list's first row in reach once a refit carried it (`Form::carry`) into a list
/// that shows more rows.
pub fn clamp_top(form: &mut Form) {
    let Some(item) = form.item_mut(LIST) else {
        return;
    };
    let shown = shown(item.rect);
    if let Control::ListBox { list: lb, .. } = &mut item.control {
        lb.top = lb.top.min(lb.items.len().saturating_sub(shown));
    }
}

/// What [`set_rows`] did to the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refill {
    Same,
    /// Rows went, were reworded or moved.
    Changed,
    /// A name came, or came once more: the host holds End Now back until it could be seen.
    Added,
}

/// Show `rows` in `form`'s list.
pub fn set_rows(form: &mut Form, rows: &[Row]) -> Refill {
    let Some(item) = form.item_mut(LIST) else {
        return Refill::Same;
    };
    let shown = shown(item.rect);
    let Control::ListBox { list: lb, .. } = &mut item.control else {
        return Refill::Same;
    };
    let mut new = list(rows);
    if new.items == lb.items && new.detail == lb.detail {
        return Refill::Same;
    }
    let count = |items: &[String], n: &String| items.iter().filter(|m| *m == n).count();
    let added = (new.items.iter()).any(|n| count(&new.items, n) > count(&lb.items, n));
    new.selected = lb
        .selected
        .and_then(|i| lb.items.get(i))
        .and_then(|name| new.items.iter().position(|n| n == name));
    new.top = lb.top.min(new.items.len().saturating_sub(shown));
    *lb = new;
    if added {
        Refill::Added
    } else {
        Refill::Changed
    }
}

pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, form: &Form, px: u32) {
    c.fill_rect(c.bounds(), p.cs.button_face);
    form::draw(c, text, p, form, true, px);
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::theme::{FontConfig, Theme};

    fn rend() -> (TextRenderer, u32) {
        let text = TextRenderer::load(&FontConfig::default());
        (text, Theme::default().fonts.size_px)
    }

    fn row(name: &str, reason: &str) -> Row {
        Row {
            name: name.into(),
            reason: reason.into(),
        }
    }

    fn fields() -> Fields {
        Fields {
            goal: Goal::LogOff,
            rows: vec![
                row("Untitled - Notepad", ""),
                row("Text Editor", "There are unsaved documents"),
            ],
            icon: None,
            critical: false,
            unchecked: false,
            closed: Closed::None,
            room: None,
        }
    }

    fn rows_of(f: &Form) -> (Vec<String>, Vec<String>, Option<usize>) {
        match &f.item(LIST).unwrap().control {
            Control::ListBox { list, .. } => {
                (list.items.clone(), list.detail.clone(), list.selected)
            }
            other => panic!("the list is a list box, not {other:?}"),
        }
    }

    #[test]
    fn a_reader_hears_each_programs_reason_after_its_name() {
        use crate::access::{ROOT, Tree, accesskit::Role};
        let (text, px) = rend();
        let f = form(&fields(), &text, px, TextUnits::ONE);
        let mut tree = Tree::window("Log Off", (400, 300));
        f.access(&mut tree, ROOT, &text, px);
        let read = |name: &str| {
            let row = tree
                .find(Role::ListBoxOption, name)
                .expect("a row per program");
            tree.get(row).unwrap().description().map(str::to_string)
        };
        assert_eq!(read("Untitled - Notepad"), None);
        assert_eq!(
            read("Text Editor").as_deref(),
            Some("There are unsaved documents")
        );
        assert_eq!(tree.unnamed(), Vec::<String>::new());
    }

    #[test]
    fn the_buttons_map_to_answers_and_cancel_is_the_default() {
        let (text, px) = rend();
        let f = form(&fields(), &text, px, TextUnits::ONE);
        assert_eq!(f.focus().map(|i| f.items[i].id), Some(CANCEL));
        assert_eq!(f.default_button().map(|i| f.items[i].id), Some(CANCEL));
        assert_eq!(choice(&Event::Pressed(END_NOW)), Some(Choice::EndNow));
        assert_eq!(choice(&Event::Pressed(CANCEL)), Some(Choice::Cancel));
        assert_eq!(choice(&Event::Default), Some(Choice::Cancel));
        assert_eq!(choice(&Event::Cancel), Some(Choice::Cancel));
        assert_eq!(choice(&Event::Redraw), None);
    }

    #[test]
    fn a_double_click_on_a_row_shows_that_row_and_elsewhere_answers_nothing() {
        let (text, px) = rend();
        let mut f = form(&fields(), &text, px, TextUnits::ONE);
        let list = f.item(LIST).unwrap().rect;
        let second = f.hit(list.x + 20, list.y + 2 + listbox::ROW_H + 2, &text, px);
        assert_eq!(double_click(&mut f, second), Some(Choice::Show(1)));
        assert_eq!(rows_of(&f).2, Some(1), "the row is picked");
        let cancel = f.item(CANCEL).unwrap().rect;
        let button = f.hit(cancel.x + 4, cancel.y + 4, &text, px);
        assert_eq!(
            double_click(&mut f, button),
            None,
            "a button is left to the form"
        );
    }

    #[test]
    fn enter_on_the_list_shows_the_marked_row_and_elsewhere_is_left_to_the_form() {
        use crate::controls::form::Key;
        let (text, px) = rend();
        let mut f = form(&fields(), &text, px, TextUnits::ONE);
        assert_eq!(key(&mut f, Key::Enter), None, "Cancel has the focus");
        f.focus_id(LIST);
        assert_eq!(key(&mut f, Key::Enter), Some(Choice::Show(0)));
        assert_eq!(rows_of(&f).2, Some(0), "the marked row is picked");
        f.key(Key::Down);
        assert_eq!(key(&mut f, Key::Enter), Some(Choice::Show(1)));
        assert_eq!(key(&mut f, Key::Escape), None, "Escape is the form's");
        let mut empty = form(
            &Fields {
                rows: Vec::new(),
                ..fields()
            },
            &text,
            px,
            TextUnits::ONE,
        );
        empty.focus_id(LIST);
        assert_eq!(key(&mut empty, Key::Enter), None, "no row to show");
    }

    #[test]
    fn alt_n_presses_end_now_and_alt_e_is_left_to_the_programs_edit_menus() {
        use crate::controls::form::Key;
        let (text, px) = rend();
        let mut f = form(&fields(), &text, px, TextUnits::ONE);
        assert_eq!(f.key(Key::Access('e')), Event::None, "Alt+E");
        assert_eq!(f.key(Key::Access('n')), Event::Pressed(END_NOW), "Alt+N");
    }

    #[test]
    fn only_a_row_added_in_place_counts_as_added_and_it_keeps_the_forms_arm() {
        use crate::controls::form::CONSENT_ARM;
        let (text, px) = rend();
        let mut f = form(&fields(), &text, px, TextUnits::ONE);
        let now = Instant::now();
        f.consent_focused(now - CONSENT_ARM);
        let mut rows = fields().rows;
        rows[0].reason = "Reworded".into();
        assert_eq!(set_rows(&mut f, &rows), Refill::Changed, "a new reason");
        rows.reverse();
        assert_eq!(
            set_rows(&mut f, &rows),
            Refill::Changed,
            "the rows in another order"
        );
        rows.push(row("Untitled - Notepad", ""));
        assert_eq!(set_rows(&mut f, &rows), Refill::Added, "a second Notepad");
        rows.pop();
        assert_eq!(set_rows(&mut f, &rows), Refill::Changed, "a row gone");
        assert!(f.consent_press(now), "Cancel stays in reach");
    }

    #[test]
    fn no_bare_letter_presses_end_now_and_enter_and_escape_keep_their_answers() {
        use crate::controls::form::Key;
        let (text, px) = rend();
        for critical in [false, true] {
            let f = Fields {
                critical,
                ..fields()
            };
            let mut f = form(&f, &text, px, TextUnits::ONE);
            assert!(f.is_consent());
            let focus = f.focus();
            for ch in ['n', 'N', 'e'] {
                let ev = f.key(Key::Char(ch));
                assert!(
                    matches!(ev, Event::None | Event::Redraw),
                    "{ch:?}, critical {critical}: {ev:?}"
                );
                assert_eq!(f.focus(), focus, "{ch:?}, critical {critical}");
            }
            let enter = if critical {
                Event::Default
            } else {
                Event::Pressed(CANCEL)
            };
            assert_eq!(f.key(Key::Enter), enter, "Enter, critical {critical}");
            assert_eq!(choice(&enter), Some(Choice::Cancel));
            assert_eq!(
                f.key(Key::Escape),
                Event::Cancel,
                "Escape, critical {critical}"
            );
            assert_eq!(
                f.key(Key::Access('n')),
                Event::Pressed(END_NOW),
                "Alt+N, critical {critical}"
            );
            f.focus_id(END_NOW);
            assert_eq!(
                f.key(Key::Enter),
                enter,
                "Enter on End Now, critical {critical}"
            );
        }
    }

    #[test]
    fn a_critical_prompt_greys_cancel_and_says_the_programs_end() {
        let (text, px) = rend();
        let f = Fields {
            critical: true,
            ..fields()
        };
        assert!(f.outro().contains("critically low"));
        let form = form(&f, &text, px, TextUnits::ONE);
        assert!(critical(&form));
        assert_eq!(form.default_button(), None, "Enter presses nothing");
        assert_eq!(form.focus().map(|i| form.items[i].id), Some(LIST));
        let mut form = form;
        form.focus_id(END_NOW);
        assert_eq!(
            form.key(crate::controls::form::Key::Space),
            Event::None,
            "nor does Space on End Now"
        );
        let calm = super::form(&fields(), &text, px, TextUnits::ONE);
        assert!(!critical(&calm), "Cancel stays for any other end");
    }

    #[test]
    fn an_unchecked_prompt_says_reprise_could_not_check_and_that_end_now_asks() {
        let (text, px) = rend();
        let f = Fields {
            unchecked: true,
            ..fields()
        };
        assert!(f.intro().contains("could not check"), "{}", f.intro());
        assert!(
            f.intro().contains("before Reprise logs off"),
            "{}",
            f.intro()
        );
        assert!(f.outro().contains("asks them to close"), "{}", f.outro());
        assert!(unchecked(&form(&f, &text, px, TextUnits::ONE)));
        assert!(!unchecked(&form(&fields(), &text, px, TextUnits::ONE)));
    }

    #[test]
    fn the_goal_words_the_prompt_and_rows_never_resize_it() {
        let (text, px) = rend();
        let mut f = fields();
        assert_eq!(f.title(), "Log Off Reprise");
        assert!(f.intro().contains("before Reprise can log off"));
        let size = client(&f, &text, px, TextUnits::ONE);
        f.rows = (0..20).map(|i| row(&format!("Program {i}"), "")).collect();
        assert_eq!(client(&f, &text, px, TextUnits::ONE), size);
        f.goal = Goal::Restart;
        assert_eq!(f.title(), "Restart Computer");
        assert!(f.intro().contains("the computer can restart"));
        f.goal = Goal::TurnOff;
        assert_eq!(f.title(), "Turn Off Computer");
    }

    #[test]
    fn the_prompt_lays_out_on_its_grid() {
        let (text, px) = rend();
        let fields = fields();
        let (w, h) = client(&fields, &text, px, TextUnits::ONE);
        assert_eq!(w, 400);
        let f = form(&fields, &text, px, TextUnits::ONE);
        let r = |id: &str| f.item(id).expect("the item exists").rect;
        let list = r(LIST);
        assert_eq!((list.x, list.width, list.height), (11, 378, 106));
        assert!(list.y >= 14 + 32 + 10, "the list starts under the picture");
        assert_eq!(r(OUTRO).y, list.bottom() + 10);
        let (end, cancel) = (r(END_NOW), r(CANCEL));
        assert_eq!((cancel.right(), cancel.bottom()), (w - 11, h - 11));
        assert_eq!(end.right() + 6, cancel.x);
        assert_eq!((end.width, end.height), (75, 23));
    }

    #[test]
    fn a_room_shorter_than_the_prompt_takes_list_rows_down_to_two() {
        let (text, px) = rend();
        let whole = client(&fields(), &text, px, TextUnits::ONE).1;
        let list_h = |room| {
            let f = Fields {
                room: Some(room),
                ..fields()
            };
            let form = form(&f, &text, px, TextUnits::ONE);
            let size = client(&f, &text, px, TextUnits::ONE);
            (form.item(LIST).unwrap().rect.height, size.1)
        };
        assert_eq!(list_h(whole), (106, whole), "room enough keeps six rows");
        assert_eq!(list_h(whole - 1), (89, whole - 17));
        assert_eq!(list_h(whole - 40), (55, whole - 51));
        assert_eq!(list_h(10), (38, whole - 68), "two rows at least");
    }

    #[test]
    fn a_list_given_its_rows_back_scrolls_up_to_show_them() {
        let (text, px) = rend();
        let f = Fields {
            rows: (0..6).map(|i| row(&format!("Program {i}"), "")).collect(),
            ..fields()
        };
        let short = Fields {
            room: Some(10),
            ..f.clone()
        };
        let mut old = form(&short, &text, px, TextUnits::ONE);
        if let Some(Control::ListBox { list, .. }) = old.item_mut(LIST).map(|i| &mut i.control) {
            list.top = 4;
        }
        let mut tall = form(&f, &text, px, TextUnits::ONE);
        tall.carry(&old);
        clamp_top(&mut tall);
        let Some(Control::ListBox { list, .. }) = tall.item(LIST).map(|i| &i.control) else {
            panic!("no list");
        };
        assert_eq!(list.top, 0, "six rows shown from the first");
    }

    #[test]
    fn set_rows_refills_the_list_in_place() {
        let (text, px) = rend();
        let mut f = form(&fields(), &text, px, TextUnits::ONE);
        assert_eq!(
            rows_of(&f).1,
            ["", "There are unsaved documents"],
            "the reason is the row's detail"
        );
        if let Some(Control::ListBox { list, .. }) = f.item_mut(LIST).map(|i| &mut i.control) {
            list.selected = Some(1);
        }
        assert!(
            set_rows(&mut f, &fields().rows) == Refill::Same,
            "the same rows change nothing"
        );
        let fewer = [row("Text Editor", "There are unsaved documents")];
        assert_eq!(set_rows(&mut f, &fewer), Refill::Changed);
        assert_eq!(
            rows_of(&f),
            (
                vec!["Text Editor".into()],
                vec![fewer[0].reason.clone()],
                Some(0)
            )
        );
        assert_eq!(set_rows(&mut f, &[]), Refill::Changed);
        assert_eq!(rows_of(&f).2, None, "a program gone takes the pick with it");
    }

    #[test]
    fn the_classic_prompt_draws_its_list_and_buttons() {
        crate::pins::fonts();
        let (text, px) = rend();
        let theme = Theme::default();
        let cs = &theme.colors;
        let fields = fields();
        let (w, h) = client(&fields, &text, px, TextUnits::ONE);
        let f = form(&fields, &text, px, TextUnits::ONE);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(&mut c, &text, &theme.paint(), &f, px);
        let r = |id: &str| f.item(id).unwrap().rect;
        let (end, cancel, list) = (r(END_NOW), r(CANCEL), r(LIST));
        assert_eq!(
            c.get(cancel.x, cancel.y + 5),
            cs.button_text.argb(),
            "Cancel's default ring"
        );
        assert_eq!(
            c.get(end.x, end.y + 5),
            cs.button_hilight.argb(),
            "End Now's raised edge"
        );
        assert_eq!(
            c.get(list.x, list.y + 10),
            cs.button_shadow.argb(),
            "the list's sunken outer edge"
        );
        assert_eq!(
            c.get(list.right() - 4, list.y + 4),
            cs.window.argb(),
            "the list's well"
        );
        let ink = |x0: i32, x1: i32, y: i32, color: u32| {
            (x0..x1)
                .flat_map(|x| (y..y + listbox::ROW_H).map(move |y| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == color)
                .count()
        };
        let row0 = list.y + 2;
        let tx = list.x + 2 + listbox::TEXT_X;
        assert!(
            ink(tx, tx + 80, row0, cs.button_text.argb()) > 20,
            "the first program's name"
        );
        assert!(
            ink(
                tx + 60,
                list.right() - 2,
                row0 + listbox::ROW_H,
                cs.gray_text.argb()
            ) > 20,
            "the second program's reason, dimmed"
        );
        assert!(
            (0..w).all(|x| c.get(x, h - 1) == cs.button_face.argb()),
            "the bottom row is empty"
        );
    }

    #[test]
    fn blue_and_glass_draw_the_prompt_in_their_looks() {
        let (text, px) = rend();
        let fields = fields();
        let (w, h) = client(&fields, &text, px, TextUnits::ONE);
        let f = form(&fields, &text, px, TextUnits::ONE);
        let classic = {
            let mut c = Canvas::new(w as u32, h as u32);
            draw(&mut c, &text, &Theme::default().paint(), &f, px);
            c
        };
        let end = f.item(END_NOW).unwrap().rect;
        for i in [Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let mut c = Canvas::new(w as u32, h as u32);
            draw(&mut c, &text, &theme.paint(), &f, px);
            assert_eq!(
                c.get(2, h - 2),
                theme.colors.button_face.argb(),
                "{i:?}: the face is the look's"
            );
            let differs = (end.y..end.bottom())
                .flat_map(|y| (end.x..end.right()).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) != classic.get(x, y))
                .count();
            assert!(
                differs > 100,
                "{i:?}: End Now is the look's button ({differs} px)"
            );
        }
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_endsession() {
        let (text, px) = rend();
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let fields = fields();
        let (w, h) = client(&fields, &text, px, TextUnits::ONE);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &form(&fields, &text, px, TextUnits::ONE),
            px,
        );
        crate::raster::write_preview(&c, "endsession-preview.png");
    }
}
