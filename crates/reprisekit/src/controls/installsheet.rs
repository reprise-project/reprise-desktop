//! The install and uninstall sheet: what a program or package is, a button that installs or
//! uninstalls it, then its progress and how it ended.

use crate::access::{ROOT, Tree, accesskit::NodeId};
use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_PAD, BUTTON_W, LINE_H, SHIELD_LEAD};
use crate::controls::form::{self, Control, Event, Form, Item};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, escape_mnemonic};
use crate::theme::TextUnits;

pub const ACT: &str = "act";
pub const CANCEL: &str = "cancel";
pub const CLOSE: &str = "close";
/// The button of [`Sheet::run`].
pub const RUN: &str = "run";
/// The button of [`Sheet::clean_up`].
pub const CLEAN_UP: &str = "clean_up";
/// The check box of [`Sheet::only_me`].
pub const ONLY_ME: &str = "only_me";
/// Takes the program's settings away too.
pub const SETTINGS: &str = "settings";
const HEAD: &str = "head";
const OPEN: &str = "open";
const NOTE: &str = "note";
const DOING: &str = "doing";
const BAR: &str = "bar";
/// The bar's steps: a fraction of the run in thousandths.
const BAR_OF: u32 = 1000;
const FACT_IDS: [(&str, &str); 4] = [
    ("fact0", "value0"),
    ("fact1", "value1"),
    ("fact2", "value2"),
    ("fact3", "value3"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Install,
    Uninstall,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Its details are being read.
    Reading,
    /// Waiting for the answer. Without `ready` it cannot go ahead, and the note says why.
    Asking {
        ready: bool,
    },
    /// Under way: the share done when known, what it is doing, and whether Cancel stops it.
    Running {
        fraction: Option<f64>,
        doing: String,
        cancellable: bool,
    },
    Done,
    /// Stopped, and why.
    Failed(String),
    /// It may not go ahead at all: only Close is offered, and the note says why.
    Refused,
}

/// How a package file stands to the installed package of its name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Installed {
    /// Not installed, or its version cannot be told.
    #[default]
    No,
    /// This version is installed: going ahead reinstalls it.
    Same(String),
    /// Version `from` is installed and the file holds the newer `to`.
    Update { from: String, to: String },
    /// Version `from` is installed and the file holds the older `to`.
    Downgrade { from: String, to: String },
}

/// What the user picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Install or Uninstall.
    Go,
    /// Cancel, Escape or the close box before the end.
    Cancel,
    /// Close, Enter or Escape once it ended.
    Close,
    /// Start the program that was installed.
    Run,
    /// Open what removes the shared parts an uninstall left.
    CleanUp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub verb: Verb,
    /// The program's name, or the package file's.
    pub name: String,
    /// 32 px, at the top left; `None` leaves the slot empty.
    pub icon: Option<Canvas>,
    /// Label and value rows (Version, Size, Source), at most four.
    pub facts: Vec<(String, String)>,
    /// What else changes with it, or why it cannot go ahead.
    pub note: String,
    /// The lines the note has room for: [`NOTE_LINES`], or more after [`Sheet::make_room`].
    pub note_lines: usize,
    pub stage: Stage,
    /// For [`Verb::Install`] of a package file: what is installed of it.
    pub installed: Installed,
    /// Going ahead asks for an administrator: the act button wears the shield.
    pub shield: bool,
    /// "Only for me" while asking, and whether it is checked; None where it can't be picked.
    pub only_me: Option<bool>,
    /// For [`Verb::Uninstall`]: "Its settings too" while asking, and whether it is checked; None
    /// where they can't go with it. It greys while the program is open.
    pub settings: Option<bool>,
    /// Run beside Close once it is installed, for a package that brought one program.
    pub run: bool,
    /// Clean Up beside Close once it is uninstalled, for shared parts that stay on the disk.
    pub clean_up: bool,
    /// For [`Verb::Uninstall`]: the name of a program it takes away that is running, which stands
    /// under the question.
    pub open: Option<String>,
    /// The open program can save nothing once it is uninstalled: the line asks to save first.
    pub save_first: bool,
    /// What runs goes on without the sheet, which has Close in place of Cancel meanwhile.
    pub runs_on: bool,
}

