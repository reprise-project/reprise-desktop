//! The copy progress dialog. A look with a [`GraphLook`] shows a throughput graph and a details
//! toggle, the others a paper flight.

use crate::access::{self, ROOT, Tree, accesskit::Role};
use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{self, CANCEL, Form, Item};
use crate::copyart::{End, Flight, Graph, GraphLook, STRIP_H, Stage};
use crate::look::Paint;
use crate::look::widgets::{
    draw_copy_flight, draw_copy_graph, draw_progress, draw_running_progress, item,
};
use crate::raster::{Canvas, Rect};
use crate::shape;
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits};

pub const PAUSE: &str = "pause";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Copy,
    Move,
    /// To the Recycle Bin.
    Delete,
    /// For good, past the Recycle Bin.
    Erase,
    Empty,
    /// Out of the Recycle Bin.
    Restore,
    /// Out of an archive into a folder.
    Extract,
    /// Into a new zip.
    Compress,
    /// Shortcuts made to the items.
    Shortcut,
    /// Pictures turned in their files.
    Rotate,
    /// Several items given new names where they are.
    Rename,
    /// Who can open everything inside a folder.
    Rights,
    /// Read-only, Hidden and such on everything inside a folder.
    Attrs,
    /// A zip written again with its password changed.
    Password(Rekey),
    /// A zip, both `from` and `to`, written again with items in it changed.
    InZip(InZip),
    /// The look at the files of a Properties sheet, which has no job after it.
    Properties,
}

reprisexdg::names! {
    /// What a password job does to a zip's password, by its word on Explorer's `--zip-password`
    /// command line and in the `$doing` selector of its messages.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Rekey {
        Add = "add",
        Remove = "remove",
        Change = "change",
    }
}

reprisexdg::names! {
    /// What a job does to items in a zip, by its word in the `$doing` selector of its messages.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum InZip {
        Delete = "delete",
        Rename = "rename",
        New = "new",
        /// Undo of a delete.
        Restore = "restore",
    }
}

impl Kind {
    /// Whether the job is measured in items rather than bytes.
    pub fn by_items(self) -> bool {
        !matches!(
            self,
            Kind::Copy
                | Kind::Move
                | Kind::Extract
                | Kind::Compress
                | Kind::Password(_)
                | Kind::InZip(_)
        )
    }

    fn has_dest(self) -> bool {
        matches!(
            self,
            Kind::Copy
                | Kind::Move
                | Kind::Extract
                | Kind::Compress
                | Kind::Shortcut
                | Kind::Password(_)
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Walks the sources for the totals.
    #[default]
    Preparing,
    /// Waits for another job on the same file to end.
    Waiting,
    Copying,
    /// Every byte is written; the destination drive is being flushed.
    Finishing,
}

/// Where the job stands, as the host reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    pub paused: bool,
    /// Held on the question a failed item asks: the time it waits counts for the rate and the
    /// flight as a pause does.
    pub asking: bool,
    /// Cancelled, and not at its end yet.
    pub cancelled: bool,
    pub bytes: u64,
    pub total_bytes: u64,
    pub items: u64,
    pub total_items: u64,
    pub current: String,
    /// Jobs queued behind this one.
    pub waiting: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// The details were shown or hidden.
    Resized,
    Pause(bool),
    Cancel,
}

/// The least time a rate is read over.
const RATE_MS: u64 = 500;
/// The hours would take three figures past it, so a longer estimate (a stalled copy's) reads as
/// none.
const LONGEST_S: f64 = 99.0 * 3600.0;
/// A host ticks the dialog at this rate while [`CopyProgress::wants_ticks`].
pub const FRAME_MS: u64 = 66;
/// A job done sooner never shows the dialog.
pub const SHOW_AFTER: std::time::Duration = std::time::Duration::from_millis(500);
const STEPS: usize = 100;
/// What a file costs a copy beside its bytes, as bytes: a stick or a share takes about as long to
/// make, name and flush a small one.
const FILE_BYTES: u64 = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct CopyProgress {
    pub kind: Kind,
    pub from: String,
    pub to: String,
    /// The graph's colour.
    pub accent: Color,
    pub status: Status,
    pub details: bool,
    rate: f64,
    /// [`CopyProgress::work`] a second.
    pace: f64,
    /// When the rates were read, and [`CopyProgress::measure`] and [`CopyProgress::work`] then.
    last: Option<(u64, u64, u64)>,
    clock: Option<u64>,
    anim_ms: u64,
    samples: Vec<f32>,
    graphed: usize,
    graph: bool,
    /// Whether Cancel still stops something.
    cancels: bool,
    pub form: Form,
}

fn pauses(s: &Status) -> bool {
    s.phase != Phase::Finishing && !s.cancelled
}

/// Paused, or held on a failed item's question: the flight stands still.
fn held(s: &Status) -> bool {
    s.paused || s.asking
}

/// The end balloon's summary and body; `first` is the first of the `landed` items. None for a job
/// that dealt with no items, as its failure box already said why. A password job always has a note,
/// and an Extract with no `first` names the archive `from`.
pub fn ended_note(
    kind: Kind,
    first: &str,
    from: &str,
    to: &str,
    landed: usize,
) -> Option<(String, String)> {
    if landed == 0 && !matches!(kind, Kind::Password(_)) {
        return None;
    }
    let items = tr!("copyprogress-items", count = landed as i64);
    let items = items.as_str();
    let what =
        |name: &str, more: usize| tr!("copyprogress-done-what", name = name, more = more as i64);
    let named = what(first, landed.saturating_sub(1));
    let named = named.as_str();
    Some(match kind {
        Kind::Copy => (
            tr!("copyprogress-done-copy", items = items),
            tr!("copyprogress-done-copy-body", what = named, to = to),
        ),
        Kind::Move => (
            tr!("copyprogress-done-move", items = items),
            tr!("copyprogress-done-copy-body", what = named, to = to),
        ),
        Kind::Delete | Kind::Erase => (
            tr!("copyprogress-done-delete", items = items),
            tr!("copyprogress-done-delete-body", what = named, from = from),
        ),
        Kind::Restore => (
            tr!("copyprogress-done-restore", items = items),
            tr!("copyprogress-done-delete-body", what = named, from = from),
        ),
        Kind::Extract => {
            let archive = what(from, 0);
            let what = if first.is_empty() { archive.as_str() } else { named };
            (
                tr!("copyprogress-done-extract", items = items),
                tr!("copyprogress-done-copy-body", what = what, to = to),
            )
        }
        Kind::Compress => (
            tr!("copyprogress-done-compress", items = items),
            tr!("copyprogress-done-compress-body", to = to),
        ),
        Kind::Shortcut => {
            let made = tr!("copyprogress-shortcuts", count = landed as i64);
            (
                tr!("copyprogress-done-shortcut", shortcuts = made.as_str()),
                tr!("copyprogress-done-shortcut-body", what = named, to = to),
            )
        }
        Kind::Rotate => (
            tr!("copyprogress-done-rotate", items = items),
            tr!("copyprogress-done-rotate-body", what = named, from = from),
        ),
        Kind::Rename => (
            tr!("copyprogress-done-rename", items = items),
            tr!("copyprogress-done-rotate-body", what = named, from = from),
        ),
        Kind::Rights => (
            tr!("copyprogress-done-rights", items = items),
            tr!("copyprogress-done-rotate-body", what = named, from = from),
        ),
        Kind::Attrs => (
            tr!("copyprogress-done-attrs", items = items),
            tr!("copyprogress-done-rotate-body", what = named, from = from),
        ),
        Kind::Password(rekey) => {
            (tr!("copyprogress-done-password", doing = rekey.name()), to.to_string())
        }
        Kind::InZip(doing) => (
            tr!("copyprogress-done-in-zip", doing = doing.name(), items = items),
            tr!("copyprogress-done-in-zip-body", doing = doing.name(), zip = to),
        ),
        Kind::Properties => return None,
        Kind::Empty => {
            (tr!("copyprogress-done-empty"), tr!("copyprogress-done-delete", items = items))
        }
    })
}

impl CopyProgress {
    pub fn new(kind: Kind, from: &str, to: &str, accent: Color) -> CopyProgress {
        let mut cp = CopyProgress {
            kind,
            from: from.into(),
            to: to.into(),
            accent,
            status: Status::default(),
            details: true,
            rate: 0.0,
            pace: 0.0,
            last: None,
            clock: None,
            anim_ms: 0,
            samples: vec![0.0; STEPS + 1],
            graphed: 0,
            graph: false,
            cancels: true,
            form: Form::new(Vec::new()),
        };
        cp.form = cp.build_form();
        cp
    }

