//! The share and screenshot dialog, run as our own child (`reprise-portal --pick`): `pick` feeds it
//! an `Input` on stdin, reads a `Choice` on stdout, nothing when it closed without one, and kills
//! it when the frontend cancels. Cancel is the default button, so Enter never shares by accident.

use crate::dialog::{self, Prompt};
use crate::wayland::Target;
use reprisebus::mutex::lock;
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::askingapp::{APP_ID, AskingApp};
use reprisekit::controls::form::{CANCEL, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::treeview::{self, Node, TreeView};
use reprisekit::controls::updown::{self, UpDown};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub struct Entry {
    pub label: String,
    pub icon: String,
    pub screen: bool,
    pub target: Target,
}

/// The client with a Remember or Delay row; a dialog without one is [`ROW`] shorter.
pub const CLIENT: (i32, i32) = (391, 393);
const GROUP: Rect = Rect::new(9, 66, 368, TREE.y + TREE.height + GROUP_FOOT - 66);
const TREE: Rect = Rect::new(24, 81, 338, 210);
const BUTTON_Y: i32 = 361;
const REMEMBER: Rect = Rect::new(9, 318, 13, 13);
/// The Delay box's row, in Remember's place: its label, the up-down and its unit.
const DELAY_LABEL: Rect = Rect::new(9, 322, 44, 13);
const DELAY: Rect = Rect::new(57, 318, updown::WIDTH, updown::HEIGHT);
const DELAY_UNITS: Rect = Rect::new(DELAY.x + updown::WIDTH + 6, 322, 60, 13);
/// "Include the window frame" in the Delay row, after its unit; in Remember's place without one.
const FRAME: Rect = Rect::new(DELAY_UNITS.x + DELAY_UNITS.width + 8, 322, 182, 13);
const FRAME_ALONE: Rect = Rect::new(REMEMBER.x, REMEMBER.y, 240, 13);
/// The Remember or Delay row's height with its gap to the buttons.
const ROW: i32 = BUTTON_Y - REMEMBER.y;
/// The Sources tree's least size on a small work area: two rows tall inside its edges.
const TREE_MIN: (i32, i32) = (240, 40);
/// The Sources group's room under the tree, as at its sides.
const GROUP_FOOT: i32 = 15;
/// A room shorter than this at 100% raises the Sources group to the consent line and puts the
/// note under the group: over it, a two-line consent line and a three-line note leave no room
/// for the tree's first row.
const NOTE_UNDER: i32 = 167;
/// The raised group's gap under the consent line, and its least gap under the header icon.
const RAISED_GAP: i32 = 7;
const ICON_GAP: i32 = 4;
const HEADER_ICON: &str = "preferences-desktop-display";
pub const SCREEN_ICON: &str = "computer";
const FALLBACK_ICON: &str = "application-x-executable";

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    #[default]
    Share,
    Screenshot,
}

impl Purpose {
    fn title(self) -> String {
        match self {
            Purpose::Share => tr!("picker-share-title"),
            Purpose::Screenshot => tr!("permit-screenshot-title"),
        }
    }

    fn prompt(self, who: &str, rows: &[Row]) -> String {
        let screens = rows.iter().any(|r| r.screen);
        let windows = rows.iter().any(|r| !r.screen);
        match self {
            Purpose::Share if !windows => tr!("picker-share-screen-prompt", who = who),
            Purpose::Share if !screens => tr!("picker-share-window-prompt", who = who),
            Purpose::Share => tr!("picker-share-prompt", who = who),
            Purpose::Screenshot => tr!("picker-screenshot-prompt", who = who),
        }
    }

    fn note(self) -> String {
        match self {
            Purpose::Share => tr!("picker-share-note"),
            Purpose::Screenshot => tr!("picker-screenshot-note"),
        }
    }

