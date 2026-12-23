//! The copy progress dialog: what a copy or move has done and has left, Pause and Cancel. A look
//! with a [`GraphLook`] shows a throughput graph and a details toggle, the others a paper flight.

use crate::access::{self, ROOT, Tree, accesskit::Role};
use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{self, Form, Item};
use crate::copyart::{End, Flight, Graph, GraphLook, STRIP_H, Stage};
use crate::look::Paint;
use crate::look::widgets::{
    draw_copy_flight, draw_copy_graph, draw_progress, draw_running_progress,
};
use crate::raster::{Canvas, Rect};
use crate::shape;
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits};

pub const PAUSE: &str = "pause";
pub const CANCEL: &str = "cancel";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Copy,
    Move,
    /// To the Recycle Bin.
    Delete,
    /// For good, past the Recycle Bin.
    Erase,
    /// Emptying the Recycle Bin.
    Empty,
    /// Out of the Recycle Bin back where it came from.
    Restore,
    /// Out of an archive into a folder.
    Extract,
    /// Into a new zip.
    Compress,
    /// Shortcuts to the items made in a folder.
    Shortcut,
    /// Pictures turned in their files.
    Rotate,
    /// Who can open everything inside a folder.
    Rights,
    /// A zip written again with a password added, removed or changed.
    Password(Lock),
}

/// What a [`Kind::Password`] job does to the zip's password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    Add,
    Remove,
    Change,
}

impl Lock {
    /// The `$doing` selector of its messages.
    pub fn word(self) -> &'static str {
        match self {
            Lock::Add => "add",
            Lock::Remove => "remove",
            Lock::Change => "change",
        }
    }
}

impl Kind {
    /// Whether the job is measured in items rather than bytes: a delete, Empty, Restore, Extract,
    /// Rotate or Shortcut.
    pub fn by_items(self) -> bool {
        !matches!(
            self,
            Kind::Copy | Kind::Move | Kind::Compress | Kind::Password(_)
        )
    }

    /// Whether the job names where its items go as well as where they come from.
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
    #[default]
    Preparing,
    /// Waits for another job on the same file to end.
    Waiting,
    Copying,
    /// Every byte is written; the destination drive is being flushed.
    Finishing,
}

/// Where the put stands, as the host reads it from the job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    pub paused: bool,
    /// Held on the question a failed item asks: the time it waits counts for the rate and the
    /// flight as a pause does.
    pub asking: bool,
    pub bytes: u64,
    pub total_bytes: u64,
    pub items: u64,
    pub total_items: u64,
    pub current: String,
    /// Puts queued behind this one.
    pub waiting: usize,
    /// When the job last began copying or came out of a hold; a dialog that comes up mid-copy
    /// measures its rate from there.
    pub resumed: Option<Mark>,
}

/// A moment of the job, on [`CopyProgress::update`]'s clock, and its counts then.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub at_ms: u64,
    pub bytes: u64,
    pub items: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// The window changes size: the details were shown or hidden.
    Resized,
    Pause(bool),
    Cancel,
}

/// A rate is shown once the copy has run this long.
const SETTLE_MS: u64 = 1000;
/// The rate is read over at least this long.
const RATE_MS: u64 = 500;
/// The longest time the line gives: past it the hours would take three figures, so a longer
/// estimate (a stalled copy's) reads as none.
const LONGEST_S: f64 = 99.0 * 3600.0;
/// The flight's frame time: it moves at about 15 frames a second. A host ticks the dialog at it
/// while [`CopyProgress::wants_ticks`].
pub const FRAME_MS: u64 = 66;
/// A put done sooner than this never shows the dialog.
pub const SHOW_AFTER: std::time::Duration = std::time::Duration::from_millis(500);
const STEPS: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct CopyProgress {
    pub kind: Kind,
    /// The source and destination folders' names.
    pub from: String,
    pub to: String,
    /// The graph's colour.
    pub accent: Color,
    pub status: Status,
    pub details: bool,
    rate: f64,
    last: Option<(u64, u64)>,
    copying_since: Option<u64>,
    clock: Option<u64>,
    anim_ms: u64,
    samples: Vec<f32>,
    graphed: usize,
    graph: bool,
    pub form: Form,
}

/// Whether the flight holds still for `s`: paused, or held on a failed item's question.
fn held(s: &Status) -> bool {
    s.paused || s.asking
}