    pub fn title(&self) -> String {
        match self.kind {
            Kind::Copy => tr!("copyprogress-title-copy"),
            Kind::Move => tr!("copyprogress-title-move"),
            Kind::Delete | Kind::Erase => tr!("copyprogress-title-delete"),
            Kind::Empty => tr!("copyprogress-title-empty"),
            Kind::Restore => tr!("copyprogress-title-restore"),
            Kind::Extract => tr!("copyprogress-title-extract"),
            Kind::Compress => tr!("copyprogress-title-compress"),
            Kind::Shortcut => tr!("copyprogress-title-shortcut"),
            Kind::Rotate => tr!("copyprogress-title-rotate"),
            Kind::Rename => tr!("copyprogress-title-rename"),
            Kind::Rights => tr!("copyprogress-title-rights"),
            Kind::Attrs => tr!("copyprogress-title-attrs"),
            Kind::Password(rekey) => tr!("copyprogress-title-password", doing = rekey.name()),
            Kind::InZip(doing) => tr!("copyprogress-title-in-zip", doing = doing.name()),
            Kind::Properties => tr!("copyprogress-title-properties"),
        }
    }

    pub fn fraction(&self) -> f64 {
        let s = &self.status;
        if s.phase == Phase::Finishing {
            return 1.0;
        }
        if s.total_bytes > 0 && !self.kind.by_items() {
            s.bytes as f64 / s.total_bytes as f64
        } else if s.total_items > 0 {
            s.items as f64 / s.total_items as f64
        } else {
            0.0
        }
        .clamp(0.0, 1.0)
    }

    /// Done and in all: items for a [`Kind::by_items`] job, else bytes.
    fn measure(&self, s: &Status) -> (u64, u64) {
        if self.kind.by_items() { (s.items, s.total_items) } else { (s.bytes, s.total_bytes) }
    }

    /// [`CopyProgress::measure`] as the time left goes by it: each file of a copy weighs
    /// [`FILE_BYTES`] more.
    fn work(&self, s: &Status) -> (u64, u64) {
        let (done, all) = self.measure(s);
        let file = if matches!(self.kind, Kind::Copy | Kind::Move) { FILE_BYTES } else { 0 };
        (done + file * s.items, all + file * s.total_items)
    }

    /// [`CopyProgress::measure`] a second, once the job has run long enough to tell.
    pub fn rate(&self) -> Option<f64> {
        (self.rate > 0.0).then_some(self.rate)
    }

    /// `now_ms` counts from the job's start; true when the dialog draws differently.
    pub fn update(&mut self, mut status: Status, now_ms: u64) -> bool {
        // The jobs behind this one can still be called off.
        let cancels = !status.cancelled && (status.phase != Phase::Finishing || status.waiting > 0);
        if cancels != self.cancels {
            self.cancels = cancels;
            self.form.set_enabled(CANCEL, cancels);
        }
        let written = status.total_bytes > 0 && status.bytes >= status.total_bytes;
        let going = !held(&status) && !status.cancelled;
        // A move flushes each item before it lands, still in the copying phase.
        if status.phase == Phase::Copying && written && going && !self.kind.by_items() {
            status.phase = Phase::Finishing;
        }
        let running = status.phase == Phase::Copying && !status.paused && !status.asking;
        let dt = self.clock.map_or(0, |c| now_ms.saturating_sub(c));
        let frame = self.anim_ms / FRAME_MS;
        // A frame flies only when the job ran at both its ends: the host stops ticking a job held
        // on a question, so the first update after the answer spans the whole wait.
        if !held(&self.status) && !held(&status) {
            self.anim_ms += dt;
        }
        self.clock = Some(now_ms);
        if running {
            let (done, work) = (self.measure(&status).0, self.work(&status).0);
            match self.last {
                Some((t, b, w)) if now_ms >= t + RATE_MS => {
                    let mixed = |rate: f64, more: u64| {
                        let inst = more as f64 * 1000.0 / (now_ms - t) as f64;
                        if rate == 0.0 { inst } else { 0.8 * rate + 0.2 * inst }
                    };
                    self.rate = mixed(self.rate, done.saturating_sub(b));
                    self.pace = mixed(self.pace, work.saturating_sub(w));
                    self.last = Some((now_ms, done, work));
                }
                Some(_) => {}
                None => self.last = Some((now_ms, done, work)),
            }
        } else {
            self.last = None;
        }
        if pauses(&status) != pauses(&self.status) {
            self.form.set_enabled(PAUSE, pauses(&status));
        }
        let paused_changed = status.paused != self.status.paused;
        let changed = status != self.status;
        self.status = status;
        if paused_changed {
            self.form.set_text(PAUSE, &pause_label(self.status.paused));
        }
        self.sample();
        changed || self.anim_ms / FRAME_MS != frame
    }

    /// Whether the host ticks it at [`FRAME_MS`]: nothing in a held job moves.
    pub fn wants_ticks(&self) -> bool {
        !held(&self.status)
    }

    fn sample(&mut self) {
        let Some(rate) = self.rate() else {
            return;
        };
        let upto = (self.fraction() * STEPS as f64).floor() as usize;
        if self.graphed == 0 {
            self.samples[0] = rate as f32;
        }
        while self.graphed < upto.min(STEPS) {
            self.graphed += 1;
            self.samples[self.graphed] = rate as f32;
        }
    }

    pub fn remaining(&self) -> String {
        self.left(true)
    }

    /// [`CopyProgress::remaining`] without its last word, for the Time remaining row.
    fn time_left(&self) -> String {
        self.left(false)
    }

    /// `sentence` ends a known time with "remaining".
    fn left(&self, sentence: bool) -> String {
        let s = &self.status;
        match s.phase {
            Phase::Finishing => {
                return tr!("copyprogress-finishing-to", to = self.to.as_str());
            }
            _ if s.cancelled => return tr!("copyprogress-cancelling"),
            Phase::Preparing | Phase::Waiting => return tr!("filesheet-calculating"),
            Phase::Copying if s.paused => return tr!("copyprogress-paused"),
            Phase::Copying => {}
        }
        let (done, all) = self.work(s);
        let left = all.saturating_sub(done) as f64;
        match self.pace {
            pace if pace > 0.0 && left <= pace * LONGEST_S => {
                let body = remaining_body(left / pace);
                if sentence { tr!("copyprogress-remaining", body = body.as_str()) } else { body }
            }
            _ => tr!("filesheet-calculating"),
        }
    }

