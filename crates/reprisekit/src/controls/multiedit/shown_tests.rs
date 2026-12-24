//! Edit scripts whose every frame is drawn twice: the rects [`Shown::changed`] names over the last
//! frame, and whole. Both have to show the same and tell the host the same.

use super::*;
use crate::controls::relit_tests::{onyx, themes};
use crate::glass::Settings;
use crate::interface::Interface;
use crate::theme::Theme;

const SIZE: (u32, u32) = (300, 170);
const BOX: Rect = Rect::new(6, 5, 286, 158);

/// Lines of plain, tabbed, right-to-left, stacked and joined text, and one long enough to draw in
/// steps.
fn page() -> String {
    let marks = "\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\u{30a}";
    let long = "a long line of words ".repeat(220);
    [
        "The quick brown fox jumps over the lazy dog",
        "\ttabs\tand (gjpqy) descenders",
        "",
        "שלום world עברית and back",
        "العربية with a word",
        &format!("Z{marks}a{marks}l{marks}go piles"),
        "e\u{301}\u{327} \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} 日本語 ÅÉ",
        &long,
        "short",
        "last line",
    ]
    .join("\n")
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Key(fn() -> MultiKey),
    Click(i32, i32),
    Drag(i32, i32),
    Paste(&'static str),
    Replace,
    Blink,
    Leave,
    Return,
}

struct Window<'a> {
    theme: &'a Theme,
    text: &'a TextRenderer,
    at: Rect,
    m: Metrics,
    edit: MultiEdit,
    view: View,
    caret_on: bool,
    focused: bool,
}

type Told = (Option<TextSpot>, Option<Rect>);

impl Window<'_> {
    fn lay(&self) -> Layout {
        layout(self.text, &self.m, &self.edit, self.at, 1)
    }

    fn caret(&self) -> Caret {
        Caret::new(self.focused, self.caret_on)
    }

    fn shown(&self) -> Shown {
        let lay = self.lay();
        shown(
            self.text,
            &self.m,
            &self.edit,
            self.view,
            &lay,
            self.caret(),
            1,
        )
    }

    fn draw(&self, c: &mut Canvas) -> Told {
        let (lay, p) = (self.lay(), self.theme.paint());
        c.fill_rect(c.bounds(), self.theme.colors.button_face);
        let (m, caret) = (&self.m, self.caret());
        draw(
            c, self.text, &p, m, &self.edit, self.view, &lay, caret, None,
        );
        (c.take_spot(), c.take_caret())
    }

    fn take(&mut self, step: Step) {
        let (text, m, lay) = (self.text, self.m, self.lay());
        self.caret_on = true;
        match step {
            Step::Key(key) => {
                self.edit.key(key(), text, &m);
            }
            Step::Click(x, y) => {
                let at = pos_at(text, &m, &self.edit, &lay, self.view, x, y, 1);
                self.edit.place(at, false);
            }
            Step::Drag(x, y) => {
                select_drag(
                    text,
                    &m,
                    &mut self.edit,
                    &lay,
                    &mut self.view,
                    x,
                    y,
                    1,
                    false,
                );
                return;
            }
            Step::Paste(s) => {
                self.edit.paste(s);
            }
            Step::Replace => {
                let o = FindOpts {
                    match_case: true,
                    down: true,
                };
                self.edit.replace_all("o", "0o", &o);
            }
            Step::Blink => self.caret_on = false,
            Step::Leave => self.focused = false,
            Step::Return => self.focused = true,
        }
        if self.focused {
            let lay = self.lay();
            self.view.follow(text, &m, &self.edit, &lay, 1);
        }
    }
}

/// Runs `steps` on `w` at `scale`; how many frames drew less than half of the edit.
fn run(what: &str, w: &mut Window, steps: &[Step], scale: i32) -> usize {
    let canvas = || Canvas::with_scale(SIZE.0, SIZE.1, scale);
    let mut frame = canvas();
    w.draw(&mut frame);
    let mut small = 0;
    for (n, &step) in steps.iter().enumerate() {
        let was = w.shown();
        w.take(step);
        let rects = w.shown().changed(&was, w.text);
        let mut whole = canvas();
        let told = w.draw(&mut whole);
        for caret in [told.0.as_ref().map(|spot| spot.caret), told.1] {
            assert!(
                caret.is_none_or(|c| rects.iter().any(|r| r.intersect(&c) == c)),
                "{what}, step {n} {step:?}: the caret {caret:?} is outside {rects:?}"
            );
        }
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
        let px: i32 = rects.iter().map(|r| r.width * r.height).sum();
        small += usize::from(2 * px < BOX.width * BOX.height);
    }
    small
}