    fn accept(self) -> String {
        match self {
            Purpose::Share => tr!("picker-share"),
            Purpose::Screenshot => tr!("picker-take"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Picked {
    pub target: Target,
    pub remember: bool,
    /// Seconds; 0 without a Delay box.
    pub delay: u8,
    /// "Include the window frame" ticked with a window picked.
    pub frame: bool,
}

/// One share or screenshot picker on screen at a time, across every program and request, given
/// out in the order they asked: a second waits for the first's answer.
static OPEN: Turns = Turns::new();

/// A single slot that blocking callers take first come, first served.
struct Turns {
    line: Mutex<Line>,
    moved: Condvar,
}

struct Line {
    held: bool,
    /// Tickets of the callers waiting, oldest first.
    waiting: VecDeque<u64>,
    next: u64,
}

/// The picker's slot, held until dropped. [`pick`] takes it, so a caller lists what to offer
/// only once its turn came.
pub struct Turn<'a>(&'a Turns);

/// Waits for the picker's slot; None once `cancel` is set. Blocks.
pub fn turn(cancel: &AtomicBool) -> Option<Turn<'static>> {
    OPEN.take(cancel)
}

impl Turns {
    const fn new() -> Turns {
        Turns {
            line: Mutex::new(Line { held: false, waiting: VecDeque::new(), next: 0 }),
            moved: Condvar::new(),
        }
    }

    /// Waits for the slot behind every caller already waiting; None once `cancel` is set, leaving
    /// the line. Blocks.
    fn take(&self, cancel: &AtomicBool) -> Option<Turn<'_>> {
        let mut line = lock(&self.line);
        let ticket = line.next;
        line.next += 1;
        line.waiting.push_back(ticket);
        loop {
            if cancel.load(Ordering::SeqCst) {
                line.waiting.retain(|&t| t != ticket);
                drop(line);
                self.moved.notify_all();
                return None;
            }
            if !line.held && line.waiting.front() == Some(&ticket) {
                line.waiting.pop_front();
                line.held = true;
                return Some(Turn(self));
            }
            line =
                (self.moved.wait_timeout(line, dialog::CHECK)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        lock(&self.0.line).held = false;
        self.0.moved.notify_all();
    }
}

/// Show the dialog, modal on `parent`, holding `_turn` until it is answered; returns the chosen
/// target, whether Remember was ticked, the delay set and the frame box, offered starting at
/// `frame`, or None on Cancel or a frontend `Close`. Blocks.
#[allow(clippy::too_many_arguments)]
pub fn pick(
    _turn: Turn<'static>,
    purpose: Purpose,
    app: AskingApp,
    asks: crate::inputlink::Asks,
    entries: Vec<Entry>,
    preselect: Option<usize>,
    remember: Option<bool>,
    delay: Option<u8>,
    frame: Option<bool>,
    parent: Option<String>,
    cancel: Arc<AtomicBool>,
) -> Option<Picked> {
    let input = Input {
        purpose,
        parent,
        app,
        preselect,
        remember,
        delay,
        frame,
        rows: entries
            .iter()
            .map(|e| Row {
                screen: e.screen,
                icon: e.icon.clone(),
                label: e.label.replace(['\n', '\t'], " "),
            })
            .collect(),
    };
    let c: Choice = dialog::run_toml(&["--pick"], &input, Some(asks), &cancel)?;
    entries.into_iter().nth(c.index).map(|e| Picked {
        target: e.target,
        remember: c.remember,
        delay: c.delay,
        frame: c.frame,
    })
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
struct Choice {
    /// Into [`Input::rows`].
    index: usize,
    remember: bool,
    delay: u8,
    frame: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
struct Row {
    screen: bool,
    icon: String,
    label: String,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
struct Input {
    purpose: Purpose,
    parent: Option<String>,
    app: AskingApp,
    preselect: Option<usize>,
    /// Whether Remember starts ticked, where it is offered.
    remember: Option<bool>,
    /// The Delay box's first value, for a screenshot that offers one.
    delay: Option<u8>,
    /// Whether "Include the window frame" starts ticked, for a screenshot that offers it.
    frame: Option<bool>,
    rows: Vec<Row>,
}

pub fn run_dialog() {
    let Some(input) = dialog::read_input::<Input>() else {
        return;
    };
    if input.rows.is_empty() {
        return;
    }
    let Input { purpose, parent, app, preselect, remember, delay, frame, rows } = input;
    let chosen: Arc<Mutex<Option<Choice>>> = Arc::new(Mutex::new(None));
    let mut icons = dialog::icons();
    let px = treeview::icon_px(repriseapp::start_forms().controls().text);
    let form = build_form(purpose, &rows, preselect, remember, delay, frame, &app, |name| {
        icons.get(name, px)
    });
    let icon = icons.get(HEADER_ICON, dialog::ICON_PX);
    repriseapp::run(Box::new(prompt(purpose, rows, form, icon, parent, chosen.clone())))
        .unwrap_or_else(|e| e.exit());
    if let Some(c) = *chosen.lock().unwrap() {
        dialog::answer(&c);
    }
}

/// The tree, screens before windows, and the visible row of each of `rows` in it.
fn build_tree(
    rows: &[Row],
    mut icon_for: impl FnMut(&str) -> Option<Canvas>,
) -> (TreeView, Vec<usize>) {
    let mut roots = Vec::new();
    let (mut index, mut visible) = (vec![0; rows.len()], 0);
    let folder = icon_for("folder");
    for (screen, title) in [(true, tr!("picker-screens")), (false, tr!("picker-windows"))] {
        if !rows.iter().any(|r| r.screen == screen) {
            continue;
        }
        let mut branch = Node::new(&title, true);
        branch.icon = folder.clone();
        branch.expanded = true;
        for (i, r) in rows.iter().enumerate().filter(|(_, r)| r.screen == screen) {
            let mut n = Node::new(&r.label, false);
            n.icon = icon_for(&r.icon).or_else(|| icon_for(FALLBACK_ICON));
            branch.children.push(n);
            index[i] = visible + branch.children.len();
        }
        visible += 1 + branch.children.len();
        roots.push(branch);
    }
    (TreeView::new(roots, reprisekit::controls::treeview::Style::Plain), index)
}

#[allow(clippy::too_many_arguments)]
fn build_form(
    purpose: Purpose,
    rows: &[Row],
    preselect: Option<usize>,
    remember: Option<bool>,
    delay: Option<u8>,
    frame: Option<bool>,
    app: &AskingApp,
    icon_for: impl FnMut(&str) -> Option<Canvas>,
) -> Form {
    let (w, _) = CLIENT;
    let (mut tree, index) = build_tree(rows, icon_for);
    // `select` reads only rows in view; any look's sizes serve.
    let cm = ControlMetrics::CLASSIC;
    let lay = reprisekit::controls::treeview::layout_without_text(&tree, TREE, &cm);
    let start = preselect.and_then(|i| index.get(i).copied()).unwrap_or(1);
    tree.select(start, &lay);
    let on_window = picked_row(rows, &tree).is_some_and(|i| !rows[i].screen);
    let asked = purpose.prompt(&crate::permit::who(app), rows);
    let mut items = Vec::from(dialog::wrapping_header(w, asked.clone(), purpose.note()));
    let at = items[0].rect;
    items.extend([
        Item::group("group", GROUP, &tr!("picker-sources")),
        Item::new("tree", TREE, Control::Tree(tree)).named(tr!("picker-sources")),
    ]);
    if let Some(checked) = remember {
        items.push(Item::new(
            "remember",
            REMEMBER,
            Control::Check { label: tr!("remember-choice"), checked, enabled: true, mixed: None },
        ));
    }
    if let Some(s) = delay {
        let max = repriseconf::config::SHOT_DELAY_MAX.into();
        items.extend([
            Item::label("delay_label", DELAY_LABEL, &tr!("picker-delay")),
            Item::new("delay", DELAY, Control::UpDown(UpDown::new(s.into(), 0, max)))
                .named(tr!("picker-delay-name")),
            Item::label("delay_units", DELAY_UNITS, &tr!("picker-delay-units")),
        ]);
    }
    if let Some(checked) = frame {
        items.push(Item::new(
            "frame",
            if delay.is_some() { FRAME } else { FRAME_ALONE },
            Control::Check { label: tr!("picker-frame"), checked, enabled: on_window, mixed: None },
        ));
    }
    let row = if remember.is_some() || delay.is_some() || frame.is_some() { 0 } else { ROW };
    items.extend(dialog::buttons(
        GROUP.right() - 11,
        BUTTON_Y - row,
        ("share", &purpose.accept()),
        ("cancel", &reprisekit::kit_tr!("cancel")),
    ));
    if let Some(id) = app.line(&asked, (at.x, at.bottom()), at.width) {
        items[1..].iter_mut().for_each(|it| it.rect.y += id.rect.height);
        items.insert(1, id);
    }
    let mut f = Form::new(items);
    f.focus_id("tree");
    f.set_consent();
    f.set_question(&["prompt", APP_ID, "note"]);
    f
}

/// The dialog's client at 100% text: [`CLIENT`], less [`ROW`] without Remember, Delay or the
/// frame box, with the app id's line.
fn client(form: &Form) -> (i32, i32) {
    let row = ["remember", "delay", "frame"];
    let cut = if row.iter().any(|id| form.item(id).is_some()) { 0 } else { ROW };
    (CLIENT.0, CLIENT.1 - cut + id_h(form))
}

/// How far the app id's line moves all under the prompt down.
fn id_h(form: &Form) -> i32 {
    form.item(APP_ID).map_or(0, |it| it.rect.height)
}

/// Lays the dialog out for `room` at 100% text: the tree and its Sources group give up height
/// down to [`TREE_MIN`]; the rows and the buttons follow, and the header's
/// lines narrow to the room even past the tree. A room under [`NOTE_UNDER`] tall raises the group
/// to the consent line and puts the note under it. Returns its size.
fn lay(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let full = client(form);
    let button_y = BUTTON_Y - (CLIENT.1 - full.1);
    let id_h = id_h(form);
    let under = room.1 < NOTE_UNDER + id_h;
    // The header icon keeps its px, so at 100% text it reaches below a one-line prompt.
    let icon = dialog::ICON_AT.1 + form.units().design(dialog::ICON_PX) + ICON_GAP;
    let raised = (dialog::PROMPT_Y + LINE_H + id_h + RAISED_GAP).max(icon);
    let lift = if under { GROUP.y + id_h - raised } else { 0 };
    // The note takes a line and Remember's gap under the group; the rows under it rise by the rest.
    let gap = REMEMBER.y - GROUP.bottom();
    let rise = if under { lift - LINE_H - gap } else { 0 };
    let narrow = (full.0 - room.0).clamp(0, TREE.width - TREE_MIN.0);
    let short = (full.1 - rise - room.1).clamp(0, TREE.height - TREE_MIN.1);
    let cut =
        |r: Rect, short| Rect::new(r.x, r.y + id_h - lift, r.width - narrow, r.height - short);
    let up = |r: Rect| Rect::new(r.x, r.y + id_h - short - rise, r.width, r.height);
    let buttons = dialog::buttons(
        GROUP.right() - 11 - narrow,
        button_y - short - rise,
        ("share", ""),
        ("cancel", ""),
    );
    let right = (full.0 - narrow).min(room.0) - 11;
    let line = |x, y| Rect::new(x, y, right - x, LINE_H);
    let note = match under {
        false => line(dialog::TEXT_X, dialog::NOTE_Y + id_h),
        true => line(GROUP.x, GROUP.bottom() + id_h - lift - short + gap),
    };
    let rects = [
        ("prompt", line(dialog::TEXT_X, dialog::PROMPT_Y)),
        (APP_ID, line(dialog::TEXT_X, dialog::PROMPT_Y + LINE_H)),
        ("note", note),
        ("group", cut(GROUP, short)),
        ("tree", cut(TREE, short)),
        ("remember", up(REMEMBER)),
        ("delay_label", up(DELAY_LABEL)),
        ("delay", up(DELAY)),
        ("delay_units", up(DELAY_UNITS)),
        (
            "frame",
            up(match form.item("delay") {
                Some(_) => FRAME,
                None => FRAME_ALONE,
            }),
        ),
    ]
    .into_iter()
    .chain(buttons.map(|b| (b.id, b.rect)));
    for (id, r) in rects {
        if let Some(it) = form.item_mut(id) {
            it.rect = r;
        }
    }
    if let Some(it) = form.item_mut("tree")
        && let Control::Tree(tv) = &mut it.control
    {
        let lay = reprisekit::controls::treeview::layout_without_text(
            tv,
            it.rect,
            &ControlMetrics::CLASSIC,
        );
        tv.follow(&lay);
    }
    (full.0 - narrow, full.1 - short - rise)
}

fn prompt(
    purpose: Purpose,
    rows: Vec<Row>,
    form: Form,
    icon: Option<Canvas>,
    parent: Option<String>,
    chosen: Arc<Mutex<Option<Choice>>>,
) -> Prompt {
    let shown = rows.clone();
    Prompt {
        parent,
        modal: true,
        on_cancel: Box::new(|_, _| {}),
        title: purpose.title(),
        size: client(&form),
        form,
        icon,
        window_icon: Some(HEADER_ICON),
        accept: "share",
        cancel: "cancel",
        on_accept: Box::new(move |form| match selection(&rows, form) {
            Some(index) => {
                let delay = form.spin("delay").map_or(0, |u| u8::try_from(u.value()).unwrap_or(0));
                *chosen.lock().unwrap() = Some(Choice {
                    index,
                    remember: form.checked("remember").unwrap_or(false),
                    delay,
                    frame: !rows[index].screen && form.checked("frame").unwrap_or(false),
                });
                true
            }
            None => false,
        }),
        others: Vec::new(),
        on_change: Some(Box::new(move |form| {
            let on_window = selection(&shown, form).is_some_and(|i| !shown[i].screen);
            form.set_enabled("frame", on_window);
        })),
        job: None,
        fit: Some(FormScroll::new(&["share", CANCEL], lay).head(&["prompt"])),
        on_token: None,
        answered: false,
    }
}

fn selection(rows: &[Row], form: &Form) -> Option<usize> {
    match form.control("tree")? {
        Control::Tree(tv) => picked_row(rows, tv),
        _ => None,
    }
}

fn picked_row(rows: &[Row], tree: &TreeView) -> Option<usize> {
    let path = tree.selected.as_ref()?;
    let [branch, child] = path[..] else {
        return None;
    };
    let screen = branch == 0 && rows.iter().any(|r| r.screen);
    rows.iter().enumerate().filter(|(_, r)| r.screen == screen).nth(child).map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialog::tests::drawn;
    use repriseapp::KeyInput;
    use repriseapp::keys::dialog_key;
    use reprisekit::access::{Act, Gesture, Request, Route, gesture};
    use reprisekit::controls::form;
    use reprisekit::controls::form::{Event, Key};
    use reprisekit::interface::Interface;
    use reprisekit::text::TextRenderer;
    use reprisekit::textedit::keysym;
    use std::time::Duration;

    fn chromium() -> AskingApp {
        AskingApp { name: "Chromium".into(), ..unlisted() }
    }

    /// An app without a desktop entry goes by its id.
    fn unlisted() -> AskingApp {
        let id = "org.chromium.Chromium";
        AskingApp { name: id.into(), id: id.into() }
    }

    fn rows() -> Vec<Row> {
        vec![
            Row { screen: false, icon: "chromium".into(), label: "gdm 0 - Chromium".into() },
            Row { screen: true, icon: SCREEN_ICON.into(), label: "Virtual-1 (1920x1080)".into() },
            Row { screen: false, icon: "".into(), label: "foot".into() },
        ]
    }

    /// Spins until `n` callers wait in `turns`' line.
    fn until_waiting(turns: &Turns, n: usize) {
        let start = std::time::Instant::now();
        while lock(&turns.line).waiting.len() < n {
            assert!(start.elapsed() < reprisebus::testbus::CEILING, "{n} callers never lined up");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_second_picker_waits_until_the_first_is_answered() {
        let turns = Turns::new();
        let first = turns.take(&AtomicBool::new(false)).expect("the free slot");
        let (shown, now_up) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| {
                let _second = turns.take(&AtomicBool::new(false));
                shown.send(()).unwrap();
            });
            until_waiting(&turns, 1);
            let early = now_up.recv_timeout(Duration::from_millis(100));
            assert!(early.is_err());
            drop(first);
            let late = now_up.recv_timeout(Duration::from_secs(60));
            assert!(late.is_ok());
        });
    }

    #[test]
    fn waiting_pickers_open_in_the_order_they_asked() {
        let turns = Turns::new();
        let first = turns.take(&AtomicBool::new(false)).expect("the free slot");
        let (shown, order) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            for (n, name) in ["A", "B", "C"].into_iter().enumerate() {
                let shown = shown.clone();
                let turns = &turns;
                s.spawn(move || {
                    let _turn = turns.take(&AtomicBool::new(false));
                    shown.send(name).unwrap();
                });
                until_waiting(turns, n + 1);
            }
            drop(first);
        });
        let got: Vec<_> = order.try_iter().collect();
        assert_eq!(got, ["A", "B", "C"]);
    }

    #[test]
    fn a_request_closed_while_waiting_leaves_the_line_without_its_turn() {
        let turns = Turns::new();
        let first = turns.take(&AtomicBool::new(false)).expect("the free slot");
        let cancel = AtomicBool::new(false);
        let (closed_tx, closed) = std::sync::mpsc::channel();
        let (next_tx, next) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| closed_tx.send(turns.take(&cancel).is_some()).unwrap());
            until_waiting(&turns, 1);
            s.spawn(|| {
                let _turn = turns.take(&AtomicBool::new(false));
                next_tx.send(()).unwrap();
            });
            until_waiting(&turns, 2);
            cancel.store(true, Ordering::SeqCst);
            let gave_up = closed.recv_timeout(Duration::from_secs(60));
            assert_eq!(gave_up, Ok(false), "a closed request gives up its wait");
            assert!(lock(&turns.line).held, "the first picker keeps the slot");
            drop(first);
            let late = next.recv_timeout(Duration::from_secs(60));
            assert!(late.is_ok(), "the one behind the closed request gets the slot");
        });
    }