    fn verb(&self) -> String {
        match self.kind {
            Kind::Copy => tr!("copyprogress-verb-copy"),
            Kind::Move => tr!("copyprogress-verb-move"),
            Kind::Delete | Kind::Erase => tr!("copyprogress-verb-delete"),
            Kind::Empty => tr!("copyprogress-verb-empty"),
            Kind::Restore => tr!("copyprogress-verb-restore"),
            Kind::Extract => tr!("copyprogress-verb-extract"),
            Kind::Compress => tr!("copyprogress-verb-compress"),
            Kind::Shortcut => tr!("copyprogress-verb-shortcut"),
            Kind::Rotate => tr!("copyprogress-verb-rotate"),
            Kind::Rename => tr!("copyprogress-verb-rename"),
            Kind::Rights => tr!("copyprogress-verb-rights"),
            Kind::Attrs => tr!("copyprogress-verb-attrs"),
            Kind::Password(rekey) => tr!("copyprogress-verb-password", doing = rekey.name()),
            Kind::InZip(doing) => tr!("copyprogress-verb-in-zip", doing = doing.name()),
            Kind::Properties => tr!("copyprogress-verb-properties"),
        }
    }

    fn items_text(&self) -> String {
        tr!("copyprogress-items", count = self.status.total_items as i64)
    }

    fn flight(&self) -> Flight {
        Flight {
            ms: self.anim_ms,
            fraction: self.fraction(),
            moving: !matches!(
                self.kind,
                Kind::Copy
                    | Kind::Extract
                    | Kind::Compress
                    | Kind::Shortcut
                    | Kind::Rotate
                    | Kind::Rename
                    | Kind::Rights
                    | Kind::Attrs
                    | Kind::Password(_)
                    | Kind::InZip(InZip::Rename | InZip::New | InZip::Restore)
                    | Kind::Properties
            ),
            stage: match self.status.phase {
                Phase::Preparing | Phase::Waiting => Stage::Preparing,
                Phase::Copying => Stage::Flying,
                Phase::Finishing => Stage::Finishing,
            },
            from: match self.kind {
                Kind::Empty | Kind::Restore => End::Bin,
                _ => End::Folder,
            },
            to: match self.kind {
                Kind::Copy
                | Kind::Move
                | Kind::Restore
                | Kind::Extract
                | Kind::Compress
                | Kind::Shortcut
                | Kind::Rotate
                | Kind::Rename
                | Kind::Rights
                | Kind::Attrs
                | Kind::Password(_)
                | Kind::InZip(InZip::Rename | InZip::New | InZip::Restore)
                | Kind::Properties => End::Folder,
                Kind::Delete => End::Bin,
                Kind::Erase | Kind::Empty | Kind::InZip(InZip::Delete) => End::Gone,
            },
        }
    }

    /// Takes the look `p` draws in. Call before laying out.
    pub fn follow(&mut self, p: &Paint) {
        let graph = graph_look(p).is_some();
        if graph != self.graph {
            self.graph = graph;
            self.rebuild();
        }
    }

    /// `None` when `c` is not the letter that the details toggle underlines.
    pub fn access_key(&mut self, c: char) -> Option<Outcome> {
        let key = crate::text::access_key(&self.toggle_label());
        (self.graph && key == c.to_lowercase().next()).then(|| self.toggle_details())
    }

    fn toggle_label(&self) -> String {
        match self.details {
            true => tr!("copyprogress-fewer-details"),
            false => tr!("copyprogress-more-details"),
        }
    }

    pub fn toggle_details(&mut self) -> Outcome {
        if !self.graph {
            return Outcome::None;
        }
        self.details = !self.details;
        self.rebuild();
        Outcome::Resized
    }

    fn rebuild(&mut self) {
        let mut f = self.build_form();
        f.carry(&self.form);
        self.form = f;
    }

    /// At 100% text.
    pub fn client(&self) -> (i32, i32) {
        if self.graph {
            (GLASS_W, self.band_y() + BAND_H)
        } else {
            (W, FLAT_BUTTONS_Y + BUTTON_H + MARGIN)
        }
    }

    fn width(&self) -> i32 {
        if self.graph { GLASS_W } else { W }
    }

    /// On the graph page the top of the buttons' band.
    fn band_y(&self) -> i32 {
        match (self.graph, self.details) {
            (false, _) => FLAT_BUTTONS_Y,
            (true, true) => DETAILS_BAND_Y,
            (true, false) => FEWER_BAND_Y,
        }
    }

    fn buttons_y(&self) -> i32 {
        if self.graph { self.band_y() + (BAND_H - BUTTON_H) / 2 } else { self.band_y() }
    }

    fn build_form(&self) -> Form {
        let w = self.width();
        let y = self.buttons_y();
        let cancel_x = w - MARGIN - BUTTON_W;
        let pause_x = cancel_x - BUTTON_GAP - BUTTON_W;
        let pause = pause_label(self.status.paused);
        let mut f = Form::new(vec![
            Item::push_button(PAUSE, pause_x, y, &pause).enabled(pauses(&self.status)),
            Item::push_button(CANCEL, cancel_x, y, &tr!("cancel")).default().enabled(self.cancels),
        ]);
        f.focus_id(CANCEL);
        f
    }

    /// Escape and the close box cancel.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(PAUSE) => Outcome::Pause(!self.status.paused),
            form::Event::Pressed(CANCEL) | form::Event::Cancel | form::Event::Default
                if self.cancels =>
            {
                Outcome::Cancel
            }
            form::Event::Redraw | form::Event::Changed(_) => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// At 100%, on the graph page only.
    fn toggle_rect(&self) -> Option<Rect> {
        self.graph.then(|| Rect::new(MARGIN, self.buttons_y() + 3, TOGGLE_W, TOGGLE_ICON))
    }

    pub fn on_toggle(&self, x: i32, y: i32, u: TextUnits) -> bool {
        self.toggle_rect().is_some_and(|r| u.rect(r).contains(x, y))
    }

    /// A press at (`x`, `y`) on the details toggle.
    pub fn press(&mut self, x: i32, y: i32, u: TextUnits) -> Option<Outcome> {
        self.on_toggle(x, y, u).then(|| self.toggle_details())
    }

    pub fn draw(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, px: u32) {
        match graph_look(p) {
            Some(look) if self.graph => self.draw_page(c, text, p, &look, px),
            _ => self.draw_flight(c, text, p, px),
        }
        form::draw(c, text, p, &self.form, true, px);
    }

    /// What the job does before it starts, then the item it is on.
    fn name_line(&self) -> String {
        match (self.status.phase, self.kind) {
            (Phase::Waiting, _) => tr!("copyprogress-waiting-other", to = self.to.as_str()),
            (Phase::Preparing, Kind::Copy) => tr!("copyprogress-preparing-copy"),
            (Phase::Preparing, Kind::Move) => tr!("copyprogress-preparing-move"),
            (Phase::Preparing, Kind::Restore) => tr!("copyprogress-preparing-restore"),
            (Phase::Preparing, Kind::Extract) => tr!("copyprogress-preparing-extract"),
            (Phase::Preparing, Kind::Compress) => tr!("copyprogress-preparing-compress"),
            (Phase::Preparing, Kind::Shortcut) => tr!("copyprogress-preparing-shortcut"),
            (Phase::Preparing, Kind::Rotate) => tr!("copyprogress-preparing-rotate"),
            (Phase::Preparing, Kind::Rename) => tr!("copyprogress-preparing-rename"),
            (Phase::Preparing, Kind::Rights) => tr!("copyprogress-preparing-rights"),
            (Phase::Preparing, Kind::Attrs) => tr!("copyprogress-preparing-attrs"),
            (Phase::Preparing, Kind::Password(_) | Kind::InZip(_)) => {
                tr!("copyprogress-preparing-zip")
            }
            (Phase::Preparing, Kind::Properties) => tr!("copyprogress-preparing-properties"),
            (Phase::Preparing, _) => tr!("copyprogress-preparing-delete"),
            _ => self.status.current.clone(),
        }
    }