fn key(k: EditKey) -> MultiKey {
    MultiKey::Edit(k)
}

const LEFT: Step = Step::Key(|| {
    key(EditKey::Left {
        select: false,
        word: false,
    })
});
const RIGHT: Step = Step::Key(|| {
    key(EditKey::Right {
        select: false,
        word: false,
    })
});
const SHIFT_RIGHT: Step = Step::Key(|| {
    key(EditKey::Right {
        select: true,
        word: true,
    })
});
const SHIFT_LEFT: Step = Step::Key(|| {
    key(EditKey::Left {
        select: true,
        word: false,
    })
});
const SHIFT_DOWN: Step = Step::Key(|| MultiKey::Down { select: true });
const SHIFT_UP: Step = Step::Key(|| MultiKey::Up { select: true });
const DOWN: Step = Step::Key(|| MultiKey::Down { select: false });
const UP: Step = Step::Key(|| MultiKey::Up { select: false });
const HOME: Step = Step::Key(|| key(EditKey::Home { select: false }));
const END: Step = Step::Key(|| key(EditKey::End { select: false }));
const ENTER: Step = Step::Key(|| MultiKey::Enter);
const TAB: Step = Step::Key(|| MultiKey::Tab);
const BACK: Step = Step::Key(|| key(EditKey::Backspace { word: false }));
const DELETE: Step = Step::Key(|| key(EditKey::Delete { word: false }));
const UNDO: Step = Step::Key(|| key(EditKey::Undo));
const REDO: Step = Step::Key(|| key(EditKey::Redo));
const ALL: Step = Step::Key(|| key(EditKey::SelectAll));
const A: Step = Step::Key(|| key(EditKey::Insert("a".into())));
const G: Step = Step::Key(|| key(EditKey::Insert("g".into())));
const ALEF: Step = Step::Key(|| key(EditKey::Insert("\u{5D0}".into())));
const ACUTE: Step = Step::Key(|| key(EditKey::Insert("\u{301}".into())));

/// Typing and what takes it back, at each edge of the page and in each kind of line.
const SCRIPT: &[Step] = &[
    A,
    G,
    ACUTE,
    ACUTE,
    ACUTE,
    BACK,
    Step::Blink,
    A,
    LEFT,
    LEFT,
    G,
    DELETE,
    HOME,
    LEFT,
    A,
    UNDO,
    UNDO,
    REDO,
    REDO,
    END,
    ENTER,
    A,
    TAB,
    G,
    BACK,
    BACK,
    BACK,
    BACK,
    DELETE,
    UNDO,
    UNDO,
    DOWN,
    DOWN,
    SHIFT_DOWN,
    SHIFT_DOWN,
    SHIFT_RIGHT,
    LEFT,
    DOWN,
    ALEF,
    ALEF,
    A,
    SHIFT_LEFT,
    SHIFT_LEFT,
    SHIFT_LEFT,
    SHIFT_LEFT,
    RIGHT,
    SHIFT_UP,
    SHIFT_UP,
    SHIFT_UP,
    A,
    UNDO,
    Step::Click(60, 20),
    Step::Drag(90, 60),
    Step::Drag(40, 90),
    Step::Drag(200, 10),
    Step::Click(10, 60),
    DOWN,
    END,
    ACUTE,
    A,
    HOME,
    DELETE,
    UNDO,
    Step::Paste("one\n\ttwo\nthree\u{302}\u{303}\u{304}"),
    UNDO,
    REDO,
    SHIFT_UP,
    Step::Leave,
    Step::Return,
    Step::Leave,
    Step::Return,
    BACK,
    ALL,
    LEFT,
    ALL,
    A,
    UNDO,
    HOME,
    DOWN,
    DOWN,
    DOWN,
    END,
    A,
    A,
    G,
    BACK,
    SHIFT_UP,
    UP,
    Step::Replace,
    UNDO,
    ENTER,
    ENTER,
    UP,
    UP,
    BACK,
    BACK,
    Step::Blink,
    Step::Blink,
    UP,
];