    #[test]
    fn screens_come_first_and_indexes_map_back() {
        let (tv, index) = build_tree(&rows(), |_| None);
        let labels: Vec<String> =
            tv.visible().iter().map(|r| tv.node(&r.path).unwrap().label.clone()).collect();
        assert_eq!(
            labels,
            ["Screens:", "Virtual-1 (1920x1080)", "Windows:", "gdm 0 - Chromium", "foot"]
        );
        assert_eq!(index, [3, 1, 4]);
    }

    #[test]
    fn alt_letter_is_an_access_key() {
        let key = |sym: u32, utf8: &str, alt: bool| KeyInput {
            sym,
            utf8: Some(utf8.into()),
            mods: repriseapp::Mods { ctrl: false, shift: false, alt },
            edit: reprisekit::textedit::key_for(sym, false, false, Some(utf8)),
        };
        assert_eq!(dialog_key(&key(0x61, "a", true)), Some(form::Key::Access('a')));
        assert_eq!(dialog_key(&key(0x41, "A", true)), Some(form::Key::Access('A')));
        assert_eq!(
            dialog_key(&key(0x61, "a", false)),
            Some(form::Key::Edit(reprisekit::textedit::EditKey::Insert("a".into())))
        );
        assert_eq!(
            dialog_key(&KeyInput {
                sym: keysym::ESCAPE,
                utf8: None,
                mods: repriseapp::Mods::ALT,
                edit: None,
            }),
            Some(form::Key::Escape)
        );
    }

    #[test]
    fn the_picker_fits_its_text() {
        for (purpose, remember, delay) in
            [(Purpose::Share, true, None), (Purpose::Screenshot, false, Some(3))]
        {
            let over = crate::dialog::overflows(|_, _| {
                build_form(
                    purpose,
                    &rows(),
                    Some(1),
                    remember.then_some(false),
                    delay,
                    delay.map(|_| false),
                    &chromium(),
                    |_| None,
                )
                .fits(FormScroll::new(&["share", CANCEL], lay))
            });
            assert!(over.is_empty(), "{purpose:?}: {}", over.join("\n"));
        }
    }