    fn folders_line(&self) -> String {
        if self.kind.has_dest() {
            tr!("copyprogress-from-to", from = self.from.as_str(), to = self.to.as_str())
        } else {
            tr!("copyprogress-from", from = self.from.as_str())
        }
    }

    /// None without a job behind this one.
    fn waiting_line(&self) -> Option<String> {
        let n = self.status.waiting;
        (n > 0).then(|| tr!("copyprogress-waiting", count = n as i64))
    }

    fn draw_flight(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, px: u32) {
        let u = p.text;
        let cs = p.cs;
        c.fill_rect(c.bounds(), cs.button_face);
        let strip = u.at(Rect::new(MARGIN, STRIP_Y, u.len(W - 2 * MARGIN), STRIP_H));
        draw_copy_flight(c, p, strip, &self.flight());
        let line = |y: i32| u.rect(Rect::new(MARGIN, y, W - 2 * MARGIN, LINE_H + 2));
        let name = self.name_line();
        let ink = cs.button_text;
        let r = line(NAME_Y);
        let cut = text.ellipsize(&name, r.width, false, px);
        text.draw(c, r, &cut, false, ink, Align::Left, px);
        let r = line(FROM_Y);
        let folders = self.folders_line();
        let cut = text.ellipsize(&folders, r.width, false, px);
        text.draw(c, r, &cut, false, ink, Align::Left, px);
        let bar = u.rect(Rect::new(MARGIN, BAR_Y, W - 2 * MARGIN, BAR_H));
        self.draw_bar(c, p, bar);
        let r = line(LEFT_Y);
        text.draw(c, r, &self.remaining(), false, ink, Align::Left, px);
        if let Some(more) = self.waiting_line() {
            let ink = item::note_ink(p, cs.button_face, cs.button_text);
            text.draw(c, r, &more, false, ink, Align::Right, px);
        }
    }

    /// It glints while the copy runs; while the drive is flushed a block sweeps across it.
    fn draw_bar(&self, c: &mut Canvas, p: &Paint, bar: Rect) {
        if self.status.phase != Phase::Finishing {
            match self.status.paused {
                true => draw_progress(c, p, bar, self.fraction(), false),
                false => draw_running_progress(c, p, bar, self.fraction()),
            }
            return;
        }
        draw_progress(c, p, bar, 0.0, true);
        let sweep = bar.width / 4;
        let t = (self.anim_ms % SWEEP_MS) as f64 / SWEEP_MS as f64;
        let x = bar.x - sweep + ((bar.width + sweep) as f64 * shape::smooth(t)) as i32;
        let clip = Rect::new(x, bar.y, sweep, bar.height).intersect(&bar.inset(2));
        let s = p.s;
        let mut full =
            Canvas::with_scale((bar.width * s) as u32, (bar.height * s) as u32, c.scale());
        draw_progress(&mut full, p, Rect::new(0, 0, bar.width, bar.height), 1.0, true);
        c.with_clip(clip.scaled(s), |c| c.blit_canvas(bar.x * s, bar.y * s, &full));
    }

    fn draw_page(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, look: &GraphLook, px: u32) {
        let u = p.text;
        let cs = p.cs;
        let w = GLASS_W - 2 * GLASS_MARGIN;
        c.fill_rect(c.bounds(), cs.window);
        let band = u.rect(Rect::new(0, self.band_y(), GLASS_W, BAND_H));
        let band = Rect::new(0, band.y, c.width as i32, c.height as i32 - band.y);
        c.fill_rect(band, look.band);
        c.fill_rect(Rect::new(0, band.y, band.width, 1), look.band_rule);
        let header = u.rect(Rect::new(GLASS_MARGIN, HEADER_Y, w, LINE_H + 2));
        self.draw_header(c, text, p, header, px);
        let big_px = px * 3 / 2;
        let big = u.rect(Rect::new(GLASS_MARGIN, BIG_Y, w, BIG_H));
        let pct = (self.fraction() * 100.0).floor() as u32;
        let heading = match (self.status.phase, self.status.paused) {
            (Phase::Finishing, _) => tr!("copyprogress-finishing"),
            _ if self.status.cancelled => tr!("copyprogress-cancelling"),
            (Phase::Preparing, _) => tr!("filesheet-calculating"),
            (Phase::Waiting, _) => tr!("copyprogress-waiting-heading"),
            (_, true) => tr!("copyprogress-paused-percent", percent = i64::from(pct)),
            _ => tr!("copyprogress-percent", percent = i64::from(pct)),
        };
        text.draw(c, big, &heading, false, look.heading, Align::Left, big_px);
        if let Some(more) = self.waiting_line() {
            text.draw(c, big, &more, false, cs.gray_text, Align::Right, px);
        }
        if self.details {
            let g = u.rect(Rect::new(GLASS_MARGIN, GRAPH_Y, w, GRAPH_H));
            let graph = Graph {
                samples: &self.samples[..=self.graphed],
                fraction: self.fraction(),
                rate: self.rate().unwrap_or(0.0),
                accent: self.accent,
            };
            draw_copy_graph(c, p, g, &graph);
            if let Some(r) = self.rate() {
                let label = if self.kind.by_items() {
                    tr!("copyprogress-speed-items", count = r.round() as i64)
                } else {
                    tr!(
                        "copyprogress-speed-bytes",
                        size = crate::i18n::short_size(r as u64).as_str()
                    )
                };
                let lw = text.measure(&label, false, px) + 6;
                let lh = u.len(LINE_H + 2);
                let ry = g.y + graph.rule_y(g.height).round() as i32;
                let ly = (ry - lh - 1).max(g.y + 2);
                let lr = Rect::new(g.right() - lw - 3, ly, lw, lh);
                c.fill_rect(lr, cs.window);
                text.draw(c, lr, &label, false, cs.window_text, Align::Center, px);
            }
            let rows = [
                (tr!("copyprogress-name"), self.status.current.clone()),
                (tr!("copyprogress-time-remaining"), self.time_left()),
                (tr!("copyprogress-items-remaining"), self.items_left()),
            ];
            for (i, (label, value)) in rows.iter().enumerate() {
                let y = ROWS_Y + i as i32 * ROW_H;
                let l = u.rect(Rect::new(GLASS_MARGIN, y, LABEL_W, LINE_H + 2));
                let v = u.rect(Rect::new(GLASS_MARGIN + LABEL_W, y, w - LABEL_W, LINE_H + 2));
                text.draw(c, l, label, false, cs.gray_text, Align::Left, px);
                let value = text.ellipsize(value, v.width, false, px);
                text.draw(c, v, &value, false, cs.window_text, Align::Left, px);
            }
        } else {
            let bar = u.rect(Rect::new(GLASS_MARGIN, FEWER_BAR_Y, w, BAR_H));
            self.draw_bar(c, p, bar);
            let r = u.rect(Rect::new(GLASS_MARGIN, FEWER_BAR_Y + BAR_H + 6, w, LINE_H + 2));
            text.draw(c, r, &self.remaining(), false, cs.window_text, Align::Left, px);
        }
        if let Some(t) = self.toggle_rect() {
            self.draw_toggle(c, text, p, u.rect(t), px);
        }
    }

    fn items_left(&self) -> String {
        let s = &self.status;
        let n = s.total_items.saturating_sub(s.items);
        if self.kind.by_items() {
            return n.to_string();
        }
        tr!(
            "copyprogress-items-left",
            count = n as i64,
            size = crate::i18n::short_size(s.total_bytes.saturating_sub(s.bytes)).as_str()
        )
    }

