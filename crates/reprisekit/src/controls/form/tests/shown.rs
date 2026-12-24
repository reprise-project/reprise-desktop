//! Scripts of keys and presses whose every frame is drawn twice: the rects [`Shown::changed`]
//! names over the last frame, and whole.

use super::*;
use crate::controls::relit_tests::{onyx, themes};
use crate::glass::Settings;
use crate::interface::Interface;
use crate::pointer::Click;
use crate::textedit::{Limit, TextSpot};

const NAME: &str = "name";
const PASSWORD: &str = "password";
const NOTE: &str = "note";
const SIZE: (i32, i32) = (320, 230);

/// Marks stacked far past a field's height.
const PILE: &str =
    "Z\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\u{30a}g\u{327}\u{328}\u{331}\u{32d}";

fn field_form() -> Form {
    let password = |id, y, shown| {
        let mut edit = TextEdit::secret();
        edit.set_shown(shown);
        edit.set_limit(Limit::Bytes(64));
        let first = Cell::new(0);
        let control = Control::Edit {
            edit,
            first,
            enabled: true,
        };
        Item::new(id, Rect::new(90, y, 110, 21), control)
    };
    let mut cued = Item::edit("cued", Rect::new(206, 38, 100, 21), "", true);
    if let Control::Edit { edit, .. } = &mut cued.control {
        edit.set_cue("Search gÅ");
    }
    let mut f = Form::new(vec![
        Item::group("box", Rect::new(4, 6, 308, 188), "Around gjpqy"),
        Item::label_at("l", 12, 19, 70, "&Name:"),
        Item::edit(NAME, Rect::new(90, 16, 110, 21), "plain", true),
        Item::edit("under", Rect::new(90, 37, 110, 21), PILE, true),
        cued,
        password(PASSWORD, 58, false),
        password("clear", 79, true),
        Item::edit("grey", Rect::new(206, 16, 100, 21), "greyed", false),
        Item::check("check", 206, 64, "Check"),
        Item::memo(NOTE, Rect::new(12, 102, 290, 60), "one\ntwo gjpqy", true),
        Item::memo("block", Rect::new(12, 164, 290, 24), "read only", true).read_only(),
        Item::button("ok", Rect::new(146, 200, 75, 23), "OK", true, true),
        Item::button("cancel", Rect::new(227, 200, 75, 23), "Cancel", true, false),
    ]);
    f.focus_id(NAME);
    f
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Key(Key1),
    Type(&'static str),
    Paste(&'static str),
    Press(&'static str, i32),
    Drag(i32, i32),
    Release,
    Wheel(i32),
    Focus(&'static str),
    Blink,
}

/// The keys the scripts press, `true` with Shift.
#[derive(Clone, Copy, Debug)]
enum Key1 {
    Left(bool),
    Right(bool),
    Home(bool),
    End(bool),
    Up,
    Down,
    Back,
    Delete,
    All,
    Undo,
    Redo,
    Line,
    Tab,
}

impl Key1 {
    fn key(self) -> Key {
        let edit = |k| Key::Edit(k);
        match self {
            Key1::Left(select) => edit(EditKey::Left {
                select,
                word: false,
            }),
            Key1::Right(select) => edit(EditKey::Right {
                select,
                word: false,
            }),
            Key1::Home(select) => edit(EditKey::Home { select }),
            Key1::End(select) => edit(EditKey::End { select }),
            Key1::Up => Key::Up,
            Key1::Down => Key::Down,
            Key1::Back => edit(EditKey::Backspace { word: false }),
            Key1::Delete => edit(EditKey::Delete { word: false }),
            Key1::All => edit(EditKey::SelectAll),
            Key1::Undo => edit(EditKey::Undo),
            Key1::Redo => edit(EditKey::Redo),
            Key1::Line => Key::NewLine,
            Key1::Tab => Key::Tab { back: false },
        }
    }
}

use Key1::*;
use Step::{Drag as Sweep, Focus, Key as K, Paste, Press, Release, Type, Wheel};

const SCRIPT: &[Step] = &[
    Type("a"),
    Type("g"),
    K(Left(false)),
    K(Left(true)),
    K(Left(true)),
    K(Right(false)),
    K(Undo),
    K(Redo),
    Step::Blink,
    K(All),
    Type("Q"),
    Paste("a long line of words that runs past the edge"),
    K(Home(false)),
    K(End(true)),
    K(Left(false)),
    K(Back),
    Paste(PILE),
    K(Delete),
    Focus("under"),
    K(Home(false)),
    Type("g"),
    K(Delete),
    Type("\u{5D0}"),
    Type("\u{5D1}"),
    K(End(true)),
    Paste("العربية"),
    Press(NAME, 30),
    Sweep(4, 0),
    Sweep(90, 3),
    Sweep(400, 30),
    Release,
    Press("cued", 20),
    Release,
    Type("x"),
    K(Back),
    Press(PASSWORD, 20),
    Release,
    Type("p"),
    Type("w"),
    K(Left(true)),
    Type("x"),
    K(All),
    K(Back),
    Focus("clear"),
    Type("p"),
    Type("g"),
    K(Back),
    Press(NOTE, 30),
    Release,
    Type("a"),
    K(Line),
    Type("b"),
    K(Line),
    Type(PILE),
    K(Line),
    Type("g"),
    K(Up),
    K(Up),
    K(Up),
    K(Home(false)),
    K(Back),
    K(Up),
    Type("top"),
    K(Undo),
    K(Undo),
    Wheel(3),
    Wheel(-3),
    Paste("one\ntwo\nthree\nfour\nfive"),
    K(All),
    K(Down),
    K(Undo),
    Press(NOTE, 60),
    Sweep(80, 30),
    Sweep(30, 100),
    Release,
    K(Left(false)),
    Paste("a line far wider than the box it is in, so that the box scrolls sideways"),
    K(Home(false)),
    Press("block", 30),
    Sweep(4, 4),
    Release,
    K(End(false)),
    Focus(NAME),
    Type("a"),
];

/// Steps that change more than fields.
const OTHERS: &[Step] = &[
    K(Tab),
    Focus("check"),
    Type(" "),
    Focus(NAME),
    Focus("ok"),
    Focus(NAME),
    Press("check", 4),
    Release,
];

struct Window<'a> {
    theme: Theme,
    text: &'a TextRenderer,
    form: Form,
}

impl Window<'_> {
    fn px(&self) -> u32 {
        self.theme.text.px(self.theme.fonts.size_px)
    }

    fn draw(&self, c: &mut Canvas) -> (Option<TextSpot>, Option<Rect>) {
        c.fill_rect(c.bounds(), self.theme.colors.button_face);
        let p = self.theme.paint();
        draw(c, self.text, &p, &self.form, true, self.px());
        (c.take_spot(), c.take_caret())
    }

    fn take(&mut self, step: Step) {
        let (text, px) = (self.text, self.px());
        self.form.caret = true;
        let at = |f: &Form, id: &str| f.at(f.item(id).unwrap());
        match step {
            Step::Key(k) => {
                self.form.key(k.key());
            }
            Type(s) => {
                self.form.key(Key::Edit(EditKey::Insert(s.into())));
            }
            Paste(s) => {
                self.form.ask_paste();
                self.form.paste(s.into());
            }
            Press(id, dx) => {
                let r = at(&self.form, id);
                let (x, y) = (r.x + dx, r.y + r.height / 2);
                let hit = self.form.hit(x, y, text, px);
                self.form.motion(x, y, hit);
                let click = Click {
                    x,
                    y,
                    time: 0,
                    double_ms: 0,
                };
                self.form.press(hit, click, false);
            }
            Sweep(dx, dy) => {
                let r = self.form.at(&self.form.items[self.form.focus().unwrap()]);
                let hit = self.form.hit(r.x + dx, r.y + dy, text, px);
                self.form.motion(r.x + dx, r.y + dy, hit);
            }
            Release => {
                self.form.release();
            }
            Wheel(rows) => {
                let r = at(&self.form, NOTE);
                let hit = self.form.hit(r.x + 9, r.y + 9, text, px);
                self.form.wheel(hit, rows);
            }
            Focus(id) => self.form.focus_id(id),
            Step::Blink => self.form.caret = false,
        }
    }
}

/// Runs `steps`; how many of their frames drew fields alone, and the most px one named.
fn run(what: &str, w: &mut Window, steps: &[Step], scale: i32) -> (usize, i32) {
    let u = w.theme.text;
    let canvas = || Canvas::with_scale(u.len(SIZE.0) as u32, u.len(SIZE.1) as u32, scale);
    let mut frame = canvas();
    w.draw(&mut frame);
    let (mut kept, mut most) = (0, 0);
    for (n, &step) in steps.iter().enumerate() {
        let was = w.form.shown(w.text).expect("a drawn form");
        w.take(step);
        let now = w.form.shown(w.text).unwrap();
        let named = now.changed(&was, w.text);
        let mut whole = canvas();
        let told = w.draw(&mut whole);
        let Some(rects) = named else {
            frame = whole;
            continue;
        };
        for &r in &rects {
            let drawn = frame.with_clip(r, |c| {
                c.clear_rect(r);
                w.draw(c)
            });
            assert_eq!(
                drawn, told,
                "{what}, step {n} {step:?}: what the host is told"
            );
        }
        let off = frame.differing_rect(&whole);
        assert!(
            off.is_empty(),
            "{what} at scale {scale}, step {n} {step:?}: {off:?} shows the last frame, {rects:?}"
        );
        kept += 1;
        most = most.max(rects.iter().map(|r| r.width * r.height).sum());
    }
    (kept, most)
}

fn scripts(look: Interface, settings: &Settings) {
    for (name, theme) in themes(look, settings) {
        let text = TextRenderer::load(&theme.fonts);
        for scale in [1, 2] {
            let mut theme = theme.clone();
            theme.look = theme.look.at_scale(scale);
            for view in [
                None,
                Some(View {
                    rect: Rect::new(8, 20, 280, 130),
                    keep: &[],
                }),
            ] {
                let mut form = field_form();
                form.view = view;
                let mut w = Window {
                    theme: theme.clone(),
                    text: &text,
                    form,
                };
                let what = format!("{name}, view {}", view.is_some());
                let (kept, most) = run(&what, &mut w, SCRIPT, scale);
                assert_eq!(kept, SCRIPT.len(), "{what}: a step drew the window whole");
                let window = w.theme.text.len(SIZE.0) * w.theme.text.len(SIZE.1);
                assert!(2 * most < window, "{what}: {most} of {window} px");
                run(&what, &mut w, OTHERS, scale);
            }
        }
    }
}

#[test]
fn typing_names_its_field_and_what_a_button_shows_names_nothing() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut form = field_form();
    form.set_shown("clear", false);
    let mut w = Window {
        theme,
        text: &text,
        form,
    };
    assert_eq!(w.form.shown(&text), None, "before the first draw");
    w.draw(&mut Canvas::new(SIZE.0 as u32, SIZE.1 as u32));
    let mut named = |step: fn(&mut Form)| {
        let was = w.form.shown(&text).unwrap();
        step(&mut w.form);
        w.form.shown(&text).unwrap().changed(&was, &text)
    };
    let name = Rect::new(90, 16, 110, 21);
    assert_eq!(
        named(|f| {
            f.key(Key::Char('a'));
        }),
        Some(vec![name])
    );
    assert_eq!(named(|f| f.show_edit_text("under", "b")).unwrap().len(), 2);
    assert_eq!(named(|f| f.set_enabled("ok", false)), None);
    assert_eq!(named(|f| f.set_text("l", "Other")), None);
}

#[test]
fn what_a_form_shows_holds_no_password() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let mut form = field_form();
    form.show_edit_text(PASSWORD, "hunter2");
    form.show_edit_text("clear", "hunter2");
    let w = Window {
        theme,
        text: &text,
        form,
    };
    w.draw(&mut Canvas::new(SIZE.0 as u32, SIZE.1 as u32));
    assert_eq!(w.form.edit_text("clear"), "hunter2");
    let shown = w.form.shown(&text).unwrap();
    assert!(!format!("{shown:?}").contains("hunter"));
    assert_ne!(
        shown,
        shown.clone(),
        "nothing tells whether the clear one changed"
    );
    let clear = w.form.at(w.form.item("clear").unwrap());
    let named = shown.changed(&shown, &text).unwrap();
    assert!(named.contains(&clear));
}

#[test]
fn what_a_form_names_draws_the_whole_frame_in_classic() {
    scripts(Interface::Classic, &Settings::default());
}

#[test]
fn what_a_form_names_draws_the_whole_frame_in_blue() {
    scripts(Interface::Blue, &Settings::default());
}

#[test]
fn what_a_form_names_draws_the_whole_frame_in_glass() {
    scripts(Interface::Glass, &Settings::default());
}

#[test]
fn what_a_form_names_draws_the_whole_frame_in_onyx() {
    scripts(Interface::Glass, &onyx());
}