    #[test]
    fn a_short_work_area_keeps_the_buttons_in_the_window() {
        // 720x450 is a 1440x900 screen at scale 2.
        use reprisekit::frame::{Chrome, FrameGeometry};
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150, 200] {
                let base = reprisekit::interfaces::theme_for(i);
                let m = &base.with_text_size(pct).metrics;
                let total = (720, 450 - m.taskbar_height);
                let client = FrameGeometry::client_size_for_total(
                    m,
                    total.0,
                    total.1,
                    false,
                    Chrome::DIALOG,
                );
                for (purpose, remember, delay) in
                    [(Purpose::Share, true, None), (Purpose::Screenshot, false, Some(3))]
                {
                    let frame = delay.map(|_| false);
                    let form = build_form(
                        purpose,
                        &rows(),
                        Some(2),
                        remember.then_some(false),
                        delay,
                        frame,
                        &AskingApp::default(),
                        |_| None,
                    );
                    if pct == 150 {
                        let mut p = prompt(purpose, rows(), form, None, None, Arc::default());
                        let mut ctx = crate::dialog::test_ctx(pct);
                        ctx.theme = base.clone();
                        ctx.size = client;
                        repriseapp::App::event(
                            &mut p,
                            repriseapp::MAIN,
                            repriseapp::Event::Resized,
                            &mut ctx,
                        );
                        let view = p.form.view.unwrap().rect;
                        let row = p.form.focus_part().unwrap();
                        assert!(
                            view.intersect(&row) == row,
                            "{i:?} 150% {purpose:?}: the picked source shows"
                        );
                        continue;
                    }
                    let mut p = prompt(purpose, rows(), form, None, None, Arc::default());
                    let mut ctx = crate::dialog::test_ctx(pct);
                    ctx.theme = base.clone();
                    ctx.size = client;
                    let u = ctx.forms().text;
                    let at = |p: &Prompt, id| u.rect(p.form.item(id).unwrap().rect);
                    let event = |p: &mut Prompt, ctx: &mut repriseapp::Ctx, ev| {
                        repriseapp::App::event(p, repriseapp::MAIN, ev, ctx)
                    };
                    event(&mut p, &mut ctx, repriseapp::Event::Resized);
                    let name = format!("{i:?} {pct}% {purpose:?}");
                    let fit = p.fit.as_ref().unwrap();
                    assert_eq!(fit.scrolls(&p.form), pct > 100, "{name}");
                    let view = p.form.view.unwrap().rect;
                    let row = p.form.focus_part().unwrap();
                    assert!(
                        row.height < p.form.item("tree").unwrap().rect.height,
                        "{name}: the tree's selected row"
                    );
                    assert!(
                        view.intersect(&row) == row,
                        "{name}: the picked source {row:?} shows in {view:?}"
                    );
                    let (take, cancel) = (at(&p, "share"), at(&p, "cancel"));
                    assert!(
                        cancel.right() <= client.0 && cancel.bottom() <= client.1,
                        "{name}: {cancel:?} ends inside {client:?}"
                    );
                    let foot = if remember { "remember" } else { "delay" };
                    let wheel = repriseapp::Event::Pointer(repriseapp::PointerInput::Scroll {
                        x: 4,
                        y: 4,
                        rows: 100,
                    });
                    event(&mut p, &mut ctx, wheel);
                    let shown =
                        (p.fit.as_ref().unwrap().bar(&p.form)).map_or(take.y, |b| b.bottom());
                    let foot = at(&p, foot);
                    assert!(
                        at(&p, "group").bottom() <= foot.y && foot.bottom() <= shown,
                        "{name}: {foot:?} shows by {shown}"
                    );
                    assert!(shown <= take.y, "{name}: the buttons stay clear");
                    assert_eq!(selection(&rows(), &p.form), Some(2), "the pick stays");
                    for scale in [1, 2] {
                        let t = ctx.forms().scaled(scale);
                        let text = TextRenderer::load(&t.fonts);
                        let (w, h) = (client.0 * scale, client.1 * scale);
                        let mut c = drawn(&p.form, (w, h), &text, &t);
                        p.fit.as_ref().unwrap().draw(&mut c, &t.paint(), &p.form);
                        let face = t.colors.button_face.argb();
                        for b in [take, cancel] {
                            let foot = (b.bottom() - 3) * scale..b.bottom() * scale;
                            let xs = b.x * scale..b.right() * scale;
                            assert!(
                                foot.flat_map(|y| xs.clone().map(move |x| (x, y)))
                                    .any(|(x, y)| c.get(x, y) != face),
                                "{name} x{scale}: {b:?}'s foot is drawn"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn screenshot_picker_pixels() {
        reprisekit::pins::fonts();
        let hash = reprisekit::pins::fnv;
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 200] {
                let mut ctx = crate::dialog::test_ctx(pct);
                ctx.theme = reprisekit::theme::Theme {
                    access_keys: true,
                    ..reprisekit::interfaces::theme_for(i)
                };
                ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
                let built = build_form(
                    Purpose::Screenshot,
                    &rows(),
                    Some(1),
                    None,
                    Some(3),
                    Some(true),
                    &chromium(),
                    |_| None,
                );
                ctx.size = if pct == 100 { client(&built) } else { (704, 346) };
                let mut p =
                    prompt(Purpose::Screenshot, rows(), built.clone(), None, None, Arc::default());
                repriseapp::App::event(
                    &mut p,
                    repriseapp::MAIN,
                    repriseapp::Event::Resized,
                    &mut ctx,
                );
                if pct == 100 {
                    assert_eq!(
                        p.form.items, built.items,
                        "{i:?}: a client the size of the dialog keeps it as built"
                    );
                } else {
                    repriseapp::App::event(&mut p, repriseapp::MAIN, wheel(3), &mut ctx);
                    assert!(p.fit.as_ref().unwrap().offset().1 > 0, "{i:?}: scrolled");
                }
                let fit = p.fit.as_ref().unwrap();
                for scale in [1, 2] {
                    let t = ctx.forms().scaled(scale);
                    let text = TextRenderer::load(&t.fonts);
                    let (w, h) = (ctx.size.0 * scale, ctx.size.1 * scale);
                    let mut c = drawn(&p.form, (w, h), &text, &t);
                    fit.draw(&mut c, &t.paint(), &p.form);
                    let key = match pct {
                        100 => format!("{}-x{scale}", i.name()),
                        _ => format!("{}-{pct}-scrolled-x{scale}", i.name()),
                    };
                    got.push((key, hash(&c)));
                }
            }
        }
        reprisekit::check_pins!("screenshot_picker", &got);
    }

    #[test]
    fn picker_pixels_at_full_size() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                for (purpose, delay) in [(Purpose::Share, None), (Purpose::Screenshot, Some(3))] {
                    let mut ctx = crate::dialog::test_ctx(pct);
                    ctx.theme = reprisekit::theme::Theme {
                        access_keys: true,
                        ..reprisekit::interfaces::theme_for(i)
                    };
                    ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
                    let frame = delay.map(|_| false);
                    let form = build_form(
                        purpose,
                        &rows(),
                        Some(1),
                        None,
                        delay,
                        frame,
                        &AskingApp::default(),
                        |_| None,
                    );
                    let mut p = prompt(purpose, rows(), form, None, None, Arc::default());
                    ctx.size = ctx.forms().text.size(p.size);
                    repriseapp::App::event(
                        &mut p,
                        repriseapp::MAIN,
                        repriseapp::Event::Resized,
                        &mut ctx,
                    );
                    let name = format!("{i:?} {pct}% {purpose:?}");
                    let fit = p.fit.as_ref().unwrap();
                    assert!(!fit.scrolls(&p.form), "{name}: the dialog fits whole");
                    let at = |id| p.form.item(id).unwrap().rect;
                    let (group, tree) = (at("group"), at("tree"));
                    assert_eq!(group.bottom() - tree.bottom(), GROUP_FOOT, "{name}");
                    let under = match delay {
                        Some(_) => at("delay").y,
                        None => at("share").y,
                    };
                    assert_eq!(under - group.bottom(), 12, "{name}: what follows the group");
                    assert_eq!(
                        repriseapp::Extended::window_icon(&p, repriseapp::MAIN),
                        Some(HEADER_ICON)
                    );
                    for scale in [1, 2] {
                        let t = ctx.forms().scaled(scale);
                        let text = TextRenderer::load(&t.fonts);
                        let (w, h) = (ctx.size.0 * scale, ctx.size.1 * scale);
                        let mut c = drawn(&p.form, (w, h), &text, &t);
                        fit.draw(&mut c, &t.paint(), &p.form);
                        let key = format!("{}-{purpose:?}-{pct}-x{scale}", i.name());
                        got.push((key, reprisekit::pins::fnv(&c)));
                    }
                }
            }
        }
        reprisekit::check_pins!("picker_full_size", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_picker() {
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme { access_keys: true, ..Theme::default() };
        let text = reprisekit::text::TextRenderer::load(&FontConfig::default());
        let form = build_form(
            Purpose::Share,
            &rows(),
            Some(1),
            Some(false),
            None,
            None,
            &chromium(),
            |_| None,
        );
        let c = drawn(&form, CLIENT, &text, &theme);
        reprisekit::raster::write_preview(&c, "picker-preview.png");
    }

    /// The share dialog with Remember and the screenshot dialog with its Delay and frame boxes,
    /// each with its accept button's access key.
    fn both_forms() -> [(form::Form, char); 2] {
        let share = build_form(
            Purpose::Share,
            &rows(),
            Some(1),
            Some(false),
            None,
            None,
            &chromium(),
            |_| None,
        );
        let shot = build_form(
            Purpose::Screenshot,
            &rows(),
            Some(1),
            None,
            Some(3),
            Some(false),
            &chromium(),
            |_| None,
        );
        [(share, 's'), (shot, 't')]
    }

    #[test]
    fn a_bare_letter_shares_nothing() {
        for (mut f, accept) in both_forms() {
            let delay = f.spin("delay").cloned();
            for c in ['s', 't', 'r', 'd', 'f'] {
                assert_eq!(f.key(Key::Char(c)), Event::None, "{c} with {accept}");
            }
            assert_eq!(f.checked("remember"), (accept == 's').then_some(false));
            assert_eq!(f.spin("delay"), delay.as_ref(), "the Delay box keeps its value");
            assert_eq!(f.key(Key::Access(accept)), Event::Pressed("share"));
        }
    }

    #[test]
    fn tab_then_enter_or_space_shares_nothing() {
        for (mut f, accept) in both_forms() {
            for _ in 0..4 {
                f.key(Key::Tab { back: false });
                let mut g = f.clone();
                assert_eq!(f.key(Key::Enter), Event::Pressed("cancel"), "{accept}");
                assert_ne!(g.key(Key::Space), Event::Pressed("share"), "{accept}");
            }
        }
    }

    #[test]
    fn the_share_prompt_names_only_the_kinds_listed() {
        let meet = AskingApp { name: "Meet".into(), ..Default::default() };
        let prompt = |rows: &[Row]| {
            let f = build_form(Purpose::Share, rows, None, None, None, None, &meet, |_| None);
            f.lines("prompt").unwrap().concat()
        };
        let (screens, windows): (Vec<_>, Vec<_>) = rows().into_iter().partition(|r| r.screen);
        let both = "Meet wants to see your screen or a window.";
        assert_eq!(prompt(&rows()), both);
        assert_eq!(prompt(&screens), "Meet wants to see your screen.");
        assert_eq!(prompt(&windows), "Meet wants to see one of your windows.");
        let meet = AskingApp { id: "org.example.Meet".into(), ..meet };
        let f = build_form(Purpose::Share, &rows(), None, None, None, None, &meet, |_| None);
        let end = "The system knows this program by the app ID org.example.Meet.\n\
                   Choose one to share. It will see everything shown on it.";
        assert_eq!(crate::dialog::tests::heard(&f), format!("{both}\n{end}"));
    }

    #[test]
    fn remember_is_offered_only_when_asked_and_starts_off() {
        assert_eq!(
            build_form(
                Purpose::Share,
                &rows(),
                None,
                None,
                None,
                None,
                &AskingApp::default(),
                |_| { None }
            )
            .checked("remember"),
            None
        );
        assert_eq!(
            build_form(
                Purpose::Share,
                &rows(),
                None,
                Some(false),
                None,
                None,
                &AskingApp::default(),
                |_| { None }
            )
            .checked("remember"),
            Some(false)
        );
    }

    #[test]
    fn a_screenshot_offers_the_delay_and_take_hands_it_back() {
        let none = build_form(
            Purpose::Share,
            &rows(),
            Some(1),
            Some(false),
            None,
            None,
            &AskingApp::default(),
            |_| None,
        );
        assert!(none.item("delay").is_none(), "sharing waits for nothing");
        let chosen = Arc::new(Mutex::new(None));
        let form = build_form(
            Purpose::Screenshot,
            &rows(),
            Some(1),
            None,
            Some(3),
            None,
            &AskingApp::default(),
            |_| None,
        );
        let mut p = prompt(Purpose::Screenshot, rows(), form, None, None, chosen.clone());
        if let Some(u) = p.form.spin_mut("delay") {
            assert_eq!(u.value(), 3, "starts at [screenshot] delay");
            u.step(2);
        }
        let ev = p.form.key(form::Key::Access('t'));
        p.decide(ev);
        assert_eq!(
            *chosen.lock().unwrap(),
            Some(Choice { index: 1, remember: false, delay: 5, frame: false })
        );
    }

    fn frame_box(f: &Form) -> (bool, bool) {
        match f.control("frame") {
            Some(Control::Check { checked, enabled, .. }) => (*checked, *enabled),
            _ => panic!("the frame box"),
        }
    }

    #[test]
    fn the_frame_box_greys_on_a_screen_and_take_hands_it_back_for_a_window() {
        let share = build_form(
            Purpose::Share,
            &rows(),
            Some(1),
            Some(false),
            None,
            None,
            &AskingApp::default(),
            |_| None,
        );
        assert!(share.item("frame").is_none(), "sharing offers no frame");
        let chosen = Arc::new(Mutex::new(None));
        let form = build_form(
            Purpose::Screenshot,
            &rows(),
            Some(1),
            None,
            Some(0),
            Some(true),
            &AskingApp::default(),
            |_| None,
        );
        assert_eq!(frame_box(&form), (true, false), "ticked, greyed on a screen");
        let mut p = prompt(Purpose::Screenshot, rows(), form.clone(), None, None, chosen.clone());
        let ev = p.form.key(form::Key::Access('t'));
        p.decide(ev);
        assert_eq!(chosen.lock().unwrap().map(|c| c.frame), Some(false), "a screen has none");
        let mut p = prompt(Purpose::Screenshot, rows(), form, None, None, chosen.clone());
        for _ in 0..2 {
            let ev = p.form.key(form::Key::Down);
            p.decide(ev);
        }
        assert_eq!(selection(&rows(), &p.form), Some(0), "the first window");
        assert_eq!(frame_box(&p.form), (true, true), "lit on a window");
        let ev = p.form.key(form::Key::Access('t'));
        p.decide(ev);
        assert_eq!(
            *chosen.lock().unwrap(),
            Some(Choice { index: 0, remember: false, delay: 0, frame: true })
        );
    }

    #[test]
    fn enter_on_the_preselected_tree_shares_nothing() {
        let chosen = Arc::new(Mutex::new(None));
        let form =
            build_form(Purpose::Share, &rows(), Some(1), None, None, None, &chromium(), |_| None);
        let mut p = prompt(Purpose::Share, rows(), form, None, None, chosen.clone());
        assert_eq!(selection(&rows(), &p.form), Some(1), "the last pick starts selected");
        let ev = p.form.key(form::Key::Enter);
        p.decide(ev);
        assert_eq!(*chosen.lock().unwrap(), None);
        assert_eq!(p.form.default_button(), p.form.index_of("cancel"));
    }

    #[test]
    fn a_source_row_is_its_source_and_a_branch_row_no_selection() {
        let (tree, index) = build_tree(&rows(), |_| None);
        let lay = reprisekit::controls::treeview::layout_without_text(
            &tree,
            TREE,
            &ControlMetrics::CLASSIC,
        );
        let mut form = Form::new(vec![Item::new("tree", TREE, Control::Tree(tree))]);
        for (row, picked) in
            [(index[0], Some(0)), (index[1], Some(1)), (index[2], Some(2)), (0, None)]
        {
            if let Some(Control::Tree(tv)) = form.control_mut("tree") {
                tv.select(row, &lay);
            }
            assert_eq!(selection(&rows(), &form), picked);
        }
    }

    /// The clients a short work area leaves the dialog, from 560x240 to 760x420.
    fn short_clients() -> impl Iterator<Item = (i32, i32)> {
        (560..=760).step_by(50).flat_map(|w| (240..=420).step_by(45).map(move |h| (w, h)))
    }

    /// The pick dialog for `purpose` fitted to `client` in look `i` at `ctx`'s text size, asked
    /// for by `app`, the source at index 2 picked and its consent gate open.
    fn fitted(
        ctx: &mut repriseapp::Ctx,
        i: reprisekit::interface::Interface,
        client: (i32, i32),
        purpose: Purpose,
        app: &AskingApp,
        chosen: Arc<Mutex<Option<Choice>>>,
    ) -> Prompt {
        fitted_with(ctx, i, client, (purpose, app), (&rows(), 2), chosen)
    }

    /// [`fitted`] listing `rows`, source `pick` picked.
    fn fitted_with(
        ctx: &mut repriseapp::Ctx,
        i: reprisekit::interface::Interface,
        client: (i32, i32),
        (purpose, app): (Purpose, &AskingApp),
        (rows, pick): (&[Row], usize),
        chosen: Arc<Mutex<Option<Choice>>>,
    ) -> Prompt {
        let (remember, delay) = match purpose {
            Purpose::Share => (true, None),
            Purpose::Screenshot => (false, Some(3)),
        };
        let form = build_form(
            purpose,
            rows,
            Some(pick),
            remember.then_some(false),
            delay,
            None,
            app,
            |_| None,
        );
        let mut p = prompt(purpose, rows.to_vec(), form, None, None, chosen);
        ctx.theme = reprisekit::interfaces::theme_for(i);
        ctx.size = client;
        repriseapp::App::event(&mut p, repriseapp::MAIN, repriseapp::Event::Resized, ctx);
        let armed = std::time::Instant::now().checked_sub(form::CONSENT_ARM);
        p.form.consent_focused(armed.unwrap());
        p
    }

    /// The dialog's tree as a reader gets it, and what was published.
    fn published(
        p: &mut Prompt,
        ctx: &repriseapp::Ctx,
    ) -> (reprisekit::access::Tree, reprisekit::access::Published) {
        let mut tree = reprisekit::access::Tree::window("T", ctx.size);
        repriseapp::Extended::access(p, repriseapp::MAIN, &mut tree, ctx);
        let mut published = reprisekit::access::Published::default();
        published.update(tree.clone());
        (tree, published)
    }

    /// The item whose `access` part published node `id`: the nearest node up from it that is
    /// keyed by an item.
    fn owner(
        tree: &reprisekit::access::Tree,
        f: &Form,
        id: reprisekit::access::accesskit::NodeId,
    ) -> Option<usize> {
        use reprisekit::access::Tree;
        let parents: std::collections::HashMap<_, _> =
            (tree.nodes()).flat_map(|(p, n)| n.children().iter().map(move |&c| (c, p))).collect();
        let mut at = id;
        loop {
            let up = *parents.get(&at)?;
            if let Some(k) = f.items.iter().position(|it| Tree::id_of(up, it.id) == at) {
                return Some(k);
            }
            at = up;
        }
    }

    /// Every node a reader can click or focus in `p` is acted on where its own control is: on
    /// the part of it in view, and on Share or Cancel only for that button.
    /// Returns how many requests acted and how many scroll their node in first.
    fn assert_acts_on_its_own_control(
        p: &mut Prompt,
        ctx: &repriseapp::Ctx,
        name: &str,
    ) -> (usize, usize) {
        let (tree, published) = published(p, ctx);
        let px = p.form.units().px(ctx.base_px());
        let u = p.form.units();
        let fit = p.fit.as_ref().unwrap();
        let clip = fit.clip(&p.form);
        let f = &p.form;
        let button =
            |k: Option<usize>| k.is_some_and(|k| ["share", "cancel"].contains(&f.items[k].id));
        let (mut acted, mut revealed) = (0, 0);
        for (id, n) in tree.nodes() {
            for act in [Act::Click, Act::Focus] {
                let t = match published.route(Request { node: id, act }) {
                    Route::Act(t) => t,
                    Route::Reveal { .. } => {
                        revealed += 1;
                        continue;
                    }
                    Route::None => continue,
                };
                acted += 1;
                let (x, y) = (t.at.0 as i32, t.at.1 as i32);
                let hit = f.hit(x, y, &ctx.text, px).map(|h| h.item);
                let owner = owner(&tree, f, id);
                let what =
                    format!("{name}: {act:?} on {:?} {:?} at {:?}", n.role(), n.label(), (x, y));
                assert!(
                    !button(hit) || hit == owner,
                    "{what} presses {:?}",
                    hit.map(|k| f.items[k].id)
                );
                let Some(o) = owner else {
                    assert_eq!(n.role(), reprisekit::access::accesskit::Role::ScrollBar, "{what}");
                    assert_eq!(hit, None, "{what}: a bar is no control of the form's");
                    continue;
                };
                let it = &f.items[o];
                let held = u.rect(f.flowed(it));
                let shown = if button(Some(o)) { held } else { clip };
                assert!(shown.contains(x, y), "{what}: outside {shown:?}");
                match hit {
                    _ if f.can_focus(it.id) => {
                        assert_eq!(hit, Some(o), "{what}: lands on {}", it.id);
                    }
                    Some(k) if k != o => {
                        let r = u.rect(f.flowed(&f.items[k]));
                        let into = held.intersect(&r) == r;
                        assert!(into, "{what}: lands on {} out of {}", f.items[k].id, it.id);
                    }
                    _ => {}
                }
            }
        }
        (acted, revealed)
    }

    #[test]
    fn a_readers_click_lands_on_the_control_it_names_at_every_short_size() {
        let mut hidden = 0;
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150, 200] {
                let mut ctx = crate::dialog::test_ctx(pct);
                for client in short_clients() {
                    for purpose in [Purpose::Share, Purpose::Screenshot] {
                        let mut p = fitted(
                            &mut ctx,
                            i,
                            client,
                            purpose,
                            &AskingApp::default(),
                            Arc::default(),
                        );
                        let name = format!("{i:?} {pct}% {client:?} {purpose:?}");
                        let (acted, revealed) = assert_acts_on_its_own_control(&mut p, &ctx, &name);
                        assert!(acted > 10, "{name}: {acted} acted");
                        if p.fit.as_ref().unwrap().scrolls(&p.form) {
                            hidden += revealed;
                            repriseapp::App::event(&mut p, repriseapp::MAIN, wheel(100), &mut ctx);
                            let name = format!("{name} scrolled");
                            assert_acts_on_its_own_control(&mut p, &ctx, &name);
                        }
                    }
                }
            }
        }
        assert!(hidden > 100, "{hidden} nodes scrolled out");
    }

