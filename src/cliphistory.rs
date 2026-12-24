//! The clipboard history: every new selection is recorded in memory, newest first, for the Super+V popup (`clipview`).
//! A selection is read over a pipe one MIME type at a time; a `secret` password-manager hint ends the read with nothing kept.
//! A newer selection abandons the read in flight. Nothing is recorded while locked or with `[clipboard] history = false`.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use reprisekit::tr;

use reprisekit::raster::Canvas;
use smithay::reexports::calloop::{
    Interest, Mode, PostAction, RegistrationToken,
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use smithay::wayland::selection::data_device::data_device_selection_alive;

use crate::clipboard::{Offer, TEXT_MIMES};
use crate::compositor::State;
use reprisefs::dropdata::{Mark, is_mark};
use reprisefs::names::shown_line;

pub const MAX_ENTRIES: usize = 25;
pub const MAX_BYTES: usize = 10 << 20;
const EXTRA_MAX: usize = 64 << 10;
const MAX_EXTRAS: usize = 8;
const STEP_TIMEOUT: Duration = Duration::from_secs(2);
/// A password manager's mark on a selection; the value `secret` keeps it
/// out of the history.
const HINT: &str = "x-kde-passwordManagerHint";
const PNG: &str = "image/png";
const THUMB_MAX_SIDE: u32 = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Text(String),
    Image {
        width: u32,
        height: u32,
    },
    /// Copied files, at least one.
    Files(Vec<PathBuf>),
}

impl Kind {
    /// What the popup's filter searches beside the row's text, which can cut the names.
    pub fn searched(&self) -> Vec<String> {
        match self {
            Kind::Files(paths) => paths.iter().take(SEARCHED).map(|p| shown_name(p)).collect(),
            Kind::Text(_) | Kind::Image { .. } => Vec::new(),
        }
    }

    /// The row's text, its files' names kept to what `fits`; `twin` when another entry has files
    /// of the same names.
    fn label(&self, twin: bool, fits: impl Fn(&str) -> bool) -> String {
        match self {
            Kind::Files(paths) => files_label(paths, twin, fits),
            Kind::Text(preview) => preview.clone(),
            Kind::Image { width, height } => tr!(
                "dlg-clip-image",
                width = width.to_string(),
                height = height.to_string()
            ),
        }
    }
}

pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    primary: Arc<[u8]>,
    pub offers: Vec<Offer>,
    pub thumb: Option<Canvas>,
    /// Who set the selection: a sandboxed program's mark holds its file list to the sandbox rule
    /// when the entry is offered again.
    pub mark: Mark,
}

impl Entry {
    /// A picture with no thumbnail, or one smaller than it fits in a `size` box.
    fn thumb_short_of(&self, size: (u32, u32)) -> bool {
        let Kind::Image { width, height } = self.kind else {
            return false;
        };
        let (w, h) = fit(width, height, size);
        self.thumb
            .as_ref()
            .is_none_or(|t| t.width < w || t.height < h)
    }

    fn size(&self) -> usize {
        let mut seen: Vec<*const u8> = Vec::new();
        let mut n = 0;
        for (_, b) in &self.offers {
            if !seen.contains(&b.as_ptr()) {
                seen.push(b.as_ptr());
                n += b.len();
            }
        }
        n
    }
}

#[derive(Default)]
pub struct History {
    entries: VecDeque<Entry>,
    next_id: u64,
}

impl History {
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    /// The entries newest first, each with its row's text, which `fits` tells of the names of
    /// copied files.
    pub fn labelled(&self, fits: impl Fn(&str) -> bool) -> Vec<(&Entry, String)> {
        let names = |e: &Entry| match &e.kind {
            Kind::Files(paths) => Some(
                paths
                    .iter()
                    .map(|p| p.file_name().map(OsString::from))
                    .collect(),
            ),
            _ => None,
        };
        let all: Vec<Option<Vec<Option<OsString>>>> = self.entries.iter().map(names).collect();
        (self.entries.iter().zip(&all))
            .map(|(e, own)| {
                let twin = own.is_some() && all.iter().filter(|o| *o == own).count() > 1;
                (e, e.kind.label(twin, &fits))
            })
            .collect()
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn push(
        &mut self,
        kind: Kind,
        primary: Arc<[u8]>,
        offers: Vec<Offer>,
        mark: Mark,
    ) -> Option<u64> {
        let is_image = matches!(kind, Kind::Image { .. });
        let old = self.entries.iter().position(|e| {
            matches!(e.kind, Kind::Image { .. }) == is_image && e.primary[..] == primary[..]
        });
        let (id, thumb) = match old.and_then(|i| self.entries.remove(i)) {
            Some(e) => (e.id, e.thumb),
            None => {
                self.next_id += 1;
                (self.next_id, None)
            }
        };
        let entry = Entry {
            id,
            kind,
            primary,
            offers,
            thumb,
            mark,
        };
        if entry.size() > MAX_BYTES {
            return None;
        }
        self.entries.push_front(entry);
        self.entries.truncate(MAX_ENTRIES);
        while self.entries.iter().map(Entry::size).sum::<usize>() > MAX_BYTES {
            self.entries.pop_back();
        }
        Some(id)
    }
}

pub fn preview(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    Some(words.join(" ").chars().take(120).collect())
}

pub fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[..8] != SIG || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let be = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    let (w, h) = (be(16), be(20));
    (w > 0 && h > 0).then_some((w, h))
}