impl Sheet {
    /// The caption the host puts on the frame.
    pub fn title(&self) -> String {
        match self.verb {
            Verb::Install => tr!("installsheet-title-install"),
            Verb::Uninstall => tr!("installsheet-title-uninstall"),
        }
    }

    fn headline(&self) -> String {
        let n = &self.name;
        match (&self.stage, self.verb) {
            (Stage::Reading, _) => tr!("installsheet-reading", name = n.as_str()),
            (Stage::Asking { .. }, Verb::Install) => match &self.installed {
                Installed::No => tr!("installsheet-ask-install", name = n.as_str()),
                Installed::Same(version) => tr!(
                    "installsheet-ask-reinstall",
                    name = n.as_str(),
                    version = version.as_str()
                ),
                Installed::Update { from, to } => tr!(
                    "installsheet-ask-update",
                    name = n.as_str(),
                    from = from.as_str(),
                    to = to.as_str()
                ),
                Installed::Downgrade { from, to } => tr!(
                    "installsheet-ask-downgrade",
                    name = n.as_str(),
                    from = from.as_str(),
                    to = to.as_str()
                ),
            },
            (Stage::Asking { .. }, Verb::Uninstall) => {
                tr!("installsheet-ask-uninstall", name = n.as_str())
            }
            (Stage::Running { .. }, Verb::Install) => {
                tr!("installsheet-installing", name = n.as_str())
            }
            (Stage::Running { .. }, Verb::Uninstall) => {
                tr!("installsheet-uninstalling", name = n.as_str())
            }
            (Stage::Done, Verb::Install) => tr!("installsheet-installed", name = n.as_str()),
            (Stage::Done, Verb::Uninstall) => tr!("installsheet-uninstalled", name = n.as_str()),
            (Stage::Failed(_), Verb::Install) => {
                tr!("installsheet-not-installed", name = n.as_str())
            }
            (Stage::Failed(_), Verb::Uninstall) => {
                tr!("installsheet-not-uninstalled", name = n.as_str())
            }
            (Stage::Refused, Verb::Install) => {
                tr!("installsheet-cannot-install", name = n.as_str())
            }
            (Stage::Refused, Verb::Uninstall) => {
                tr!("installsheet-cannot-uninstall", name = n.as_str())
            }
        }
    }

    /// The line under the question to uninstall a program that is open.
    fn still_open(&self) -> Option<String> {
        let open = self.open.as_deref()?;
        let asks = self.stage == Stage::Asking { ready: true } && self.verb == Verb::Uninstall;
        asks.then(|| match self.save_first {
            true => tr!("installsheet-save-first", program = open),
            false => tr!("installsheet-still-open", program = open),
        })
    }

    /// Gives the note room for all its lines in `text` at `px` grown by `u`, up to
    /// [`MOST_NOTE_LINES`]. The room never shrinks, so the buttons stay in place through the
    /// stages.
    pub fn make_room(&mut self, text: &TextRenderer, px: u32, u: TextUnits) {
        let most = MOST_NOTE_LINES;
        let lines = crate::text::wrap_capped(text, &self.note, u.len(COL_W), px, false, most);
        self.note_lines = self.note_lines.max(lines.len());
    }

    /// All that it asks, for a host to see that it asks something else; None while it can't go
    /// ahead.
    pub fn question(&self) -> Option<(String, Option<String>)> {
        (self.stage == Stage::Asking { ready: true }).then(|| (self.headline(), self.still_open()))
    }

    /// Whether Close is the only way left.
    fn ended(&self) -> bool {
        matches!(self.stage, Stage::Done | Stage::Failed(_) | Stage::Refused)
            || self.runs_on && matches!(self.stage, Stage::Running { .. })
    }

    /// The button a form event stands for. Enter presses the default button: Cancel while asking,
    /// so Enter never goes ahead.
    pub fn choice(&self, ev: &Event) -> Option<Choice> {
        match ev {
            Event::Pressed(ACT) => Some(Choice::Go),
            Event::Pressed(CLOSE) => Some(Choice::Close),
            Event::Pressed(RUN) => Some(Choice::Run),
            Event::Pressed(CLEAN_UP) => Some(Choice::CleanUp),
            Event::Pressed(CANCEL) | Event::Default | Event::Cancel if self.ended() => {
                Some(Choice::Close)
            }
            Event::Pressed(CANCEL) | Event::Default | Event::Cancel => Some(Choice::Cancel),
            _ => None,
        }
    }
}