    #[test]
    fn a_share_after_a_cancel_in_one_dispatch_shares_nothing() {
        let mut ctx = crate::dialog::test_ctx(100);
        let chosen = Arc::new(Mutex::new(None));
        let mut open = || {
            let i = Interface::Classic;
            fitted(&mut ctx, i, CLIENT, Purpose::Share, &AskingApp::default(), chosen.clone())
        };
        let share = |p: &mut Prompt| p.decide(form::Event::Pressed("share"));
        let mut p = open();
        assert!(p.decide(form::Event::Cancel).quit);
        assert!(!share(&mut p).quit, "a Share after it answers nothing");
        assert_eq!(*chosen.lock().unwrap(), None, "the Cancel stands");
        assert!(share(&mut open()).quit);
        assert!(chosen.lock().unwrap().is_some(), "a Share alone shares");
    }

    #[test]
    fn a_readers_cancel_between_a_resize_and_its_draw_cancels() {
        // The narrow client moves Share to where Cancel was.
        use reprisekit::access::accesskit::Role;
        let mut ctx = crate::dialog::test_ctx(100);
        let i = Interface::Classic;
        let full =
            fitted(&mut ctx, i, CLIENT, Purpose::Share, &AskingApp::default(), Arc::default());
        let centre = |id| full.form.rect(id).map(|r| r.x + r.width / 2).unwrap();
        let dx = centre("cancel") - centre("share");
        let narrow = (CLIENT.0 - dx, CLIENT.1);
        let chosen = Arc::new(Mutex::new(None));
        let mut p =
            fitted(&mut ctx, i, narrow, Purpose::Share, &AskingApp::default(), chosen.clone());
        let (tree, before) = published(&mut p, &ctx);
        let cancel = tree.find(Role::DefaultButton, "Cancel").unwrap();
        let click = |published: &reprisekit::access::Published| {
            let req = Request { node: cancel, act: Act::Click };
            match published.route(req) {
                Route::Act(t) => match gesture(Act::Click, t) {
                    Some(Gesture::Click((x, y))) => (x as i32, y as i32),
                    g => panic!("a click on a button clicks, not {g:?}"),
                },
                r => panic!("a click on a button acts, not {r:?}"),
            }
        };

        ctx.size = CLIENT;
        repriseapp::App::event(&mut p, repriseapp::MAIN, repriseapp::Event::Resized, &mut ctx);
        let px = p.form.units().px(ctx.base_px());
        let hit =
            |p: &Prompt, (x, y)| (p.form.hit(x, y, &ctx.text, px)).map(|h| p.form.items[h.item].id);
        assert_eq!(
            hit(&p, click(&before)),
            Some("share"),
            "the tree from before the resize aims Cancel's click at Share"
        );
        let (x, y) = click(&published(&mut p, &ctx).1);
        assert_eq!(hit(&p, (x, y)), Some("cancel"));
        let (button, mods) = (repriseapp::BTN_LEFT, repriseapp::Mods::default());
        let press = repriseapp::PointerInput::Press { x, y, button, time: 1, mods };
        let release = repriseapp::PointerInput::Release { x, y, button, mods };
        let mut event = |input| {
            let ev = repriseapp::Event::Pointer(input);
            repriseapp::App::event(&mut p, repriseapp::MAIN, ev, &mut ctx)
        };
        event(press);
        assert!(event(release).quit, "the click closes the dialog");
        assert!(chosen.lock().unwrap().is_none(), "and shares nothing");
    }