/// The most names a row of copied files lists.
const NAMES: usize = 3;
/// The most names of copied files the filter searches.
const SEARCHED: usize = 32;
/// The most characters of a name a row takes; a program can offer one of any length.
const NAME_MAX: usize = 255;

fn shown_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    shown_line(&name.to_string_lossy(), NAME_MAX)
}

fn files_label(paths: &[PathBuf], twin: bool, fits: impl Fn(&str) -> bool) -> String {
    let names: Vec<String> = paths.iter().take(NAMES).map(|p| shown_name(p)).collect();
    let folder = match twin {
        true => shown_line(&reprisefs::launcher::folder_name(&paths[0]), NAME_MAX),
        false => String::new(),
    };
    let label = |names: &str, listed: usize, folder: &str| {
        tr!(
            "dlg-clip-files",
            names = names,
            more = paths.len() - listed,
            twin = if twin { "yes" } else { "no" },
            folder = folder
        )
    };
    for listed in (1..=names.len()).rev() {
        let whole = label(&names[..listed].join(", "), listed, &folder);
        if fits(&whole) {
            return whole;
        }
    }
    // One name, its middle and the folder's cut to the most characters the row holds.
    let cut = |n: usize| label(&cut_middle(&names[0], n), 1, &cut_middle(&folder, n));
    let (mut kept, mut over) = (1, names[0].chars().count().max(folder.chars().count()));
    while kept + 1 < over {
        let n = kept.midpoint(over);
        if fits(&cut(n)) {
            kept = n;
        } else {
            over = n;
        }
    }
    cut(kept)
}

/// `name` in at most `most` characters, an ellipsis in its middle.
fn cut_middle(name: &str, most: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= most {
        return name.to_string();
    }
    let kept = most.saturating_sub(1);
    let (head, tail) = (kept.div_ceil(2), kept / 2);
    let ends = [&chars[..head], &['\u{2026}'], &chars[chars.len() - tail..]];
    ends.concat().into_iter().collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Hint,
    Text(String),
    Png,
    Extra(String),
}

impl Step {
    fn mime(&self) -> &str {
        match self {
            Step::Hint => HINT,
            Step::Text(m) | Step::Extra(m) => m,
            Step::Png => PNG,
        }
    }

    fn limit(&self) -> usize {
        match self {
            Step::Hint => 64,
            Step::Text(_) | Step::Png => MAX_BYTES,
            Step::Extra(_) => EXTRA_MAX,
        }
    }
}

pub fn plan(offered: &[String]) -> Vec<Step> {
    let has = |m: &str| offered.iter().any(|o| o == m);
    let text = TEXT_MIMES.iter().find(|m| has(m));
    if text.is_none() && !has(PNG) {
        return Vec::new();
    }
    let mut steps = Vec::new();
    if has(HINT) {
        steps.push(Step::Hint);
    }
    if let Some(m) = text {
        steps.push(Step::Text(m.to_string()));
    }
    if has(PNG) {
        steps.push(Step::Png);
    }
    let mut extras: Vec<&String> = Vec::new();
    for o in offered {
        let skip = !o.contains('/')
            || o.starts_with("text/plain")
            || o == PNG
            || o == HINT
            || is_mark(o)
            || extras.contains(&o);
        if !skip && extras.len() < MAX_EXTRAS {
            extras.push(o);
        }
    }
    steps.extend(extras.into_iter().map(|o| Step::Extra(o.clone())));
    steps
}

#[derive(Default)]
struct Got {
    text: Option<Arc<[u8]>>,
    png: Option<Arc<[u8]>>,
    extras: Vec<Offer>,
}

impl Got {
    fn from_offers(offers: &[Offer]) -> Got {
        let mut got = Got::default();
        for (mime, bytes) in offers {
            if TEXT_MIMES.contains(&mime.as_str()) {
                got.text.get_or_insert(bytes.clone());
            } else if mime == PNG {
                got.png = Some(bytes.clone());
            } else if mime != HINT && !is_mark(mime) {
                got.extras.push((mime.clone(), bytes.clone()));
            }
        }
        got
    }

    /// The files among the extras, none for a list past [`EXTRA_MAX`].
    fn files(&self) -> Vec<PathBuf> {
        use reprisefs::fileclip;
        let mimes: Vec<&str> = self.extras.iter().map(|(m, _)| m.as_str()).collect();
        (fileclip::source(&mimes))
            .and_then(|s| self.extras.iter().find(|(m, _)| m == s.files))
            .map_or_else(Vec::new, |(m, b)| fileclip::decode(m, b).paths)
    }

    fn into_entry(self) -> Option<(Kind, Arc<[u8]>, Vec<Offer>)> {
        let files = self.files();
        let text = self.text.and_then(|t| {
            let preview = preview(&String::from_utf8_lossy(&t))?;
            Some((t, preview))
        });
        let png = self.png.and_then(|p| Some((png_size(&p)?, p)));
        let mut offers = Vec::new();
        let (kind, primary) = match (text, png.as_ref()) {
            (Some((t, preview)), _) => {
                offers.extend(crate::clipboard::text_offers(&t));
                match files.is_empty() {
                    true => (Kind::Text(preview), t),
                    false => (Kind::Files(files), t),
                }
            }
            (None, Some(((width, height), p))) => (
                Kind::Image {
                    width: *width,
                    height: *height,
                },
                p.clone(),
            ),
            (None, None) => return None,
        };
        if let Some((_, p)) = png {
            offers.push((PNG.to_string(), p));
        }
        offers.extend(self.extras);
        Some((kind, primary, offers))
    }
}