fn scripts(look: Interface, settings: &Settings) {
    for (name, theme) in themes(look, settings) {
        let text = TextRenderer::load(&theme.fonts);
        for scale in [1, 2] {
            for (wrap, bars_always) in [(false, true), (false, false), (true, false)] {
                let mut m = Metrics {
                    wrap,
                    bars_always,
                    ..Metrics::for_font(&text, theme.fonts.size_px)
                };
                m.follow_look(&theme.controls());
                let mut w = Window {
                    theme: &theme,
                    text: &text,
                    at: BOX,
                    m,
                    edit: MultiEdit::new(&page()),
                    view: View::default(),
                    caret_on: true,
                    focused: true,
                };
                let what = format!("{name}, wrap {wrap}, bars {bars_always}");
                let small = run(&what, &mut w, SCRIPT, scale);
                assert!(
                    3 * small > SCRIPT.len(),
                    "{what}: {small} of {} frames kept to a part of the edit",
                    SCRIPT.len()
                );
            }
        }
    }
}

/// Text far taller than its rows inks past the rows beside it, into the one typed in.
#[test]
fn ink_past_the_next_row_stays_when_the_row_after_it_changes() {
    let theme = &themes(Interface::Classic, &Settings::default())[0].1;
    let text = TextRenderer::load(&theme.fonts);
    let m = Metrics {
        font_px: 24,
        line_h: 6,
        ..Metrics::default()
    };
    let row = Rect::new(0, 0, 100, m.line_h);
    let above = text.ink_past(row, "\u{C9}", false, m.font_px, 1).0;
    assert!(above > m.line_h, "{above} px over a row of {}", m.line_h);
    let mut w = Window {
        theme,
        text: &text,
        at: BOX,
        m,
        edit: MultiEdit::new(&"\u{C9}\n".repeat(9)),
        view: View::default(),
        caret_on: true,
        focused: true,
    };
    let typing = [
        G,
        DOWN,
        DOWN,
        DOWN,
        G,
        BACK,
        UNDO,
        DOWN,
        SHIFT_RIGHT,
        UP,
        ALEF,
        G,
    ];
    for scale in [1, 2] {
        run("tight rows", &mut w, &typing, scale);
    }
}

#[test]
fn the_caret_on_the_last_row_stays_in_a_box_of_any_height() {
    for look in [Interface::Classic, Interface::Blue] {
        for (name, theme) in themes(look, &Settings::default()) {
            let text = TextRenderer::load(&theme.fonts);
            let mut m = Metrics {
                bars_always: false,
                ..Metrics::for_font(&text, theme.fonts.size_px)
            };
            m.follow_look(&theme.controls());
            for (flat, over) in [false, true]
                .into_iter()
                .flat_map(|flat| (-1..=2).map(move |over| (flat, over)))
            {
                let edges = if flat { 0 } else { 4 };
                let mut w = Window {
                    theme: &theme,
                    text: &text,
                    at: Rect {
                        height: 3 * m.line_h + over + edges,
                        ..BOX
                    },
                    m: Metrics { flat, ..m },
                    edit: MultiEdit::new("one\ntwo\nthree\nfour"),
                    view: View::default(),
                    caret_on: true,
                    focused: true,
                };
                let what = format!("{name}, flat {flat}, {over} px over three rows");
                let steps = [DOWN, DOWN, DOWN, DOWN, G, A, Step::Blink, SHIFT_LEFT, BACK];
                for scale in [1, 2] {
                    run(&what, &mut w, &steps, scale);
                }
            }
        }
    }
}

#[test]
fn what_an_edit_names_draws_the_whole_frame_in_classic() {
    scripts(Interface::Classic, &Settings::default());
}

#[test]
fn what_an_edit_names_draws_the_whole_frame_in_blue() {
    scripts(Interface::Blue, &Settings::default());
}

#[test]
fn what_an_edit_names_draws_the_whole_frame_in_glass() {
    scripts(Interface::Glass, &Settings::default());
}

#[test]
fn what_an_edit_names_draws_the_whole_frame_in_onyx() {
    scripts(Interface::Glass, &onyx());
}