/// The end balloon's summary and body for a `kind` job from `from` to `to` that dealt with
/// `landed` items, `first` the first of them, whether or not its dialog is still up; none for a
/// job that dealt with no items, as its failure box already said why. A password job rewrites one
/// zip and always has a note. An Extract with no `first` took its items out of the archive `from`.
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
            tr!("copyprogress-done-move-body", what = named, to = to),
        ),
        Kind::Delete | Kind::Erase => (
            tr!("copyprogress-done-delete", items = items),
            tr!("copyprogress-done-delete-body", what = named, from = from),
        ),
        Kind::Restore => (
            tr!("copyprogress-done-restore", items = items),
            tr!("copyprogress-done-restore-body", what = named, from = from),
        ),
        Kind::Extract => {
            let archive = what(from, 0);
            let what = if first.is_empty() {
                archive.as_str()
            } else {
                named
            };
            (
                tr!("copyprogress-done-extract", items = items),
                tr!("copyprogress-done-extract-body", what = what, to = to),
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
        Kind::Rights => (
            tr!("copyprogress-done-rights", items = items),
            tr!("copyprogress-done-rights-body", what = named, from = from),
        ),
        Kind::Password(lock) => (
            tr!("copyprogress-done-password", doing = lock.word()),
            to.to_string(),
        ),
        Kind::Empty => (
            tr!("copyprogress-done-empty"),
            tr!("copyprogress-done-delete", items = items),
        ),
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
            last: None,
            copying_since: None,
            clock: None,
            anim_ms: 0,
            samples: vec![0.0; STEPS + 1],
            graphed: 0,
            graph: false,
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
            Kind::Rights => tr!("copyprogress-title-rights"),
            Kind::Password(lock) => tr!("copyprogress-title-password", doing = lock.word()),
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

    /// What the bar measures done and in all: items for a [`Kind::by_items`] job, else bytes.
    fn measure(&self, s: &Status) -> (u64, u64) {
        if self.kind.by_items() {
            (s.items, s.total_items)
        } else {
            (s.bytes, s.total_bytes)
        }
    }

    /// Bytes (items for a [`Kind::by_items`] job) a second, once the job has run long enough to
    /// tell.
    pub fn rate(&self) -> Option<f64> {
        let settled = matches!((self.copying_since, self.clock), (Some(t), Some(now)) if now >= t + SETTLE_MS);
        (self.rate > 0.0 && settled).then_some(self.rate)
    }

    /// Take the job's `status` at `now_ms`, counted from the job's start; true when the dialog
    /// draws differently.
    pub fn update(&mut self, status: Status, now_ms: u64) -> bool {
        let running = status.phase == Phase::Copying && !status.paused && !status.asking;
        // A dialog first updated on a job already copying measures from the moment it began or
        // resumed copying, so what it copied before the dialog showed counts towards the rate.
        let joined = (self.clock.is_none() && running)
            .then_some(status.resumed)
            .flatten()
            .filter(|m| m.at_ms <= now_ms)
            .map(|m| {
                let done = if self.kind.by_items() {
                    m.items
                } else {
                    m.bytes
                };
                (m.at_ms, done)
            });
        if running && self.copying_since.is_none() {
            self.copying_since = Some(joined.map_or(now_ms, |(t, _)| t));
        }
        let dt = self.clock.map_or(0, |c| now_ms.saturating_sub(c));
        let frame = self.anim_ms / FRAME_MS;
        // A frame flies only when the job ran at both its ends: the host stops ticking a job held
        // on a question, so the first update after the answer spans the whole wait.
        if !held(&self.status) && !held(&status) {
            self.anim_ms += dt;
        }
        self.clock = Some(now_ms);
        if running {
            let done = self.measure(&status).0;
            match self.last {
                Some((t, b)) if now_ms >= t + RATE_MS => {
                    let inst = done.saturating_sub(b) as f64 * 1000.0 / (now_ms - t) as f64;
                    self.rate = if self.rate == 0.0 {
                        inst
                    } else {
                        0.8 * self.rate + 0.2 * inst
                    };
                    self.last = Some((now_ms, done));
                }
                Some(_) => {}
                None => self.last = Some(joined.unwrap_or((now_ms, done))),
            }
        } else {
            self.last = None;
        }
        let finishing = status.phase == Phase::Finishing;
        if finishing != (self.status.phase == Phase::Finishing) {
            self.form.set_enabled(PAUSE, !finishing);
        }
        let paused_changed = status.paused != self.status.paused;
        let changed = status != self.status;
        self.status = status;
        if paused_changed
            && let Some(form::Control::Button { label, .. }) =
                self.form.item_mut(PAUSE).map(|i| &mut i.control)
        {
            *label = pause_label(self.status.paused);
        }
        self.sample();
        changed || self.anim_ms / FRAME_MS != frame
    }

    /// Whether its host ticks it at [`FRAME_MS`]: not while its job is paused or waits on a
    /// question, when nothing in it moves (the time line reads Paused or holds its estimate).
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
        let first_known = self.samples.iter().position(|&s| s > 0.0).unwrap_or(0);
        for i in 0..first_known {
            self.samples[i] = self.samples[first_known];
        }
    }

    /// The time remaining in words.
    pub fn remaining(&self) -> String {
        self.left(true)
    }

    /// [`CopyProgress::remaining`] without its last word, for the Time remaining row.
    fn time_left(&self) -> String {
        self.left(false)
    }

    /// The time left; `sentence` ends a known time with "remaining".
    fn left(&self, sentence: bool) -> String {
        let s = &self.status;
        match s.phase {
            Phase::Preparing | Phase::Waiting => return tr!("copyprogress-calculating"),
            Phase::Finishing => {
                return tr!("copyprogress-finishing-to", to = self.to.as_str());
            }
            Phase::Copying if s.paused => return tr!("copyprogress-paused"),
            Phase::Copying => {}
        }
        let (done, all) = self.measure(s);
        let left = all.saturating_sub(done) as f64;
        match self.rate() {
            Some(r) if left <= r * LONGEST_S => {
                let body = remaining_body(left / r);
                if sentence {
                    tr!("copyprogress-remaining", body = body.as_str())
                } else {
                    body
                }
            }
            _ => tr!("copyprogress-calculating"),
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
            Kind::Rights => tr!("copyprogress-verb-rights"),
            Kind::Password(lock) => tr!("copyprogress-verb-password", doing = lock.word()),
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
                    | Kind::Rights
                    | Kind::Password(_)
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
                | Kind::Rights
                | Kind::Password(_) => End::Folder,
                Kind::Delete => End::Bin,
                Kind::Erase | Kind::Empty => End::Gone,
            },
        }
    }

    /// Follow the look `p` draws in: the graph page or the flight. Call before laying out.
    pub fn follow(&mut self, p: &Paint) {
        let graph = graph_look(p).is_some();
        if graph != self.graph {
            self.graph = graph;
            self.rebuild();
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

    /// The client size at 100% text.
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

    /// Where the buttons' row starts: the band's top on the graph page.
    fn band_y(&self) -> i32 {
        match (self.graph, self.details) {
            (false, _) => FLAT_BUTTONS_Y,
            (true, true) => DETAILS_BAND_Y,
            (true, false) => FEWER_BAND_Y,
        }
    }

    fn buttons_y(&self) -> i32 {
        if self.graph {
            self.band_y() + (BAND_H - BUTTON_H) / 2
        } else {
            self.band_y()
        }
    }

    fn build_form(&self) -> Form {
        let w = self.width();
        let y = self.buttons_y();
        let cancel_x = w - MARGIN - BUTTON_W;
        let pause_x = cancel_x - BUTTON_GAP - BUTTON_W;
        let pause = pause_label(self.status.paused);
        let mut f = Form::new(vec![
            Item::button(
                PAUSE,
                Rect::new(pause_x, y, BUTTON_W, BUTTON_H),
                &pause,
                self.status.phase != Phase::Finishing,
                false,
            ),
            Item::button(
                CANCEL,
                Rect::new(cancel_x, y, BUTTON_W, BUTTON_H),
                &tr!("cancel"),
                true,
                true,
            ),
        ]);
        f.focus_id(CANCEL);
        f
    }

    /// A form event read as what the dialog does: Escape and the close box cancel.
    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(PAUSE) => Outcome::Pause(!self.status.paused),
            form::Event::Pressed(CANCEL) | form::Event::Cancel | form::Event::Default => {
                Outcome::Cancel
            }
            form::Event::Redraw | form::Event::Changed(_) => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// The details toggle's rect at 100%, on the graph page only.
    fn toggle_rect(&self) -> Option<Rect> {
        self.graph
            .then(|| Rect::new(MARGIN, self.buttons_y() + 3, TOGGLE_W, TOGGLE_ICON))
    }

    /// Whether (`x`, `y`) is on the details toggle.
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

    /// The line above the bar: what the job does while it has not started, else the item it is on.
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
            (Phase::Preparing, Kind::Rights) => tr!("copyprogress-preparing-rights"),
            (Phase::Preparing, Kind::Password(_)) => tr!("copyprogress-preparing-password"),
            (Phase::Preparing, _) => tr!("copyprogress-preparing-delete"),
            _ => self.status.current.clone(),
        }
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
        text.pinned(cut.lang)
            .draw(c, r, &cut.text, false, ink, Align::Left, px);
        let r = line(FROM_Y);
        let from_to = if self.kind.has_dest() {
            tr!(
                "copyprogress-from-to",
                from = self.from.as_str(),
                to = self.to.as_str()
            )
        } else {
            tr!("copyprogress-from", from = self.from.as_str())
        };
        let cut = text.ellipsize(&from_to, r.width, false, px);
        text.pinned(cut.lang)
            .draw(c, r, &cut.text, false, ink, Align::Left, px);
        let bar = u.rect(Rect::new(MARGIN, BAR_Y, W - 2 * MARGIN, BAR_H));
        self.draw_bar(c, p, bar);
        let r = line(LEFT_Y);
        text.draw(c, r, &self.remaining(), false, ink, Align::Left, px);
        if self.status.waiting > 0 {
            let more = tr!("copyprogress-waiting", count = self.status.waiting as i64);
            text.draw(c, r, &more, false, cs.gray_text, Align::Right, px);
        }
    }

    /// The bar, glinting while the copy runs, or while the drive is flushed a block sweeping
    /// across it.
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
        draw_progress(
            &mut full,
            p,
            Rect::new(0, 0, bar.width, bar.height),
            1.0,
            true,
        );
        c.with_clip(clip.scaled(s), |c| {
            c.blit_canvas(bar.x * s, bar.y * s, &full)
        });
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
            (Phase::Preparing, _) => tr!("copyprogress-calculating"),
            (Phase::Waiting, _) => tr!("copyprogress-waiting-heading"),
            (Phase::Finishing, _) => tr!("copyprogress-finishing"),
            (_, true) => tr!("copyprogress-paused-percent", percent = i64::from(pct)),
            _ => tr!("copyprogress-percent", percent = i64::from(pct)),
        };
        text.draw(c, big, &heading, false, look.heading, Align::Left, big_px);
        if self.status.waiting > 0 {
            let more = tr!("copyprogress-waiting", count = self.status.waiting as i64);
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
                let v = u.rect(Rect::new(
                    GLASS_MARGIN + LABEL_W,
                    y,
                    w - LABEL_W,
                    LINE_H + 2,
                ));
                text.draw(c, l, label, false, cs.gray_text, Align::Left, px);
                let value = text.ellipsize(value, v.width, false, px);
                text.pinned(value.lang).draw(
                    c,
                    v,
                    &value.text,
                    false,
                    cs.window_text,
                    Align::Left,
                    px,
                );
            }
        } else {
            let bar = u.rect(Rect::new(GLASS_MARGIN, FEWER_BAR_Y, w, BAR_H));
            self.draw_bar(c, p, bar);
            let r = u.rect(Rect::new(
                GLASS_MARGIN,
                FEWER_BAR_Y + BAR_H + 6,
                w,
                LINE_H + 2,
            ));
            text.draw(
                c,
                r,
                &self.remaining(),
                false,
                cs.window_text,
                Align::Left,
                px,
            );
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

    /// The header up to its folders: "Copying 12 items (1.2 GB) from".
    fn lead(&self) -> String {
        match self.status.phase {
            _ if self.kind.by_items() => tr!(
                "copyprogress-lead",
                verb = self.verb().as_str(),
                items = self.items_text().as_str()
            ),
            Phase::Preparing | Phase::Waiting => tr!(
                "copyprogress-lead",
                verb = self.verb().as_str(),
                items = self.items_text().as_str()
            ),
            _ => tr!(
                "copyprogress-lead-size",
                verb = self.verb().as_str(),
                items = self.items_text().as_str(),
                size = crate::i18n::short_size(self.status.total_bytes).as_str()
            ),
        }
    }

    /// "Copying 12 items (1.2 GB) from Downloads to KINGSTON", the folders in the link ink.
    fn draw_header(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, r: Rect, px: u32) {
        let lead = self.lead() + " ";
        let to = if self.kind.has_dest() {
            format!(" {} ", tr!("copyprogress-to"))
        } else {
            String::new()
        };
        let fixed = text.measure(&lead, false, px) + text.measure(&to, false, px);
        let each = if to.is_empty() {
            (r.width - fixed).max(0)
        } else {
            ((r.width - fixed) / 2).max(0)
        };
        let from = text.ellipsize(&self.from, each, false, px);
        let dest = if to.is_empty() {
            Default::default()
        } else {
            text.ellipsize(&self.to, each, false, px)
        };
        let mut x = r.x;
        for (s, lang, ink) in [
            (lead.as_str(), None, p.cs.window_text),
            (&from.text, from.lang, p.cs.hot_light),
            (to.as_str(), None, p.cs.window_text),
            (&dest.text, dest.lang, p.cs.hot_light),
        ] {
            let text = text.pinned(lang);
            let w = text.measure(s, false, px);
            text.draw(
                c,
                Rect::new(x, r.y, w + 1, r.height),
                s,
                false,
                ink,
                Align::Left,
                px,
            );
            x += w;
        }
    }

    /// A round button with a chevron, pointing down to show the details and up to hide them.
    fn draw_toggle(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, r: Rect, px: u32) {
        let side = r.height;
        let d = p.s * c.scale();
        let k = f64::from(d);
        let ring = shape::mix(premul_of(p.cs.window), premul_of(p.cs.window_text), 0.35);
        let face = shape::mix(premul_of(p.cs.window), premul_of(p.cs.button_face), 0.5);
        let ink = premul_of(p.cs.window_text);
        let up = self.details;
        let n = side * d;
        let s = f64::from(side);
        let chevron: Vec<(f64, f64)> = {
            let (a, b) = if up { (0.62, 0.40) } else { (0.40, 0.62) };
            [(0.30, a), (0.50, b), (0.70, a)]
                .iter()
                .map(|&(x, y)| (x * s * k, y * s * k))
                .collect()
        };
        let art = shape::draw(side, side, d, |x, y| {
            let c0 = s * k / 2.0;
            let outer = shape::ellipse(x, y, c0, c0, c0 - 0.5 * k, c0 - 0.5 * k);
            let inner = shape::ellipse(x, y, c0, c0, c0 - 1.5 * k, c0 - 1.5 * k);
            let mark = shape::stroke(x, y, &chevron, 1.6 * k);
            let base = shape::shares(&[(ring, outer - inner), (face, inner)]);
            shape::over(shape::scale(ink, mark), base)
        });
        debug_assert_eq!(art.width as i32, n);
        c.blit_over(r.x * p.s, r.y * p.s, &art.at_scale(c.scale()));
        let label = if self.details {
            tr!("copyprogress-fewer-details")
        } else {
            tr!("copyprogress-more-details")
        };
        let (plain, key) = crate::text::split_mnemonic(&label);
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
        let lines = [
            self.status.current.clone(),
            tr!(
                "copyprogress-access-from-to",
                from = self.from.as_str(),
                to = self.to.as_str()
            ),
            self.remaining(),
        ];
        for (i, l) in lines.iter().enumerate() {
            tree.push(ROOT, ("line", i), access::static_text(all, l, true));
        }
        let mut bar = access::range(
            Role::ProgressIndicator,
            all,
            self.fraction() * 100.0,
            0.0,
            100.0,
            true,
        );
        bar.set_label(self.title());
        tree.push(ROOT, "progress", bar);
        if let Some(t) = self.toggle_rect() {
            let label = if self.details {
                tr!("copyprogress-access-fewer-details")
            } else {
                tr!("copyprogress-access-more-details")
            };
            tree.push(
                ROOT,
                "details",
                access::button(u.rect(t), &label, true, false),
            );
        }
        if let Some(f) = self.form.access(tree, ROOT, text, px) {
            tree.set_focus(f);
        }
    }
}