    /// "Copying 12 items (1.2 GB) from Downloads to KINGSTON", with `from` and `to` as the folders.
    fn header(&self, from: &str, to: &str) -> String {
        let (verb, items) = (self.verb(), self.items_text());
        let dest = if self.kind.has_dest() { "yes" } else { "no" };
        match self.status.phase {
            Phase::Copying | Phase::Finishing if !self.kind.by_items() => {
                let size = crate::i18n::short_size(self.status.total_bytes);
                tr!(
                    "copyprogress-header-size",
                    dest = dest,
                    verb = verb,
                    items = items,
                    size = size,
                    from = from,
                    to = to
                )
            }
            _ => tr!(
                "copyprogress-header",
                dest = dest,
                verb = verb,
                items = items,
                from = from,
                to = to
            ),
        }
    }

    /// The folders are in the link ink, each cut to an equal share of what the words leave.
    fn draw_header(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, r: Rect, px: u32) {
        // Of the private use area, which no message holds.
        const FROM: char = '\u{e000}';
        const TO: char = '\u{e001}';
        let header = self.header(&FROM.to_string(), &TO.to_string());
        let words: i32 = header.split([FROM, TO]).map(|s| text.measure(s, false, px)).sum();
        let each = (r.width - words).max(0) / if self.kind.has_dest() { 2 } else { 1 };
        let mut x = r.x;
        for part in header.split_inclusive([FROM, TO]) {
            let folder = match part.chars().last() {
                Some(FROM) => &self.from,
                Some(TO) => &self.to,
                _ => "",
            };
            let folder = text.ellipsize(folder, each, false, px);
            let plain = part.trim_end_matches([FROM, TO]);
            for (s, ink) in [(plain, p.cs.window_text), (&folder, p.cs.hot_light)] {
                let w = text.measure(s, false, px);
                text.draw(c, Rect::new(x, r.y, w + 1, r.height), s, false, ink, Align::Left, px);
                x += w;
            }
        }
    }

    /// The chevron points down to show the details, up to hide them.
    fn draw_toggle(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, r: Rect, px: u32) {
        let side = r.height;
        let d = p.s * c.scale();
        let k = f64::from(d);
        let ring = shape::mix(shape::opaque(p.cs.window), shape::opaque(p.cs.window_text), 0.35);
        let face = shape::mix(shape::opaque(p.cs.window), shape::opaque(p.cs.button_face), 0.5);
        let ink = shape::opaque(p.cs.window_text);
        let up = self.details;
        let s = f64::from(side);
        let chevron: Vec<(f64, f64)> = {
            let (a, b) = if up { (0.62, 0.40) } else { (0.40, 0.62) };
            [(0.30, a), (0.50, b), (0.70, a)].iter().map(|&(x, y)| (x * s * k, y * s * k)).collect()
        };
        let art = shape::draw(side, side, d, |x, y| {
            let c0 = s * k / 2.0;
            let outer = shape::ellipse(x, y, c0, c0, c0 - 0.5 * k, c0 - 0.5 * k);
            let inner = shape::ellipse(x, y, c0, c0, c0 - 1.5 * k, c0 - 1.5 * k);
            let mark = shape::stroke(x, y, &chevron, 1.6 * k);
            let base = shape::shares(&[(ring, outer - inner), (face, inner)]);
            shape::over(shape::scale(ink, mark), base)
        });
        c.blit_over(r.x * p.s, r.y * p.s, &art.at_scale(c.scale()));
        let (plain, key) = crate::text::split_mnemonic(&self.toggle_label());
        let t = Rect::new(r.x + side + 6, r.y, r.width - side - 6, side);
        text.draw(c, t, &plain, false, p.cs.window_text, Align::Left, px);
        if let Some(i) = key {
            let (x0, x1) = text.span(&plain, i, false, px);
            if let Some(b) = text.baseline(t, false, px) {
                c.fill_rect(Rect::new(t.x + x0, b + 1, x1 - x0, 1), p.cs.window_text);
            }
        }
    }

