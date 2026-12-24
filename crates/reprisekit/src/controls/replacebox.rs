//! The replace prompt: a copy or a move is about to land on a name the
//! folder already holds. Confirm File Replace shows the file that is
//! there and the one coming in, each with its icon, or its picture once the
//! host has it ([`Fields::pictures`]), its size and date;
//! Confirm Folder Replace says the folders merge. The answers are Yes,
//! Skip and Cancel, and Keep both before Skip where the host can put the
//! item beside the one there ([`Fields::keep_both`]). While more questions
//! of its kind may follow, a "Do this for all" check box above the buttons
//! ([`Fields::for_all`]) gives them the answer pressed next, and a second one
//! ([`Fields::skip_same`]) leaves out those whose two files are the same,
//! whatever the answer. In a put of several items a line there says what
//! Cancel leaves undone ([`Fields::cancels`]). While the host compares the
//! later files the prompt shows how far it is, and only Cancel answers
//! ([`Fields::comparing`]).
//!
//! The model is [`Fields`]; [`form`] lays it out over [`client`]'s size
//! as a [`Form`], which draws ([`draw`]), hit-tests (`Form::hit`) and adds
//! its screen reader nodes (`Form::access`) like any other form. In a
//! client shorter than that ([`fitted`]) the gaps between its rows close,
//! the one under the first line first, so the buttons stay inside it.
//! [`choice`] reads a form event as the button it stands for.

use crate::classic::widgets::{BUTTON_H, LINE_H};
use crate::controls::form::{self, Event, Form, Item};
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::{Cut, TextRenderer};
use crate::theme::TextUnits;

pub const YES: &str = "yes";
/// The "Do this for all" check box.
pub const ALL: &str = "all";
/// The "Skip the other files that are the same" check box.
pub const SAME: &str = "same";
pub const KEEP_BOTH: &str = "keep_both";
pub const NO: &str = "no";
pub const CANCEL: &str = "cancel";

/// One side of Confirm File Replace: the file already there or the one
/// coming in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    /// "512 bytes", "1.23 KB".
    pub size: String,
    /// A picture's width and height, once the host read them.
    pub dims: Option<(u32, u32)>,
    /// The modified date, "Today, September 28, 2026, 9:41:07 AM"; empty when unknown.
    pub modified: String,
    /// The file's 32 px icon; `None` leaves the slot empty.
    pub icon: Option<Canvas>,
    /// The file's own picture, at most [`PICTURE`] px a side, in place of the icon.
    pub picture: Option<Canvas>,
}

/// The square a [`Side::picture`] fits in.
pub const PICTURE: i32 = 64;

/// The widest [`Side::dims`] a prompt with [`Fields::pictures`] keeps room for.
const WIDEST_DIMS: (u32, u32) = (99_999, 99_999);

impl Side {
    /// The size line: the file's size and, for a picture, its width and height.
    fn size_line(&self, dims: Option<(u32, u32)>) -> String {
        match dims.filter(|_| !self.size.is_empty()) {
            Some((w, h)) => tr!(
                "replacebox-size-dims",
                size = self.size.as_str(),
                w = w,
                h = h
            ),
            None => self.size.clone(),
        }
    }

    /// The size line of a file holding the same bytes as the other one.
    fn same_line(&self, dims: Option<(u32, u32)>) -> String {
        match self.size.is_empty() {
            true => String::new(),
            false => tr!("replacebox-same", size = self.size_line(dims)),
        }
    }

    /// The line under the size: "modified: " and the date, or nothing without a date.
    fn date_line(&self) -> String {
        match self.modified.is_empty() {
            true => String::new(),
            false => tr!("replacebox-modified", date = self.modified.as_str()),
        }
    }
}

/// What becomes of the files inside a folder asked about that have the name of a file coming in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inside {
    /// A question follows for each.
    #[default]
    Asked,
    /// A question follows for each but those found to be the same, which are left out.
    AskedUnlessSame,
    /// They get the answer given for all.
    Answered,
    /// They get the answer given for all, a Yes that no question about a file deleted for good was
    /// given: a question follows for each of those.
    AnsweredUnlessGone,
    /// [`Inside::Answered`], but those found to be the same are left out.
    AnsweredUnlessSame,
    /// [`Inside::AnsweredUnlessGone`], but those found to be the same are left out.
    AnsweredUnlessSameOrGone,
    /// They are replaced for good and no question follows: the folder is in a zip.
    Replaced,
}

impl Inside {
    /// The `$files` selector of the folder prompt's text.
    fn key(self) -> &'static str {
        match self {
            Inside::Asked => "asked",
            Inside::AskedUnlessSame => "asked-unless-same",
            Inside::Answered => "answered",
            Inside::AnsweredUnlessGone => "answered-unless-gone",
            Inside::AnsweredUnlessSame => "answered-unless-same",
            Inside::AnsweredUnlessSameOrGone => "answered-unless-same-or-gone",
            Inside::Replaced => "replaced",
        }
    }
}

/// What the prompt asks about.
#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    /// A file onto a file.
    File {
        existing: Box<Side>,
        incoming: Box<Side>,
    },
    /// A folder onto a folder: the two merge.
    Folder(Inside),
}

/// What lands on the taken name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// A paste or a drop: a copy or a move.
    Put,
    /// A Restore from the Recycle Bin, which sends each item it replaces to the bin.
    Restore,
}

/// What Cancel stops, before any of it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Copy,
    Move,
    /// Some items copied and some moved.
    CopyMove,
    Zip,
    Restore,
}

/// The "Skip the other files that are the same" check box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SkipSame {
    pub ticked: bool,
    /// The put moves, so its label says the files it skips are not moved.
    pub moves: bool,
}

/// The other files a question's answer is for, as those of the photo it asks about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Others {
    pub count: usize,
    /// How many of them are there already.
    pub taken: usize,
    /// The names of those that are there with other contents.
    pub differ: Vec<String>,
    /// How many of them are there but were not compared: said once some differ.
    pub unread: usize,
}

/// The prompt's model.
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    /// Words Confirm File Replace's question and Confirm Folder Replace's paragraph.
    pub op: Op,
    /// The name both share.
    pub name: String,
    /// The folder holding it where that is not the put's own: the one a sort moves it to, or for a
    /// file inside a folder merge the merged folder and those below it (`Reports/2024`).
    pub folder: Option<String>,
    pub subject: Subject,
    /// The 32 px picture at the top left; `None` leaves the slot empty.
    pub icon: Option<Canvas>,
    /// The other files that get this answer too: a line says so, with room for it.
    pub others: Others,
    /// The "Do this for all" check box, ticked or not; `None` leaves it out, where no other
    /// question of this kind may follow.
    pub for_all: Option<bool>,
    /// The check box under it, for the later files whose contents are the same in both places;
    /// `None` leaves it out.
    pub skip_same: Option<SkipSame>,
    /// How many later files the host has compared after an answer with `skip_same` ticked, and of
    /// how many.
    pub comparing: Option<(usize, usize)>,
    /// Either file may have a picture ([`Side::picture`]), so the rows are tall enough for one: the
    /// prompt keeps its size when it arrives.
    pub pictures: bool,
    /// The two files hold the same bytes: the incoming one's size line says so.
    pub same: bool,
    /// The put holds more than the item asked about, and Cancel puts none of it: a line says so.
    pub cancels: Option<Work>,
    /// The host can put the incoming item beside the one there under a numbered name: Keep both
    /// shows.
    pub keep_both: bool,
    /// Yes deletes the existing file for good, as it cannot go to the Recycle Bin: a line says so.
    pub for_good: bool,
}

impl Fields {
    /// The caption the host puts on the frame.
    pub fn title(&self) -> String {
        match self.subject {
            Subject::File { .. } => tr!("replacebox-title-file"),
            Subject::Folder(_) => tr!("replacebox-title-folder"),
        }
    }
}

/// A button on the prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Yes,
    KeepBoth,
    /// Skip.
    No,
    Cancel,
}

/// The button a form event stands for: Enter presses Yes, Escape (and
/// the frame's close box, which the host sends as `Event::Cancel`) is
/// Cancel. Anything else is no answer yet.
pub fn choice(ev: &Event) -> Option<Choice> {
    match ev {
        Event::Default | Event::Pressed(YES) => Some(Choice::Yes),
        Event::Pressed(KEEP_BOTH) => Some(Choice::KeepBoth),
        Event::Pressed(NO) => Some(Choice::No),
        Event::Cancel | Event::Pressed(CANCEL) => Some(Choice::Cancel),
        _ => None,
    }
}

// Client coordinates.

const ICON: i32 = 32;
/// The picture's top-left.
const ICON_XY: (i32, i32) = (14, 14);
const TEXT_X: i32 = 62;
/// The first line's row.
const TEXT_Y: i32 = 16;
/// The margin right of the widest line, and under the buttons.
const MARGIN: i32 = 11;
/// The buttons: 80 px wide and 7 apart, ending `button_right` from the
/// right edge. In a fitted client too narrow for the row they narrow, to
/// no less than `MIN_BUTTON_W`, keeping `MARGIN` at the left; narrower still,
/// the row starts at `MARGIN` and gives up the room at the right.
const BUTTON_W: i32 = 80;
const MIN_BUTTON_W: i32 = 56;
const BUTTON_GAP: i32 = 7;

