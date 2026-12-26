//! Glass's preview pane right of the view.

use crate::Explorer;
use crate::panereader::{Reads, Request};
use crate::preview::{Loaded, text_box};
use repriseapp::{Ctx, Reply};
use reprisekit::controls::explorerbar::{NAV_DIVIDER_W, NAV_GRAB};
use reprisekit::controls::filepreview::{self, Body, FilePreview};
use reprisekit::controls::multiedit::Metrics;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::tr;
use std::time::Instant;

/// How many times the pane's size a picture is read at, so a wider pane still draws it whole.
const READ_ROOM: i32 = 2;
/// The least the view keeps beside the panes, and the preview pane's own least width.
pub(crate) const VIEW_MIN_W: i32 = 200;
pub(crate) const PANE_MIN_W: i32 = reprisekit::controls::explorerbar::MIN_W;

pub(crate) struct Pane {
    pub qv: FilePreview,
    pub reads: Reads,
    mono: TextRenderer,
    metrics: Metrics,
}

#[derive(Debug, PartialEq)]
enum Want {
    Note(String),
    File(usize),
}

impl Pane {
    fn new(ctx: &Ctx) -> Pane {
        let (mono, metrics) = text_box(ctx, true);
        let reads = Reads::new(ctx.wake.clone());
        Pane { qv: FilePreview::new(empty_facts(), None), reads, mono, metrics }
    }

    /// The pane is blank until the selection is shown again. The reader and the read out stay.
    pub(crate) fn follow_text(&mut self, ctx: &Ctx) {
        (self.mono, self.metrics) = text_box(ctx, true);
        self.qv = FilePreview::new(empty_facts(), None);
        self.reads.want_none();
    }

    fn note(&mut self, text: String) {
        self.reads.want_none();
        if !matches!(self.qv.body(), Body::Note(t) if *t == text) {
            self.qv = FilePreview::new(empty_facts(), None);
            self.qv.set_body(Body::Note(text));
        }
    }

    fn land(&mut self, l: Loaded) {
        self.qv.set_body(l.body().unwrap_or_else(|| Body::Note(tr!("preview-pane-none"))));
    }

    #[cfg(test)]
    pub fn mono_px(&self) -> u32 {
        self.metrics.font_px
    }
}

fn empty_facts() -> filepreview::Facts {
    filepreview::Facts {
        name: String::new(),
        kind: String::new(),
        size: None,
        modified: String::new(),
    }
}

/// The pane's body and the divider at its left edge.
pub(crate) fn split(frame: Rect) -> (Rect, Rect) {
    let divider = Rect::new(frame.x, frame.y, NAV_DIVIDER_W, frame.height);
    let body =
        Rect::new(divider.right(), frame.y, (frame.width - NAV_DIVIDER_W).max(0), frame.height);
    (divider, body)
}

/// Where a press takes the divider: it and [`NAV_GRAB`] px of the pane right of it, clear of the
/// view's scrollbar.
fn grip(frame: Rect) -> Rect {
    let (d, _) = split(frame);
    Rect::new(d.x, d.y, d.width + NAV_GRAB, d.height)
}

impl Explorer {
    /// Hidden, the pane goes once no read is out: shown again, it waits behind that read instead of
    /// starting a second.
    pub(crate) fn sync_pane(&mut self, ctx: &mut Ctx) {
        if !self.pane_on() {
            match self.pane.as_mut() {
                Some(p) if p.reads.busy() => p.note(String::new()),
                _ => self.pane = None,
            }
            return;
        }
        let want = match self.pane_wants() {
            Want::Note(text) => Err(text),
            Want::File(i) => match (self.items.get(i), self.facts_of(i)) {
                (Some(it), Some(facts)) => Ok((it.clone(), facts)),
                _ => Err(tr!("preview-pane-none")),
            },
        };
        let frame = self.shell_layout(ctx).and_then(|sl| sl.preview);
        let entry = want.as_ref().ok().and_then(|(it, _)| self.held_of(it));
        let pane = self.pane.get_or_insert_with(|| Pane::new(ctx));
        let (it, facts) = match want {
            Err(text) => return pane.note(text),
            Ok(file) => file,
        };
        let key = (it.path.clone(), it.size, it.modified, it.changed);
        if pane.reads.shows(&key) {
            return;
        }
        pane.qv = FilePreview::new(facts, None);
        pane.qv.set_body(Body::Note(String::new()));
        let scale = ctx.icons.scale();
        let (w, h) = frame.map_or(filepreview::CARD, |r| (r.width, r.height));
        let room = |v: i32| ((v - 2 * filepreview::PAD).max(1) * READ_ROOM * scale) as u32;
        let route = filepreview::route(it.mime.as_deref());
        pane.reads.want(Request { key, route, max: (room(w), room(h)), scale, entry });
    }

    fn pane_on(&self) -> bool {
        self.shell_on && self.settings.preview_pane
    }

    fn pane_wants(&self) -> Want {
        let set = &self.sv.selection.set;
        let none = || Want::Note(tr!("preview-pane-none"));
        match (set.len(), self.sv.selection.single()) {
            (0, _) => Want::Note(tr!("preview-pane-select")),
            (1, Some(i)) => match self.sv.entries.get(i) {
                Some(e) if !e.is_folder() => Want::File(i),
                _ => none(),
            },
            _ => none(),
        }
    }

    /// Some when the read of the file shown landed.
    pub(crate) fn take_pane(&mut self) -> Option<Reply> {
        let pane = self.pane.as_mut()?;
        if let Some(landed) = pane.reads.take() {
            pane.land(landed);
            return Some(Reply::redraw());
        }
        if !pane.reads.busy() && !self.pane_on() {
            self.pane = None;
        }
        None
    }