#[derive(Default)]
pub struct Recorder {
    pub history: History,
    /// The entry the seat's clipboard was recorded as, which outlives its owner.
    live: Option<u64>,
    capture: Option<Capture>,
    /// Bumped by every capture, so a watch or timer of an abandoned one
    /// that still fires finds nothing to act on.
    generation: u64,
    /// A thumbnail decode is running; one runs at a time.
    thumbing: bool,
    /// Picture entries waiting for their thumbnail, newest last. Each is in the history when
    /// queued, so the list holds at most [`MAX_ENTRIES`].
    thumbs_waiting: Vec<u64>,
    #[cfg(test)]
    thumbs_in_flight: usize,
    #[cfg(test)]
    thumbs_in_flight_peak: usize,
}

#[cfg(test)]
impl Recorder {
    /// The type being read of a new selection.
    pub fn reading(&self) -> Option<&str> {
        Some(self.capture.as_ref()?.step.as_ref()?.mime())
    }
}

/// A selection being read, one type at a time. The selection stays the
/// seat's while it lives: any change abandons it first.
struct Capture {
    generation: u64,
    /// The selection's mark when the read began: the entry keeps it whatever holds the seat by its end.
    mark: Mark,
    steps: VecDeque<Step>,
    step: Option<Step>,
    watch: Option<RegistrationToken>,
    timer: Option<RegistrationToken>,
    buf: Vec<u8>,
    got: Got,
}

enum Read {
    More,
    Done,
    TooLarge,
}

impl State {
    pub fn record_selection(&mut self) {
        self.abandon_history_read();
        self.panels.history.live = None;
        if !self.config.clipboard.history {
            self.panels.history.history.clear();
            return;
        }
        if self.desktop_locked() {
            return;
        }
        if let Some(offers) = self.own_offers() {
            self.record(Got::from_offers(&offers), self.clip.mark.clone());
            return;
        }
        let steps = plan(self.clip_offered());
        if steps.is_empty() {
            if !self.clip_offered().is_empty() {
                log::debug!(
                    "clipboard history: nothing to show in {:?}",
                    self.clip_offered()
                );
            }
            return;
        }
        let r = &mut self.panels.history;
        r.generation += 1;
        r.capture = Some(Capture {
            generation: r.generation,
            mark: self.clip.mark.clone(),
            steps: steps.into(),
            step: None,
            watch: None,
            timer: None,
            buf: Vec::new(),
            got: Got::default(),
        });
        self.next_history_step();
    }

    /// Put entry `id` back on the clipboard, held by Reprise and marked as its program's was.
    /// False when the entry is gone.
    pub(crate) fn clip_offer_entry(&mut self, id: u64) -> bool {
        let Some((mut offers, mark)) = (self.panels.history.history)
            .get(id)
            .map(|e| (e.offers.clone(), e.mark.clone()))
        else {
            return false;
        };
        offers.extend((mark.types().into_iter()).map(|m| (m, Arc::from(&[][..]))));
        self.clip_offer_each(offers, mark);
        true
    }

    /// The history entry the clipboard was recorded as.
    pub(crate) fn clip_live_entry(&self) -> Option<u64> {
        self.panels.history.live
    }

    /// The client holding the clipboard destroyed its source without a new selection, which
    /// Smithay tells no handler: the copy recorded of it stays on the clipboard.
    pub(crate) fn clip_keep_orphaned(&mut self) {
        if self.clip.offered.is_empty() || data_device_selection_alive(&self.seat) {
            return;
        }
        self.clip.offered.clear();
        if let Some(id) = self.panels.history.live {
            self.clip_offer_entry(id);
        }
    }

    pub fn clear_history(&mut self) {
        self.abandon_history_read();
        self.panels.history.history.clear();
    }

    /// The selection changed: its read in flight stops before the loop turns again, so no step reads the new one.
    pub(crate) fn abandon_history_read(&mut self) {
        let Some(c) = self.panels.history.capture.take() else {
            return;
        };
        for t in [c.watch, c.timer].into_iter().flatten() {
            self.handle.remove(t);
        }
    }

    fn next_history_step(&mut self) {
        let Some(c) = self.panels.history.capture.as_mut() else {
            return;
        };
        if let Some(t) = c.timer.take() {
            self.handle.remove(t);
        }
        // The watch of the step before removed itself.
        c.buf = Vec::new();
        let Some(step) = c.steps.pop_front() else {
            let (got, mark) = (std::mem::take(&mut c.got), c.mark.clone());
            self.panels.history.capture = None;
            self.record(got, mark);
            return;
        };
        let generation = c.generation;
        let (read, write) = match std::io::pipe() {
            Ok(p) => p,
            Err(e) => {
                log::warn!("clipboard history: pipe: {e}");
                self.abandon_history_read();
                return;
            }
        };
        if let Err(e) = self.request_clipboard(step.mime(), write.into()) {
            log::debug!("clipboard history: {e}");
            self.abandon_history_read();
            return;
        }
        let watch = self.handle.insert_source(
            Generic::new(read, Interest::READ, Mode::Level),
            move |_, pipe, state| Ok(state.history_readable(generation, &**pipe)),
        );
        let timer =
            self.handle
                .insert_source(Timer::from_duration(STEP_TIMEOUT), move |_, _, state| {
                    state.history_timed_out(generation);
                    TimeoutAction::Drop
                });
        let Some(c) = self.panels.history.capture.as_mut() else {
            return;
        };
        c.step = Some(step);
        match (watch, timer) {
            (Ok(w), Ok(t)) => {
                c.watch = Some(w);
                c.timer = Some(t);
            }
            (w, t) => {
                log::warn!("clipboard history: cannot watch the pipe");
                for t in [w.ok(), t.ok()].into_iter().flatten() {
                    self.handle.remove(t);
                }
                self.abandon_history_read();
            }
        }
    }