/// Confirm File Replace's rows: the question, the file already there,
/// "with this one?", the file coming in, the buttons.
const FILE_QUESTION_Y: i32 = 57;
const FILE_EXISTING_Y: i32 = 80;
const FILE_WITH_Y: i32 = 122;
const FILE_INCOMING_Y: i32 = 145;
const FILE_BUTTON_Y: i32 = 195;
/// A file's icon, and its size and date lines right of it, the size
/// 3 px below the icon's top.
const SIDE_ICON_X: i32 = 77;
const SIDE_TEXT_X: i32 = 119;
const SIDE_TEXT_DY: i32 = 3;
/// With pictures the row is [`PICTURE`] tall, its picture in a square at the text column, and an
/// icon in the middle of that square.
const PICTURE_X: i32 = TEXT_X;
const PICTURE_TEXT_X: i32 = PICTURE_X + PICTURE + 10;
/// The narrowest Confirm File Replace, and its buttons' right margin.
const FILE_MIN_W: i32 = 420;
const FILE_BUTTON_RIGHT: i32 = 11;

/// Confirm Folder Replace: its paragraph starts after one blank row and
/// wraps to a 330 px column; the buttons sit 23 px under it.
const FOLDER_PARA_Y: i32 = TEXT_Y + 2 * LINE_H;
const FOLDER_WRAP_W: i32 = 330;
const FOLDER_BUTTON_GAP: i32 = 23;
/// The narrowest Confirm Folder Replace, and its buttons' right margin:
/// the row starts at the text column.
const FOLDER_MIN_W: i32 = 413;
const FOLDER_BUTTON_RIGHT: i32 = FOLDER_MIN_W - TEXT_X - (4 * BUTTON_W + 3 * BUTTON_GAP);

/// The rows between the prompt's text and its buttons ([`Foot`]), at the text column: `FOOT_PITCH`
/// apart, the first `FOOT_RISE` px above where the buttons sit without any, the buttons
/// `FOOT_BUTTON_GAP` under the last row's pitch.
const FOOT_PITCH: i32 = 19;
const FOOT_RISE: i32 = 4;
const FOOT_BUTTON_GAP: i32 = 6;
/// Room for the check box and the gap before its label, in every look.
const CHECK_LABEL_X: i32 = 24;

/// What each gap above Confirm File Replace's question, existing file,
/// "with this one?" and incoming file gives up, in that order, in
/// a client too short for it.
const FILE_GIVES: [i32; 4] = [20, 6, 6, 6];
/// What the gap above its buttons gives up, without foot rows.
const FILE_BUTTON_GIVE: i32 = 11;
/// What the blank row above Confirm Folder Replace's paragraph and, without foot rows, the gap
/// above its buttons give up.
const FOLDER_GIVE: i32 = 9;
const FOLDER_BUTTON_GIVE: i32 = 16;
/// What the gaps above the first foot row, each later one and the buttons under them give up.
const FOOT_GIVES: (i32, i32, i32) = (10, 4, 7);

/// The widest the first line runs: the prompt is at most 553 px wide.
const FIRST_MAX_W: i32 = 480;

/// The `$op` selector of the messages a Restore words its own way.
fn op_key(op: Op) -> &'static str {
    match op {
        Op::Put => "put",
        Op::Restore => "restore",
    }
}

fn buttons(f: &Fields) -> Vec<(&'static str, String)> {
    let keep = f
        .keep_both
        .then(|| (KEEP_BOTH, tr!("replacebox-keep-both")));
    ([(YES, tr!("yes"))].into_iter().chain(keep))
        .chain([(NO, tr!("replacebox-skip")), (CANCEL, tr!("cancel"))])
        .collect()
}

/// A row between the prompt's text and its buttons.
#[derive(Clone, Debug, PartialEq)]
enum Foot {
    ForGood,
    Others(Others),
    /// How many of them were not compared.
    Unread(usize),
    /// What Cancel leaves undone.
    Cancels(Work),
    /// The "Do this for all" check box, ticked or not.
    All(bool),
    Same(SkipSame),
    /// How many later files were compared, and of how many.
    Comparing(usize, usize),
}

impl Others {
    fn line(&self) -> String {
        let (count, taken) = (self.count, self.taken);
        match &self.differ[..] {
            [] if taken == 0 => tr!("replacebox-others", count = count),
            [] => tr!("replacebox-others-taken", count = count, taken = taken),
            [name] => tr!(
                "replacebox-others-differs",
                count = count,
                name = name.as_str()
            ),
            names => tr!(
                "replacebox-others-differ",
                count = count,
                differ = names.len()
            ),
        }
    }

    /// With the one name its line gives cut in its middle to fit the line in `max` px.
    fn fitted(mut self, text: &TextRenderer, px: u32, max: i32) -> Others {
        let whole = self.line();
        if let [name] = &mut self.differ[..] {
            let named = std::mem::take(name);
            let room = max - text.measure(&whole, false, px) + text.measure(&named, false, px);
            self.differ[0] = text.ellipsize_name(&named, room, false, px).text.into();
        }
        self
    }
}

impl Foot {
    /// Its text, with a check box's access key marked, and where that starts.
    fn label(&self) -> (i32, String) {
        match self {
            Foot::ForGood => (TEXT_X, tr!("replacebox-for-good")),
            Foot::Others(others) => (TEXT_X, others.line()),
            Foot::Unread(count) => (TEXT_X, tr!("replacebox-others-unread", count = *count)),
            Foot::Cancels(work) => (TEXT_X, cancels_text(*work)),
            Foot::All(_) => (TEXT_X + CHECK_LABEL_X, tr!("replacebox-for-all")),
            Foot::Same(s) => (
                TEXT_X + CHECK_LABEL_X,
                tr!(
                    "replacebox-skip-same",
                    moves = if s.moves { "yes" } else { "no" }
                ),
            ),
            Foot::Comparing(done, of) => (
                TEXT_X,
                tr!("replacebox-comparing", done = *done, count = *of),
            ),
        }
    }
}

/// How much taller than an icon a picture is.
const TALL: i32 = PICTURE - ICON;