    pub(crate) fn draw_pane(&self, c: &mut Canvas, frame: Rect, ctx: &Ctx) {
        let (divider, body) = split(frame);
        let paint = Paint { s: 1, ..ctx.theme.paint() };
        let line = (ctx.theme.look.style().and_then(|st| st.panes))
            .map_or(ctx.theme.colors.button_face, |p| p.preview_edge);
        c.fill_rect(divider, line);
        c.fill_rect(body, ctx.theme.colors.window);
        let Some(p) = &self.pane else {
            return;
        };
        let px = ctx.theme.fonts.size_px;
        filepreview::draw(c, &paint, &ctx.text, px, &p.mono, &p.metrics, &p.qv, body);
    }

    pub(crate) fn access_pane(&self, tree: &mut reprisekit::access::Tree, frame: Rect, ctx: &Ctx) {
        let Some(p) = &self.pane else {
            return;
        };
        let (_, body) = split(frame);
        let node = reprisekit::access::named(
            reprisekit::access::accesskit::Role::Pane,
            body,
            &tr!("preview-pane-name"),
        );
        let id = tree.push(reprisekit::access::ROOT, "preview pane", node);
        filepreview::access_pane(tree, id, &p.qv, ctx.theme.text, &p.mono, &p.metrics, body);
    }

    /// None off the pane.
    pub(crate) fn pane_press(
        &mut self,
        x: i32,
        y: i32,
        extend: bool,
        ctx: &mut Ctx,
    ) -> Option<Reply> {
        let frame = self.shell_layout(ctx)?.preview?;
        if grip(frame).contains(x, y) {
            self.pane_drag = Some(x - frame.x);
            return Some(Reply::redraw());
        }
        if !frame.contains(x, y) {
            return None;
        }
        let (_, body) = split(frame);
        let moved = self
            .pane
            .as_mut()
            .is_some_and(|p| p.qv.press((x, y), extend, &p.mono, &p.metrics, body));
        Some(Reply::redraw_if(moved))
    }

    /// The narrowest client that keeps the shown panes whole and the view [`VIEW_MIN_W`] wide.
    pub(crate) fn panes_min_w(&self) -> i32 {
        let u = self.forms.text;
        let s = &self.settings;
        let nav = match s.nav_pane {
            true => u.len(s.nav_width) + NAV_DIVIDER_W,
            false => 0,
        };
        let preview = match s.preview_pane {
            true => u.len(PANE_MIN_W) + NAV_DIVIDER_W,
            false => 0,
        };
        nav + u.len(VIEW_MIN_W) + preview
    }

    /// The pane keeps at least [`PANE_MIN_W`] and the view [`VIEW_MIN_W`].
    pub(crate) fn pane_drag_to(&mut self, x: i32, ctx: &Ctx) -> Option<Reply> {
        let grab = self.pane_drag?;
        let u = ctx.theme.controls().text;
        let nav = self.layout(ctx).bar.map_or(0, |b| b.frame.width);
        let widest = u.within(ctx.size.0 - nav - NAV_DIVIDER_W - VIEW_MIN_W);
        let width = u
            .within(ctx.size.0 - (x - grab) - NAV_DIVIDER_W)
            .clamp(PANE_MIN_W, widest.max(PANE_MIN_W));
        if width == self.settings.preview_width {
            return Some(Reply::none());
        }
        self.settings.preview_width = width;
        Some(Reply::redraw())
    }

    /// Keeps the divider's width. A selection dragged in the text is offered as the primary
    /// selection.
    pub(crate) fn pane_release(&mut self) {
        if let Some(p) = self.pane.as_mut() {
            repriseapp::keys::note_pick(p.qv.release());
        }
        self.settings_dirty |= self.pane_drag.take().is_some();
    }

    pub(crate) fn pane_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        let Some(frame) = self.shell_layout(ctx).and_then(|sl| sl.preview) else {
            return false;
        };
        let (_, body) = split(frame);
        (self.pane.as_mut()).is_some_and(|p| p.qv.motion((x, y), &p.mono, &p.metrics, body))
    }

    pub(crate) fn pane_tick(&mut self, now: Instant, ctx: &Ctx) -> bool {
        let Some(frame) = self.shell_layout(ctx).and_then(|sl| sl.preview) else {
            return false;
        };
        let (_, body) = split(frame);
        (self.pane.as_mut()).is_some_and(|p| p.qv.tick(now, &p.mono, &p.metrics, body))
    }

    /// None off the pane.
    pub(crate) fn pane_scroll(&mut self, x: i32, y: i32, rows: i32, ctx: &Ctx) -> Option<Reply> {
        let frame = self.shell_layout(ctx)?.preview?;
        if !frame.contains(x, y) {
            return None;
        }
        let (_, body) = split(frame);
        let moved = (self.pane.as_mut())
            .is_some_and(|p| p.qv.scroll(rows as i64, &p.mono, &p.metrics, body));
        Some(Reply::redraw_if(moved))
    }

    pub(crate) fn on_pane_divider(&self, x: i32, y: i32, ctx: &Ctx) -> bool {
        let shown = self.shell_layout(ctx).and_then(|sl| sl.preview);
        self.pane_drag.is_some()
            || (self.popup.is_none() && shown.is_some_and(|f| grip(f).contains(x, y)))
    }
}

#[cfg(test)]
#[path = "previewpane_tests.rs"]
mod tests;