const W: i32 = 400;
const MARGIN: i32 = 12;
const ICON: Rect = Rect::new(MARGIN, 12, 32, 32);
const TEXT_X: i32 = 56;
const COL_W: i32 = W - TEXT_X - MARGIN;
const HEAD_Y: i32 = 14;
const HEAD_LINES: usize = 2;
const FACTS_Y: i32 = 52;
const FACT_H: i32 = 16;
const LABEL_W: i32 = 64;
/// The least lines the note's slot holds, or the step line and the bar under it.
pub const NOTE_LINES: usize = 4;
const MOST_NOTE_LINES: usize = 12;
const NOTE_GAP: i32 = 8;
const BAR_GAP: i32 = 4;
const BAR_H: i32 = 16;
const BUTTON_GAP_Y: i32 = 14;

fn note_y(s: &Sheet) -> i32 {
    FACTS_Y + s.facts.len().min(FACT_IDS.len()) as i32 * FACT_H + NOTE_GAP
}

fn button_y(s: &Sheet) -> i32 {
    note_y(s) + s.note_lines as i32 * LINE_H + BUTTON_GAP_Y
}

fn bar_rect(s: &Sheet) -> Rect {
    Rect::new(TEXT_X, note_y(s) + LINE_H + BAR_GAP, COL_W, BAR_H)
}

/// The client size at 100%: it stays the same through every stage, but for a note that needs more
/// room.
pub fn client(s: &Sheet) -> (i32, i32) {
    (W, button_y(s) + BUTTON_H + MARGIN)
}

/// Note `id` at `y`: `body` wrapped to the column at `px` grown by `u`, at most `max` lines, the
/// last ending in "..." when cut.
fn wrapped(
    id: &'static str,
    y: i32,
    body: &str,
    max: usize,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
) -> Item {
    let lines = crate::text::wrap_capped(text, body, u.len(COL_W), px, false, max);
    let shown: Vec<&str> = lines.iter().map(|l| l.text.as_ref()).collect();
    Item::lines_at(id, TEXT_X, y, COL_W, &shown).lang(lines.first().and_then(|l| l.lang))
}