    fn history_timed_out(&mut self, generation: u64) {
        let Some(c) = self.panels.history.capture.as_mut() else {
            return;
        };
        if c.generation != generation {
            return;
        }
        log::debug!("clipboard history: the selection owner did not answer in time");
        // The timer drops itself.
        c.timer = None;
        self.abandon_history_read();
    }

    fn history_readable(&mut self, generation: u64, pipe: impl std::io::Read) -> PostAction {
        let Some(c) = self
            .panels
            .history
            .capture
            .as_mut()
            .filter(|c| c.generation == generation)
        else {
            return PostAction::Remove;
        };
        let Some(step) = c.step.clone() else {
            return PostAction::Remove;
        };
        match read_some(pipe, &mut c.buf, step.limit()) {
            Read::More => return PostAction::Continue,
            Read::TooLarge if matches!(step, Step::Extra(_)) => {
                c.watch = None;
                self.next_history_step();
                return PostAction::Remove;
            }
            Read::TooLarge => {
                log::debug!("clipboard history: the selection is too large to keep");
                c.watch = None;
                self.abandon_history_read();
                return PostAction::Remove;
            }
            Read::Done => {}
        }
        // This watch goes with the return; the next step makes its own.
        c.watch = None;
        let bytes = std::mem::take(&mut c.buf);
        match step {
            Step::Hint => {
                if bytes.trim_ascii() == b"secret" {
                    log::debug!("clipboard history: a secret selection; not kept");
                    self.abandon_history_read();
                    return PostAction::Remove;
                }
            }
            Step::Text(_) => c.got.text = Some(bytes.into()),
            Step::Png => c.got.png = Some(bytes.into()),
            Step::Extra(mime) => c.got.extras.push((mime, bytes.into())),
        }
        self.next_history_step();
        PostAction::Remove
    }

    fn record(&mut self, got: Got, mark: Mark) {
        let Some((kind, primary, offers)) = got.into_entry() else {
            return;
        };
        let r = &mut self.panels.history;
        let Some(id) = r.history.push(kind, primary, offers, mark) else {
            return;
        };
        r.live = Some(id);
        let history = &r.history;
        r.thumbs_waiting
            .retain(|&w| w != id && history.get(w).is_some());
        r.thumbs_waiting.push(id);
        self.next_thumb();
    }

    /// Starts the decode of the newest waiting picture's thumbnail unless one is running. A
    /// decode takes a while for a large picture, so it runs off the loop.
    fn next_thumb(&mut self) {
        let size = self.thumb_size();
        let r = &mut self.panels.history;
        if r.thumbing {
            return;
        }
        let (id, png) = loop {
            let Some(id) = r.thumbs_waiting.pop() else {
                return;
            };
            let png = (r.history.get(id))
                .filter(|e| e.thumb_short_of(size))
                .and_then(|e| e.offers.iter().find(|(m, _)| m == PNG))
                .map(|(_, b)| b.clone());
            if let Some(png) = png {
                break (id, png);
            }
        };
        r.thumbing = true;
        let started = self.spawn_job(move || {
            // Caught here, so a panic still lands and the next decode starts.
            let thumb = crate::crash::guarded(|| thumbnail(&png, size))
                .ok()
                .flatten();
            Box::new(move |state: &mut State| state.thumb_landed(id, thumb))
        });
        let r = &mut self.panels.history;
        if !started {
            r.thumbing = false;
        }
        #[cfg(test)]
        if started {
            r.thumbs_in_flight += 1;
            r.thumbs_in_flight_peak = r.thumbs_in_flight_peak.max(r.thumbs_in_flight);
        }
    }

    /// Queues a fresh decode of each picture whose thumbnail is smaller than the outputs now
    /// draw it, as after a scale went up; the popup shows the old one until it lands.
    pub fn refresh_thumbs(&mut self) {
        let size = self.thumb_size();
        let r = &mut self.panels.history;
        let short: Vec<u64> = (r.history.entries())
            .filter(|e| e.thumb.is_some() && e.thumb_short_of(size))
            .map(|e| e.id)
            .collect();
        for id in short {
            if !r.thumbs_waiting.contains(&id) {
                r.thumbs_waiting.insert(0, id);
            }
        }
        self.next_thumb();
    }