    pub fn access(&self, tree: &mut Tree, text: &TextRenderer, p: &Paint, px: u32) {
        let u = p.text;
        let (w, h) = u.size(self.client());
        let all = Rect::new(0, 0, w, h);
        let lines = [self.name_line(), self.folders_line(), self.remaining()];
        for (i, l) in lines.into_iter().chain(self.waiting_line()).enumerate() {
            tree.push(ROOT, ("line", i), access::static_text(all, &l, true));
        }
        let mut bar =
            access::range(Role::ProgressIndicator, all, self.fraction() * 100.0, 0.0, 100.0, true);
        bar.set_label(self.title());
        tree.push(ROOT, "progress", bar);
        if let Some(t) = self.toggle_rect() {
            let toggle = access::button(u.rect(t), &self.toggle_label(), true, false);
            tree.push(ROOT, "details", toggle);
        }
        if let Some(f) = self.form.access(tree, ROOT, text, px) {
            tree.set_focus(f);
        }
    }
}

fn pause_label(paused: bool) -> String {
    if paused { tr!("copyprogress-resume") } else { tr!("copyprogress-pause") }
}

/// Whether `p`'s look draws the graph page.
pub fn graph_look(p: &Paint) -> Option<GraphLook> {
    p.look.style().and_then(|st| st.copy_graph)
}

const W: i32 = 360;
const MARGIN: i32 = 10;
const STRIP_Y: i32 = 6;
const NAME_Y: i32 = 70;
const FROM_Y: i32 = 86;
const BAR_Y: i32 = 106;
const BAR_H: i32 = 16;
const LEFT_Y: i32 = 128;
const FLAT_BUTTONS_Y: i32 = 150;

const GLASS_W: i32 = 440;
const GLASS_MARGIN: i32 = 16;
const HEADER_Y: i32 = 12;
const BIG_Y: i32 = 30;
const BIG_H: i32 = 24;
const GRAPH_Y: i32 = 62;
const GRAPH_H: i32 = 84;
const ROWS_Y: i32 = 156;
const ROW_H: i32 = 18;
const LABEL_W: i32 = 110;
const DETAILS_BAND_Y: i32 = 216;
const FEWER_BAR_Y: i32 = 64;
const FEWER_BAND_Y: i32 = 112;
const BAND_H: i32 = 44;
const TOGGLE_ICON: i32 = 17;
const TOGGLE_W: i32 = 130;
const SWEEP_MS: u64 = 1400;

/// "A few seconds", seconds in fives, minutes, then hours and minutes; each unit takes over once
/// the smaller one rounds up to it.
fn remaining_body(secs: f64) -> String {
    let secs = secs.max(0.0).ceil() as u64;
    let fives = secs.div_ceil(5) * 5;
    let minutes = ((secs + 30) / 60).max(1);
    let about = |span: String| tr!("copyprogress-about", span = span.as_str());
    if secs <= 5 {
        tr!("copyprogress-few-seconds")
    } else if fives < 60 {
        about(tr!("copyprogress-seconds", count = fives as i64))
    } else if minutes < 60 {
        about(tr!("copyprogress-minutes", count = minutes as i64))
    } else {
        let (h, m) = (minutes / 60, minutes % 60);
        let hours = tr!("copyprogress-hours", count = h as i64);
        match m {
            0 => about(hours),
            m => about(tr!(
                "copyprogress-hours-minutes",
                hours = hours.as_str(),
                minutes = tr!("copyprogress-minutes", count = m as i64).as_str()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue;
    use crate::interface::Interface;
    use crate::interfaces::{blue_theme, theme_for};
    use crate::theme::{FontConfig, Theme};

    const SKY: Color = Color::rgb(0x2E, 0x8C, 0xFF);

    fn copying(bytes: u64, total: u64) -> Status {
        Status {
            phase: Phase::Copying,
            bytes,
            total_bytes: total,
            items: 3,
            total_items: 12,
            current: "holiday.mkv".into(),
            ..Status::default()
        }
    }

    #[test]
    fn a_delete_is_measured_in_items_and_named_by_its_kind() {
        let mut cp = CopyProgress::new(Kind::Delete, "Downloads", "", SKY);
        let at = |items| Status {
            phase: Phase::Copying,
            items,
            total_items: 1000,
            bytes: 900,
            total_bytes: 1000,
            ..Status::default()
        };
        cp.update(at(0), 0);
        cp.update(at(100), 1000);
        cp.update(at(200), 2000);
        assert_eq!(cp.fraction(), 0.2, "items, not bytes");
        assert_eq!(cp.remaining(), "About 10 seconds remaining");
        assert_eq!(cp.title(), "Deleting...");
        assert_eq!(
            CopyProgress::new(Kind::Empty, "a", "", SKY).title(),
            "Emptying the Recycle Bin..."
        );
        assert_eq!(CopyProgress::new(Kind::Restore, "a", "", SKY).title(), "Restoring...");
        assert_eq!(
            ended(&cp, 2),
            Some(("Deleted 2 items".to_string(), "'a.txt' and 1 more from Downloads".to_string()))
        );
    }

    fn ended(cp: &CopyProgress, landed: usize) -> Option<(String, String)> {
        ended_note(cp.kind, "a.txt", &cp.from, &cp.to, landed)
    }

    #[test]
    fn a_copy_says_once_how_many_items_which_and_where_to() {
        let cp = CopyProgress::new(Kind::Copy, "Documents", "KINGSTON", SKY);
        let note = |n| ended(&cp, n).unwrap();
        assert_eq!(note(1), ("Copied 1 item".into(), "'a.txt' to KINGSTON".into()));
        assert_eq!(note(11), ("Copied 11 items".into(), "'a.txt' and 10 more to KINGSTON".into()));
    }

    #[test]
    fn a_job_that_dealt_with_no_items_leaves_no_balloon() {
        for kind in [
            Kind::Copy,
            Kind::Move,
            Kind::Delete,
            Kind::Erase,
            Kind::Restore,
            Kind::Extract,
            Kind::Compress,
            Kind::Rotate,
            Kind::Rename,
            Kind::Rights,
            Kind::Attrs,
            Kind::Empty,
            Kind::InZip(InZip::Delete),
        ] {
            let cp = CopyProgress::new(kind, "Sub", "Sub", SKY);
            assert_eq!(ended(&cp, 0), None, "{kind:?}");
            assert!(ended(&cp, 1).is_some(), "{kind:?}");
        }
    }

    #[test]
    fn an_extraction_names_its_archives_or_the_one_its_items_came_from() {
        let cp = CopyProgress::new(Kind::Extract, "pack.zip", "Downloads", SKY);
        assert!(!Kind::Extract.by_items());
        assert_eq!(cp.title(), "Extracting...");
        for (first, body) in
            [("b.zip", "'b.zip' and 2 more to Downloads"), ("", "'pack.zip' to Downloads")]
        {
            assert_eq!(
                ended_note(cp.kind, first, &cp.from, &cp.to, 3),
                Some(("Extracted 3 items".to_string(), body.to_string()))
            );
        }
        assert!(!cp.flight().moving, "the archive stays where it is");
    }

    #[test]
    fn a_password_job_says_what_it_does_to_the_password() {
        for (lock, title, done) in [
            (Rekey::Add, "Adding a password...", "Password added"),
            (Rekey::Remove, "Removing the password...", "Password removed"),
            (Rekey::Change, "Changing the password...", "Password changed"),
        ] {
            let kind = Kind::Password(lock);
            let cp = CopyProgress::new(kind, "Documents", "a.zip", SKY);
            assert!(!kind.by_items(), "{lock:?} counts bytes");
            assert_eq!(cp.title(), title);
            assert_eq!(ended(&cp, 2), Some((done.into(), "a.zip".into())));
            assert!(ended(&cp, 0).is_some(), "a password job counts bytes");
            assert!(!cp.flight().moving, "the zip stays where it is");
        }
    }

    #[test]
    fn a_shortcut_job_says_it_made_shortcuts() {
        let mut cp = CopyProgress::new(Kind::Shortcut, "Documents", "Desktop", SKY);
        assert_eq!(cp.title(), "Creating Shortcuts...");
        assert_eq!(cp.name_line(), "Preparing to create shortcuts...");
        assert_eq!(
            ended(&cp, 21),
            Some((
                "Created 21 shortcuts".to_string(),
                "'a.txt' and 20 more in Desktop".to_string()
            ))
        );
        assert_eq!(ended(&cp, 1).map(|n| n.0).as_deref(), Some("Created 1 shortcut"));
        assert_eq!(ended(&cp, 0), None);
        assert!(!cp.flight().moving, "the files stay where they are");
        assert!(Kind::Shortcut.by_items(), "a shortcut is an item of no bytes");
        cp.status.phase = Phase::Copying;
        cp.status.current = "a.txt".into();
        assert_eq!(cp.name_line(), "a.txt");
        cp.status.total_items = 21;
        assert_eq!(cp.header("a", "b"), "Creating shortcuts of 21 items from a to b");
    }

    #[test]
    fn a_job_waiting_for_another_on_its_file_says_so() {
        let mut cp = CopyProgress::new(Kind::Password(Rekey::Add), "Documents", "a.zip", SKY);
        cp.status.phase = Phase::Waiting;
        assert_eq!(cp.name_line(), "Waiting for another change to 'a.zip' to end...");
        assert_eq!(cp.flight().stage, Stage::Preparing);
        assert_eq!(cp.remaining(), "Calculating...");
    }

    #[test]
    fn a_compression_counts_bytes_and_names_its_zip() {
        let mut cp = CopyProgress::new(Kind::Compress, "Documents", "Reports.zip", SKY);
        assert!(!Kind::Compress.by_items());
        cp.update(
            Status {
                phase: Phase::Copying,
                bytes: 860,
                total_bytes: 1000,
                items: 0,
                total_items: 1,
                ..Status::default()
            },
            0,
        );
        assert_eq!(cp.fraction(), 0.86, "860 of 1000 bytes, the one item unfinished");
        assert_eq!(cp.title(), "Compressing...");
        assert_eq!(
            ended(&cp, 1),
            Some(("Compressed 1 item".to_string(), "Into Reports.zip".to_string()))
        );
        assert!(!cp.flight().moving, "the items stay where they are");
    }

    use crate::pins::fnv;

    #[test]
    fn the_time_left_reads_in_rounded_words() {
        let cases = [
            (3.0, "A few seconds"),
            (5.0, "A few seconds"),
            (5.5, "About 10 seconds"),
            (21.0, "About 25 seconds"),
            (55.0, "About 55 seconds"),
            (55.5, "About 1 minute"),
            (59.5, "About 1 minute"),
            (65.0, "About 1 minute"),
            (89.0, "About 1 minute"),
            (90.0, "About 2 minutes"),
            (130.0, "About 2 minutes"),
            (3569.0, "About 59 minutes"),
            (3570.0, "About 1 hour"),
            (3599.0, "About 1 hour"),
            (3600.0, "About 1 hour"),
            (3629.0, "About 1 hour"),
            (3630.0, "About 1 hour and 1 minute"),
            (7199.0, "About 2 hours"),
            (7500.0, "About 2 hours and 5 minutes"),
        ];
        for (secs, want) in cases {
            assert_eq!(remaining_body(secs), want, "{secs} s");
        }
    }

    #[test]
    fn the_rate_waits_half_a_second_from_the_first_look_then_follows_the_bytes() {
        let mut cp = CopyProgress::new(Kind::Copy, "Downloads", "KINGSTON", SKY);
        cp.update(copying(40_000_000, 100_000_000), 20_000);
        cp.update(copying(43_200_000, 100_000_000), 20_400);
        assert_eq!(cp.remaining(), "Calculating...", "too soon to tell");
        cp.update(copying(44_000_000, 100_000_000), 20_500);
        let rate = cp.rate().expect("a rate after half a second");
        assert!((rate - 8.0e6).abs() < 1.0, "8 MB a second, not {rate}");
        assert_eq!(cp.remaining(), "About 10 seconds remaining");
    }

    #[test]
    fn a_pause_holds_the_flight_wants_no_ticks_and_drops_no_rate() {
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        cp.update(copying(0, 100), 0);
        cp.update(copying(50, 100), 1000);
        let flown = cp.anim_ms;
        let paused = Status { paused: true, ..copying(50, 100) };
        cp.update(paused.clone(), 1500);
        cp.update(paused, 9000);
        assert_eq!(cp.anim_ms, flown, "the sheets stop where they are");
        assert_eq!(cp.remaining(), "Paused");
        assert!(!cp.wants_ticks(), "nothing moves while paused");
        assert!(cp.event(form::Event::Pressed(PAUSE)) == Outcome::Pause(false));
        let label = |cp: &CopyProgress| match &cp.form.item(PAUSE).unwrap().control {
            form::Control::Button { label, .. } => label.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(label(&cp), "&Resume");
        cp.update(copying(50, 100), 9100);
        assert_eq!(label(&cp), "&Pause");
        assert!(cp.wants_ticks());
    }

    #[test]
    fn the_flight_holds_its_frame_while_the_job_waits_on_a_question_and_goes_on_from_it() {
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        hold(&mut cp, &copying(0, 100), 0, 10 * FRAME_MS);
        assert_eq!(cp.flight().ms, 10 * FRAME_MS, "ten frames flown");
        assert!(cp.wants_ticks());

        let asking = Status { asking: true, ..copying(50, 100) };
        hold(&mut cp, &asking, 11 * FRAME_MS, 40 * FRAME_MS);
        assert_eq!(cp.flight().ms, 10 * FRAME_MS, "the sheets stop where they are");
        assert!(!cp.update(asking.clone(), 41 * FRAME_MS), "a held frame draws nothing new");
        assert!(!cp.wants_ticks(), "nothing moves until the answer");

        cp.update(copying(50, 100), 60_000);
        assert_eq!(cp.flight().ms, 10 * FRAME_MS, "the time on the question is no flight");
        assert!(cp.wants_ticks());
        assert!(cp.update(copying(50, 100), 60_000 + FRAME_MS));
        assert_eq!(cp.flight().ms, 11 * FRAME_MS, "the next frame after the held one");
    }

    /// `cp` takes `status` every frame from `from` up to `to` ms.
    fn hold(cp: &mut CopyProgress, status: &Status, from: u64, to: u64) {
        for t in (from..=to).step_by(FRAME_MS as usize) {
            cp.update(status.clone(), t);
        }
    }

    #[test]
    fn a_wait_keeps_the_estimate_and_the_rate_picks_up_after() {
        const ALL: u64 = 100_000_000;
        const ESTIMATE: &str = "About 15 seconds remaining";
        let held = |asking, paused| Status { asking, paused, ..copying(8_000_000, ALL) };
        let question = [
            (held(true, false), 61_000, ESTIMATE),
            (held(true, true), 62_000, "Paused"),
            (held(true, false), 92_000, ESTIMATE),
        ];
        for (case, waits) in
            [("a pause", &[(held(false, true), 61_000, "Paused")][..]), ("a question", &question)]
        {
            let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
            hold(&mut cp, &copying(0, ALL), 0, 0);
            hold(&mut cp, &copying(8_000_000, ALL), 1000, 1000);
            assert_eq!(cp.remaining(), ESTIMATE);
            let mut from = 1066;
            for (status, to, shown) in waits {
                hold(&mut cp, status, from, *to);
                assert_eq!(cp.remaining(), *shown, "{case} until {to}");
                from = to + 66;
            }
            hold(&mut cp, &copying(8_000_000, ALL), from, from);
            hold(&mut cp, &copying(12_000_000, ALL), from + 500, from + 500);
            let rate = cp.rate().expect("a rate");
            assert!((rate - 8.0e6).abs() < 1.0, "{case}: 8 MB a second, not {rate}");
            assert_eq!(cp.remaining(), ESTIMATE, "{case}");
        }
    }

    #[test]
    fn the_time_left_counts_a_file_beside_its_bytes() {
        const FILM: u64 = 150_000_000;
        // Files and bytes a second, and in all.
        for (what, (files, bytes), (all_files, all_bytes), want) in [
            ("photos, then a film", (10, 35_000), (401, 1_400_000 + FILM), "50 seconds"),
            ("a film alone", (0, 8_000_000), (1, FILM), "15 seconds"),
            ("small files alone", (10, 35_000), (1000, 3_500_000), "2 minutes"),
        ] {
            let mut cp = CopyProgress::new(Kind::Move, "CAMERA", "BACKUP", SKY);
            for s in 0..=5 {
                let status = Status {
                    items: files * s,
                    total_items: all_files,
                    ..copying(bytes * s, all_bytes)
                };
                cp.update(status, s * 1000);
            }
            assert_eq!(cp.remaining(), format!("About {want} remaining"), "{what}");
        }
    }

    #[test]
    fn a_stalled_copy_gives_no_estimate_past_99_hours() {
        const ALL: u64 = 100_000_000_000;
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        hold(&mut cp, &copying(0, ALL), 0, 0);
        hold(&mut cp, &copying(1_000_000, ALL), 1000, 1000);
        assert_eq!(cp.remaining(), "About 27 hours and 47 minutes remaining", "1 MB a second");
        hold(&mut cp, &copying(1_000_000, ALL), 1066, 4000);
        assert_eq!(
            cp.remaining(),
            "About 84 hours and 47 minutes remaining",
            "a stall stretches the estimate"
        );
        hold(&mut cp, &copying(1_000_000, ALL), 4066, 600_000);
        assert!(cp.rate().is_some_and(|r| r > 0.0 && r < 1e-100));
        assert_eq!(cp.remaining(), "Calculating...");
        cp.status = Status { items: 12, ..copying(ALL, ALL) };
        assert_eq!(cp.remaining(), "A few seconds remaining");
    }

    #[test]
    fn finishing_fills_the_bar_and_names_the_drive() {
        for (phase, bytes) in [(Phase::Finishing, 90), (Phase::Copying, 100)] {
            let mut cp = CopyProgress::new(Kind::Move, "a", "KINGSTON", SKY);
            cp.update(Status { phase, ..copying(bytes, 100) }, 0);
            assert_eq!(cp.fraction(), 1.0, "{phase:?}");
            assert_eq!(cp.remaining(), "Finishing: writing to KINGSTON...", "{phase:?}");
            assert_eq!(cp.title(), "Moving...");
        }
    }

    #[test]
    fn the_graph_look_lays_out_a_page_and_the_others_the_flight() {
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        cp.follow(&Theme::default().paint());
        assert_eq!(cp.client(), (360, 183));
        let cancel = cp.form.item(CANCEL).unwrap().rect;
        assert_eq!((cancel.right(), cancel.bottom()), (350, 173));
        let glass = theme_for(Interface::Glass);
        cp.follow(&glass.paint());
        assert_eq!(cp.client(), (440, 260));
        assert_eq!(cp.toggle_details(), Outcome::Resized);
        assert_eq!(cp.client(), (440, 156));
        let cancel = cp.form.item(CANCEL).unwrap().rect;
        assert_eq!(cancel.bottom() + 11, 156, "Cancel sits in the band");
        let u = TextUnits::ONE;
        let t = cp.toggle_rect().unwrap();
        assert_eq!(cp.press(t.x + 4, t.y + 4, u), Some(Outcome::Resized));
        assert!(cp.details);
        assert_eq!(cp.access_key('p'), None, "Pause has its own letter");
        assert_eq!(cp.access_key('D'), Some(Outcome::Resized), "Fewer details");
        assert_eq!(cp.access_key('d'), Some(Outcome::Resized), "More details");
        cp.follow(&blue_theme(blue::Variant::Olive).paint());
        assert_eq!(cp.toggle_details(), Outcome::None, "no details without the graph");
        assert_eq!(cp.access_key('d'), None, "the letter is the form's there");
    }

    #[test]
    fn the_drawn_lines_are_read_out_whole() {
        let theme = theme_for(Interface::Classic);
        let text = TextRenderer::load(&theme.fonts);
        let one_behind = Status { waiting: 1, ..Status::default() };
        for (kind, status, lines) in [
            (
                Kind::Copy,
                copying(10, 100),
                vec!["holiday.mkv", "From 'Tom & Jerry' to 'KINGSTON'", "Calculating..."],
            ),
            (
                Kind::Delete,
                one_behind,
                vec![
                    "Preparing to delete...",
                    "From 'Tom & Jerry'",
                    "Calculating...",
                    "1 more waiting",
                ],
            ),
        ] {
            let mut cp = CopyProgress::new(kind, "Tom & Jerry", "KINGSTON", SKY);
            cp.update(status, 0);
            let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 400, 200)));
            cp.access(&mut tree, &text, &theme.paint(), theme.fonts.size_px);
            let said: Vec<_> = (tree.nodes())
                .filter(|(_, n)| n.role() == Role::Label)
                .filter_map(|(_, n)| n.value())
                .collect();
            assert_eq!(said, lines, "{kind:?}");
        }
    }

    #[test]
    fn cancel_works_once_and_while_it_can_stop_something() {
        let cancelled = |bytes| Status { cancelled: true, ..copying(bytes, 100) };
        let finishing = |waiting| Status { phase: Phase::Finishing, waiting, ..copying(100, 100) };
        let to_drive = "Finishing: writing to b...";
        for (before, status, line, (pause, cancel)) in [
            (copying(0, 100), copying(10, 100), "Calculating...", (true, true)),
            (copying(0, 100), copying(100, 100), to_drive, (false, true)),
            (copying(0, 100), finishing(0), to_drive, (false, false)),
            (copying(0, 100), finishing(1), to_drive, (false, true)),
            (copying(0, 100), cancelled(10), "Cancelling...", (false, false)),
            (copying(100, 100), cancelled(100), "Cancelling...", (false, false)),
            (
                Status { paused: true, ..copying(10, 100) },
                cancelled(10),
                "Cancelling...",
                (false, false),
            ),
        ] {
            let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
            cp.update(before, 0);
            cp.update(status.clone(), 100);
            for look in [Interface::Classic, Interface::Glass] {
                cp.follow(&theme_for(look).paint());
                assert_eq!(cp.remaining(), line, "{status:?}");
                let live = |id| cp.form.can_focus(id);
                assert_eq!((live(PAUSE), live(CANCEL)), (pause, cancel), "{look:?} {status:?}");
                let ends = if cancel { Outcome::Cancel } else { Outcome::None };
                assert_eq!(cp.event(form::Event::Cancel), ends, "{status:?}");
            }
        }
        let cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        assert_eq!(cp.form.default_button().map(|i| cp.form.items[i].id), Some(CANCEL));
    }

    #[test]
    fn the_flight_is_pinned_per_look_scheme_and_stage() {
        let mut themes = vec![("classic".to_string(), Theme::default())];
        for v in blue::Variant::ALL {
            themes.push((format!("blue {v:?}"), blue_theme(v)));
        }
        let stages = [
            ("preparing", Stage::Preparing, 0.0),
            ("copying", Stage::Flying, 0.4),
            ("finishing", Stage::Finishing, 1.0),
        ];
        let ops = [
            ("copy", false, End::Folder, End::Folder),
            ("move", true, End::Folder, End::Folder),
            ("delete", true, End::Folder, End::Bin),
            ("erase", true, End::Folder, End::Gone),
            ("empty", true, End::Bin, End::Gone),
            ("restore", true, End::Bin, End::Folder),
        ];
        let mut got = Vec::new();
        for (i, (name, theme)) in themes.iter().enumerate() {
            for (stage_name, stage, fraction) in stages {
                for (op, moving, from, to) in ops {
                    for s in [1, 2] {
                        // A scheme changes one colour, which this picture has in every place.
                        if i > 1 && (stage_name, op, s) != ("copying", "restore", 1) {
                            continue;
                        }
                        let mut c = Canvas::with_scale(340, STRIP_H as u32, s);
                        let f = Flight { ms: 420, fraction, moving, stage, from, to };
                        draw_copy_flight(&mut c, &theme.paint(), Rect::new(0, 0, 340, STRIP_H), &f);
                        got.push((format!("{name} {stage_name} {op} @{s}"), fnv(&c)));
                    }
                }
            }
        }
        crate::pins::check("copy_flight", &got);
        let distinct: std::collections::HashSet<_> = got.iter().map(|g| g.1).collect();
        assert!(distinct.len() > got.len() * 3 / 4, "the states draw apart");
    }

    #[test]
    fn the_dialog_pins_in_each_look_at_scale_1_and_2() {
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let (text, p) = (TextRenderer::load(&theme.fonts), theme.paint());
            let mut cp = CopyProgress::new(Kind::Copy, "Downloads", "KINGSTON", SKY);
            cp.follow(&p);
            cp.update(copying(0, 1 << 30), 0);
            cp.update(copying(1 << 28, 1 << 30), 2000);
            let (w, h) = cp.client();
            for s in [1, 2] {
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                cp.draw(&mut c, &text, &p, theme.fonts.size_px);
                got.push((format!("{i:?} {s}"), fnv(&c)));
            }
        }
        crate::pins::check("controls/copy_progress", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_copyprogress() {
        // Writes target/copyprogress-*.png.
        let text = TextRenderer::load(&FontConfig::default());
        for (name, theme) in [
            ("classic", Theme { access_keys: true, ..Theme::default() }),
            ("blue", Theme { access_keys: true, ..theme_for(Interface::Blue) }),
            ("glass", Theme { access_keys: true, ..theme_for(Interface::Glass) }),
        ] {
            for s in [1, 2] {
                let p = theme.paint();
                let mut cp = CopyProgress::new(Kind::Move, "Downloads", "KINGSTON", SKY);
                cp.follow(&p);
                for k in 0..40u64 {
                    let b = k * 9_000_000 + (k % 7) * 2_000_000;
                    cp.update(copying(b, 900_000_000), k * 300);
                }
                let (w, h) = cp.client();
                let mut c = Canvas::with_scale(w as u32, h as u32, s);
                cp.draw(&mut c, &text, &p, theme.fonts.size_px);
                crate::raster::write_preview(&c, &format!("copyprogress-{name}@{s}.png"));
            }
        }
    }
}