/// The lines of text with their rows, each file block's row, the foot's
/// rows, and the buttons' row.
struct Plan {
    lines: Vec<(Cut<'static>, i32)>,
    /// Each file block's top, existing then incoming.
    sides: Vec<(i32, Side)>,
    /// How much taller than an icon the file blocks are: [`TALL`] with room for the pictures.
    more: i32,
    foot: Vec<(Foot, i32)>,
    button_y: i32,
    min_w: i32,
    button_right: i32,
}

fn cancels_text(work: Work) -> String {
    let work = match work {
        Work::Copy => "copy",
        Work::Move => "move",
        Work::CopyMove => "copy-move",
        Work::Zip => "zip",
        Work::Restore => "restore",
    };
    tr!("replacebox-cancels", work = work)
}

fn foot(f: &Fields) -> Vec<Foot> {
    let same = f.skip_same.map(Foot::Same);
    let comparing = f.comparing.map(|(done, of)| Foot::Comparing(done, of));
    let others = (f.others.count > 0).then(|| Foot::Others(f.others.clone()));
    let unread = f.others.unread;
    let unread = (unread > 0 && !f.others.differ.is_empty()).then_some(Foot::Unread(unread));
    (f.for_good.then_some(Foot::ForGood).into_iter())
        .chain(others)
        .chain(unread)
        .chain(f.cancels.map(Foot::Cancels))
        .chain(f.for_all.map(Foot::All))
        .chain(comparing.or(same))
        .collect()
}

/// The rows of a foot of `n` and the buttons' row, whose buttons sit at `y` without it, and what
/// the gap above each gives up, `give` above the buttons without it.
fn foot_rows(n: usize, y: i32, give: i32) -> (Vec<i32>, Vec<i32>) {
    if n == 0 {
        return (vec![y], vec![give]);
    }
    let top = y - FOOT_RISE;
    let row = |i: usize| top + i as i32 * FOOT_PITCH;
    let ys = (0..n).map(row).chain([row(n) + FOOT_BUTTON_GAP]);
    let (first, next, buttons) = FOOT_GIVES;
    let gives = [first]
        .into_iter()
        .chain(vec![next; n - 1])
        .chain([buttons]);
    (ys.collect(), gives.collect())
}

/// `rows` moved up to save `over` px, the gap above each giving up to its `gives`, the first
/// gaps first.
fn squeeze(over: i32, rows: &mut [i32], gives: &[i32]) {
    let (mut over, mut up) = (over.max(0), 0);
    for (y, give) in rows.iter_mut().zip(gives) {
        let g = *give.min(&over);
        over -= g;
        up += g;
        *y -= up;
    }
}

/// The rows at 100%, closed up to fit a client `height` tall. One too short for all the foot rows
/// does without the line about Cancel, then without the one about the photo's other files. The line
/// about a file gone for good stays: the offer to skip the same files goes for it.
fn plan(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits, client: (i32, i32)) -> Plan {
    let over = |p: &Plan| p.button_y + BUTTON_H + MARGIN > client.1;
    let mut f = f.clone();
    let line_w = FIRST_MAX_W.min(client.0 - TEXT_X - MARGIN);
    f.others = f.others.fitted(text, px, u.len(line_w));
    let mut plan = plan_rows(&f, text, px, u, client);
    if over(&plan) && f.cancels.is_some() && (f.skip_same.is_some() || f.others.count > 0) {
        f.cancels = None;
        plan = plan_rows(&f, text, px, u, client);
    }
    if over(&plan) && f.others.count > 0 {
        f.others = Others::default();
        plan = plan_rows(&f, text, px, u, client);
    }
    if over(&plan) && f.for_good && f.skip_same.is_some() {
        f.skip_same = None;
        plan = plan_rows(&f, text, px, u, client);
    }
    plan
}

/// The rows of a client `height` tall: one too short for the pictures has the icons, in file blocks
/// that share the height left.
fn plan_rows(
    f: &Fields,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
    (width, height): (i32, i32),
) -> Plan {
    let first_w = FIRST_MAX_W.min(width - TEXT_X - MARGIN);
    let left = |p: &Plan| height - (p.button_y + BUTTON_H + MARGIN);
    let of = |more| plan_of(f, text, px, u, (first_w, height), more);
    if !f.pictures {
        return of(0);
    }
    let tall = of(TALL);
    if left(&tall) >= 0 {
        return tall;
    }
    let icons = of(0);
    match left(&icons) / 2 {
        more @ 1.. => of(more.min(TALL - 1)),
        _ => icons,
    }
}

/// [`plan_rows`] with its first line at most `first_w` wide and each file block `more` px taller
/// than an icon, a picture's height at [`TALL`].
fn plan_of(
    f: &Fields,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
    (first_w, height): (i32, i32),
    more: i32,
) -> Plan {
    let what = match f.subject {
        Subject::File { .. } => "file",
        Subject::Folder(_) => "folder",
    };
    let foot = foot(f);
    let over = |rows: &[i32]| rows.last().map_or(0, |y| y + BUTTON_H + MARGIN - height);
    let mut lines = vec![(first_line(f, what, text, px, u.len(first_w)), TEXT_Y)];
    match &f.subject {
        Subject::File { existing, incoming } => {
            let button_y = FILE_BUTTON_Y + 2 * more;
            let (below, below_gives) = foot_rows(foot.len(), button_y, FILE_BUTTON_GIVE);
            let mut rows = vec![
                FILE_QUESTION_Y,
                FILE_EXISTING_Y,
                FILE_WITH_Y + more,
                FILE_INCOMING_Y + more,
            ];
            rows.extend(below);
            let gives = [&FILE_GIVES[..], &below_gives].concat();
            squeeze(over(&rows), &mut rows, &gives);
            // Only what goes to the Recycle Bin is asked about in its words.
            let op = match f.for_good {
                true => Op::Put,
                false => f.op,
            };
            lines.push((
                tr!("replacebox-would-you-like-to-replace-the", op = op_key(op)).into(),
                rows[0],
            ));
            lines.push((tr!("replacebox-with-this-one").into(), rows[2]));
            Plan {
                lines,
                sides: vec![
                    (rows[1], Side::clone(existing)),
                    (rows[3], Side::clone(incoming)),
                ],
                more,
                button_y: rows[rows.len() - 1],
                foot: foot.into_iter().zip(rows.split_off(4)).collect(),
                min_w: FILE_MIN_W,
                button_right: FILE_BUTTON_RIGHT,
            }
        }
        Subject::Folder(inside) => {
            let merge = tr!(
                "replacebox-merge-text",
                op = op_key(f.op),
                files = inside.key()
            );
            let para = crate::text::wrap(text, &merge, u.len(FOLDER_WRAP_W), px);
            let button_y = FOLDER_PARA_Y + para.len() as i32 * LINE_H + FOLDER_BUTTON_GAP;
            let (below, below_gives) = foot_rows(foot.len(), button_y, FOLDER_BUTTON_GIVE);
            let mut rows = [vec![FOLDER_PARA_Y], below].concat();
            let gives = [vec![FOLDER_GIVE], below_gives].concat();
            squeeze(over(&rows), &mut rows, &gives);
            let mut y = rows[0];
            for l in para {
                lines.push((l, y));
                y += LINE_H;
            }
            Plan {
                lines,
                sides: Vec::new(),
                more: 0,
                button_y: rows[rows.len() - 1],
                foot: foot.into_iter().zip(rows.split_off(1)).collect(),
                min_w: FOLDER_MIN_W,
                button_right: FOLDER_BUTTON_RIGHT,
            }
        }
    }
}

/// The first line, whole.
fn whole_first_line(f: &Fields) -> String {
    let what = match f.subject {
        Subject::File { .. } => "file",
        Subject::Folder(_) => "folder",
    };
    first_line_of(what, f.folder.as_deref(), &f.name)
}

fn first_line_of(what: &str, dir: Option<&str>, name: &str) -> String {
    match dir {
        None => tr!("replacebox-contains", kind = what, name = name),
        Some(dir) => tr!(
            "replacebox-folder-contains",
            kind = what,
            dir = dir,
            name = name
        ),
    }
}

/// The first line on one row of `max` px: past that the folder loses its start at a slash
/// (".../2024/Q3") and then the name its middle. A cut line keeps the whole line's language.
fn first_line(f: &Fields, what: &str, text: &TextRenderer, px: u32, max: i32) -> Cut<'static> {
    let line = |dir: Option<&str>, name: &str| first_line_of(what, dir, name);
    let full = line(f.folder.as_deref(), &f.name);
    let text = text.lang_of(&full);
    if text.measure(&full, false, px) <= max {
        return full.into();
    }
    let lang = text.lang_for(&full);
    let shortened = |text: String| Cut {
        text: text.into(),
        lang,
    };
    let dots = "...";
    if let Some(dir) = &f.folder {
        use unicode_segmentation::UnicodeSegmentation;
        let mut room = max - text.measure(&line(Some(dots), &f.name), false, px);
        let mut cut = dir.len();
        for (i, cluster) in dir.grapheme_indices(true).rev() {
            room -= text.measure(cluster, false, px);
            if room < 0 {
                break;
            }
            cut = i;
        }
        if cut < dir.len() {
            cut += dir[cut..].find('/').unwrap_or(0);
            return shortened(line(Some(&format!("{dots}{}", &dir[cut..])), &f.name));
        }
    }
    let dir = f.folder.as_ref().map(|_| dots);
    let room = max - text.measure(&line(dir, ""), false, px);
    shortened(line(
        dir,
        &text.ellipsize_name(&f.name, room, false, px).text,
    ))
}

fn side_text_x(tall: bool) -> i32 {
    if tall { PICTURE_TEXT_X } else { SIDE_TEXT_X }
}

fn button_row_w(n: usize, button_w: i32) -> i32 {
    n as i32 * button_w + (n as i32 - 1).max(0) * BUTTON_GAP
}