    /// The box a picture's thumbnail is decoded to: an image row's picture at the largest
    /// output scale, so no row draws it grown.
    fn thumb_size(&self) -> (u32, u32) {
        let scale = (self.scene.outputs().iter())
            .map(|o| self.draw_scale_at(Some(o)))
            .max()
            .unwrap_or(1);
        let (w, h) = reprisekit::controls::cliphistory::picture_px(&self.config.theme.controls());
        ((w * scale) as u32, (h * scale) as u32)
    }

    fn thumb_landed(&mut self, id: u64, thumb: Option<Canvas>) {
        self.panels.history.thumbing = false;
        #[cfg(test)]
        {
            self.panels.history.thumbs_in_flight -= 1;
        }
        if let Some(thumb) = thumb
            && let Some(e) = self.panels.history.history.get_mut(id)
        {
            e.thumb = Some(thumb.clone());
            self.clip_thumb_ready(id, &thumb);
        }
        self.next_thumb();
    }
}

fn read_some(mut pipe: impl std::io::Read, buf: &mut Vec<u8>, limit: usize) -> Read {
    let mut chunk = [0u8; 16 * 1024];
    match pipe.read(&mut chunk) {
        Ok(0) => Read::Done,
        Ok(n) if buf.len() + n > limit => Read::TooLarge,
        Ok(n) => {
            buf.extend_from_slice(&chunk[..n]);
            Read::More
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
            ) =>
        {
            Read::More
        }
        Err(e) => {
            log::debug!("clipboard history: read: {e}");
            Read::Done
        }
    }
}

fn thumbnail(png: &[u8], size: (u32, u32)) -> Option<Canvas> {
    reprisekit::icontheme::png_to_canvas_resampled(png, THUMB_MAX_SIDE, |w, h| fit(w, h, size))
        .map_err(|e| log::debug!("clipboard history: no thumbnail: {e}"))
        .ok()
}

/// `w` x `h` shrunk to fit a `bw` x `bh` box, aspect kept; never grown.
pub fn fit(w: u32, h: u32, (bw, bh): (u32, u32)) -> (u32, u32) {
    if w <= bw && h <= bh {
        return (w.max(1), h.max(1));
    }
    let (w, h, bw, bh) = (u64::from(w), u64::from(h), u64::from(bw), u64::from(bh));
    let (fw, fh) = match w * bh >= h * bw {
        true => (bw, h * bw / w),
        false => (w * bh / h, bh),
    };
    (fw.max(1) as u32, fh.max(1) as u32)
}