/// Lay `s`'s stage out as a consent form ([`Form::set_consent`]) whose default is Cancel (Close once
/// it ended). A new stage builds it again and takes the old one's wait ([`Form::carry_gate`]).
pub fn form(s: &Sheet, text: &TextRenderer, px: u32, u: TextUnits) -> Form {
    let mut items = Vec::new();
    if let Some(icon) = &s.icon {
        items.push(Item::picture("icon", ICON, Some(icon.clone())));
    }
    let open = s.still_open();
    let lines = HEAD_LINES - usize::from(open.is_some());
    items.push(wrapped(HEAD, HEAD_Y, &s.headline(), lines, text, px, u));
    if let Some(open) = open {
        let y = HEAD_Y + lines as i32 * LINE_H;
        items.push(wrapped(OPEN, y, &open, 1, text, px, u));
    }
    let value_w = COL_W - LABEL_W;
    for (i, ((label, value), (lid, vid))) in s.facts.iter().zip(FACT_IDS).enumerate() {
        let y = FACTS_Y + i as i32 * FACT_H;
        let value = text.ellipsize(value, u.len(value_w), false, px);
        items.push(Item::label_at(
            lid,
            TEXT_X,
            y,
            LABEL_W,
            &escape_mnemonic(label),
        ));
        items.push(
            Item::label_at(
                vid,
                TEXT_X + LABEL_W,
                y,
                value_w,
                &escape_mnemonic(&value.text),
            )
            .lang(value.lang),
        );
    }
    let y = note_y(s);
    match &s.stage {
        Stage::Running {
            doing, fraction, ..
        } => {
            let doing = text.ellipsize(doing, u.len(COL_W), false, px);
            items.push(
                Item::label_at(DOING, TEXT_X, y, COL_W, &escape_mnemonic(&doing.text))
                    .lang(doing.lang),
            );
            let done = fraction.unwrap_or(0.0).clamp(0.0, 1.0) * f64::from(BAR_OF);
            items.push(Item::progress(BAR, bar_rect(s), done.round() as u32, BAR_OF).running());
        }
        stage => {
            let body = match stage {
                Stage::Failed(why) => why.as_str(),
                _ => s.note.as_str(),
            };
            items.push(wrapped(NOTE, y, body, s.note_lines, text, px, u));
        }
    }
    let by = button_y(s);
    let right = Rect::new(W - MARGIN - BUTTON_W, by, BUTTON_W, BUTTON_H);
    let left = |w: i32| Rect::new(right.x - BUTTON_GAP - w, by, w, BUTTON_H);
    let fitting = |label: &str, lead: i32| {
        let ink = u.design(text.measure(&label.replace('&', ""), false, px));
        BUTTON_W.max(ink + 2 * BUTTON_PAD + lead)
    };
    let focus = if s.ended() {
        if s.run && s.stage == Stage::Done {
            let run = tr!("installsheet-run");
            items.push(Item::button(RUN, left(BUTTON_W), &run, true, false));
        }
        if s.clean_up && s.stage == Stage::Done {
            let label = tr!("installsheet-clean-up");
            let w = left(fitting(&label, 0));
            items.push(Item::button(CLEAN_UP, w, &label, true, false));
        }
        items.push(Item::button(CLOSE, right, &tr!("close"), true, true));
        CLOSE
    } else {
        let act = match (s.verb, &s.installed) {
            (Verb::Install, Installed::Same(_)) => tr!("installsheet-reinstall"),
            (Verb::Install, _) => tr!("installsheet-install"),
            (Verb::Uninstall, _) => tr!("installsheet-uninstall"),
        };
        let act_w = match s.shield {
            true => fitting(&act, SHIELD_LEAD),
            false => BUTTON_W,
        };
        let ready = s.stage == Stage::Asking { ready: true };
        let cancellable = match &s.stage {
            Stage::Running { cancellable, .. } => *cancellable,
            _ => true,
        };
        let button = Item::button(ACT, left(act_w), &act, ready, false);
        items.push(match s.shield {
            true => button.shielded(),
            false => button,
        });
        if let (true, Some(on)) = (ready, s.only_me) {
            let y = by + (BUTTON_H - LINE_H) / 2;
            items.push(Item::check(ONLY_ME, MARGIN, y, &tr!("installsheet-only-me")).checked(on));
        }
        if let (true, Some(on)) = (ready, s.settings) {
            let y = by + (BUTTON_H - LINE_H) / 2;
            let check = Item::check(SETTINGS, MARGIN, y, &tr!("installsheet-settings"));
            items.push(check.checked(on).enabled(s.open.is_none()));
        }
        items.push(Item::button(
            CANCEL,
            right,
            &tr!("cancel"),
            cancellable,
            true,
        ));
        CANCEL
    };
    let mut f = Form::new(items);
    f.focus_id(focus);
    f.set_consent();
    f
}

/// Whether `f`, laid out from `s`, cuts none of the rows that hold `word`, nor the note when it
/// does.
pub fn shows_whole(s: &Sheet, f: &Form, word: &str) -> bool {
    let packed = |t: &str| t.split_whitespace().collect::<String>();
    let whole = |id: &str, text: &str| {
        let shown = match f.item(id).map(|i| &i.control) {
            Some(Control::Label { text: shown, .. }) => {
                packed(shown) == packed(&escape_mnemonic(text))
            }
            Some(Control::Lines(lines)) => packed(&lines.concat()) == packed(text),
            _ => false,
        };
        !text.contains(word) || shown
    };
    (s.facts.iter().zip(FACT_IDS)).all(|((_, value), (_, id))| whole(id, value))
        && whole(NOTE, &s.note)
}

/// Paint the sheet's `form` on `c`, whose top-left is the client's.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, f: &Form, px: u32) {
    c.fill_rect(c.bounds(), p.cs.button_face);
    form::draw(c, text, p, f, true, px);
}

/// The sheet's screen reader nodes under the root; returns the focused node.
pub fn access(f: &Form, tree: &mut Tree, text: &TextRenderer, px: u32) -> Option<NodeId> {
    f.access(tree, ROOT, text, px)
}

#[cfg(test)]
#[path = "installsheet_tests.rs"]
mod tests;