fn pause_label(paused: bool) -> String {
    if paused {
        tr!("copyprogress-resume")
    } else {
        tr!("copyprogress-pause")
    }
}

fn premul_of(c: Color) -> shape::Px {
    shape::premul(c, 255)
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

/// `secs` left in words: "A few seconds", seconds in fives under a minute, then minutes, then
/// hours and minutes. Each unit takes over once the smaller one rounds up to it.
pub fn remaining_text(secs: f64) -> String {
    tr!(
        "copyprogress-remaining",
        body = remaining_body(secs).as_str()
    )
}

/// [`remaining_text`] without its last word.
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
        assert_eq!(
            CopyProgress::new(Kind::Restore, "a", "", SKY).title(),
            "Restoring..."
        );
        assert_eq!(
            ended(&cp, 2),
            Some((
                "Deleted 2 items".to_string(),
                "'a.txt' and 1 more from Downloads".to_string()
            ))
        );
    }

    fn ended(cp: &CopyProgress, landed: usize) -> Option<(String, String)> {
        ended_note(cp.kind, "a.txt", &cp.from, &cp.to, landed)
    }

    #[test]
    fn a_copy_says_once_how_many_items_which_and_where_to() {
        let cp = CopyProgress::new(Kind::Copy, "Documents", "KINGSTON", SKY);
        let note = |n| ended(&cp, n).unwrap();
        assert_eq!(
            note(1),
            ("Copied 1 item".into(), "'a.txt' to KINGSTON".into())
        );
        assert_eq!(
            note(11),
            (
                "Copied 11 items".into(),
                "'a.txt' and 10 more to KINGSTON".into()
            )
        );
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
            Kind::Rights,
            Kind::Empty,
        ] {
            let cp = CopyProgress::new(kind, "Sub", "Sub", SKY);
            assert_eq!(ended(&cp, 0), None, "{kind:?}");
            assert!(ended(&cp, 1).is_some(), "{kind:?}");
        }
    }

    #[test]
    fn an_extraction_names_its_archives_or_the_one_its_items_came_from() {
        let cp = CopyProgress::new(Kind::Extract, "pack.zip", "Downloads", SKY);
        assert!(Kind::Extract.by_items());
        assert_eq!(cp.title(), "Extracting...");
        for (first, body) in [
            ("b.zip", "'b.zip' and 2 more to Downloads"),
            ("", "'pack.zip' to Downloads"),
        ] {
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
            (Lock::Add, "Adding a password...", "Password added"),
            (Lock::Remove, "Removing the password...", "Password removed"),
            (Lock::Change, "Changing the password...", "Password changed"),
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
        assert_eq!(
            ended(&cp, 1).map(|n| n.0).as_deref(),
            Some("Created 1 shortcut")
        );
        assert_eq!(ended(&cp, 0), None);
        assert!(!cp.flight().moving, "the files stay where they are");
        assert!(
            Kind::Shortcut.by_items(),
            "a shortcut is an item of no bytes"
        );
        cp.status.phase = Phase::Copying;
        cp.status.current = "a.txt".into();
        assert_eq!(cp.name_line(), "a.txt");
        cp.status.total_items = 21;
        assert_eq!(cp.lead(), "Creating shortcuts of 21 items from");
    }

    #[test]
    fn a_job_waiting_for_another_on_its_file_says_so() {
        let mut cp = CopyProgress::new(Kind::Password(Lock::Add), "Documents", "a.zip", SKY);
        cp.status.phase = Phase::Waiting;
        assert_eq!(
            cp.name_line(),
            "Waiting for another change to 'a.zip' to end..."
        );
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
        assert_eq!(
            cp.fraction(),
            0.86,
            "860 of 1000 bytes, the one item unfinished"
        );
        assert_eq!(cp.title(), "Compressing...");
        assert_eq!(
            ended(&cp, 1),
            Some((
                "Compressed 1 item".to_string(),
                "Into Reports.zip".to_string()
            ))
        );
        assert!(!cp.flight().moving, "the items stay where they are");
    }

    use crate::pins::fnv;

    #[test]
    fn the_time_left_reads_in_rounded_words() {
        let cases = [
            (3.0, "A few seconds remaining"),
            (5.0, "A few seconds remaining"),
            (5.5, "About 10 seconds remaining"),
            (21.0, "About 25 seconds remaining"),
            (55.0, "About 55 seconds remaining"),
            (55.5, "About 1 minute remaining"),
            (59.5, "About 1 minute remaining"),
            (65.0, "About 1 minute remaining"),
            (89.0, "About 1 minute remaining"),
            (90.0, "About 2 minutes remaining"),
            (130.0, "About 2 minutes remaining"),
            (3569.0, "About 59 minutes remaining"),
            (3570.0, "About 1 hour remaining"),
            (3599.0, "About 1 hour remaining"),
            (3600.0, "About 1 hour remaining"),
            (3629.0, "About 1 hour remaining"),
            (3630.0, "About 1 hour and 1 minute remaining"),
            (7199.0, "About 2 hours remaining"),
            (7500.0, "About 2 hours and 5 minutes remaining"),
        ];
        for (secs, want) in cases {
            assert_eq!(remaining_text(secs), want, "{secs} s");
        }
    }

    #[test]
    fn the_rate_waits_a_second_then_follows_the_bytes() {
        let mut cp = CopyProgress::new(Kind::Copy, "Downloads", "KINGSTON", SKY);
        cp.update(copying(0, 100_000_000), 0);
        cp.update(copying(4_000_000, 100_000_000), 500);
        assert_eq!(cp.remaining(), "Calculating...", "too soon to tell");
        cp.update(copying(8_000_000, 100_000_000), 1000);
        let rate = cp.rate().expect("a rate after a second");
        assert!((rate - 8.0e6).abs() < 1.0, "8 MB a second, not {rate}");
        assert_eq!(cp.remaining(), "About 15 seconds remaining");
    }

    /// A dialog that comes up on a job already copying counts what was copied before it showed:
    /// a second into the job it has a rate and a time.
    #[test]
    fn a_dialog_shown_mid_copy_measures_from_the_jobs_start() {
        let mut cp = CopyProgress::new(Kind::Copy, "Downloads", "KINGSTON", SKY);
        let resumed = Some(Mark::default());
        let at = |bytes| Status {
            resumed,
            ..copying(bytes, 100_000_000)
        };
        cp.update(at(4_000_000), 500);
        assert_eq!(cp.remaining(), "Calculating...", "too soon to tell");
        cp.update(at(8_000_000), 1000);
        let rate = cp.rate().expect("a rate a second into the job");
        assert!((rate - 8.0e6).abs() < 1.0, "8 MB a second, not {rate}");
        assert_eq!(cp.remaining(), "About 15 seconds remaining");
    }

    /// A dialog that comes up once a failure box was answered 20 s into the job measures from
    /// the answer, not across the wait.
    #[test]
    fn a_dialog_shown_after_a_held_job_measures_from_where_it_went_on() {
        let mut cp = CopyProgress::new(Kind::Copy, "Downloads", "KINGSTON", SKY);
        let resumed = Some(Mark {
            at_ms: 20_000,
            bytes: 1_000_000,
            items: 1,
        });
        let at = |bytes| Status {
            resumed,
            ..copying(bytes, 100_000_000)
        };
        cp.update(at(2_000_000), 20_100);
        cp.update(at(9_000_000), 21_000);
        let rate = cp.rate().expect("a rate a second after the answer");
        assert!((rate - 8.0e6).abs() < 1.0, "8 MB a second, not {rate}");
    }

    #[test]
    fn a_pause_holds_the_flight_wants_no_ticks_and_drops_no_rate() {
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        cp.update(copying(0, 100), 0);
        cp.update(copying(50, 100), 1000);
        let flown = cp.anim_ms;
        let paused = Status {
            paused: true,
            ..copying(50, 100)
        };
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

        let asking = Status {
            asking: true,
            ..copying(50, 100)
        };
        hold(&mut cp, &asking, 11 * FRAME_MS, 40 * FRAME_MS);
        assert_eq!(
            cp.flight().ms,
            10 * FRAME_MS,
            "the sheets stop where they are"
        );
        assert!(
            !cp.update(asking.clone(), 41 * FRAME_MS),
            "a held frame draws nothing new"
        );
        assert!(!cp.wants_ticks(), "nothing moves until the answer");

        cp.update(copying(50, 100), 60_000);
        assert_eq!(
            cp.flight().ms,
            10 * FRAME_MS,
            "the time on the question is no flight"
        );
        assert!(cp.wants_ticks());
        assert!(cp.update(copying(50, 100), 60_000 + FRAME_MS));
        assert_eq!(
            cp.flight().ms,
            11 * FRAME_MS,
            "the next frame after the held one"
        );
    }

    /// `cp` takes `status` every frame from `from` up to `to` ms.
    fn hold(cp: &mut CopyProgress, status: &Status, from: u64, to: u64) {
        for t in (from..=to).step_by(FRAME_MS as usize) {
            cp.update(status.clone(), t);
        }
    }

    #[test]
    fn a_wait_on_a_question_keeps_the_estimate_and_the_rate_picks_up_after() {
        const ALL: u64 = 100_000_000;
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        hold(&mut cp, &copying(0, ALL), 0, 0);
        hold(&mut cp, &copying(8_000_000, ALL), 1000, 1000);
        assert_eq!(cp.remaining(), "About 15 seconds remaining");
        let asking = Status {
            asking: true,
            ..copying(8_000_000, ALL)
        };
        hold(&mut cp, &asking, 1066, 61_000);
        assert_eq!(
            cp.remaining(),
            "About 15 seconds remaining",
            "a minute on the question is no copying at all"
        );
        let paused = Status {
            paused: true,
            ..asking.clone()
        };
        hold(&mut cp, &paused, 61_066, 62_000);
        assert_eq!(cp.remaining(), "Paused");
        hold(&mut cp, &asking, 62_066, 92_000);
        assert_eq!(cp.remaining(), "About 15 seconds remaining");

        hold(&mut cp, &copying(8_000_000, ALL), 92_066, 92_066);
        hold(&mut cp, &copying(12_000_000, ALL), 92_566, 92_566);
        let rate = cp.rate().expect("a rate");
        assert!((rate - 8.0e6).abs() < 1.0, "8 MB a second, not {rate}");
        assert_eq!(cp.remaining(), "About 15 seconds remaining");
    }

    #[test]
    fn a_pause_resumed_goes_on_from_the_rate_before_it() {
        const ALL: u64 = 100_000_000;
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        hold(&mut cp, &copying(0, ALL), 0, 0);
        hold(&mut cp, &copying(8_000_000, ALL), 1000, 1000);
        let paused = Status {
            paused: true,
            ..copying(8_000_000, ALL)
        };
        hold(&mut cp, &paused, 1066, 61_000);
        hold(&mut cp, &copying(8_000_000, ALL), 61_066, 61_066);
        hold(&mut cp, &copying(12_000_000, ALL), 61_566, 61_566);
        let rate = cp.rate().expect("a rate");
        assert!((rate - 8.0e6).abs() < 1.0, "8 MB a second, not {rate}");
        assert_eq!(cp.remaining(), "About 15 seconds remaining");
    }

    #[test]
    fn a_stalled_copy_gives_no_estimate_past_99_hours() {
        const ALL: u64 = 100_000_000_000;
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        hold(&mut cp, &copying(0, ALL), 0, 0);
        hold(&mut cp, &copying(1_000_000, ALL), 1000, 1000);
        assert_eq!(
            cp.remaining(),
            "About 27 hours and 47 minutes remaining",
            "1 MB a second"
        );
        hold(&mut cp, &copying(1_000_000, ALL), 1066, 4000);
        assert_eq!(
            cp.remaining(),
            "About 84 hours and 46 minutes remaining",
            "a stall stretches the estimate"
        );
        hold(&mut cp, &copying(1_000_000, ALL), 4066, 600_000);
        assert!(cp.rate().is_some_and(|r| r > 0.0 && r < 1e-100));
        assert_eq!(cp.remaining(), "Calculating...");
        cp.status = copying(ALL, ALL);
        assert_eq!(cp.remaining(), "A few seconds remaining");
    }

    #[test]
    fn finishing_fills_the_bar_and_names_the_drive() {
        let mut cp = CopyProgress::new(Kind::Move, "a", "KINGSTON", SKY);
        cp.update(
            Status {
                phase: Phase::Finishing,
                ..copying(90, 100)
            },
            0,
        );
        assert_eq!(cp.fraction(), 1.0);
        assert_eq!(cp.remaining(), "Finishing: writing to KINGSTON...");
        assert_eq!(cp.title(), "Moving...");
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
        cp.follow(&blue_theme(blue::Variant::Olive).paint());
        assert_eq!(
            cp.toggle_details(),
            Outcome::None,
            "no details without the graph"
        );
    }

    #[test]
    fn the_lines_read_out_folder_names_with_their_ampersands() {
        let theme = theme_for(Interface::Classic);
        let text = TextRenderer::load(&theme.fonts);
        let mut cp = CopyProgress::new(Kind::Copy, "Tom & Jerry", "KINGSTON", SKY);
        cp.update(copying(10, 100), 0);
        let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 400, 200)));
        cp.access(&mut tree, &text, &theme.paint(), theme.fonts.size_px);
        let said = tree
            .nodes()
            .find(|(_, n)| n.value() == Some("From Tom & Jerry to KINGSTON"));
        assert!(said.is_some(), "the & is read out");
    }

    #[test]
    fn escape_and_cancel_cancel() {
        let mut cp = CopyProgress::new(Kind::Copy, "a", "b", SKY);
        assert_eq!(cp.event(form::Event::Cancel), Outcome::Cancel);
        assert_eq!(cp.event(form::Event::Pressed(CANCEL)), Outcome::Cancel);
        assert_eq!(
            cp.form.default_button().map(|i| cp.form.items[i].id),
            Some(CANCEL)
        );
    }

    /// The flight in each look and Blue scheme, each stage, at 1 and 2.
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
        for (name, theme) in &themes {
            for (stage_name, stage, fraction) in stages {
                for (op, moving, from, to) in ops {
                    for s in [1, 2] {
                        let mut c = Canvas::with_scale(340, STRIP_H as u32, s);
                        let f = Flight {
                            ms: 420,
                            fraction,
                            moving,
                            stage,
                            from,
                            to,
                        };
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
    fn every_look_draws_the_dialog_inside_its_face() {
        let text = TextRenderer::load(&FontConfig::default());
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let p = theme.paint();
            let mut cp = CopyProgress::new(Kind::Copy, "Downloads", "KINGSTON", SKY);
            cp.follow(&p);
            cp.update(copying(0, 1 << 30), 0);
            cp.update(copying(1 << 28, 1 << 30), 2000);
            let (w, h) = cp.client();
            let mut c = Canvas::new(w as u32, h as u32);
            cp.draw(&mut c, &text, &p, theme.fonts.size_px);
            let face = if i == Interface::Glass {
                graph_look(&p).unwrap().band
            } else {
                theme.colors.button_face
            };
            assert_eq!(
                c.get(1, h - 2),
                face.argb(),
                "{i:?}: the bottom is the face"
            );
            let bar_or_graph = (20..w - 20)
                .filter(|&x| c.get(x, 110) != c.get(x, 2))
                .count();
            assert!(
                bar_or_graph > 40,
                "{i:?}: something is drawn across the middle"
            );
        }
    }

    /// Writes target/copyprogress-*.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_copyprogress() {
        let text = TextRenderer::load(&FontConfig::default());
        for (name, theme) in [
            (
                "classic",
                Theme {
                    access_keys: true,
                    ..Theme::default()
                },
            ),
            (
                "blue",
                Theme {
                    access_keys: true,
                    ..theme_for(Interface::Blue)
                },
            ),
            (
                "glass",
                Theme {
                    access_keys: true,
                    ..theme_for(Interface::Glass)
                },
            ),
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