#[cfg(test)]
#[path = "../crates/reprisekit/src/icontheme/interlaced_png.rs"]
mod interlaced_png;

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> (Kind, Arc<[u8]>, Vec<Offer>) {
        let b: Arc<[u8]> = Arc::from(s.as_bytes());
        (
            Kind::Text(s.into()),
            b.clone(),
            crate::clipboard::text_offers(&b),
        )
    }

    fn push_text(h: &mut History, s: &str) -> Option<u64> {
        let (k, p, o) = text(s);
        h.push(k, p, o, Mark::Host)
    }

    fn labels(h: &History) -> Vec<String> {
        h.labelled(|_| true).into_iter().map(|(_, l)| l).collect()
    }

    fn png_offer(p: Arc<[u8]>) -> Vec<Offer> {
        vec![(PNG.to_string(), p)]
    }

    #[test]
    fn newest_first_and_a_repeat_moves_up_with_its_id() {
        let mut h = History::default();
        let a = push_text(&mut h, "a").unwrap();
        let b = push_text(&mut h, "b").unwrap();
        assert_ne!(a, b);
        assert_eq!(labels(&h), ["b", "a"]);
        assert_eq!(push_text(&mut h, "a"), Some(a));
        assert_eq!(labels(&h), ["a", "b"]);
    }

    #[test]
    fn keeps_twenty_five_entries() {
        let mut h = History::default();
        for i in 0..30 {
            push_text(&mut h, &i.to_string());
        }
        let l = labels(&h);
        assert_eq!(l.len(), MAX_ENTRIES);
        assert_eq!(l[0], "29");
        assert_eq!(l[24], "5");
    }

    #[test]
    fn drops_the_oldest_past_ten_megabytes_and_refuses_one_larger() {
        let mut h = History::default();
        let big = |fill: u8| -> (Kind, Arc<[u8]>, Vec<Offer>) {
            let p: Arc<[u8]> = vec![fill; 4 << 20].into();
            (
                Kind::Image {
                    width: 1,
                    height: fill as u32,
                },
                p.clone(),
                png_offer(p),
            )
        };
        for fill in 1..=3 {
            let (k, p, o) = big(fill);
            h.push(k, p, o, Mark::Host).unwrap();
        }
        assert_eq!(labels(&h), ["Image, 1x3", "Image, 1x2"]);
        let p: Arc<[u8]> = vec![0u8; MAX_BYTES + 1].into();
        let refused = h.push(
            Kind::Image {
                width: 9,
                height: 9,
            },
            p.clone(),
            png_offer(p),
            Mark::Host,
        );
        assert_eq!(refused, None);
        assert_eq!(labels(&h).len(), 2);
    }

    #[test]
    fn shared_text_buffers_count_once() {
        let mut h = History::default();
        let id = push_text(&mut h, "hello").unwrap();
        let e = h.get(id).unwrap();
        assert_eq!(e.offers.len(), TEXT_MIMES.len());
        assert_eq!(e.size(), 5);
    }

    #[test]
    fn remove_and_clear() {
        let mut h = History::default();
        let a = push_text(&mut h, "a").unwrap();
        push_text(&mut h, "b");
        h.remove(a);
        assert_eq!(labels(&h), ["b"]);
        h.clear();
        assert!(labels(&h).is_empty());
    }

    #[test]
    fn preview_is_one_line_and_blank_text_has_none() {
        assert_eq!(
            preview("  one\n\ttwo  three \n").as_deref(),
            Some("one two three")
        );
        assert_eq!(preview(" \n\t "), None);
        assert_eq!(preview(&"x".repeat(500)).unwrap().chars().count(), 120);
    }

    #[test]
    fn png_size_reads_the_header() {
        let mut c = Canvas::new(7, 3);
        c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(1, 2, 3));
        let png = reprisekit::raster::to_png(&c);
        assert_eq!(png_size(&png), Some((7, 3)));
        assert_eq!(png_size(b"hello, this is not a png at all"), None);
        let thumb = thumbnail(&png, (32, 32)).unwrap();
        assert_eq!((thumb.width, thumb.height), (7, 3));
    }

    #[test]
    fn an_interlaced_2000_px_png_copied_gets_a_thumbnail() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let (w, h_px) = (2000, 1500);
        let grey: Vec<u8> = (0..w * h_px).map(|i| (i % w * 255 / w) as u8).collect();
        let png = super::interlaced_png::interlaced_png(w, h_px, 1, &grey);
        let got = Got {
            png: Some(png.into()),
            ..Got::default()
        };
        h.state.record(got, Mark::Host);
        let newest = h.state.panels.history.live.unwrap();
        h.until("the picture has its thumbnail", |s| {
            (s.panels.history.history.get(newest)).is_some_and(|e| e.thumb.is_some())
        });
        let e = h.state.panels.history.history.get(newest).unwrap();
        let thumb = e.thumb.as_ref().unwrap();
        let (_, bh) = h.state.thumb_size();
        assert_eq!(
            (thumb.width, thumb.height),
            (bh * 4 / 3, bh),
            "decoded as tall as an image row's picture"
        );
    }

    #[test]
    fn opening_the_popup_decodes_again_a_thumbnail_smaller_than_it_draws() {
        let mut h = crate::harness::Harness::new();
        h.state.config.clipboard.history = true;
        crate::fsjobs::setup(&mut h.state);
        let mut c = Canvas::new(400, 300);
        c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(1, 2, 3));
        let png: Arc<[u8]> = reprisekit::raster::to_png(&c).into();
        let kind = Kind::Image {
            width: 400,
            height: 300,
        };
        let offers = vec![(PNG.to_string(), png.clone())];
        let history = &mut h.state.panels.history.history;
        let id = history.push(kind, png, offers, Mark::Host).unwrap();
        history.get_mut(id).unwrap().thumb = Some(Canvas::new(32, 24));
        h.state
            .open_clipview(Some(reprisekit::raster::Rect::new(500, 400, 1, 1)));
        let want = fit(400, 300, h.state.thumb_size());
        h.until("the picture is decoded at the size it draws", |s| {
            let e = s.panels.history.history.get(id).unwrap();
            e.thumb
                .as_ref()
                .is_some_and(|t| (t.width, t.height) == want)
        });
    }

    fn copied(uris: &str) -> Kind {
        let offers = [
            ("text/uri-list".to_string(), Arc::from(uris.as_bytes())),
            ("text/plain".to_string(), Arc::from(&b"/paths"[..])),
        ];
        Got::from_offers(&offers).into_entry().expect("an entry").0
    }

    #[test]
    fn copied_files_show_their_names_and_a_count_and_the_folder_only_beside_a_twin() {
        let mut h = History::default();
        let mut copy = |uris: &str| {
            h.push(
                copied(uris),
                Arc::from(uris.as_bytes()),
                Vec::new(),
                Mark::Host,
            );
        };
        copy("file:///home/u/Photos/one.jpg\r\n");
        copy("file:///home/u/b%20c.txt\r\nfile:///home/u/d\r\n");
        copy("file:///d/1\r\nfile:///d/2\r\nfile:///d/3\r\nfile:///d/4\r\nfile:///d/5\r\n");
        copy("file:///home/u/Backup/one.jpg\r\n");
        copy("https://example.org/\r\n");
        assert_eq!(
            labels(&h),
            [
                "/paths",
                "one.jpg in Backup",
                "1, 2, 3 and 2 more",
                "b c.txt, d",
                "one.jpg in Photos"
            ]
        );
    }

    #[test]
    fn a_row_of_files_never_passes_its_room_and_keeps_the_count() {
        let kind =
            copied("file:///d/a%20very%20long%20name%20of%20a%20report.pdf\r\nfile:///d/x\r\n");
        let within = |n: usize| kind.label(false, |l| l.chars().count() <= n);
        assert_eq!(within(60), "a very long name of a report.pdf, x");
        assert_eq!(within(35), "a very long name of a report.pdf, x");
        assert_eq!(within(34), "a very long\u{2026} report.pdf and 1 more");
        assert_eq!(within(20), "a ve\u{2026}.pdf and 1 more");
        let twin = kind.label(true, |l| l.chars().count() <= 30);
        assert!(twin.ends_with("pdf and 1 more in d"), "{twin}");
        assert_eq!(
            within(5),
            "\u{2026} and 1 more",
            "the shortest where none fits"
        );
    }

    #[test]
    fn a_name_of_any_length_is_cut_with_a_few_measurements() {
        let long = "x".repeat(32_000);
        let measured = std::cell::Cell::new(0);
        for uris in [
            format!("file:///{long}{long}\r\n"),
            format!("file:///{long}/{long}\r\n"),
        ] {
            let kind = copied(&uris);
            for room in [0, 40, 200, 1000] {
                measured.set(0);
                let label = kind.label(true, |l| {
                    measured.set(measured.get() + 1);
                    l.chars().count() <= room
                });
                assert!(measured.get() <= 9, "{} for {room}", measured.get());
                assert!(label.chars().count() <= room.max(6), "{label}");
            }
            assert_eq!(kind.searched(), ["x".repeat(NAME_MAX)]);
        }
    }

    #[test]
    fn a_folder_shows_without_characters_that_reorder_or_break_the_row() {
        let kind = copied("file:///home/u/a%E2%80%AEb%0Ac/one.jpg\r\n");
        assert_eq!(kind.label(true, |_| true), "one.jpg in abc");
    }

    #[test]
    fn the_filter_gets_the_whole_names_of_a_cut_row() {
        let kind = copied(
            "file:///d/a%20very%20long%20name%20of%20a%20report.pdf\r\nfile:///d/notes.txt\r\n",
        );
        assert_eq!(
            kind.label(false, |l| l.chars().count() <= 20),
            "a ve\u{2026}.pdf and 1 more"
        );
        assert_eq!(
            kind.searched(),
            ["a very long name of a report.pdf", "notes.txt"]
        );
        assert!(Kind::Text("a".into()).searched().is_empty());
    }

    #[test]
    fn fit_keeps_the_aspect_and_never_grows() {
        assert_eq!(fit(1920, 1080, (32, 32)), (32, 18));
        assert_eq!(fit(100, 400, (32, 32)), (8, 32));
        assert_eq!(fit(10, 5, (32, 32)), (10, 5));
        assert_eq!(fit(4000, 1, (32, 32)), (32, 1));
        assert_eq!(
            fit(1920, 1080, (83, 47)),
            (83, 46),
            "a wide picture fills the width"
        );
        assert_eq!(fit(1024, 768, (83, 47)), (62, 47), "a 4:3 one the height");
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_plan_reads_the_hint_first_then_text_png_and_small_extras() {
        let offered = strs(&[
            "text/html",
            "UTF8_STRING",
            "text/plain",
            "image/png",
            "x-kde-passwordManagerHint",
            "TARGETS",
            "text/plain;charset=utf-8",
            "text/html",
        ]);
        assert_eq!(
            plan(&offered),
            vec![
                Step::Hint,
                Step::Text("text/plain;charset=utf-8".into()),
                Step::Png,
                Step::Extra("text/html".into()),
            ]
        );
    }

    #[test]
    fn nothing_is_read_from_a_selection_with_no_text_or_png() {
        assert!(plan(&strs(&["text/uri-list", "x-special/gnome-copied-files"])).is_empty());
        assert!(plan(&strs(&["x-kde-passwordManagerHint"])).is_empty());
        assert_eq!(plan(&strs(&["image/png"])), vec![Step::Png]);
    }

    #[test]
    fn extras_stop_at_eight() {
        let many: Vec<String> = (0..20).map(|i| format!("application/x-{i}")).collect();
        let mut offered = many.clone();
        offered.push("TEXT".into());
        let steps = plan(&offered);
        assert_eq!(steps.len(), 1 + MAX_EXTRAS);
        assert_eq!(steps[0], Step::Text("TEXT".into()));
    }

    #[test]
    fn text_wins_over_a_png_and_both_are_offered_back() {
        let t: Arc<[u8]> = Arc::from(&b"cells"[..]);
        let mut c = Canvas::new(2, 2);
        c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(9, 9, 9));
        let p: Arc<[u8]> = reprisekit::raster::to_png(&c).into();
        let got = Got {
            text: Some(t),
            png: Some(p),
            extras: vec![("text/html".into(), Arc::from(&b"<b>cells</b>"[..]))],
        };
        let (kind, primary, offers) = got.into_entry().unwrap();
        assert_eq!(kind, Kind::Text("cells".into()));
        assert_eq!(&primary[..], b"cells");
        let mimes: Vec<&str> = offers.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(
            mimes,
            [
                "text/plain;charset=utf-8",
                "text/plain",
                "UTF8_STRING",
                "TEXT",
                "image/png",
                "text/html"
            ]
        );
    }

    #[test]
    fn an_image_entry_needs_a_real_png() {
        let got = Got {
            text: None,
            png: Some(Arc::from(&b"not a png"[..])),
            extras: Vec::new(),
        };
        assert!(got.into_entry().is_none());
        let blank = Got {
            text: Some(Arc::from(&b"   "[..])),
            ..Got::default()
        };
        assert!(blank.into_entry().is_none());
    }

    #[test]
    fn a_selection_of_reprises_is_sorted_by_type_and_drops_the_hint() {
        let t: Arc<[u8]> = Arc::from(&b"hi"[..]);
        let mut offers = crate::clipboard::text_offers(&t);
        offers.push((HINT.into(), Arc::from(&b"x"[..])));
        offers.push(("text/html".into(), Arc::from(&b"<i>hi</i>"[..])));
        let got = Got::from_offers(&offers);
        assert_eq!(got.text.as_deref(), Some(&b"hi"[..]));
        assert!(got.png.is_none());
        assert_eq!(got.extras.len(), 1);
    }

    /// The types a copied password is offered as: KeePassXC's through Qt's data device, Firefox's
    /// through GTK 3's, and the Bitwarden desktop app's through arboard's data control source.
    const QT: &[&str] = &["text/plain", HINT];
    const GTK3: &[&str] = &[
        "UTF8_STRING",
        "COMPOUND_TEXT",
        "TEXT",
        "STRING",
        "text/plain;charset=utf-8",
        "text/plain",
        HINT,
    ];
    const ARBOARD: &[&str] = &[
        "text/plain;charset=utf-8",
        "text/plain",
        "STRING",
        "UTF8_STRING",
        "TEXT",
        HINT,
    ];

    /// A client's copy of `mimes`, the hint answering `hint` and every other type `text`.
    fn copy_hinted(
        c: &mut crate::harness::TestClient,
        mimes: &[&str],
        text: &[u8],
        hint: &[u8],
        control: bool,
    ) {
        let offers: Vec<(&str, &[u8])> = (mimes.iter())
            .map(|&m| (m, if m == HINT { hint } else { text }))
            .collect();
        if control {
            c.control_copy_each(&offers);
        } else {
            c.copy_each(&offers);
        }
    }

    /// Turns the loop until the history has read what it reads of `c`'s selection.
    fn read_over(h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient) {
        let end = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            h.roundtrip(c);
            h.run_for(5);
            if !c.side.source_sends.is_empty() && h.state.panels.history.capture.is_none() {
                return;
            }
            assert!(std::time::Instant::now() < end, "the read never ended");
        }
    }

    #[test]
    fn a_password_managers_copy_is_never_read_nor_kept_after_its_program_quits() {
        for (who, mimes, control) in [
            ("Qt", QT, false),
            ("GTK 3", GTK3, false),
            ("arboard", ARBOARD, true),
        ] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            h.map_toplevel(&mut c, "test.app", 300, 200);
            copy_hinted(&mut c, mimes, b"hunter2", b"secret", control);
            read_over(&mut h, &mut c);
            assert_eq!(c.side.source_sends, [HINT], "{who}: only the hint is read");
            assert_eq!(h.state.panels.history.history.entries().count(), 0, "{who}");
            c.hang_up();
            h.run_for(50);
            assert!(
                !h.state.clip_has_text(),
                "{who}: the copy leaves with its program"
            );
        }
    }

    #[test]
    fn a_copy_whose_hint_is_public_is_recorded() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        copy_hinted(&mut c, QT, b"alice", b"public", false);
        read_over(&mut h, &mut c);
        assert_eq!(labels(&h.state.panels.history.history), ["alice"]);
    }

    #[test]
    fn a_new_selection_stops_the_history_read_of_the_old_one_at_once() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect_sandboxed();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        c.copy(&["text/plain;charset=utf-8"], b"from the sandbox");
        c.queue.flush().expect("client flush");
        h.until("the history asks for the copy", |s| {
            s.panels.history.capture.is_some()
        });
        assert!(
            h.state
                .panels
                .history
                .capture
                .as_ref()
                .unwrap()
                .mark
                .sandboxed()
        );
        h.state.clip_copy("Reprise's own");
        assert!(
            h.state.panels.history.capture.is_none(),
            "the read stops with the change, before any idle"
        );
        h.run_for(20);
        let history = &h.state.panels.history.history;
        assert_eq!(labels(history), ["Reprise's own"]);
        assert!(history.entries().all(|e| !e.mark.sandboxed()));
    }

    #[test]
    fn fifty_png_selections_run_one_thumbnail_job_at_a_time() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        for i in 0..50u8 {
            let mut c = Canvas::new(64, 48);
            c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(i, 2, 3));
            let got = Got {
                png: Some(reprisekit::raster::to_png(&c).into()),
                ..Got::default()
            };
            h.state.record(got, Mark::Host);
        }
        assert_eq!(
            h.state.panels.history.thumbs_in_flight, 1,
            "one decode runs while the other pictures wait"
        );
        let newest = h.state.panels.history.live.unwrap();
        h.until("the newest picture has its thumbnail", |s| {
            (s.panels.history.history.get(newest)).is_some_and(|e| e.thumb.is_some())
        });
        h.until("every kept picture has its thumbnail", |s| {
            (s.panels.history.history.entries()).all(|e| e.thumb.is_some())
        });
        let r = &h.state.panels.history;
        assert_eq!(r.history.entries().count(), MAX_ENTRIES);
        assert_eq!(r.thumbs_in_flight_peak, 1, "decodes never overlapped");
    }

    #[test]
    fn a_read_stops_at_the_steps_limit() {
        let mut buf = Vec::new();
        assert!(matches!(
            read_some(&b"0123456789"[..], &mut buf, 64),
            Read::More
        ));
        assert_eq!(buf, b"0123456789");
        assert!(matches!(read_some(&b""[..], &mut buf, 64), Read::Done));
        let mut buf = Vec::new();
        assert!(matches!(
            read_some(&[0u8; 65][..], &mut buf, 64),
            Read::TooLarge
        ));
    }
}