/// The client size the prompt needs at 100%, for text set at `px` that grows by `u`: its own
/// width, or wider for a long name, and tall enough for its rows and buttons.
pub fn client(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> (i32, i32) {
    let p = plan(f, text, px, u, (i32::MAX, i32::MAX));
    let lines = p.lines.iter().map(|(l, _)| {
        let text = l
            .lang
            .map_or_else(|| text.lang_of(&l.text), |g| text.pinned(Some(g)));
        TEXT_X + u.design(text.measure(&l.text, false, px))
    });
    // The incoming file's size line takes its longer form's room at once: the files are compared
    // and a picture's width and height read while the prompt is up.
    let room = f.pictures.then_some(WIDEST_DIMS);
    let facts = p.sides.iter().flat_map(|(_, s)| {
        [s.same_line(room.or(s.dims)), s.date_line()]
            .map(|t| side_text_x(p.more == TALL) + u.design(text.measure(&t, false, px)))
    });
    // The check box's room stays while the comparison's line is in its place.
    let same = f.skip_same.map(Foot::Same);
    let foot = p.foot.iter().map(|(row, _)| row).chain(&same).map(|row| {
        let (x, label) = row.label();
        let label = match row {
            Foot::All(_) | Foot::Same(_) => crate::text::split_mnemonic(&label).0,
            Foot::ForGood
            | Foot::Others(..)
            | Foot::Unread(_)
            | Foot::Cancels(_)
            | Foot::Comparing(..) => label,
        };
        x + u.design(text.measure(&label, false, px))
    });
    let widest = lines.chain(facts).chain(foot).max().unwrap_or(0);
    let w = (widest + MARGIN)
        .max(TEXT_X + button_row_w(buttons(f).len(), BUTTON_W) + p.button_right)
        .max(p.min_w);
    (w, p.button_y + BUTTON_H + MARGIN)
}

/// Lay the prompt out over [`client`]'s size. Yes is the default button and has the focus.
pub fn form(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits) -> Form {
    layout(f, text, px, u, client(f, text, px, u))
}

/// [`form`] in the client `size` (px at the text size) the host fitted the
/// prompt to, smaller than [`client`]'s: its rows close up and its buttons
/// keep inside the client.
pub fn fitted(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits, size: (i32, i32)) -> Form {
    let (w, h) = client(f, text, px, u);
    let room = (w.min(u.within(size.0)), h.min(u.within(size.1)));
    layout(f, text, px, u, room)
}

/// The prompt laid out at 100% in a client `room` big.
fn layout(f: &Fields, text: &TextRenderer, px: u32, u: TextUnits, room: (i32, i32)) -> Form {
    const LINE_IDS: [&str; 12] = [
        "line0", "line1", "line2", "line3", "line4", "line5", "line6", "line7", "line8", "line9",
        "line10", "line11",
    ];
    const SIDE_IDS: [(&str, &str, &str); 2] = [
        ("existing_icon", "existing_size", "existing_modified"),
        ("incoming_icon", "incoming_size", "incoming_modified"),
    ];
    let (w, h) = room;
    let p = plan(f, text, px, u, room);
    let whole = whole_first_line(f);
    let button_y = p.button_y.min(h - BUTTON_H - MARGIN).max(0);
    let tall = p.more == TALL;
    let mut items = Vec::new();
    if let Some(icon) = &f.icon {
        items.push(Item::picture(
            "icon",
            Rect::new(ICON_XY.0, ICON_XY.1, ICON, ICON),
            Some(icon.clone()),
        ));
    }
    for ((line, y), id) in p.lines.iter().zip(LINE_IDS) {
        let shown = crate::text::escape_mnemonic(&line.text);
        let item = Item::label_at(id, TEXT_X, *y, w - TEXT_X - MARGIN, &shown).lang(line.lang);
        items.push(match id == LINE_IDS[0] && line.text != whole {
            true => item.tip(whole.as_str()),
            false => item,
        });
    }
    for (i, ((y, side), (icon_id, size_id, date_id))) in p.sides.iter().zip(SIDE_IDS).enumerate() {
        let dy = p.more / 2;
        let at = match tall {
            true => Rect::new(PICTURE_X, *y, PICTURE, PICTURE),
            false => Rect::new(SIDE_ICON_X, *y + dy, ICON, ICON),
        };
        let (shown, (cw, ch)) = match &side.picture {
            Some(c) if tall => (Some(c), (c.width as i32, c.height as i32)),
            _ => (side.icon.as_ref(), (ICON, ICON)),
        };
        if let Some(c) = shown {
            let r = Rect::new(
                at.x + (at.width - cw) / 2,
                at.y + (at.height - ch) / 2,
                cw,
                ch,
            );
            items.push(Item::picture(icon_id, r, Some(c.clone())));
        }
        let x = side_text_x(tall);
        let (ty, tw) = (y + dy + SIDE_TEXT_DY, w - x - MARGIN);
        let size = match f.same && i == 1 {
            true => side.same_line(side.dims),
            false => side.size_line(side.dims),
        };
        items.push(Item::label_at(size_id, x, ty, tw, &size));
        let date = side.date_line();
        items.push(Item::label_at(date_id, x, ty + LINE_H, tw, &date));
    }
    let asks = f.comparing.is_none();
    for (row, y) in &p.foot {
        let label = row.label().1;
        let line = |id| Item::label_at(id, TEXT_X, *y, w - TEXT_X - MARGIN, &label);
        let check = |id, on| {
            Item::check(id, TEXT_X, *y, &label)
                .checked(on)
                .enabled(asks)
        };
        items.push(match row {
            Foot::ForGood => line("for-good"),
            Foot::Others(..) => line("others"),
            Foot::Unread(_) => line("unread"),
            Foot::Cancels(_) => line("cancels"),
            Foot::Comparing(..) => line("comparing").live(),
            Foot::All(ticked) => check(ALL, *ticked),
            Foot::Same(s) => check(SAME, s.ticked),
        });
    }
    let row = buttons(f);
    let n = row.len();
    let room = w - MARGIN - p.button_right - button_row_w(n, 0);
    let button_w = (room / n.max(1) as i32).clamp(MIN_BUTTON_W, BUTTON_W);
    let mut x = (w - p.button_right - button_row_w(n, button_w)).max(MARGIN);
    for (i, (id, label)) in row.into_iter().enumerate() {
        items.push(Item::button(
            id,
            Rect::new(x, button_y, button_w, BUTTON_H),
            &label,
            asks || id == CANCEL,
            i == 0,
        ));
        x += button_w + BUTTON_GAP;
    }
    let mut form = Form::new(items);
    form.focus_id(YES);
    form
}

/// Paint the prompt's `form` on `c`, whose top-left is the client's.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, form: &Form, px: u32) {
    c.fill_rect(c.bounds(), p.cs.button_face);
    form::draw(c, text, p, form, true, px);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{FontConfig, Theme};

    fn rend() -> (TextRenderer, u32) {
        let text = TextRenderer::load(&FontConfig::default());
        (text, Theme::default().fonts.size_px)
    }

    fn side(size: &str) -> Side {
        Side {
            size: size.into(),
            dims: None,
            modified: "Monday, September 21, 2026, 4:05:12 PM".into(),
            icon: Some(Canvas::new(32, 32)),
            picture: None,
        }
    }

    fn file() -> Fields {
        Fields {
            op: Op::Put,
            name: "notes.txt".into(),
            folder: None,
            subject: Subject::File {
                existing: Box::new(side("512 bytes")),
                incoming: Box::new(side("1.23 KB")),
            },
            icon: Some(Canvas::new(32, 32)),
            others: Others::default(),
            for_all: None,
            cancels: None,
            skip_same: None,
            comparing: None,
            pictures: false,
            same: false,
            keep_both: true,
            for_good: false,
        }
    }

    fn folder() -> Fields {
        Fields {
            op: Op::Put,
            name: "Reports".into(),
            folder: None,
            subject: Subject::Folder(Inside::Asked),
            icon: Some(Canvas::new(32, 32)),
            others: Others::default(),
            for_all: Some(false),
            cancels: None,
            skip_same: None,
            comparing: None,
            pictures: false,
            same: false,
            keep_both: false,
            for_good: false,
        }
    }

    fn button_ids(f: &Form) -> Vec<&'static str> {
        f.items
            .iter()
            .filter(|i| matches!(i.control, form::Control::Button { .. }))
            .map(|i| i.id)
            .collect()
    }

    fn button_labels(f: &Form) -> Vec<String> {
        (f.items.iter())
            .filter_map(|i| match &i.control {
                form::Control::Button { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    /// The buttons are Yes, Keep both, Skip and Cancel, with or without the check box; Keep both
    /// shows only where the host offers it, before Skip.
    /// Enter is Yes and Escape is Cancel every way.
    #[test]
    fn the_buttons_follow_the_batch_and_map_to_answers() {
        let (text, px) = rend();
        let ids = |f: Fields| button_ids(&form(&f, &text, px, TextUnits::ONE));
        let one = form(&file(), &text, px, TextUnits::ONE);
        assert_eq!(button_ids(&one), [YES, KEEP_BOTH, NO, CANCEL]);
        assert_eq!(
            button_labels(&one),
            ["&Yes", "&Keep both", "&Skip", "Cancel"]
        );
        assert_eq!(one.default_button().map(|i| one.items[i].id), Some(YES));
        let without = Fields {
            keep_both: false,
            for_good: false,
            ..file()
        };
        assert_eq!(ids(without), [YES, NO, CANCEL]);
        let batch = Fields {
            for_all: Some(false),
            ..file()
        };
        let batch = form(&batch, &text, px, TextUnits::ONE);
        assert_eq!(button_ids(&batch), [YES, KEEP_BOTH, NO, CANCEL]);
        assert_eq!(
            button_labels(&batch),
            ["&Yes", "&Keep both", "&Skip", "Cancel"]
        );
        let many = form(&folder(), &text, px, TextUnits::ONE);
        assert_eq!(button_ids(&many), [YES, NO, CANCEL]);
        assert_eq!(many.default_button().map(|i| many.items[i].id), Some(YES));
        assert_eq!(many.focus().map(|i| many.items[i].id), Some(YES));
        let one_folder = Fields {
            for_all: None,
            keep_both: true,
            for_good: false,
            ..folder()
        };
        assert_eq!(ids(one_folder.clone()), [YES, KEEP_BOTH, NO, CANCEL]);
        let one_folder = form(&one_folder, &text, px, TextUnits::ONE);
        assert_eq!(
            button_labels(&one_folder),
            ["&Yes", "&Keep both", "&Skip", "Cancel"]
        );
        let folders = Fields {
            keep_both: true,
            for_good: false,
            ..folder()
        };
        assert_eq!(ids(folders), [YES, KEEP_BOTH, NO, CANCEL]);
        assert_eq!(choice(&Event::Default), Some(Choice::Yes));
        assert_eq!(
            choice(&Event::Changed(ALL)),
            None,
            "the tick answers nothing"
        );
        assert_eq!(choice(&Event::Pressed(KEEP_BOTH)), Some(Choice::KeepBoth));
        assert_eq!(choice(&Event::Pressed(NO)), Some(Choice::No));
        assert_eq!(choice(&Event::Cancel), Some(Choice::Cancel));
        assert_eq!(choice(&Event::Redraw), None);
    }

    /// Confirm File Replace is 420x229: the question, the file already
    /// there, "with this one?" and the file coming in, then its four buttons
    /// 80 px wide and 7 apart, 11 px in from the right and the bottom. The
    /// check box adds a row above them.
    #[test]
    fn the_file_prompt_lays_out_on_its_grid() {
        crate::pins::fonts();
        let (text, px) = rend();
        assert_eq!(client(&file(), &text, px, TextUnits::ONE), (420, 229));
        let f = form(&file(), &text, px, TextUnits::ONE);
        let r = |id: &str| {
            let r = f.item(id).expect("the item exists").rect;
            (r.x, r.y)
        };
        assert_eq!(r("icon"), (14, 14));
        assert_eq!(r("line0"), (62, 16));
        assert_eq!(r("line1"), (62, 57));
        assert_eq!(r("existing_icon"), (77, 80));
        assert_eq!(r("existing_size"), (119, 83));
        assert_eq!(r("existing_modified"), (119, 96));
        assert_eq!(r("line2"), (62, 122));
        assert_eq!(r("incoming_icon"), (77, 145));
        assert_eq!(r("incoming_size"), (119, 148));
        assert_eq!(r(YES), (68, 195));
        assert_eq!(r(KEEP_BOTH), (155, 195));
        assert_eq!(r(NO), (242, 195));
        assert_eq!(r(CANCEL), (329, 195));
        assert_eq!(f.item(NO).unwrap().rect.width, 80);
        let batch = Fields {
            for_all: Some(false),
            ..file()
        };
        assert_eq!(client(&batch, &text, px, TextUnits::ONE), (420, 250));
        let f = form(&batch, &text, px, TextUnits::ONE);
        let r = |id: &str| f.item(id).expect("the item exists").rect;
        assert_eq!((r(ALL).x, r(ALL).y), (62, 191));
        assert_eq!((r(YES).x, r(YES).y), (68, 216));
        assert_eq!(f.checked(ALL), Some(false));
    }

    /// Confirm Folder Replace is 413x138: its paragraph starts two rows
    /// under the first line and wraps to three lines, and the buttons sit
    /// 23 px under it. The check box adds a row between the two.
    #[test]
    fn the_folder_prompt_wraps_its_paragraph_over_the_buttons() {
        let (text, px) = rend();
        let fields = Fields {
            for_all: None,
            keep_both: true,
            for_good: false,
            ..folder()
        };
        let f = form(&fields, &text, px, TextUnits::ONE);
        assert!(f.item("existing_size").is_none());
        let rows: Vec<i32> = f
            .items
            .iter()
            .filter(|i| i.id.starts_with("line"))
            .map(|i| i.rect.y)
            .collect();
        assert_eq!(rows[..2], [16, 42]);
        assert_eq!(rows.len(), 4, "the paragraph wraps to three lines");
        let yes = f.item(YES).unwrap().rect;
        assert_eq!(yes.y, rows[rows.len() - 1] + LINE_H + 23);
        assert_eq!(yes.x, 62);
        assert_eq!(client(&fields, &text, px, TextUnits::ONE), (413, 138));
        assert_eq!(client(&folder(), &text, px, TextUnits::ONE), (413, 159));
        assert_eq!(fields.title(), "Confirm Folder Replace");
        assert_eq!(file().title(), "Confirm File Replace");
    }

    /// A file inside a folder merge names the folder holding it under the merged one.
    #[test]
    fn a_file_inside_a_merge_names_its_folder() {
        let (text, px) = rend();
        let mut inside = file();
        inside.folder = Some("Reports/2024".into());
        let f = form(&inside, &text, px, TextUnits::ONE);
        let line0 = |f: &Form| match &f.item("line0").expect("the first line").control {
            form::Control::Label { text, .. } => text.clone(),
            other => panic!("a label, not {other:?}"),
        };
        assert_eq!(
            line0(&f),
            "The folder 'Reports/2024' already contains a file named 'notes.txt'."
        );
        assert_eq!(
            line0(&form(&file(), &text, px, TextUnits::ONE)),
            "This folder already contains a file named 'notes.txt'."
        );
    }

    #[test]
    fn an_ampersand_in_the_name_or_folder_shows_and_is_no_access_key() {
        let (text, px) = rend();
        let mut amp = file();
        amp.name = "R&D notes.txt".into();
        amp.folder = Some("Q&A".into());
        let f = form(&amp, &text, px, TextUnits::ONE);
        let form::Control::Label { text: label, .. } = &f.item("line0").unwrap().control else {
            panic!("the first line is a label");
        };
        assert_eq!(
            crate::text::split_mnemonic(label),
            (
                "The folder 'Q&A' already contains a file named 'R&D notes.txt'.".to_string(),
                None
            )
        );
    }

    /// A long name widens the prompt, and the buttons stay at its right.
    #[test]
    fn a_long_name_widens_the_prompt() {
        let (text, px) = rend();
        let mut long = file();
        long.name = "a considerably longer file name than the prompt starts with.txt".into();
        let (w, _) = client(&long, &text, px, TextUnits::ONE);
        assert!(w > 420);
        let f = form(&long, &text, px, TextUnits::ONE);
        assert_eq!(f.item(CANCEL).unwrap().rect.right(), w - 11);
    }

    fn line0(f: &Form) -> String {
        match &f.item("line0").expect("the first line").control {
            form::Control::Label { text, .. } => text.clone(),
            other => panic!("a label, not {other:?}"),
        }
    }

    /// A deep folder stops widening the prompt at 553 px: the folder loses its start, so the
    /// folders nearest the file and the file's name stay.
    #[test]
    fn a_deep_folder_is_elided_from_its_start() {
        let (text, px) = rend();
        for (px, u) in [
            (px, TextUnits::ONE),
            (px * 3 / 2, TextUnits::new(px * 3 / 2, px)),
        ] {
            let mut deep = file();
            deep.folder = Some(format!("{}/2024", ["Reports"; 80].join("/")));
            let (w, _) = client(&deep, &text, px, u);
            assert!(w <= 553, "{w} px wide");
            let line = line0(&form(&deep, &text, px, u));
            assert!(line.starts_with("The folder '.../Reports/"), "{line}");
            assert!(
                line.ends_with("/2024' already contains a file named 'notes.txt'."),
                "{line}"
            );
            deep.folder = Some("e\u{301}".repeat(400));
            let line = line0(&form(&deep, &text, px, u));
            assert!(line.starts_with("The folder '...e\u{301}"), "{line}");
        }
    }

    #[test]
    fn a_name_past_the_widest_prompt_is_cut_in_its_middle() {
        let (text, px) = rend();
        let mut long = file();
        long.name = "a".repeat(400);
        long.folder = Some("Reports".into());
        let (w, _) = client(&long, &text, px, TextUnits::ONE);
        assert!(w <= 553, "{w} px wide");
        let line = line0(&form(&long, &text, px, TextUnits::ONE));
        assert!(
            line.starts_with("The folder '...' already contains a file named 'aaa"),
            "{line}"
        );
        assert!(line.contains("a...a"), "{line}");
        assert!(line.ends_with("aaa'."), "{line}");
    }

    /// Two names that differ near their end stay apart, long ones in a prompt as wide as it gets
    /// and short ones in one fitted to a narrow client; the tip has the whole line.
    #[test]
    fn names_that_differ_near_their_end_stay_apart() {
        let theme = Theme::default().with_form_text(200);
        let (u, px) = (theme.text, theme.fonts.size_px);
        let text = TextRenderer::load(&FontConfig::default());
        let long = "Szerződés tervezet a nyári felújításról és a kert rendezéséről";
        for (stem, end, size) in [
            (long, ". változat.txt", (1100, 600)),
            ("Szerződés tervezet", ".txt", (792, 520)),
        ] {
            let named = |n: u32| Fields {
                name: format!("{stem} {n}{end}"),
                ..file()
            };
            let [a, b] = [11, 12].map(|n| fitted(&named(n), &text, px, u, size));
            let (a, b) = (a.item("line0").unwrap(), b.item("line0").unwrap());
            let shown = |it: &Item| match &it.control {
                form::Control::Label { text, .. } => text.clone(),
                _ => panic!("line0 is a label"),
            };
            assert_ne!(shown(a), shown(b), "at {size:?}");
            assert!(shown(a).contains("..."), "the premise: {}", shown(a));
            assert!(shown(a).ends_with(&format!("11{end}'.")), "{}", shown(a));
            assert!(
                text.measure(&shown(a), false, px) <= u.len(a.rect.width),
                "{} fits its row at {size:?}",
                shown(a)
            );
            assert_eq!(
                a.tip.as_deref(),
                Some(whole_first_line(&named(11)).as_str())
            );
        }
        let whole = form(&file(), &text, px, u);
        assert_eq!(whole.item("line0").unwrap().tip, None);
    }

    /// At text 200 in an 840x420 client, shorter than its own, Confirm File Replace closes the
    /// gap under its first line, keeps its rows in order and its buttons inside the client. In a
    /// client as big as its own it lays out as [`form`] does. With the foot's two rows it still fits,
    /// and at 600 px wide the buttons narrow with the left margin kept.
    #[test]
    fn a_file_prompt_fitted_to_a_short_client_keeps_its_buttons_inside() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default().with_text_size(200);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        let u = p.text;
        let fields = file();
        let own = u.size(client(&fields, &text, px, u));
        assert_eq!(own.0, 840);
        assert!(own.1 > 420, "{} px tall in its own client", own.1);
        let rects = |f: &Form| f.items.iter().map(|i| i.rect).collect::<Vec<_>>();
        let whole = fitted(&fields, &text, px, u, own);
        assert_eq!(rects(&whole), rects(&form(&fields, &text, px, u)));
        let f = fitted(&fields, &text, px, u, (840, 420));
        let at = |id: &str| u.rect(f.item(id).expect("the item exists").rect);
        for (above, below) in [
            ("line0", "line1"),
            ("line1", "existing_size"),
            ("existing_modified", "line2"),
            ("line2", "incoming_size"),
            ("incoming_modified", YES),
        ] {
            assert!(at(above).bottom() <= at(below).y, "{above} over {below}");
        }
        assert_eq!(at("line0"), u.rect(whole.item("line0").unwrap().rect));
        for id in [YES, KEEP_BOTH, NO, CANCEL] {
            assert!(at(id).bottom() <= 420, "{id} ends at {}", at(id).bottom());
            assert!(at(id).right() <= 840, "{id} ends at x {}", at(id).right());
        }
        let batch = Fields {
            for_all: Some(false),
            cancels: Some(Work::Copy),
            ..file()
        };
        let wide = fitted(&batch, &text, px, u, (840, 420));
        let at = |id: &str| u.rect(wide.item(id).expect("the item exists").rect);
        for (above, below) in [
            ("incoming_modified", "cancels"),
            ("cancels", ALL),
            (ALL, YES),
        ] {
            assert!(at(above).bottom() <= at(below).y, "{above} over {below}");
        }
        assert!(at(YES).bottom() <= 420, "Yes ends at {}", at(YES).bottom());
        let narrow = fitted(&batch, &text, px, u, (600, 420));
        let row = [YES, KEEP_BOTH, NO, CANCEL].map(|id| u.rect(narrow.item(id).unwrap().rect));
        assert!(
            row[0].x >= u.len(MARGIN),
            "Yes keeps the left margin at 600"
        );
        assert!(row.windows(2).all(|r| r[0].right() < r[1].x), "{row:?}");
        assert!(row[0].width >= u.len(MIN_BUTTON_W) && row[0].width < u.len(BUTTON_W));
        let pin = |f: &Form| {
            let mut c = Canvas::new(840, 420);
            f.drawn_with(&p);
            draw(&mut c, &text, &p, f, px);
            crate::pins::fnv(&c)
        };
        crate::pins::check(
            "controls/replacebox_fitted",
            &[
                ("text 200 840x420".into(), pin(&f)),
                ("batch text 200 840x420".into(), pin(&wide)),
            ],
        );
    }

    /// The line about Cancel sits above the check box and names the work; without either the
    /// buttons keep their place.
    #[test]
    fn the_prompt_says_first_that_the_existing_file_is_gone_for_good() {
        let (text, px) = rend();
        let fields = Fields {
            for_good: true,
            for_all: Some(false),
            cancels: Some(Work::Copy),
            ..file()
        };
        let f = form(&fields, &text, px, TextUnits::ONE);
        let line = f.item("for-good").expect("the line");
        let form::Control::Label { text: says, .. } = &line.control else {
            panic!("a label")
        };
        assert_eq!(
            says,
            "The existing file is deleted permanently. This and earlier actions cannot be undone."
        );
        let y = |id: &str| f.item(id).expect("the item exists").rect.y;
        assert!(y("incoming_modified") < line.rect.y && line.rect.y < y("cancels"));
        let (w, _) = client(&fields, &text, px, TextUnits::ONE);
        assert!(line.rect.x + text.measure(says, false, px) <= w - MARGIN);
    }

    #[test]
    fn the_prompt_says_what_cancel_leaves_undone() {
        let (text, px) = rend();
        let of = |cancels, for_all| {
            let fields = Fields {
                cancels,
                for_all,
                ..file()
            };
            let size = client(&fields, &text, px, TextUnits::ONE);
            (form(&fields, &text, px, TextUnits::ONE), size)
        };
        let (f, size) = of(Some(Work::Copy), Some(false));
        assert_eq!(size, (420, 269));
        let y = |id: &str| f.item(id).expect("the item exists").rect.y;
        assert_eq!((y("cancels"), y(ALL), y(YES)), (191, 210, 235));
        assert!(of(None, None).0.item("cancels").is_none());
        for (work, says) in [
            (Work::Copy, "If you cancel, none of the items is copied."),
            (Work::Move, "If you cancel, none of the items is moved."),
            (
                Work::CopyMove,
                "If you cancel, none of the items is copied or moved.",
            ),
            (
                Work::Zip,
                "If you cancel, nothing is added to the compressed folder.",
            ),
            (
                Work::Restore,
                "If you cancel, none of the items is restored.",
            ),
        ] {
            let (f, _) = of(Some(work), None);
            match &f.item("cancels").expect("the line").control {
                form::Control::Label { text, .. } => assert_eq!(text, says),
                other => panic!("a label, not {other:?}"),
            }
        }
    }

    /// Two pictures make each file's row 64 px tall and the prompt 64 px taller; until one
    /// arrives its icon sits in the middle of the square, and nothing moves when it does. Their
    /// widths and heights and the word that both are the same are on the size lines, their room
    /// kept before.
    #[test]
    fn the_file_prompt_shows_both_pictures_and_says_when_they_are_the_same() {
        crate::pins::fonts();
        let (text, px) = rend();
        let theme = Theme::default();
        let waiting = Fields {
            pictures: true,
            ..file()
        };
        let picture = |w: u32, h: u32, rgb: (u8, u8, u8)| {
            let mut c = Canvas::new(w, h);
            c.fill_rect(c.bounds(), crate::theme::Color::rgb(rgb.0, rgb.1, rgb.2));
            Some(c)
        };
        let mut shown = waiting.clone();
        if let Subject::File { existing, incoming } = &mut shown.subject {
            existing.picture = picture(64, 48, (200, 40, 40));
            incoming.picture = picture(36, 64, (40, 40, 200));
            (existing.dims, incoming.dims) = (Some((4000, 3000)), Some((99_999, 99_999)));
        }
        shown.same = true;
        let size = client(&waiting, &text, px, TextUnits::ONE);
        assert_eq!(size, (460, 293));
        assert_eq!(client(&shown, &text, px, TextUnits::ONE), size);
        let built = [&waiting, &shown].map(|f| form(f, &text, px, TextUnits::ONE));
        let rect = |f: &Form, id: &str| {
            let r = f.item(id).expect("the item exists").rect;
            (r.x, r.y, r.width, r.height)
        };
        assert_eq!(rect(&built[0], "existing_icon"), (78, 96, 32, 32));
        assert_eq!(rect(&built[1], "existing_icon"), (62, 88, 64, 48));
        assert_eq!(rect(&built[1], "incoming_icon"), (76, 177, 36, 64));
        for id in ["existing_size", "incoming_size", "incoming_modified", YES] {
            assert_eq!(rect(&built[0], id), rect(&built[1], id), "{id} stays");
        }
        let label = |f: &Form, id: &str| match &f.item(id).expect("the line").control {
            form::Control::Label { text, .. } => text.clone(),
            other => panic!("a label, not {other:?}"),
        };
        assert_eq!(label(&built[0], "incoming_size"), "1.23 KB");
        assert_eq!(
            label(&built[1], "incoming_size"),
            "1.23 KB, 99999 x 99999, the same contents as the existing file"
        );
        assert_eq!(label(&built[1], "existing_size"), "512 bytes, 4000 x 3000");
        let mut got = Vec::new();
        for (what, f) in ["waiting", "shown"].iter().zip(&built) {
            for s in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, s);
                draw(&mut c, &text, &theme.paint(), f, px);
                got.push((format!("{what} 460x293 @{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/replacebox_pictures", &got);
    }

    /// A client too short for the pictures lays the prompt out with the icons, its buttons inside.
    #[test]
    fn a_client_too_short_for_the_pictures_shows_the_icons() {
        let (text, px) = rend();
        let mut fields = Fields {
            pictures: true,
            for_all: Some(false),
            cancels: Some(Work::Copy),
            ..file()
        };
        if let Subject::File { existing, .. } = &mut fields.subject {
            existing.picture = Some(Canvas::new(64, 64));
        }
        let f = fitted(&fields, &text, px, TextUnits::ONE, (420, 210));
        assert_eq!(f.item("existing_icon").unwrap().rect.width, 32);
        assert!(f.item(YES).unwrap().rect.bottom() <= 210);
        let (_, own) = client(&fields, &text, px, TextUnits::ONE);
        let tall_from = (210..=own)
            .find(|&h| {
                let f = fitted(&fields, &text, px, TextUnits::ONE, (420, h));
                f.item("existing_icon").unwrap().rect.width == 64
            })
            .expect("the pictures fit the prompt's own height");
        for h in 230..tall_from {
            let f = fitted(&fields, &text, px, TextUnits::ONE, (420, h));
            let under = h - f.item(YES).unwrap().rect.bottom();
            assert!((MARGIN..=MARGIN + 1).contains(&under), "{under} px at {h}");
        }
        let f = fitted(&fields, &text, px, TextUnits::ONE, (420, 290));
        assert_eq!(f.item("existing_icon").unwrap().rect.width, 64);
        assert!(f.item(YES).unwrap().rect.bottom() <= 290);
    }

    fn skipping(ticked: bool, moves: bool) -> Fields {
        Fields {
            for_all: Some(false),
            skip_same: Some(SkipSame { ticked, moves }),
            cancels: Some(if moves { Work::Move } else { Work::Copy }),
            pictures: true,
            ..file()
        }
    }

    /// The check box for the files that are the same sits under the one for all, and in a move says
    /// they are not moved. While the later files are compared their count is in its place, only
    /// Cancel is live, no button has the focus, and the prompt keeps its size.
    #[test]
    fn the_prompt_offers_to_skip_the_same_files_and_shows_how_far_their_comparison_is() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let (text, px) = rend();
        let comparing = Fields {
            comparing: Some((12, 340)),
            ..skipping(true, true)
        };
        let label = |f: &Form, id: &str| match &f.item(id).expect("the row").control {
            form::Control::Label { text, .. } => text.clone(),
            form::Control::Check { label, .. } => label.clone(),
            other => panic!("a row, not {other:?}"),
        };
        let own = |f: &Fields| client(f, &text, px, TextUnits::ONE);
        let laid = |f: &Fields| form(f, &text, px, TextUnits::ONE);
        let (copy, moving, busy) = (
            laid(&skipping(false, false)),
            laid(&skipping(true, true)),
            laid(&comparing),
        );
        assert_eq!(
            label(&copy, SAME),
            "Skip the other fi&les that are the same"
        );
        assert_eq!(
            label(&moving, SAME),
            "Skip the other fi&les that are the same (they are not moved)"
        );
        assert!(copy.item(ALL).unwrap().rect.bottom() <= copy.item(SAME).unwrap().rect.y);
        assert!(copy.item(SAME).unwrap().rect.bottom() <= copy.item(YES).unwrap().rect.y);
        assert_eq!(label(&busy, "comparing"), "Comparing files: 12 of 340");
        assert!(busy.item("comparing").unwrap().live, "read out as it moves");
        assert!(busy.item(SAME).is_none());
        assert_eq!(own(&comparing), own(&skipping(true, true)));
        assert_eq!(busy.focus(), None, "an Enter typed ahead presses nothing");
        for id in [YES, KEEP_BOTH, NO, CANCEL] {
            let live = matches!(
                busy.item(id).unwrap().control,
                form::Control::Button { enabled: true, .. }
            );
            assert_eq!(live, id == CANCEL, "{id}");
        }
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(look);
            for (what, fields) in [("moves", skipping(true, true)), ("busy", comparing.clone())] {
                let ((w, h), f) = (own(&fields), laid(&fields));
                for s in [1, 2] {
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    draw(&mut c, &text, &theme.paint(), &f, px);
                    got.push((
                        format!("{look:?} {what} {w}x{h} @{s}"),
                        crate::pins::fnv(&c),
                    ));
                }
            }
        }
        crate::pins::check("controls/replacebox_same", &got);
    }

    /// At twice the text size the prompt with every row fits a 1024x768 screen's client, and a
    /// client too short for them all leaves out the line about Cancel.
    #[test]
    fn the_prompt_with_every_row_fits_a_small_screen_at_large_text() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default().with_text_size(200);
        let (px, u) = (theme.fonts.size_px, theme.text);
        for (height, cancels, for_good) in [
            (640, true, false),
            (420, false, false),
            (640, true, true),
            (420, false, true),
        ] {
            let fields = Fields {
                for_good,
                ..skipping(false, true)
            };
            let (own_w, own_h) = u.size(client(&fields, &text, px, u));
            assert!(own_w <= 1000, "{own_w} px wide");
            let f = fitted(&fields, &text, px, u, (own_w, height.min(own_h)));
            assert_eq!(f.item("for-good").is_some(), for_good, "at {height}");
            let same = height == 640 || !for_good;
            assert_eq!(f.item(SAME).is_some(), same, "at {height}");
            let last = if same { SAME } else { ALL };
            assert_eq!(f.item("cancels").is_some(), cancels, "at {height}");
            let at = |id: &str| u.rect(f.item(id).expect("the item exists").rect);
            for (above, below) in [
                ("existing_modified", "line2"),
                ("line2", "incoming_size"),
                ("incoming_modified", ALL),
                (last, YES),
            ] {
                assert!(
                    at(above).bottom() <= at(below).y,
                    "{above} over {below} at {height}"
                );
            }
            assert!(!same || at(ALL).bottom() <= at(SAME).y, "at {height}");
            assert!(at(CANCEL).bottom() <= height, "the buttons at {height}");
        }
    }

    #[test]
    fn the_prompt_about_a_folder_in_a_zip_shows_all_its_words_at_150_percent_in_every_look() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let fields = Fields {
            subject: Subject::Folder(Inside::Replaced),
            cancels: Some(Work::Zip),
            ..folder()
        };
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(look).with_text_size(150);
            let text = TextRenderer::load(&theme.fonts);
            let (px, u) = (theme.fonts.size_px, theme.text);
            let (w, h) = u.size(client(&fields, &text, px, u));
            assert!(w <= 1000 && h <= 640, "{look:?}: {w}x{h}");
            let f = form(&fields, &text, px, u);
            let at = |id: &str| u.rect(f.item(id).expect("the item exists").rect);
            let mut said = Vec::new();
            let mut bottom = at("line0").bottom();
            for i in f.items.iter().filter(|i| i.id.starts_with("line")).skip(1) {
                let form::Control::Label { text: line, .. } = &i.control else {
                    panic!("{} is a label", i.id);
                };
                let r = u.rect(i.rect);
                assert!(r.y >= bottom, "{look:?}: {line}");
                assert!(text.measure(line, false, px) <= r.width, "{look:?}: {line}");
                bottom = r.bottom();
                said.push(line.as_str());
            }
            let merge = tr!("replacebox-merge-text", op = "put", files = "replaced");
            assert_eq!(said.join(" "), merge, "{look:?}");
            assert!(merge.contains("this and earlier actions cannot be undone"));
            assert!(bottom <= at("cancels").y, "{look:?}");
            assert!(at(ALL).bottom() <= at(YES).y, "{look:?}");
            assert!(at(YES).bottom() <= h, "{look:?}");
        }
    }

    /// The line about a photo's other files goes last of all: with every row at twice the text size
    /// it fits a small screen, and shorter clients leave out the one about Cancel first.
    #[test]
    fn the_prompt_says_that_the_answer_counts_for_a_photos_other_files() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default().with_text_size(200);
        let (px, u) = (theme.fonts.size_px, theme.text);
        for ((count, taken), differ, says) in [
            (
                (1, 0),
                &[][..],
                "The answer counts for the photo's other file too.",
            ),
            (
                (1, 1),
                &[],
                "The answer counts for the photo's other file too (it is there already).",
            ),
            (
                (3, 0),
                &[],
                "The answer counts for the photo's 3 other files too.",
            ),
            (
                (3, 1),
                &[],
                "The answer counts for the photo's 3 other files too (1 is there already).",
            ),
            (
                (3, 2),
                &[],
                "The answer counts for the photo's 3 other files too (2 are there already).",
            ),
            (
                (1, 1),
                &["b.nef"],
                "The answer counts for the photo's other file too (b.nef differs there).",
            ),
            (
                (3, 2),
                &["b.nef"],
                "The answer counts for the photo's 3 other files too (b.nef differs there).",
            ),
            (
                (3, 3),
                &["b.nef", "b.xmp"],
                "The answer counts for the photo's 3 other files too (2 differ there).",
            ),
        ] {
            let fields = Fields {
                others: Others {
                    count,
                    taken,
                    differ: differ.iter().map(|n| n.to_string()).collect(),
                    unread: 0,
                },
                ..skipping(false, true)
            };
            let (own_w, own_h) = u.size(client(&fields, &text, px, u));
            assert!(own_w <= 1000, "{own_w} px wide");
            let f = fitted(&fields, &text, px, u, (own_w, own_h.min(680)));
            match &f.item("others").expect("the line").control {
                form::Control::Label { text, .. } => assert_eq!(text, says),
                other => panic!("a label, not {other:?}"),
            }
            for (height, shown) in [(own_h, [true, true]), (420, [false, false])] {
                let f = fitted(&fields, &text, px, u, (own_w, height));
                let there = ["others", "cancels"].map(|id| f.item(id).is_some());
                assert_eq!(there, shown, "at {height} of {own_h}");
                let at = |id: &str| u.rect(f.item(id).expect("the item exists").rect);
                assert!(at(SAME).bottom() <= at(YES).y && at(CANCEL).bottom() <= height);
            }
        }
        assert!(form(&file(), &text, px, u).item("others").is_none());

        let fields = Fields {
            others: Others {
                count: 3,
                taken: 1,
                differ: vec![format!("{} DSC_4110.nef.xmp", "wedding ".repeat(20))],
                unread: 0,
            },
            ..file()
        };
        let (w, h) = u.size(client(&fields, &text, px, u));
        for w in [w, 1000] {
            let f = fitted(&fields, &text, px, u, (w, h));
            let line = f.item("others").expect("the line");
            let form::Control::Label { text: says, .. } = &line.control else {
                panic!("a label");
            };
            assert!(
                says.contains("...") && says.ends_with(" differs there)."),
                "{says}"
            );
            let room = u.rect(line.rect).width;
            assert!(text.measure(says, false, px) <= room, "{says} in {w}");
        }
    }

    /// The files Yes also replaces that were not compared have a line of their own under the one
    /// that names those that differ.
    #[test]
    fn the_prompt_says_how_many_files_there_were_not_compared() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default().with_text_size(200);
        let (px, u) = (theme.fonts.size_px, theme.text);
        for (unread, differ, says) in [
            (
                1,
                &["a.xmp"][..],
                Some("1 more is there but was not compared."),
            ),
            (
                2,
                &["a.xmp"],
                Some("2 more are there but were not compared."),
            ),
            (0, &["a.xmp"], None),
            (1, &[], None),
        ] {
            let fields = Fields {
                others: Others {
                    count: 3,
                    taken: 3,
                    differ: differ.iter().map(|n| n.to_string()).collect(),
                    unread,
                },
                ..skipping(false, true)
            };
            let (w, h) = u.size(client(&fields, &text, px, u));
            let f = fitted(&fields, &text, px, u, (w, h.min(680)));
            let shown = f.item("unread").map(|i| match &i.control {
                form::Control::Label { text, .. } => text.as_str(),
                other => panic!("a label, not {other:?}"),
            });
            assert_eq!(shown, says);
            let at = |id: &str| u.rect(f.item(id).expect("the item exists").rect);
            if says.is_some() {
                assert!(at("others").bottom() <= at("unread").y);
                assert!(at("unread").bottom() <= at(ALL).y);
            }
        }
    }

    /// The check box above the buttons, unticked and ticked, at scale 1 and 2.
    #[test]
    fn the_file_prompt_draws_its_check_box() {
        crate::pins::fonts();
        let (text, px) = rend();
        let theme = Theme::default();
        let mut got = Vec::new();
        for (what, ticked, cancels, others) in [
            ("unticked", false, None, 0),
            ("ticked", true, None, 0),
            ("cancels", false, Some(Work::Copy), 0),
            ("others", false, Some(Work::Move), 2),
        ] {
            let fields = Fields {
                for_all: Some(ticked),
                cancels,
                others: Others {
                    count: others,
                    taken: others / 2,
                    ..Others::default()
                },
                ..file()
            };
            let (w, h) = client(&fields, &text, px, TextUnits::ONE);
            let f = form(&fields, &text, px, TextUnits::ONE);
            for s in [1, 2] {
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                draw(&mut c, &text, &theme.paint(), &f, px);
                got.push((format!("{what} {w}x{h} @{s}"), crate::pins::fnv(&c)));
            }
        }
        assert_ne!(got[0].1, got[2].1, "a tick shows");
        crate::pins::check("controls/replacebox_batch", &got);
    }

    /// One folder with Keep both: Yes, Keep both, Skip and Cancel under its paragraph, at scale 1
    /// and 2.
    #[test]
    fn the_one_folder_prompt_draws_keep_both() {
        crate::pins::fonts();
        let (text, px) = rend();
        let theme = Theme::default();
        let fields = Fields {
            for_all: None,
            keep_both: true,
            for_good: false,
            ..folder()
        };
        let f = form(&fields, &text, px, TextUnits::ONE);
        assert_eq!(button_ids(&f), [YES, KEEP_BOTH, NO, CANCEL]);
        let (w, h) = client(&fields, &text, px, TextUnits::ONE);
        let got = [1, 2].map(|s| {
            let mut c = Canvas::with_scale(w as u32, h as u32, s);
            draw(&mut c, &text, &theme.paint(), &f, px);
            (format!("folder {w}x{h} @{s}"), crate::pins::fnv(&c))
        });
        crate::pins::check("controls/replacebox_folder", &got);
    }

    /// A Restore says what it replaces goes to the bin, onto a folder and onto a file, at scale 1
    /// and 2; a paste keeps its own words.
    #[test]
    fn a_restore_says_what_it_replaces_goes_to_the_bin() {
        crate::pins::fonts();
        let (text, px) = rend();
        let theme = Theme::default();
        let restore = |f: Fields| Fields {
            op: Op::Restore,
            ..f
        };
        let words = |f: &Fields| {
            plan(f, &text, px, TextUnits::ONE, (i32::MAX, i32::MAX))
                .lines
                .into_iter()
                .skip(1)
                .map(|(l, _)| String::from(l))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let merges = |inside| Fields {
            subject: Subject::Folder(inside),
            ..folder()
        };
        for (inside, put, restored) in [
            (
                Inside::Asked,
                "The files in the existing folder stay, and you are asked about each one that has \
                 the same name as a file coming in. Do you want to put the two folders together?",
                "The files in the existing folder stay, and you are asked about each one that has \
                 the same name as a file you are restoring. Do you still want to restore the \
                 folder?",
            ),
            (
                Inside::AskedUnlessSame,
                "The files in the existing folder stay, and you are asked about each one that has \
                 the same name as a file coming in, but not about those that are the same. Do you \
                 want to put the two folders together?",
                "The files in the existing folder stay, and you are asked about each one that has \
                 the same name as a file you are restoring, but not about those that are the same. \
                 Do you still want to restore the folder?",
            ),
            (
                Inside::Answered,
                "The files in the existing folder stay. Those with the same name as a file coming \
                 in get the answer you gave for all. Do you want to put the two folders together?",
                "The files in the existing folder stay. Those with the same name as a file you are \
                 restoring get the answer you gave for all. Do you still want to restore the \
                 folder?",
            ),
            (
                Inside::AnsweredUnlessGone,
                "The files in the existing folder stay. Those with the same name as a file coming \
                 in get the answer you gave for all, but you are asked about each one that would \
                 be deleted permanently. Do you want to put the two folders together?",
                "The files in the existing folder stay. Those with the same name as a file you are \
                 restoring get the answer you gave for all, but you are asked about each one that \
                 would be deleted permanently. Do you still want to restore the folder?",
            ),
        ] {
            assert_eq!(words(&merges(inside)), put);
            assert_eq!(words(&restore(merges(inside))), restored);
        }
        for (inside, put) in [
            (
                Inside::AnsweredUnlessSame,
                "The files in the existing folder stay. Those with the same name as a file coming \
                 in get the answer you gave for all, but files that are the same are skipped. Do \
                 you want to put the two folders together?",
            ),
            (
                Inside::AnsweredUnlessSameOrGone,
                "The files in the existing folder stay. Those with the same name as a file coming \
                 in get the answer you gave for all, but files that are the same are skipped, and \
                 you are asked about each one that would be deleted permanently. Do you want to \
                 put the two folders together?",
            ),
            (
                Inside::Replaced,
                "The files in the existing folder that have the same name as a file coming in are \
                 replaced and deleted permanently. You are not asked about each one. If a file is \
                 replaced, this and earlier actions cannot be undone. The other files stay. Do \
                 you want to put the two folders together?",
            ),
        ] {
            assert_eq!(words(&merges(inside)), put);
        }
        assert_eq!(
            words(&restore(file())),
            "Would you like to move the existing file to the Recycle Bin and replace it with this \
             one?"
        );
        let restore_for_good = Fields {
            for_good: true,
            ..restore(file())
        };
        assert_eq!(
            words(&restore_for_good),
            "Would you like to replace the existing file with this one?"
        );
        assert_eq!(
            words(&file()),
            "Would you like to replace the existing file with this one?"
        );
        let mut got = Vec::new();
        for (what, fields) in [
            ("restore", restore(folder())),
            ("restore file", restore(file())),
        ] {
            let f = form(&fields, &text, px, TextUnits::ONE);
            let (w, h) = client(&fields, &text, px, TextUnits::ONE);
            for s in [1, 2] {
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                draw(&mut c, &text, &theme.paint(), &f, px);
                got.push((format!("{what} {w}x{h} @{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/replacebox_restore", &got);
    }

    /// The pixels: the default ring around Yes, the plain bevel of Cancel,
    /// the size line's ink beside the incoming file, and the empty margin
    /// under the buttons.
    #[test]
    fn the_prompt_draws_its_buttons_and_facts() {
        crate::pins::fonts();
        let (text, px) = rend();
        let theme = Theme::default();
        let cs = &theme.colors;
        let fields = file();
        let (w, h) = client(&fields, &text, px, TextUnits::ONE);
        let f = form(&fields, &text, px, TextUnits::ONE);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(&mut c, &text, &theme.paint(), &f, px);
        assert_eq!(
            c.get(68, 200),
            cs.button_text.argb(),
            "Yes wears the black default ring at x 68"
        );
        assert_eq!(
            c.get(329, 200),
            cs.button_hilight.argb(),
            "Cancel's plain raised edge at x 329"
        );
        let ink = (119..160)
            .flat_map(|x| (148..148 + LINE_H).map(move |y| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == cs.button_text.argb())
            .count();
        assert!(ink > 10, "the size line is drawn at (119, 148): {ink}");
        assert!(
            (0..w).all(|x| c.get(x, h - 1) == cs.button_face.argb()),
            "the bottom row is empty"
        );
    }

    /// Writes target/replacebox-file-preview.png, -batch-preview.png,
    /// -folder-preview.png and -same-preview.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_replacebox() {
        let (text, px) = rend();
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        for (fields, name) in [
            (file(), "replacebox-file-preview.png"),
            (
                Fields {
                    for_all: Some(false),
                    ..file()
                },
                "replacebox-batch-preview.png",
            ),
            (folder(), "replacebox-folder-preview.png"),
            (skipping(false, true), "replacebox-same-preview.png"),
        ] {
            let (w, h) = client(&fields, &text, px, TextUnits::ONE);
            let mut c = Canvas::new(w as u32, h as u32);
            draw(
                &mut c,
                &text,
                &theme.paint(),
                &form(&fields, &text, px, TextUnits::ONE),
                px,
            );
            crate::raster::write_preview(&c, name);
        }
    }

    #[test]
    fn a_cut_first_line_keeps_the_language_of_the_whole_line() {
        use crate::fontfallback::Lang::Ja;
        let text = TextRenderer::cjk_stub(9, 12);
        let name = |name: String| Fields { name, ..file() };
        let lang = |f: &Fields| {
            form(f, &text, 11, TextUnits::ONE)
                .item("line0")
                .unwrap()
                .lang
        };
        let built = form(
            &name(format!("漢字{0}の{0}.txt", "a".repeat(100))),
            &text,
            11,
            TextUnits::ONE,
        );
        let form::Control::Label { text: line, .. } = &built.item("line0").unwrap().control else {
            panic!("line0 is a label");
        };
        assert!(
            !line.contains('の'),
            "the premise: the kana is cut off: {line}"
        );
        assert_eq!(built.item("line0").unwrap().lang, Some(Ja));
        assert_eq!(
            lang(&name("漢字.txt".into())),
            None,
            "a whole line shows its own language"
        );
    }
}