    fn wheel(rows: i32) -> repriseapp::Event {
        repriseapp::Event::Pointer(repriseapp::PointerInput::Scroll { x: 4, y: 4, rows })
    }

    #[test]
    fn a_readers_click_on_a_hidden_source_scrolls_it_in_and_shares_nothing() {
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [150, 200] {
                let mut ctx = crate::dialog::test_ctx(pct);
                for client in [(704, 346), (560, 240)] {
                    let share = Purpose::Share;
                    let mut probe =
                        fitted(&mut ctx, i, client, share, &AskingApp::default(), Arc::default());
                    let (tree, _) = published(&mut probe, &ctx);
                    let nodes: Vec<_> = tree.nodes().map(|(id, n)| (id, n.clone())).collect();
                    for (id, n) in nodes {
                        for act in [Act::Click, Act::Focus] {
                            let chosen = Arc::new(Mutex::new(None));
                            let mut p = fitted(
                                &mut ctx,
                                i,
                                client,
                                share,
                                &AskingApp::default(),
                                chosen.clone(),
                            );
                            let name = format!(
                                "{i:?} {pct}% {client:?} {act:?} on {:?} {:?}",
                                n.role(),
                                n.label()
                            );
                            let req = Request { node: id, act };
                            let mut route = published(&mut p, &ctx).1.route(req);
                            for _ in 0..4 {
                                let Route::Reveal { reveal, .. } = route else {
                                    break;
                                };
                                let b = reveal.node;
                                let node = Rect::new(
                                    b.x0 as i32,
                                    b.y0 as i32,
                                    (b.x1 - b.x0).ceil() as i32,
                                    (b.y1 - b.y0).ceil() as i32,
                                );
                                let at = (reveal.at.0 as i32, reveal.at.1 as i32);
                                let r = repriseapp::Reader::Reveal {
                                    at,
                                    row: reveal.row,
                                    node,
                                    view: reveal.view,
                                };
                                repriseapp::Extended::reader(&mut p, repriseapp::MAIN, r, &ctx);
                                route = published(&mut p, &ctx).1.route(req);
                            }
                            let Route::Act(t) = route else {
                                assert!(
                                    !matches!(route, Route::Reveal { .. }),
                                    "{name}: never comes in"
                                );
                                continue;
                            };
                            let owner = owner(&published(&mut p, &ctx).0, &p.form, id);
                            let is_share = owner.is_some_and(|k| p.form.items[k].id == "share");
                            let (x, y) = match gesture(act, t) {
                                Some(Gesture::Click((x, y))) => (x as i32, y as i32),
                                Some(Gesture::Focus((x, y))) => {
                                    let at = (x as i32, y as i32);
                                    let focus = repriseapp::Reader::Focus(at);
                                    repriseapp::Extended::reader(
                                        &mut p,
                                        repriseapp::MAIN,
                                        focus,
                                        &ctx,
                                    );
                                    assert!(chosen.lock().unwrap().is_none(), "{name}");
                                    let item = |o: usize| p.form.items[o].id;
                                    let Some(o) = owner.filter(|&o| p.form.can_focus(item(o)))
                                    else {
                                        continue;
                                    };
                                    assert_eq!(p.form.focus(), Some(o), "{name}: focused");
                                    let view = p.form.view.unwrap().rect;
                                    let part = p.form.focus_part().unwrap();
                                    let kept = ["share", "cancel"].contains(&item(o));
                                    let shown = kept || view.intersect(&part) == part;
                                    assert!(shown, "{name}: {part:?} shows in {view:?}");
                                    continue;
                                }
                                _ => continue,
                            };
                            let mods = repriseapp::Mods::default();
                            let button = repriseapp::BTN_LEFT;
                            for input in [
                                repriseapp::PointerInput::Press { x, y, button, time: 1, mods },
                                repriseapp::PointerInput::Release { x, y, button, mods },
                            ] {
                                let ev = repriseapp::Event::Pointer(input);
                                repriseapp::App::event(&mut p, repriseapp::MAIN, ev, &mut ctx);
                            }
                            let shared = chosen.lock().unwrap().is_some();
                            assert_eq!(shared, is_share, "{name}: shares only on Share");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn no_key_shares_in_a_scrolled_dialog() {
        const SPACE: u32 = 0x20;
        let key = |sym: u32, utf8: Option<&str>| {
            repriseapp::Event::Key(KeyInput {
                sym,
                utf8: utf8.map(Into::into),
                mods: repriseapp::Mods::default(),
                edit: reprisekit::textedit::key_for(sym, false, false, utf8),
            })
        };
        let mut ctx = crate::dialog::test_ctx(200);
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for purpose in [Purpose::Share, Purpose::Screenshot] {
                let scrolled = |ctx: &mut repriseapp::Ctx, chosen| {
                    let mut p = fitted(ctx, i, (704, 346), purpose, &chromium(), chosen);
                    repriseapp::App::event(&mut p, repriseapp::MAIN, wheel(3), ctx);
                    let fit = p.fit.as_ref().unwrap();
                    assert!(fit.offset().1 > 0 && fit.bar(&p.form).is_some(), "{i:?}");
                    p
                };
                let chosen = Arc::new(Mutex::new(None));
                let mut p = scrolled(&mut ctx, chosen.clone());
                for c in ['s', 't', 'r', 'd'] {
                    let sym = c as u32;
                    let reply = repriseapp::App::event(
                        &mut p,
                        repriseapp::MAIN,
                        key(sym, Some(&c.to_string())),
                        &mut ctx,
                    );
                    assert!(!reply.quit, "{i:?} {purpose:?}: {c}");
                }
                assert_eq!(*chosen.lock().unwrap(), None);
                for tabs in 1..=4 {
                    for last in [keysym::RETURN, SPACE] {
                        let chosen = Arc::new(Mutex::new(None));
                        let mut p = scrolled(&mut ctx, chosen.clone());
                        for _ in 0..tabs {
                            repriseapp::App::event(
                                &mut p,
                                repriseapp::MAIN,
                                key(keysym::TAB, None),
                                &mut ctx,
                            );
                        }
                        let utf8 = (last == SPACE).then_some(" ");
                        repriseapp::App::event(&mut p, repriseapp::MAIN, key(last, utf8), &mut ctx);
                        assert_eq!(
                            *chosen.lock().unwrap(),
                            None,
                            "{i:?} {purpose:?} {tabs} tabs, {last:#x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_app_name_wraps_the_prompt_inside_the_view() {
        let app = &unlisted();
        let mut ctx = crate::dialog::test_ctx(200);
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for client in [(704, 346), (1000, 1000)] {
                let p = fitted(&mut ctx, i, client, Purpose::Share, app, Arc::default());
                let f = &p.form;
                let u = f.units();
                let px = u.px(ctx.base_px());
                let prompt = f.flowed(f.item("prompt").unwrap());
                let words = Purpose::Share.prompt(&app.said(), &rows());
                let width = u.rect(prompt).width;
                let lines = reprisekit::text::wrap(ctx.text.dialog(f.font), &words, width, px);
                let name = format!("{i:?} {client:?}");
                let short = client.1 < 1000;
                assert!(lines.len() > 1 || !short, "{name}: {lines:?}");
                assert_eq!(
                    lines.iter().map(|l| l.as_str()).collect::<String>().replace(' ', ""),
                    words.replace(' ', ""),
                    "{name}: every word shows"
                );
                assert_eq!(
                    prompt.height,
                    lines.len() as i32 * LINE_H,
                    "{name}: the line grows to hold them"
                );
                let view = f.view.unwrap().rect;
                assert!(prompt.right() <= view.right(), "{name}: {prompt:?} ends in {view:?}");
                let note = f.flowed(f.item("note").unwrap());
                assert!(note.y >= prompt.bottom(), "{name}: the note moves down");
            }
        }
    }

    /// The tree's picked path and its row in px while the row shows in the tree.
    fn picked_row(p: &Prompt) -> Option<(Vec<usize>, Rect)> {
        let f = &p.form;
        let tree = f.item("tree")?;
        let Control::Tree(tv) = &tree.control else {
            return None;
        };
        let row = f.focus_part_px()?;
        let shown = f.focus() == f.items.iter().position(|it| it.id == "tree");
        let picked = tv.selected.clone()?;
        (shown && row != f.units().rect(f.flowed(tree))).then_some((picked, row))
    }

    fn centre(r: Rect) -> (i32, i32) {
        (r.x + r.width / 2, r.y + r.height / 2)
    }

    fn click(p: &mut Prompt, ctx: &mut repriseapp::Ctx, r: Rect) {
        let ((x, y), mods, button) = (centre(r), repriseapp::Mods::default(), repriseapp::BTN_LEFT);
        for input in [
            repriseapp::PointerInput::Press { x, y, button, time: 1, mods },
            repriseapp::PointerInput::Release { x, y, button, mods },
        ] {
            repriseapp::App::event(p, repriseapp::MAIN, repriseapp::Event::Pointer(input), ctx);
        }
    }

    #[test]
    fn the_dialog_opens_with_the_consent_line_and_then_the_picked_source_in_view() {
        // Only a client under 230 px tall (more with large text) may cut the line or the row short.
        let mut long = rows();
        long.extend((0..12).map(|k| Row {
            screen: false,
            icon: String::new(),
            label: format!("Window {k}"),
        }));
        let clients = [240, 280, 300, 330, 346, 420]
            .into_iter()
            .flat_map(|h| [560, 660, 704, 760].map(|w| (w, h)))
            .chain(short_clients())
            .chain([
                (560, 230),
                (480, 230),
                (704, 220),
                (560, 200),
                (480, 180),
                (400, 160),
                (704, 200),
                (1000, 200),
            ])
            .collect::<Vec<_>>();
        let mut wrong = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let fonts = reprisekit::interfaces::theme_for(i).fonts;
            for pct in [100, 125, 150, 175, 200] {
                let mut ctx = crate::dialog::test_ctx(pct);
                ctx.text = reprisekit::text::TextRenderer::load(&fonts).into();
                for &client in &clients {
                    for purpose in [Purpose::Share, Purpose::Screenshot] {
                        for rs in [&rows()[..], &long[..]] {
                            for pick in [0, 2, rs.len() - 1] {
                                for app in [&chromium(), &unlisted()] {
                                    let mut p = fitted_with(
                                        &mut ctx,
                                        i,
                                        client,
                                        (purpose, app),
                                        (rs, pick),
                                        Arc::default(),
                                    );
                                    let f = &p.form;
                                    let u = f.units();
                                    let view = p.fit.as_ref().unwrap().clip(f);
                                    let asker = [Some("prompt"), f.item(APP_ID).map(|it| it.id)];
                                    let line = (asker.into_iter().flatten())
                                        .map(|id| u.rect(f.flowed(f.item(id).unwrap())))
                                        .reduce(|a, b| a.union(&b))
                                        .unwrap();
                                    let tree = f.item("tree").unwrap();
                                    let Control::Tree(tv) = &tree.control else { unreachable!() };
                                    let first = tv.selected_row(&tv.visible()) == Some(tv.top);
                                    let shown = picked_row(&p);
                                    let row = shown.as_ref().map(|s| s.1);
                                    let seen = |r: Rect| view.intersect(&r) == r;
                                    let name = format!(
                                        "{i:?} {pct}% {client:?} {purpose:?} {} rows, pick \
                                         {pick}, {}: line {line:?} row {row:?} in {view:?}",
                                        rs.len(),
                                        app.name
                                    );
                                    let bars = reprisekit::interfaces::theme_for(i)
                                        .look
                                        .controls_at_100()
                                        .scroll
                                        * (u.small() - 1);
                                    let top = client.1 < 230 + bars && line.y == view.y;
                                    let at_most = top && first && shown.is_some();
                                    let tall = top && line.height > view.height;
                                    let whole = row.is_some_and(seen);
                                    if !(seen(line) || tall) || !(whole || at_most) {
                                        wrong.push(name);
                                        continue;
                                    }
                                    let Some((picked, row)) = shown.filter(|_| whole) else {
                                        continue;
                                    };
                                    click(&mut p, &mut ctx, row);
                                    if picked_row(&p) != Some((picked.clone(), row)) {
                                        wrong.push(format!("{name}: clicked"));
                                        continue;
                                    }
                                    let focus = repriseapp::Reader::Focus(centre(row));
                                    repriseapp::Extended::reader(
                                        &mut p,
                                        repriseapp::MAIN,
                                        focus,
                                        &ctx,
                                    );
                                    if picked_row(&p) != Some((picked, row)) {
                                        wrong.push(format!("{name}: focused"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} opens:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn a_readers_focus_that_moves_nothing_scrolls_nothing() {
        // The consent line and the Sources group take no focus.
        let mut checked = 0;
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [125, 150, 175, 200] {
                let mut ctx = crate::dialog::test_ctx(pct);
                for client in [(560, 240), (704, 300), (704, 346)] {
                    for by in -40..=40 {
                        for id in ["prompt", "group"] {
                            let mut p = fitted(
                                &mut ctx,
                                i,
                                client,
                                Purpose::Share,
                                &AskingApp::default(),
                                Arc::default(),
                            );
                            let (f, fit) = (&mut p.form, p.fit.as_mut().unwrap());
                            let row = f.focus_part_px().unwrap();
                            fit.show(f, Rect::new(row.x, row.y + by, row.width, row.height));
                            let row = f.focus_part_px().unwrap();
                            if fit.clip(f).intersect(&row) != row {
                                continue;
                            }
                            let r = f.units().rect(f.flowed(f.item(id).unwrap()));
                            let at = (r.x + 2, r.y + r.height / 2);
                            let before = fit.offset();
                            let focus = repriseapp::Reader::Focus(at);
                            repriseapp::Extended::reader(&mut p, repriseapp::MAIN, focus, &ctx);
                            let name = format!("{i:?} {pct}% {client:?} by {by} on {id}");
                            assert_eq!(p.fit.as_ref().unwrap().offset(), before, "{name}");
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 1000, "{checked} scrolls with the row whole");
    }
}
