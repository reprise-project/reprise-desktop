//! Glass's blurred backdrop on the scene: one `reprisefx` element per piece of glass, made each
//! frame by a scene node beneath the chrome it backs.
//! Glass blurs the output's backdrop with chrome left out (`GlassCtx::update_backdrop`); glass over
//! chrome or under other glass (`[glass] blur_frames`) blurs a backdrop of its own, with the glass
//! beneath it drawn in.
//! The output's backdrop holds only the part of the output its glass reads while that is small (the
//! taskbar's on a bare desktop, `strip`), and all of it from the update that reads more until none
//! did for [`SPREAD_IDLE`].
//! During a drag with `[glass] fast_drag`, a screen frame of an output the dragged window shows on
//! draws its glass from the pictures as they stand and they are brought up to date after it
//! (`trails_on`).

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use reprisefx::{Glass, GlassFrame, GlassFx, Lens, Picture, Quality, Shape, Source, Update};
use reprisekit::backdrop::{corner_radius, rounded_rects};
use reprisekit::classic::frame::FrameGeometry;
use reprisekit::glass::tint::Surface;
use reprisekit::glass::{Material, Settings};
use reprisescene::{
    CustomElement, CustomId, CustomNode, Input, NodeId, SceneElement, TreeId, View,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Color32F, Frame, Offscreen,
            damage::OutputDamageTracker,
            element::{
                Element, Id, Kind, NamespacedElement, RenderElement, UnderlyingStorage,
                utils::{CropRenderElement, Relocate, RelocateRenderElement},
            },
            gles::{GlesError, GlesFrame, GlesRenderer, GlesTexture},
            utils::{CommitCounter, DamageSet, OpaqueRegions},
        },
    },
    output::Output,
    utils::{
        Buffer as BufferCoords, Logical, Physical, Point, Rectangle, Scale, Size, Transform,
        user_data::UserDataMap,
    },
};

use crate::compositor::{DeskScene, State};
use crate::config::Config;
use crate::input::Interaction;
use crate::raster::Rect;
use crate::shaders::OnNeed;

#[derive(Default)]
pub struct GlassCtx {
    /// The shaders, compiled on first use; the getters return None when they did not compile
    /// (glass then draws nothing behind its art).
    fx: OnNeed<GlassFx>,
    flip: OnNeed<reprisefx::FlipFx>,
    strokes: OnNeed<reprisefx::StrokeFx>,
    pass: Cell<Pass>,
    /// The backdrop the frame being built blurs; None blurs the frame beneath each piece of glass.
    source: RefCell<Option<Source>>,
    backdrops: RefCell<HashMap<String, OutputBackdrop>>,
    glasses: RefCell<Vec<Weak<Glass>>>,
    made: RefCell<Vec<Id>>,
    nodes: RefCell<Vec<Placed>>,
    own: RefCell<Vec<(Rc<Glass>, Source)>>,
    /// Private backdrops by output and glass (a resize makes the glass a new node); the entry's
    /// `Weak` keeps the glass's address from being reused while it lives.
    beneath: RefCell<HashMap<BeneathKey, Beneath>>,
    /// The nodes of the pass's glass that its output draws none of ([`GlassCtx::find_unseen`]).
    unseen: RefCell<Vec<NodeId>>,
    /// The elements being made are a backdrop of its own for glass above, this many output pixels
    /// per texel: glass draws into it at that resolution.
    drawing_beneath: Cell<Option<i32>>,
    /// The time every update takes as now, so [`KEEP_IDLE`] never passes between a test's frames.
    #[cfg(test)]
    clock: Cell<Option<Instant>>,
}

struct Placed {
    node: CustomId,
    glass: Weak<Glass>,
    pane: Rc<RefCell<Pane>>,
}

/// A private backdrop's output and glass.
type BeneathKey = (String, *const Glass);

struct Beneath {
    backdrop: OutputBackdrop,
    glass: Weak<Glass>,
    reuse: Reuse,
    /// Where its glass lay at the last update ([`Stacked::place`]).
    place: Rectangle<i32, Logical>,
    /// When `place` last changed: its glass moved or resized.
    moved: Option<Instant>,
}

impl Beneath {
    /// Whether it is output-sized and stays so at `now`.
    fn output_sized(&self, now: Instant) -> bool {
        self.backdrop.within.is_some() && moving(self.moved, now)
    }

    /// Whether to keep it after a frame at `now` whose glass did not draw from it. An output-sized
    /// one goes once its glass stops moving: it comes back feed-sized.
    fn kept(&mut self, now: Instant) -> bool {
        self.reuse.kept(now)
            && self.glass.strong_count() > 0
            && (self.backdrop.within.is_none() || moving(self.moved, now))
    }
}

/// How long a private backdrop outlives its last use: glass dragged past other glass resumes it,
/// its damage tracker drawing only what changed in between.
const KEEP_IDLE: Duration = Duration::from_secs(2);

/// How long an output's backdrop stays output-sized after its glass last read that much of it. Its
/// growth can make that frame late, so it may come only after a real pause.
const SPREAD_IDLE: Duration = Duration::from_secs(5 * 60);

/// How many private backdrops an output holds output-sized at once: each is three textures the
/// size of the output.
const OUTPUT_SIZED: usize = 2;

/// Whether glass whose feed last changed at `moved` draws from an output-sized private backdrop
/// at `now`, `others` on its output doing so already: only glass that moves draws less from one.
fn output_sized(moved: Option<Instant>, now: Instant, others: usize) -> bool {
    others < OUTPUT_SIZED && moving(moved, now)
}

fn moving(moved: Option<Instant>, now: Instant) -> bool {
    moved.is_some_and(|t| now.saturating_duration_since(t) <= KEEP_IDLE)
}

/// How many pieces a private backdrop keeps apart before it keeps only what its glass reads now.
const KEPT_PIECES: usize = 16;

/// When glass last drew from its private backdrop.
#[derive(Debug, Default)]
struct Reuse {
    last: Option<Instant>,
    /// It drew from it in the last update.
    used: bool,
}

impl Reuse {
    fn drawn(&mut self, now: Instant) {
        self.last = Some(now);
        self.used = true;
    }

    /// Whether the glass drew from it in the last update.
    fn in_use(&self) -> bool {
        self.used
    }

    /// Whether to keep it after an update at `now` that did not draw from it.
    fn kept(&mut self, now: Instant) -> bool {
        self.used = false;
        self.last
            .is_some_and(|t| now.saturating_duration_since(t) <= KEEP_IDLE)
    }
}

smithay::render_elements! {
    /// What a backdrop draws: the output's, only within its cuts (cut into pieces when it holds a
    /// capturing element); a private one, the scene below its glass where it feeds that glass.
    Private<=GlesRenderer>;
    Moved=RelocateRenderElement<CropRenderElement<Shared>>,
    Whole=Shared,
    Shifted=RelocateRenderElement<Shared>,
    Cut=CropRenderElement<Shared>,
    Piece=NamespacedElement<CropRenderElement<Shared>>,
}

/// A scene element made once per walk and cut into each piece of the backdrop.
struct Shared(Rc<SceneElement<GlesRenderer>>);

impl Element for Shared {
    fn id(&self) -> &Id {
        self.0.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.0.current_commit()
    }
    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.0.location(scale)
    }
    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.0.src()
    }
    fn transform(&self) -> Transform {
        self.0.transform()
    }
    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.0.geometry(scale)
    }
    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.0.damage_since(scale, commit)
    }
    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.0.opaque_regions(scale)
    }
    fn alpha(&self) -> f32 {
        self.0.alpha()
    }
    fn kind(&self) -> Kind {
        self.0.kind()
    }
    fn is_framebuffer_effect(&self) -> bool {
        self.0.is_framebuffer_effect()
    }
}

impl RenderElement<GlesRenderer> for Shared {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        self.0.draw(frame, src, dst, damage, opaque_regions, cache)
    }
    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        self.0.underlying_storage(renderer)
    }
    fn capture_framebuffer(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), GlesError> {
        self.0.capture_framebuffer(frame, src, dst, cache)
    }
}

/// The parts of the output's backdrop to draw for glass fed from `feeds` (texels): overlapping
/// feeds joined, top first. Glass far apart (a caption and the taskbar) leaves what lies between
/// undrawn.
fn pieces(feeds: impl Iterator<Item = Rectangle<i32, Physical>>) -> Vec<Rectangle<i32, Physical>> {
    let mut out: Vec<Rectangle<i32, Physical>> = Vec::new();
    for mut f in feeds {
        while let Some(i) = out.iter().position(|p| p.overlaps(f)) {
            f = f.merge(out.swap_remove(i));
        }
        out.push(f);
    }
    out.sort_by_key(|r| (r.loc.y, r.loc.x));
    out
}

/// The area `rects` cover, as disjoint rects.
fn disjoint(
    rects: impl Iterator<Item = Rectangle<i32, Physical>>,
) -> Vec<Rectangle<i32, Physical>> {
    let mut out: Vec<Rectangle<i32, Physical>> = Vec::new();
    for r in rects {
        let new = r.subtract_rects(out.iter().copied());
        out.extend(new);
    }
    out
}

/// `r` (output pixels) in texels of `d` output pixels, rounded out.
fn shrunk(r: Rectangle<i32, Physical>, d: i32) -> Rectangle<i32, Physical> {
    let (x0, y0) = (r.loc.x.div_euclid(d), r.loc.y.div_euclid(d));
    let x1 = (r.loc.x + r.size.w + d - 1).div_euclid(d);
    let y1 = (r.loc.y + r.size.h + d - 1).div_euclid(d);
    Rectangle::new((x0, y0).into(), (x1 - x0, y1 - y0).into())
}

/// Texels an output's whole backdrop has at least (a MiB) before it holds a strip.
const STRIP_FROM: i64 = 256 * 1024;

/// The part of an output of `seen` pixels a backdrop holds for glass that takes `rooms` (output
/// pixels), `d` of them per texel: their bounds, rounded out to sixteenths of the output on the
/// blur's coarsest texel grid. None when the whole output costs little more.
fn strip(
    rooms: &[Rectangle<i32, Physical>],
    seen: Size<i32, Physical>,
    d: i32,
) -> Option<Rectangle<i32, Physical>> {
    let bounds = rooms.iter().copied().reduce(|a, b| a.merge(b))?;
    let up = |v: i32, step: i32| (v + step - 1) / step * step;
    let (w, h) = (up(seen.w / 16, 8).max(8), up(seen.h / 16, 8).max(8));
    let (x, y) = (bounds.loc.x / w * w, bounds.loc.y / h * h);
    let right = up(bounds.loc.x + bounds.size.w, w).min(seen.w);
    let bottom = up(bounds.loc.y + bounds.size.h, h).min(seen.h);
    let r = Rectangle::new((x, y).into(), (right - x, bottom - y).into());
    let area = |s: Size<i32, Physical>| i64::from(s.w) * i64::from(s.h);
    let whole = area(seen);
    (whole >= STRIP_FROM * i64::from(d * d) && 2 * area(r.size) <= whole).then_some(r)
}

/// What the backdrop of an output with no glass holds: a cell of [`strip`]'s grid, or all of a small
/// output.
fn cell(seen: Size<i32, Physical>, d: i32) -> Rectangle<i32, Physical> {
    strip(&[Rectangle::from_size((1, 1).into())], seen, d).unwrap_or(Rectangle::from_size(seen))
}

/// What an output's backdrop that holds `held` holds next, for glass that fits in `strip` (None:
/// only in `whole`) and has not needed all of `held` for a while (`settled`). It grows to `whole`
/// at once, so moving glass makes its textures one time.
fn next_area(
    held: Option<Rectangle<i32, Physical>>,
    strip: Option<Rectangle<i32, Physical>>,
    whole: Rectangle<i32, Physical>,
    settled: bool,
) -> Rectangle<i32, Physical> {
    match (held, strip) {
        (None, Some(s)) => s,
        (Some(h), Some(s)) if h.contains_rect(s) => match settled {
            true => s,
            false => h,
        },
        _ => whole,
    }
}

/// A shown glass node in stacking order, with what its glass reads.
struct Stacked {
    glass: Rc<Glass>,
    anchor: NodeId,
    reads: Reads,
    /// Its pane's place in the layout: unlike its feed, a drag's quality leaves it alone.
    place: Rectangle<i32, Logical>,
    /// What a private backdrop of it holds ([`held_feed`]).
    held: Option<Rectangle<i32, Physical>>,
}

struct OutputBackdrop {
    texture: GlesTexture,
    tracker: OutputDamageTracker,
    /// The size it was made for, output pixels (the output's; a private one's own), and the output
    /// scale's bits.
    key: (Size<i32, Physical>, u64),
    /// The part of the output it holds, output pixels.
    area: Rectangle<i32, Physical>,
    drawn: bool,
    picture: Picture,
    hidden: bool,
    /// The settings and quality of the last update that drew it.
    look: Option<(Settings, Quality)>,
    /// What its glass read at that update, output pixels: its picture holds the blur there.
    needed: Vec<Rectangle<i32, Physical>>,
    /// The glass nodes the output drew none of at that update or in a frame since: their
    /// pictures may be gone or old.
    unseen: Vec<NodeId>,
    /// A held frame left it as it was: what changed since waits for the next blur.
    skipped: bool,
    /// A held frame left a window's own glass showing its program as it was: it blurs again
    /// within a `[glass] blur_rate` interval (`reblur`).
    owed: bool,
    /// `GlassCtx::take_owed` asked a catch-up frame for the owed blur, and no update has drawn it
    /// yet.
    catching_up: bool,
    /// The clear colour it was last drawn on: the tracker sees a change only when it draws.
    clear: Option<Color32F>,
    /// The texels an output-sized backdrop draws, disjoint: where its glass reads; None for a
    /// backdrop that draws wherever its tracker finds a change.
    within: Option<Vec<Rectangle<i32, Physical>>>,
    /// The texels an output-sized backdrop drew and keeps current, disjoint: they stay where they
    /// lie on the output, so a moving glass draws only what it newly reads.
    kept: Vec<Rectangle<i32, Physical>>,
    /// The dragged window showed on the output at its last screen frame ([`GlassCtx::trails_on`]).
    dragged: bool,
    /// When glass last needed all that `area` holds, or a drag blurred.
    spread: Option<Instant>,
}

/// Whether a frame keeps the last blur (`[glass] blur_rate`'s cap is not up).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    No,
    /// It keeps it; what the frame's asks changed under glass waits for the next blur.
    Keep(Under),
}

impl Hold {
    pub fn keeps(self) -> bool {
        self != Hold::No
    }
}

/// Where the asks for a frame may have changed what glass shows through it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Under {
    /// Only the pointer or the cursor asked.
    #[default]
    Nothing,
    /// Only a program's pixels within a box changed.
    Within(Drawn),
    Anywhere,
}

/// Which glass reads the backdrop where a program drew (`GlassCtx::readers`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readers {
    Nobody,
    /// Only the drawing window's own glass.
    Own,
    Other,
}

/// A program's commit that changed only pixels: the box they lie in (layout) and the layer
/// entry (window) showing them, if all of them lie in one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drawn {
    pub r: Rectangle<i32, Logical>,
    pub window: Option<NodeId>,
}

impl Under {
    pub fn and(self, other: Under) -> Under {
        match (self, other) {
            (Under::Nothing, u) | (u, Under::Nothing) => u,
            (Under::Within(a), Under::Within(b)) => Under::Within(Drawn {
                r: a.r.merge(b.r),
                window: a.window.filter(|_| a.window == b.window),
            }),
            _ => Under::Anywhere,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Pass {
    pub settings: Settings,
    pub output: Size<i32, Physical>,
    /// The output's name, hashed: glass keeps its damage per output ([`GlassFrame::screen`]).
    pub screen: u64,
    pub quality: Quality,
    pub hold: Hold,
    /// How far past what glass reads its backdrop and picture are kept, physical pixels: a
    /// [`LATE_LEAD`] in every coarse pass, so a trailing frame's glass finds them drawn and
    /// captures read what the screen's updates read.
    pub lead: i32,
}

impl GlassCtx {
    pub fn new() -> Rc<GlassCtx> {
        Rc::new(GlassCtx::default())
    }

    /// How many glasses are listed and still alive.
    #[cfg(test)]
    pub fn live_glasses(&self) -> usize {
        let glasses = self.glasses.borrow();
        glasses.iter().filter(|g| g.strong_count() > 0).count()
    }

    pub fn glass_fx(&self, renderer: &mut GlesRenderer) -> Option<GlassFx> {
        self.fx.get(renderer, "glass", GlassFx::new, |e| {
            log::warn!("glass: no blur, the shaders did not compile: {e}")
        })
    }

    pub fn flip_fx(&self, renderer: &mut GlesRenderer) -> Option<reprisefx::FlipFx> {
        self.flip
            .get(renderer, "3D switcher", reprisefx::FlipFx::new, |e| {
                log::warn!("3D switcher: no cards, the shader did not compile: {e}")
            })
    }

    /// Whether glass's, the 3D switcher's and the savers' shaders are compiled.
    #[cfg(test)]
    pub fn compiled(&self) -> [bool; 3] {
        [
            self.fx.made().is_some(),
            self.flip.made().is_some(),
            self.strokes.made().is_some(),
        ]
    }

    pub fn stroke_fx(&self, renderer: &mut GlesRenderer) -> Option<reprisefx::StrokeFx> {
        self.strokes
            .get(renderer, "screen savers", reprisefx::StrokeFx::new, |e| {
                log::warn!("screen savers: no stars or lines, the shader did not compile: {e}")
            })
    }

    pub fn begin(&self, output: &Output, settings: Settings, quality: Quality, hold: Hold) {
        *self.source.borrow_mut() = None;
        self.own.borrow_mut().clear();
        self.made.borrow_mut().clear();
        self.unseen.borrow_mut().clear();
        let size = output
            .current_mode()
            .map(|m| output.current_transform().transform_size(m.size))
            .unwrap_or_default();
        let mut screen = std::hash::DefaultHasher::new();
        output.name().hash(&mut screen);
        let scale = output.current_scale().fractional_scale();
        self.pass.set(Pass {
            settings,
            output: size,
            screen: screen.finish(),
            quality,
            hold,
            lead: lead(quality, scale),
        });
    }

    /// Find the glass `output` draws none of: opaque content hides it on the screen, and no glass
    /// that shows reads it. It keeps no private backdrop and nothing is blurred for it.
    fn find_unseen(&self, scene: &DeskScene, output: &Output) {
        let unseen = scene.unseen_on(output);
        if let Some(b) = self.backdrops.borrow_mut().get_mut(&output.name()) {
            for n in &unseen {
                if !b.unseen.contains(n) {
                    b.unseen.push(*n);
                }
            }
        }
        *self.unseen.borrow_mut() = unseen;
    }

    fn sees(&self, n: &Placed) -> bool {
        !self.unseen.borrow().contains(&n.node.into())
    }

    fn unseen_glass(&self, glass: *const Glass) -> bool {
        (self.nodes.borrow().iter()).any(|n| Weak::as_ptr(&n.glass) == glass && !self.sees(n))
    }

    /// Whether glass that was unseen at or after the last update of `b` draws again.
    fn uncovers(&self, scene: &DeskScene, b: &OutputBackdrop) -> bool {
        let unseen = self.unseen.borrow();
        (b.unseen.iter()).any(|n| scene.is_alive(*n) && !unseen.contains(n))
    }

    /// In a frame on the output named `name` that updates no backdrop: drop the private backdrops
    /// unused for [`KEEP_IDLE`], those of unseen glass among them.
    fn drop_idle(&self, name: &str) {
        let now = self.now();
        self.beneath.borrow_mut().retain(|(o, glass), b| {
            o != name || (b.reuse.in_use() && !self.unseen_glass(*glass)) || b.kept(now)
        });
    }

    /// Draw what changed in `output`'s backdrop, blur what that changed, and have the frame begun
    /// for it draw its glass from the picture. With `wanted` false every backdrop is dropped.
    pub fn update_backdrop(
        &self,
        renderer: &mut GlesRenderer,
        scene: &DeskScene,
        output: &Output,
        clear: Color32F,
        wanted: bool,
    ) {
        self.nodes
            .borrow_mut()
            .retain(|n| n.glass.strong_count() > 0 && scene.is_alive(n.node));
        if !wanted {
            self.backdrops.borrow_mut().clear();
            self.beneath.borrow_mut().clear();
            return;
        }
        let (Some(area), Some(mode)) = (reprisescene::output_rect(output), output.current_mode())
        else {
            return;
        };
        let seen = output.current_transform().transform_size(mode.size);
        let scale = output.current_scale().fractional_scale();
        let name = output.name();
        self.find_unseen(scene, output);
        let own = match self.pass.get().settings.blur_frames {
            true => self.drawn_beneath(scene, area, seen, scale),
            false => Vec::new(),
        };
        {
            let d = reprisefx::blur::backdrop_downscale(scale);
            let view = View::new(area, scale / f64::from(d));
            let reads = self.reads_on(scene, area, seen, scale, &own);
            let needed: Vec<_> = reads.iter().flat_map(|r| r.needed.clone()).collect();
            // Only the backdrop the glass reads is drawn: what changes elsewhere (the water under
            // Rain each frame) waits until glass moves over it.
            let cuts = disjoint(reads.iter().flat_map(|r| &r.feeds).map(|&f| shrunk(f, d)));
            let walked: Vec<Rc<SceneElement<GlesRenderer>>> = match cuts.is_empty() {
                true => Vec::new(),
                false => (scene.backdrop_elements(renderer, &view).into_iter())
                    .map(Rc::new)
                    .collect(),
            };
            // The tracker sees the scene whole, so glass moving over a still scene finds no damage
            // and `keep_within` draws only what it newly reads. A capturing element over a cut
            // draws through the tracker, which then sees only the pieces the glass reads; one
            // away from every cut draws nothing the glass reads and is left out.
            let capturing = |e: &Rc<SceneElement<GlesRenderer>>| e.is_framebuffer_effect();
            let in_cuts = |e: &Rc<SceneElement<GlesRenderer>>| {
                let g = e.geometry(view.scale);
                cuts.iter().any(|c| c.overlaps(g))
            };
            let whole = !walked.iter().any(|e| capturing(e) && in_cuts(e));
            let mut backdrops = self.backdrops.borrow_mut();
            let room = whole.then(|| self.room_on(scene, area, seen, scale, &own));
            let Some(b) = self.fitted(renderer, &mut backdrops, &name, room, seen, scale) else {
                return;
            };
            let at = Point::from((b.area.loc.x / d, b.area.loc.y / d));
            let mut elements: Vec<Private> = Vec::new();
            if whole {
                let drawn = walked.iter().filter(|e| !capturing(e));
                let to = Point::from((-at.x, -at.y));
                elements.extend(drawn.map(|e| {
                    let e = Shared(e.clone());
                    Private::Shifted(RelocateRenderElement::from_element(
                        e,
                        to,
                        Relocate::Relative,
                    ))
                }));
            } else {
                let feeds = reads.iter().filter_map(|r| r.feed);
                for (i, cut) in pieces(feeds.map(|f| shrunk(f, d))).into_iter().enumerate() {
                    // The damage tracker keeps one state per id: an element in a later piece is
                    // namespaced by it.
                    let cut_out = walked.iter().filter_map(|e| {
                        CropRenderElement::from_element(Shared(e.clone()), view.scale, cut)
                    });
                    elements.extend(cut_out.map(|e| match i {
                        0 => Private::Cut(e),
                        _ => Private::Piece(NamespacedElement::new(e, i)),
                    }));
                }
            }
            if b.within.is_some() != whole {
                // The texture holds what the other way drew, not what the tracker last saw.
                b.drawn = false;
            }
            let local = |r: Rectangle<i32, Physical>| Rectangle::new(r.loc - at, r.size);
            b.within = whole.then(|| cuts.into_iter().map(local).collect());
            *self.source.borrow_mut() = self.redraw(renderer, b, &elements, clear, output, &needed);
            let pass = self.pass.get();
            b.look = Some((pass.settings, pass.quality));
            b.unseen.clone_from(&self.unseen.borrow());
            b.skipped = false;
            b.owed = false;
            b.catching_up = false;
        }
        if self.pass.get().settings.blur_frames {
            self.update_beneath(renderer, scene, output, clear, &own);
        } else {
            self.beneath.borrow_mut().retain(|(o, _), _| *o != name);
        }
    }

    /// The backdrop of the output named `name`, `seen` pixels at `scale`, made anew when it does not
    /// hold what it should for glass that takes `room` ([`next_area`]); None needs all of the output.
    fn fitted<'a>(
        &self,
        renderer: &mut GlesRenderer,
        backdrops: &'a mut HashMap<String, OutputBackdrop>,
        name: &str,
        room: Option<Vec<Rectangle<i32, Physical>>>,
        seen: Size<i32, Physical>,
        scale: f64,
    ) -> Option<&'a mut OutputBackdrop> {
        let made_for = OutputBackdrop::key(seen, scale);
        let whole = Rectangle::from_size(seen);
        let held = backdrops.get(name).filter(|b| b.key == made_for);
        let d = reprisefx::blur::backdrop_downscale(scale);
        let cell = cell(seen, d);
        let empty = room.as_ref().is_some_and(Vec::is_empty);
        let fits = match empty {
            true => Some(cell),
            false => room.and_then(|r| strip(&r, seen, d)),
        };
        let now = self.now();
        let settled = held.is_none_or(|b| b.settled(now));
        let before = held.map(|b| b.area);
        let holds = match before {
            Some(a) if empty && !settled => a,
            // A backdrop no glass needs gives way without growing first.
            _ => {
                let held = before.filter(|a| *a != cell && !empty);
                next_area(held, fits, whole, settled)
            }
        };
        if before != Some(holds) {
            let mut fresh = OutputBackdrop::new(renderer, holds, scale, name)?;
            fresh.key = made_for;
            if let Some(b) = backdrops.remove(name).filter(|b| b.key == made_for) {
                fresh.picture = b.picture;
                (fresh.dragged, fresh.spread) = (b.dragged, b.spread);
            }
            backdrops.insert(name.to_string(), fresh);
        }
        let b = backdrops.get_mut(name)?;
        let grew = holds == whole && before != Some(whole);
        if grew || fits.is_none_or(|f| f == holds) || self.pass.get().quality == Quality::Coarse {
            b.spread = Some(now);
        }
        Some(b)
    }

    /// What the glass shown on the output at `area` reads from its picture, glass drawn from its
    /// own backdrop (`own`) aside: only changes there are drawn and blurred, the rest wait until
    /// glass reads them.
    fn reads_on(
        &self,
        scene: &DeskScene,
        area: Rectangle<i32, Logical>,
        seen: Size<i32, Physical>,
        scale: f64,
        own: &[Stacked],
    ) -> Vec<Reads> {
        let pass = self.pass.get();
        let keep = |n: &Placed| self.sees_beside(n, own);
        let reads = self.reads_where(scene, area, seen, scale, &pass, keep);
        reads.into_iter().map(|(_, r)| r).collect()
    }

    /// Whether the output shows `n` and it draws from the output's backdrop, not one of `own`.
    fn sees_beside(&self, n: &Placed, own: &[Stacked]) -> bool {
        self.sees(n) && !(own.iter()).any(|o| Weak::as_ptr(&n.glass) == Rc::as_ptr(&o.glass))
    }

    /// The [`room`] of the glass of [`GlassCtx::reads_on`].
    fn room_on(
        &self,
        scene: &DeskScene,
        area: Rectangle<i32, Logical>,
        seen: Size<i32, Physical>,
        scale: f64,
        own: &[Stacked],
    ) -> Vec<Rectangle<i32, Physical>> {
        let pass = self.pass.get();
        let keep = |n: &Placed| self.sees_beside(n, own);
        let rooms = self.panes_where(scene, area, scale, keep, |pane, at| {
            room(pane, at, seen, scale, &pass)
        });
        rooms.into_iter().filter_map(|(_, r)| r).collect()
    }

    /// What the glass shown on the output at `area` that `keep` picks reads from its picture in
    /// `pass`, by glass.
    fn reads_where(
        &self,
        scene: &DeskScene,
        area: Rectangle<i32, Logical>,
        seen: Size<i32, Physical>,
        scale: f64,
        pass: &Pass,
        keep: impl Fn(&Placed) -> bool,
    ) -> Vec<(*const Glass, Reads)> {
        self.panes_where(scene, area, scale, keep, |pane, at| {
            Reads::of(pane, at, seen, scale, pass)
        })
    }

    /// `read` of each pane shown on the output at `area` that `keep` picks, and where it lies there.
    fn panes_where<R>(
        &self,
        scene: &DeskScene,
        area: Rectangle<i32, Logical>,
        scale: f64,
        keep: impl Fn(&Placed) -> bool,
        read: impl Fn(&Pane, Point<f64, Physical>) -> R,
    ) -> Vec<(*const Glass, R)> {
        self.nodes
            .borrow()
            .iter()
            .filter(|n| n.glass.strong_count() > 0 && scene.is_alive(n.node))
            .filter(|n| keep(n))
            .filter_map(|n| {
                let Some((at, true)) = scene.coords(n.node) else {
                    return None;
                };
                let pane = n.pane.borrow();
                Rectangle::new(at, pane.extent()).overlaps(area).then(|| {
                    let at = (at - area.loc).to_f64().to_physical(scale);
                    (Weak::as_ptr(&n.glass), read(&pane, at))
                })
            })
            .collect()
    }

    /// Which glass shown on `output` reads its backdrop where `d` drew. The drawing window's own
    /// glass keeps its lookups clear of its client (its first hole, `keep_reach`), so it reads
    /// what the window draws only outside that hole.
    fn readers(&self, scene: &DeskScene, output: &Output, d: Drawn) -> Readers {
        let (Some(area), Some(mode)) = (reprisescene::output_rect(output), output.current_mode())
        else {
            return Readers::Other;
        };
        let Some(r) = d.r.intersection(area) else {
            return Readers::Nobody;
        };
        let seen = output.current_transform().transform_size(mode.size);
        let scale = output.current_scale().fractional_scale();
        let r = Rectangle::new(r.loc - area.loc, r.size).to_physical_precise_up(scale);
        let pass = self.pass.get();
        let mut readers = Readers::Nobody;
        let nodes = self.nodes.borrow();
        for n in nodes.iter() {
            if n.glass.strong_count() == 0 || !scene.is_alive(n.node) || !self.sees(n) {
                continue;
            }
            let Some((at, true)) = scene.coords(n.node) else {
                continue;
            };
            let pane = n.pane.borrow();
            if !Rectangle::new(at, pane.extent()).overlaps(area) {
                continue;
            }
            let at = (at - area.loc).to_f64().to_physical(scale);
            let own = d.window.is_some() && anchor(scene, n.node.into()) == d.window;
            // Grown a pixel: `r` rounds out and the hole to the nearest pixel, and the lookups'
            // push-out keeps two texels clear past the hole's edge.
            let client = (pane.holes.first()).filter(|_| own).map(|&h| {
                let c = physical(h, at, Scale::from(scale));
                Rectangle::new(c.loc - Point::from((1, 1)), c.size + Size::from((2, 2)))
            });
            let read = r.subtract_rects(client);
            let reads = Reads::of(&pane, at, seen, scale, &pass);
            if (reads.reach.iter()).any(|x| read.iter().any(|y| x.overlaps(*y))) {
                match own {
                    true => readers = Readers::Own,
                    false => return Readers::Other,
                }
            }
        }
        readers
    }

    /// The glass shown on the output at `area` that draws from a backdrop of its own, bottom
    /// first: glass with other glass drawn above it, or with left-out chrome beneath it.
    fn drawn_beneath(
        &self,
        scene: &DeskScene,
        area: Rectangle<i32, Logical>,
        seen: Size<i32, Physical>,
        scale: f64,
    ) -> Vec<Stacked> {
        let pass = self.pass.get();
        let nodes = self.nodes.borrow();
        let shown = scene.leaves_in(area);
        let mut stacked: Vec<(usize, &Placed)> = nodes
            .iter()
            .filter(|n| self.sees(n))
            .filter_map(|n| Some((shown.iter().position(|&l| l == n.node.into())?, n)))
            .collect();
        // Bottom first: a lower glass's backdrop is final before glass above draws that glass.
        stacked.sort_by_key(|&(i, _)| std::cmp::Reverse(i));
        let stacked: Vec<Stacked> = stacked
            .into_iter()
            .filter_map(|(_, n)| {
                let (Some(glass), Some((at, true)), Some(anchor)) = (
                    n.glass.upgrade(),
                    scene.coords(n.node),
                    anchor(scene, n.node.into()),
                ) else {
                    return None;
                };
                let pane = n.pane.borrow();
                let place = Rectangle::new(at, pane.extent());
                let at = (at - area.loc).to_f64().to_physical(scale);
                let reads = Reads::of(&pane, at, seen, scale, &pass);
                let held = held_feed(&pane, at, seen, scale, &pass, &reads);
                Some(Stacked {
                    glass,
                    anchor,
                    reads,
                    place,
                    held,
                })
            })
            .collect();
        let own: Vec<bool> = stacked
            .iter()
            .enumerate()
            .map(|(i, n)| {
                // Glass above draws this glass from this glass's own backdrop: the output's holds
                // the clients of the windows above it.
                let drawn_above = stacked[i + 1..].iter().any(|u| {
                    u.anchor != n.anchor
                        && u.reads
                            .reach
                            .iter()
                            .any(|r| n.reads.needed.iter().any(|m| m.overlaps(*r)))
                });
                drawn_above
                    || n.reads
                        .reach
                        .iter()
                        .any(|r| scene.left_out_below(n.anchor, layout(*r, area.loc, scale)))
            })
            .collect();
        stacked
            .into_iter()
            .zip(own)
            .filter_map(|(n, own)| own.then_some(n))
            .collect()
    }

    fn update_beneath(
        &self,
        renderer: &mut GlesRenderer,
        scene: &DeskScene,
        output: &Output,
        clear: Color32F,
        own: &[Stacked],
    ) {
        let (Some(area), Some(mode)) = (reprisescene::output_rect(output), output.current_mode())
        else {
            return;
        };
        let seen = output.current_transform().transform_size(mode.size);
        let scale = output.current_scale().fractional_scale();
        let name = output.name();
        let pass = self.pass.get();
        let mut beneath = self.beneath.borrow_mut();
        let mut used = Vec::new();
        let now = self.now();
        let d = reprisefx::blur::backdrop_downscale(scale);
        let s = &pass.settings;
        let f = held_texel(s, scale);
        let whole = Rectangle::from_size(seen);
        for n in own {
            let (glass, anchor, reads) = (n.glass.clone(), n.anchor, &n.reads);
            let held = n.held.map_or(whole, |r| {
                let r = shrunk(r, f);
                let r = Rectangle::new(r.loc.upscale(f), r.size.upscale(f));
                r.intersection(whole).unwrap_or(r)
            });
            let key = (name.clone(), Rc::as_ptr(&glass));
            let moved = match beneath.get(&key) {
                Some(b) if b.place == n.place => b.moved,
                Some(_) => Some(now),
                None => None,
            };
            let others = (beneath.iter())
                .filter(|(k, b)| k.0 == name && **k != key && b.output_sized(now))
                .count();
            let whole_sized = output_sized(moved, now, others);
            let holds = if whole_sized { whole } else { held };
            if beneath.get(&key).is_none_or(|b| {
                b.backdrop.key != OutputBackdrop::key(holds.size, scale)
                    || b.backdrop.within.is_some() != whole_sized
            }) {
                let Some(backdrop) = OutputBackdrop::new(renderer, holds, scale, &name) else {
                    continue;
                };
                // A new picture: the glass draws whole from it once.
                glass.refresh();
                match beneath.get_mut(&key) {
                    Some(b) => b.backdrop = backdrop,
                    None => {
                        let glass = Rc::downgrade(&glass);
                        let reuse = Reuse::default();
                        beneath.insert(
                            key.clone(),
                            Beneath {
                                backdrop,
                                glass,
                                reuse,
                                place: n.place,
                                moved,
                            },
                        );
                    }
                }
            }
            let Some(b) = beneath.get_mut(&key) else {
                continue;
            };
            (b.place, b.moved) = (n.place, moved);
            // A feed-sized backdrop of glass moved at the same size keeps its textures: the
            // tracker sees every element move.
            b.backdrop.area = holds;
            let cut = shrunk(held, d);
            let view = View::new(area, scale / f64::from(d));
            self.drawing_beneath.set(Some(d));
            let below = (scene.elements_below(renderer, anchor, &view).into_iter())
                .map(|e| Shared(Rc::new(e)));
            let elements: Vec<Private> = match whole_sized {
                true => below.map(Private::Whole).collect(),
                false => below
                    .filter_map(|e| CropRenderElement::from_element(e, view.scale, cut))
                    .map(|e| {
                        let to = Point::from((-cut.loc.x, -cut.loc.y));
                        Private::Moved(RelocateRenderElement::from_element(
                            e,
                            to,
                            Relocate::Relative,
                        ))
                    })
                    .collect(),
            };
            self.drawing_beneath.set(None);
            b.backdrop.within = whole_sized.then(|| vec![cut]);
            if let Some(source) = self.redraw(
                renderer,
                &mut b.backdrop,
                &elements,
                clear,
                output,
                &reads.needed,
            ) {
                b.reuse.drawn(now);
                self.own.borrow_mut().push((glass, source));
                used.push(key);
            }
        }
        beneath.retain(|k, b| k.0 != name || used.contains(k) || b.kept(now));
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.clock.get() {
            return now;
        }
        Instant::now()
    }

    /// Drop the private backdrops on `output` its glass did not draw from in the last update:
    /// the output stopped rendering, so no drag resumes them soon.
    pub fn output_stopped(&self, output: &Output) {
        let name = output.name();
        (self.beneath.borrow_mut()).retain(|(o, _), b| *o != name || b.reuse.in_use());
    }

    /// Drop `output`'s backdrop and the private backdrops on it.
    pub fn output_removed(&self, output: &Output) {
        let name = output.name();
        self.backdrops.borrow_mut().remove(&name);
        (self.beneath.borrow_mut()).retain(|(o, _), _| *o != name);
    }

    fn redraw<E: RenderElement<GlesRenderer>>(
        &self,
        renderer: &mut GlesRenderer,
        b: &mut OutputBackdrop,
        elements: &[E],
        clear: Color32F,
        output: &Output,
        needed: &[Rectangle<i32, Physical>],
    ) -> Option<Source> {
        let name = output.name();
        let mode = output.current_mode()?;
        let fx = self.glass_fx(renderer)?;
        let d = reprisefx::blur::backdrop_downscale(output.current_scale().fractional_scale());
        // Without a capturing element the damage is known before drawing, so the picture's blur
        // can draw the backdrop inside its own frame.
        let inside = !elements.iter().any(Element::is_framebuffer_effect);
        // keep_within counts every texel it names as drawn, which only the blur's own frame does.
        debug_assert!(inside || b.within.is_none());
        let age = usize::from(b.drawn && (!inside || b.clear == Some(clear)));
        let rendered = match inside {
            true => b
                .tracker
                .damage_output(age, elements)
                .map(|(damage, _)| damage.cloned().unwrap_or_default())
                .map_err(|e| format!("{e:?}")),
            false => renderer
                .bind(&mut b.texture)
                .map_err(|e| e.to_string())
                .and_then(|mut fb| {
                    b.tracker
                        .render_output(renderer, &mut fb, age, elements, clear)
                        .map(|r| r.damage.cloned().unwrap_or_default())
                        .map_err(|e| format!("{e:?}"))
                }),
        };
        let damage = match rendered {
            Ok(damage) => damage,
            Err(e) => {
                log::warn!("glass: the backdrop of {name} did not render: {e}");
                b.drawn = false;
                return None;
            }
        };
        let damage = match &b.within {
            Some(cuts) => keep_within(&mut b.kept, cuts, &damage, age > 0),
            None => damage,
        };
        b.drawn = true;
        b.clear = Some(clear);
        let at = b.area.loc;
        let changed: Vec<Rectangle<i32, Physical>> = damage
            .iter()
            .map(|r| {
                Rectangle::new(
                    (at.x + r.loc.x * d, at.y + r.loc.y * d).into(),
                    (r.size.w * d, r.size.h * d).into(),
                )
            })
            .collect();
        b.picture.place(Some(b.area));
        let pass = self.pass.get();
        let update = Update {
            backdrop: &b.texture,
            changed: &changed,
            settings: &pass.settings,
            quality: pass.quality,
            output: output.current_transform().transform_size(mode.size),
            scale: output.current_scale().fractional_scale(),
            hold: pass.hold.keeps(),
            needed: Some(needed),
        };
        let view = Scale::from(f64::from_bits(b.key.1) / f64::from(d));
        let mut draw = |frame: &mut GlesFrame<'_, '_>| {
            draw_damaged(frame, elements, view, &damage, clear, None)
        };
        let draw: Option<reprisefx::Drawing<'_>> =
            (inside && !damage.is_empty()).then_some(&mut draw);
        if let Err(e) = b.picture.update_drawing(renderer, &fx, &update, draw) {
            log::warn!("glass: the backdrop of {name} did not blur: {e}");
            b.drawn = false;
            return None;
        }
        b.needed = needed.to_vec();
        b.picture.source()
    }

    /// Update `output`'s backdrop for a screen frame whose asks changed what lies under glass at
    /// `under`: a held blur and a frame only programs asked for, drawing where no glass reads, show
    /// the pictures as they stand.
    pub fn update_screen_backdrop(
        &self,
        renderer: &mut GlesRenderer,
        scene: &DeskScene,
        output: &Output,
        clear: Color32F,
        wanted: bool,
        under: Under,
    ) {
        let name = output.name();
        if wanted {
            self.find_unseen(scene, output);
        }
        let mut uncovers = false;
        if let Some(b) = self.backdrops.borrow_mut().get_mut(&name) {
            uncovers = self.uncovers(scene, b);
            b.hidden &= !uncovers;
        }
        if uncovers {
            // Glass that shows again shows its blur as it is now.
            let mut pass = self.pass.get();
            pass.hold = Hold::No;
            self.pass.set(pass);
        }
        let pass = self.pass.get();
        let same = |b: &OutputBackdrop| {
            let seen = pass.output;
            let scale = output.current_scale().fractional_scale();
            b.key == OutputBackdrop::key(seen, scale)
                && b.look == Some((pass.settings, pass.quality))
        };
        // An output that shows no glass gives its backdrop back in an update.
        let d = reprisefx::blur::backdrop_downscale(output.current_scale().fractional_scale());
        let cell = cell(pass.output, d);
        let outlived = |b: &OutputBackdrop| b.hidden && b.area != cell && b.settled(self.now());
        if wanted
            && let Some(b) = self.backdrops.borrow_mut().get_mut(&name)
            && !outlived(b)
            && (b.hidden
                || (pass.hold.keeps() && b.drawn && same(b) && self.holds_reads(scene, output, b)))
        {
            // A held blur shows the picture as it was, so its backdrops need no drawing either.
            if let (false, Hold::Keep(under)) = (b.hidden, pass.hold) {
                match under {
                    Under::Anywhere => b.skipped = true,
                    Under::Within(d) => match self.readers(scene, output, d) {
                        Readers::Other => b.skipped = true,
                        Readers::Own => b.owed = true,
                        Readers::Nobody => {}
                    },
                    Under::Nothing => {}
                }
            }
            self.show_pictures(&name, b);
            return;
        }
        if wanted
            && let Under::Within(d) = under
            && let Some(b) = self.backdrops.borrow().get(&name)
            && !b.hidden
            && !uncovers
            && b.drawn
            && same(b)
            && !self.owes_blur(&name, b)
            && self.readers(scene, output, d) == Readers::Nobody
            && self.reads_drawn(scene, output, b)
        {
            self.show_pictures(&name, b);
            return;
        }
        self.update_backdrop(renderer, scene, output, clear, wanted);
    }

    /// Whether an update of the output named `name` (its backdrop `b`) is owed a blur: a held
    /// frame left a change unblurred where glass reads, or a catch-up waits for it.
    fn owes_blur(&self, name: &str, b: &OutputBackdrop) -> bool {
        b.skipped
            || b.owed
            || b.catching_up
            || b.picture.is_stale()
            || (self.beneath.borrow().iter())
                .any(|((o, _), p)| o == name && p.reuse.in_use() && p.backdrop.picture.is_stale())
            || (self.glasses.borrow().iter())
                .filter_map(Weak::upgrade)
                .any(|g| g.is_stale())
    }

    /// Whether each glass shown on `output` reads, where it is now, only what the last update of
    /// its backdrop (`b`, the output's, or its own) drew: none moved past it or is new.
    fn reads_drawn(&self, scene: &DeskScene, output: &Output, b: &OutputBackdrop) -> bool {
        let beneath = self.beneath.borrow();
        (self.reads_now(scene, output, &beneath).iter()).all(|(own, reads)| {
            let held = own
                .as_ref()
                .map_or(&b.needed, |k| &beneath[k].backdrop.needed);
            (reads.needed.iter()).all(|r| r.subtract_rects(held.iter().copied()).is_empty())
        })
    }

    /// Whether `b`, the backdrop of `output`, holds all that the glass drawing from it reads now.
    fn holds_reads(&self, scene: &DeskScene, output: &Output, b: &OutputBackdrop) -> bool {
        b.area.size == self.pass.get().output
            || (self.reads_now(scene, output, &self.beneath.borrow()).iter()).all(|(own, reads)| {
                own.is_some() || reads.needed.iter().all(|r| b.area.contains_rect(*r))
            })
    }

    /// As `update_screen_backdrop`, for a frame that copies `output` (a capture, a mirror): what
    /// the screen's glass owes its own window's program (`owes`) stays owed, as the screen
    /// showed none of it.
    pub fn update_copy_backdrop(
        &self,
        renderer: &mut GlesRenderer,
        scene: &DeskScene,
        output: &Output,
        clear: Color32F,
        wanted: bool,
    ) {
        let name = output.name();
        let owed = (self.backdrops.borrow().get(&name)).is_some_and(|b| b.owed);
        self.update_screen_backdrop(renderer, scene, output, clear, wanted, Under::Anywhere);
        if let Some(b) = self.backdrops.borrow_mut().get_mut(&name) {
            b.owed |= owed;
        }
    }

    /// Have the frame begun for the output named `name` draw its glass from `b`'s picture and the
    /// private ones its glass drew from, as they stand.
    fn show_pictures(&self, name: &str, b: &OutputBackdrop) {
        self.drop_idle(name);
        *self.source.borrow_mut() = b.picture.source();
        let mut own = self.own.borrow_mut();
        for ((o, _), b) in self.beneath.borrow().iter() {
            if let (true, Some(g), Some(s)) = (
                *o == name && b.reuse.in_use(),
                b.glass.upgrade(),
                b.backdrop.picture.source(),
            ) {
                own.push((g, s));
            }
        }
    }

    /// Whether the screen frame begun for `output` trails ([`trails`]): only while the dragged
    /// window shows on it (`dragged`) or did at its last frame, so other outputs draw changes once.
    /// Call once per screen frame: it records `dragged` for the next one.
    pub fn trails_on(&self, output: &Output, dragged: bool) -> bool {
        let pass = self.pass.get();
        let mut backdrops = self.backdrops.borrow_mut();
        let Some(b) = backdrops.get_mut(&output.name()) else {
            return false;
        };
        let was = std::mem::replace(&mut b.dragged, dragged);
        trails(pass.quality, pass.hold) && (dragged || was)
    }

    /// Have the frame begun for `output` draw its glass from the pictures as they stand
    /// ([`GlassCtx::trails_on`]); false when they were made for another size, scale or `[glass]`
    /// settings, when its glass is all hidden, or when glass now reads past what the last update
    /// drew (a window moved further than the lead, glass that is new).
    pub fn show_last(&self, scene: &DeskScene, output: &Output) -> bool {
        let name = output.name();
        let pass = self.pass.get();
        let scale = output.current_scale().fractional_scale();
        self.find_unseen(scene, output);
        let backdrops = self.backdrops.borrow();
        let Some(b) = backdrops.get(&name) else {
            return false;
        };
        let fits = !b.hidden
            && !self.uncovers(scene, b)
            && b.drawn
            && b.key == OutputBackdrop::key(pass.output, scale)
            && b.look.is_some_and(|(s, _)| s == pass.settings)
            && self.reads_drawn(scene, output, b);
        if fits {
            self.show_pictures(&name, b);
        }
        fits
    }

    /// After a `show_last` frame: update the pictures for the next one. True when a change lies
    /// where glass reads now, so a frame should show it.
    pub fn update_late(
        &self,
        renderer: &mut GlesRenderer,
        scene: &DeskScene,
        output: &Output,
        clear: Color32F,
    ) -> bool {
        if (self.backdrops.borrow().get(&output.name())).is_none_or(|b| b.hidden) {
            return false;
        }
        let before = self.shown_versions();
        self.own.borrow_mut().clear();
        self.update_backdrop(renderer, scene, output, clear, true);
        // Start the GPU on it while the frame waits for its flip, not with the next frame.
        // SAFETY: the context is current inside `with_context`.
        let _ = renderer.with_context(|gl| unsafe { gl.Flush() });
        self.reads_changed(scene, output, &before)
    }

    /// The pictures the frame being built draws from and how far each had changed.
    fn shown_versions(&self) -> HashMap<u64, CommitCounter> {
        let source = self.source.borrow();
        let own = self.own.borrow();
        (source.iter().chain(own.iter().map(|(_, s)| s)))
            .map(Source::version)
            .collect()
    }

    /// Whether glass shown on `output` reads, where it is now, a change to its picture since
    /// `before`; a picture `before` lacks, or a backdrop that failed to draw, counts as changed.
    /// The retry frame then draws fresh: `show_last` needs a drawn backdrop, so a lasting GL
    /// error asks no frame after it.
    fn reads_changed(
        &self,
        scene: &DeskScene,
        output: &Output,
        before: &HashMap<u64, CommitCounter>,
    ) -> bool {
        let backdrops = self.backdrops.borrow();
        let Some(b) = backdrops.get(&output.name()) else {
            return false;
        };
        let beneath = self.beneath.borrow();
        (self.reads_now(scene, output, &beneath).iter()).any(|(own, reads)| {
            let backdrop = match own {
                Some(k) => &beneath[k].backdrop,
                None => b,
            };
            let Some(source) = backdrop.picture.source().filter(|_| backdrop.drawn) else {
                return true;
            };
            let (id, _) = source.version();
            match before.get(&id).and_then(|&c| source.changed_since(c)) {
                Some(changed) => {
                    (changed.iter()).any(|c| reads.needed.iter().any(|n| n.overlaps(*c)))
                }
                None => true,
            }
        })
    }

    /// What each glass drawn on `output` reads where it is now, the lead aside, with the private
    /// backdrop it draws from (`beneath`'s key); None draws from the output's.
    fn reads_now(
        &self,
        scene: &DeskScene,
        output: &Output,
        beneath: &HashMap<BeneathKey, Beneath>,
    ) -> Vec<(Option<BeneathKey>, Reads)> {
        let (Some(area), Some(mode)) = (reprisescene::output_rect(output), output.current_mode())
        else {
            return Vec::new();
        };
        let seen = output.current_transform().transform_size(mode.size);
        let scale = output.current_scale().fractional_scale();
        let name = output.name();
        let pass = Pass {
            lead: 0,
            ..self.pass.get()
        };
        let reads = self.reads_where(scene, area, seen, scale, &pass, |n| self.sees(n));
        (reads.into_iter())
            .map(|(glass, reads)| {
                let key = (name.clone(), glass);
                let own = beneath.get(&key).is_some_and(|p| p.reuse.in_use());
                (own.then_some(key), reads)
            })
            .collect()
    }

    /// Note whether the screen frame drawing `elements` shows any of the output's glass. True when
    /// glass shows again after frames that hid it all; the caller then rebuilds the elements.
    pub fn settle<E: Element>(&self, output: &Output, elements: &[E], scale: Scale<f64>) -> bool {
        let mut backdrops = self.backdrops.borrow_mut();
        let Some(b) = backdrops.get_mut(&output.name()) else {
            return false;
        };
        let shown = shows_glass(&self.made.borrow(), elements, scale);
        let resumed = b.hidden && shown;
        b.hidden = !shown;
        if resumed {
            let mut pass = self.pass.get();
            pass.hold = Hold::No;
            self.pass.set(pass);
            self.made.borrow_mut().clear();
        }
        resumed
    }

    pub fn any_stale(&self) -> bool {
        let backdrops = self.backdrops.borrow();
        let shown = |o: &String| backdrops.get(o).is_some_and(|b| !b.hidden);
        backdrops
            .values()
            .any(|b| !b.hidden && (b.skipped || b.picture.is_stale()))
            || self
                .beneath
                .borrow()
                .iter()
                .any(|((o, _), b)| shown(o) && b.reuse.in_use() && b.backdrop.picture.is_stale())
            || self
                .glasses
                .borrow()
                .iter()
                .filter_map(Weak::upgrade)
                .any(|g| g.is_stale())
    }

    /// What a capture of `output` keeps of the last blur: what its screen's last frame held,
    /// still waiting for the next blur, it holds too.
    pub fn capture_hold(&self, output: &Output) -> Hold {
        let held = (self.backdrops.borrow().get(&output.name())).is_some_and(|b| b.skipped);
        match held {
            true => Hold::Keep(Under::Anywhere),
            false => Hold::No,
        }
    }

    /// Whether a held frame left `output`'s glass behind its own window's program.
    pub fn owes(&self, output: &Output) -> bool {
        (self.backdrops.borrow().get(&output.name())).is_some_and(|b| !b.hidden && b.owed)
    }

    /// As `owes`, settling the debt: the caller asks the frame that blurs.
    pub fn take_owed(&self, output: &Output) -> bool {
        let owes = self.owes(output);
        if let Some(b) = self.backdrops.borrow_mut().get_mut(&output.name()) {
            b.owed = false;
            b.catching_up |= owes;
        }
        owes
    }

    pub fn refresh_stale(&self) -> bool {
        let mut any = false;
        let mut backdrops = self.backdrops.borrow_mut();
        for b in backdrops.values_mut() {
            if !b.hidden && (b.skipped || b.picture.is_stale()) {
                b.skipped = false;
                b.picture.refresh();
                any = true;
            }
        }
        for ((o, _), b) in self.beneath.borrow_mut().iter_mut() {
            let shown = backdrops.get(o).is_some_and(|b| !b.hidden);
            if shown && b.reuse.in_use() && b.backdrop.picture.is_stale() {
                b.backdrop.picture.refresh();
                any = true;
            }
        }
        let mut glasses = self.glasses.borrow_mut();
        glasses.retain(|g| g.strong_count() > 0);
        for g in glasses.iter().filter_map(Weak::upgrade) {
            if g.is_stale() {
                g.refresh();
                any = true;
            }
        }
        any
    }
}

/// Whether any of the glass elements `made` shows among `elements`; one not among them (drawn into
/// another picture) counts as shown.
fn shows_glass<E: Element>(made: &[Id], elements: &[E], scale: Scale<f64>) -> bool {
    let mut opaque: Vec<Rectangle<i32, Physical>> = Vec::new();
    let mut found = 0;
    for e in elements {
        let geometry = e.geometry(scale);
        if made.contains(e.id()) {
            if !geometry.subtract_rects(opaque.iter().copied()).is_empty() {
                return true;
            }
            found += 1;
        }
        opaque.extend(e.opaque_regions(scale).into_iter().map(|mut r| {
            r.loc += geometry.loc;
            r
        }));
    }
    found < made.len()
}

/// The per-element caches of the framebuffer effects a stream of frames draws, as the damage
/// tracker keeps them.
pub(crate) type Effects = HashMap<Id, UserDataMap>;

/// `elements` (front to back) drawn where `damage` lies into the frame's draw binding, as the
/// damage tracker draws them: hidden parts skipped, the clear under no opaque region. With
/// `effects`, a framebuffer effect the damage reaches captures the frame beneath it first, and no
/// opaque region hides anything, as what lies under one may be what the effect reads; the caller
/// has grown `damage` to cover each such effect whole.
pub(crate) fn draw_damaged<E: RenderElement<GlesRenderer>>(
    frame: &mut GlesFrame<'_, '_>,
    elements: &[E],
    scale: Scale<f64>,
    damage: &[Rectangle<i32, Physical>],
    clear: Color32F,
    mut effects: Option<&mut Effects>,
) -> Result<(), GlesError> {
    let output = Rectangle::from_size(frame.output_size());
    let captures = effects.is_some()
        && elements.iter().any(|e| {
            let geometry = e.geometry(scale);
            e.is_framebuffer_effect() && damage.iter().any(|d| d.overlaps(geometry))
        });
    let mut opaque: Vec<Rectangle<i32, Physical>> = Vec::new();
    let mut shown = Vec::new();
    for e in elements {
        let geometry = e.geometry(scale);
        let Some(visible) = geometry.intersection(output) else {
            continue;
        };
        if visible.subtract_rects(opaque.iter().copied()).is_empty() {
            continue;
        }
        let parts: Vec<_> = damage
            .iter()
            .filter_map(|d| d.intersection(geometry))
            .collect();
        let parts = Rectangle::subtract_rects_many_in_place(parts, opaque.iter().copied());
        let start = opaque.len();
        if !captures {
            opaque.extend(
                e.opaque_regions(scale)
                    .into_iter()
                    .map(|mut r| {
                        r.loc += geometry.loc;
                        r
                    })
                    .filter_map(|r| r.intersection(output)),
            );
        }
        shown.push((e, geometry, parts, start..opaque.len()));
    }
    let cleared = Rectangle::subtract_rects_many_in_place(damage.to_vec(), opaque.iter().copied());
    frame.clear(clear, &cleared)?;
    for (e, geometry, mut parts, own) in shown.into_iter().rev() {
        if parts.is_empty() {
            continue;
        }
        let local = |mut r: Rectangle<i32, Physical>| {
            r.loc -= geometry.loc;
            r
        };
        parts.iter_mut().for_each(|r| *r = local(*r));
        let own: Vec<_> = opaque[own].iter().map(|r| local(*r)).collect();
        let cache = match effects.as_deref_mut() {
            Some(effects) if e.is_framebuffer_effect() => {
                let cache = effects.entry(e.id().clone()).or_default();
                e.capture_framebuffer(frame, e.src(), geometry, cache)?;
                Some(&*cache)
            }
            _ => None,
        };
        e.draw(frame, e.src(), geometry, &parts, &own, cache)?;
    }
    Ok(())
}

impl OutputBackdrop {
    /// The key of a backdrop holding `size` output pixels.
    fn key(size: Size<i32, Physical>, scale: f64) -> (Size<i32, Physical>, u64) {
        (size, scale.to_bits())
    }

    /// Whether no glass has needed all it holds for a while ([`SPREAD_IDLE`]).
    fn settled(&self, now: Instant) -> bool {
        (self.spread).is_none_or(|t| now.saturating_duration_since(t) > SPREAD_IDLE)
    }

    /// A backdrop holding `area` of the output, output pixels.
    fn new(
        renderer: &mut GlesRenderer,
        area: Rectangle<i32, Physical>,
        scale: f64,
        name: &str,
    ) -> Option<OutputBackdrop> {
        let key = OutputBackdrop::key(area.size, scale);
        let d = reprisefx::blur::backdrop_downscale(scale);
        let size: Size<i32, Physical> =
            ((area.size.w + d - 1) / d, (area.size.h + d - 1) / d).into();
        let view = scale / f64::from(d);
        let texture: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, (size.w, size.h).into())
            .map_err(|e| log::warn!("glass: no backdrop for {name}: {e}"))
            .ok()?;
        Some(OutputBackdrop {
            texture,
            tracker: OutputDamageTracker::new(size, view, Transform::Normal),
            key,
            area,
            drawn: false,
            picture: Picture::new(),
            hidden: false,
            look: None,
            needed: Vec::new(),
            unseen: Vec::new(),
            skipped: false,
            owed: false,
            catching_up: false,
            clear: None,
            within: None,
            kept: Vec::new(),
            dragged: false,
            spread: None,
        })
    }
}

/// The disjoint texels a backdrop drawn only within `cuts` draws this update: `damage` there and
/// what of `cuts` it did not keep (all of them when not `current`). Updates `kept` to match.
fn keep_within(
    kept: &mut Vec<Rectangle<i32, Physical>>,
    cuts: &[Rectangle<i32, Physical>],
    damage: &[Rectangle<i32, Physical>],
    current: bool,
) -> Vec<Rectangle<i32, Physical>> {
    let before = match current {
        true => std::mem::take(kept),
        false => Vec::new(),
    };
    let fresh = Rectangle::subtract_rects_many_in_place(cuts.to_vec(), before.iter().copied());
    let changed = (damage.iter())
        .flat_map(|r| cuts.iter().filter_map(|c| r.intersection(*c)))
        .collect();
    let mut draw = Rectangle::subtract_rects_many_in_place(changed, fresh.iter().copied());
    draw.extend(fresh);
    draw.retain(|r| !r.is_empty());
    let mut still =
        Rectangle::subtract_rects_many_in_place(before, damage.iter().chain(cuts).copied());
    if still.len() >= KEPT_PIECES {
        still.clear();
    }
    still.extend_from_slice(cuts);
    *kept = still;
    draw
}

#[derive(Debug, PartialEq)]
struct Reads {
    needed: Vec<Rectangle<i32, Physical>>,
    reach: Vec<Rectangle<i32, Physical>>,
    /// Each of `reach` grown by the blur's reach again: what a backdrop must hold for the glass,
    /// a frame's ring and not its client's middle.
    feeds: Vec<Rectangle<i32, Physical>>,
    /// The bounds of `feeds`; None for glass off the output.
    feed: Option<Rectangle<i32, Physical>>,
}

impl Reads {
    fn of(
        pane: &Pane,
        at: Point<f64, Physical>,
        seen: Size<i32, Physical>,
        scale: f64,
        pass: &Pass,
    ) -> Reads {
        let s = &pass.settings;
        let to = |r: Rect| physical(r, at, Scale::from(scale));
        let holes: Vec<_> = pane.holes.iter().map(|&h| to(h)).collect();
        let (texel, blur) = (
            reprisefx::blur::texel(s.blur, s.material, pass.quality, scale),
            reprisefx::blur::reach(s.blur, s.material, pass.quality, scale),
        );
        let keep = match pane.holes.is_empty() {
            true => 0,
            false => reprisefx::blur::keep_reach(s.blur, s.material, pass.quality, scale),
        };
        let output = Rectangle::from_size(seen);
        let mut out = Reads {
            needed: Vec::new(),
            reach: Vec::new(),
            feeds: Vec::new(),
            feed: None,
        };
        for shape in &pane.shapes {
            let r = to(shape.rect);
            let past =
                Lens::new(s.material, r, seen, scale).map_or(0, |l| l.reach()) + keep + pass.lead;
            for part in r.subtract_rects(holes.iter().copied()) {
                let grow = |r: Rectangle<i32, Physical>, g: i32| {
                    Rectangle::new(
                        (r.loc.x - g, r.loc.y - g).into(),
                        (r.size.w + 2 * g, r.size.h + 2 * g).into(),
                    )
                    .intersection(output)
                };
                out.needed.extend(grow(part, past + texel));
                let reach = grow(part, past + blur);
                out.reach.extend(reach);
                out.feeds.extend(reach.and_then(|r| grow(r, blur)));
            }
        }
        out.feed = out.feeds.iter().copied().reduce(|a, b| a.merge(b));
        out
    }
}

/// How far past what glass reads a pass of `quality` keeps its backdrop and picture
/// ([`Pass::lead`]), physical pixels.
fn lead(quality: Quality, scale: f64) -> i32 {
    match quality {
        Quality::Coarse => (f64::from(LATE_LEAD) * scale).ceil() as i32,
        Quality::Full => 0,
    }
}

/// What a private backdrop of `pane`'s glass holds, given what it reads in `pass` (`reads`): its
/// feed at both qualities with `fast_drag`, so a drag's start and end keep the backdrop's size and
/// textures.
fn held_feed(
    pane: &Pane,
    at: Point<f64, Physical>,
    seen: Size<i32, Physical>,
    scale: f64,
    pass: &Pass,
    reads: &Reads,
) -> Option<Rectangle<i32, Physical>> {
    if !pass.settings.fast_drag {
        return reads.feed;
    }
    let quality = match pass.quality {
        Quality::Full => Quality::Coarse,
        Quality::Coarse => Quality::Full,
    };
    let other = Pass {
        quality,
        lead: lead(quality, scale),
        ..*pass
    };
    let feeds = [reads.feed, Reads::of(pane, at, seen, scale, &other).feed];
    feeds.into_iter().flatten().reduce(|a, b| a.merge(b))
}

/// What the output's backdrop keeps for `pane`'s glass, so that it holds still through what does not
/// move the glass far: its feed at both qualities (a drag on another output is coarse here too), and
/// for glass partly off the output (a hidden bar) also once it has slid in.
fn room(
    pane: &Pane,
    at: Point<f64, Physical>,
    seen: Size<i32, Physical>,
    scale: f64,
    pass: &Pass,
) -> Option<Rectangle<i32, Physical>> {
    let size = pane.extent().to_f64().to_physical(scale);
    let onto = |v: f64, len: f64, most: i32| v.min(f64::from(most) - len).max(0.0);
    let slid = Point::from((onto(at.x, size.w, seen.w), onto(at.y, size.h, seen.h)));
    ([at, slid].into_iter())
        .filter_map(|at| {
            let reads = Reads::of(pane, at, seen, scale, pass);
            held_feed(pane, at, seen, scale, pass, &reads)
        })
        .reduce(|a, b| a.merge(b))
}

/// The coarsest texel, output pixels, of glass drawn with `s` at `scale` at either quality: a
/// private backdrop's origin on it lies on the blur's texel grid at both.
fn held_texel(s: &Settings, scale: f64) -> i32 {
    let at = |q| reprisefx::blur::texel(s.blur, s.material, q, scale);
    match s.fast_drag {
        true => at(Quality::Full).max(at(Quality::Coarse)),
        false => at(Quality::Full),
    }
}

/// What `pane` reads beneath it at `scale`, pane-local and logical: each shape's part outside the
/// holes grown by what its picture's texels read (one texel, then the blur's reach) at either
/// quality, the lens's reach, the lookups' move out from the first hole and the pass's lead, a pixel
/// more for rounding.
fn reads_beneath(pane: &Pane, pass: &Pass, scale: f64) -> Vec<Rectangle<i32, Logical>> {
    let s = &pass.settings;
    let blur = [Quality::Full, Quality::Coarse]
        .map(|q| {
            let keep = match pane.holes.is_empty() {
                true => 0,
                false => reprisefx::blur::keep_reach(s.blur, s.material, q, scale),
            };
            reprisefx::blur::reach(s.blur, s.material, q, scale)
                + reprisefx::blur::texel(s.blur, s.material, q, scale)
                + keep
        })
        .into_iter()
        .max()
        .unwrap_or(0);
    let logical = |r: Rect| Rectangle::new((r.x, r.y).into(), (r.width, r.height).into());
    let holes: Vec<Rectangle<i32, Logical>> = pane.holes.iter().map(|&h| logical(h)).collect();
    (pane.shapes.iter())
        .flat_map(|shape| {
            let r = physical(shape.rect, Point::default(), Scale::from(scale));
            let bend = Lens::new(s.material, r, pass.output, scale).map_or(0, |l| l.reach());
            let g = (f64::from(blur + bend + pass.lead) / scale).ceil() as i32 + 1;
            (logical(shape.rect).subtract_rects(holes.iter().copied()))
                .into_iter()
                .map(move |p| {
                    Rectangle::new(
                        (p.loc.x - g, p.loc.y - g).into(),
                        (p.size.w + 2 * g, p.size.h + 2 * g).into(),
                    )
                })
        })
        .collect()
}

fn layout(
    r: Rectangle<i32, Physical>,
    origin: Point<i32, Logical>,
    scale: f64,
) -> Rectangle<i32, Logical> {
    let x0 = (f64::from(r.loc.x) / scale).floor() as i32;
    let y0 = (f64::from(r.loc.y) / scale).floor() as i32;
    let x1 = (f64::from(r.loc.x + r.size.w) / scale).ceil() as i32;
    let y1 = (f64::from(r.loc.y + r.size.h) / scale).ceil() as i32;
    Rectangle::new(origin + Point::from((x0, y0)), (x1 - x0, y1 - y0).into())
}

/// The layer entry `node` belongs to: its ancestor right under a layer tree; None for a node under
/// no layer.
pub fn anchor(scene: &DeskScene, node: NodeId) -> Option<NodeId> {
    let root = scene.root();
    let mut id = node;
    loop {
        let parent = scene.parent(id)?;
        if scene.parent(parent) == Some(root) {
            return Some(id);
        }
        id = parent.into();
    }
}

pub fn wanted(config: &Config) -> bool {
    config.theme.glass().is_some() && config.glass.see_through()
}

/// Logical pixels a window may move between frames under trailing glass before the glass reads
/// past what the last update drew (`Pass::lead`).
pub const LATE_LEAD: i32 = 64;

/// The drag and hold half of whether a screen frame trails, which [`GlassCtx::trails_on`] applies
/// per output: during a `fast_drag` drag, unless `blur_rate` holds the blur.
fn trails(quality: Quality, hold: Hold) -> bool {
    quality == Quality::Coarse && hold == Hold::No
}

/// Whether the window or dialog a drag moves or sizes (its scene tree, `dragged`) shows on
/// `output` ([`GlassCtx::trails_on`]).
pub fn drag_shows_on(scene: &DeskScene, dragged: Option<TreeId>, output: &Output) -> bool {
    dragged.is_some_and(|t| scene.outputs_of(t).contains(output))
}

pub fn quality(interaction: &Interaction, settings: &Settings) -> Quality {
    let dragging = matches!(
        interaction,
        Interaction::Move { .. } | Interaction::Resize { .. } | Interaction::DialogMove { .. }
    );
    reprisefx::blur::quality(dragging, settings.fast_drag)
}

/// The scene tree of the window or dialog a drag that [`quality`] counts moves or sizes.
pub fn dragged_tree(state: &State) -> Option<TreeId> {
    match state.interaction {
        Interaction::Move { window, .. } | Interaction::Resize { window, .. } => {
            state.win(window).map(|w| w.tree)
        }
        Interaction::DialogMove { index, .. } => state.dialogs.views.get(index).map(|v| v.tree()),
        _ => None,
    }
}

/// The outputs whose glass a change of blur quality redraws: those at a scale where the coarse
/// blur differs from the full one.
pub fn requality_outputs(scene: &DeskScene, settings: &Settings) -> Vec<Output> {
    let differs = |o: &&Output| {
        let scale = o.current_scale().fractional_scale();
        let texel = |q| reprisefx::blur::texel(settings.blur, settings.material, q, scale);
        texel(Quality::Coarse) != texel(Quality::Full)
    };
    scene.outputs().iter().filter(differs).cloned().collect()
}

pub fn leave_out(scene: &mut DeskScene, node: impl Into<NodeId>) {
    scene.set_in_backdrop(node, false);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneShape {
    pub rect: Rect,
    /// The style's corner table: entry `i` is how many pixels row `i` from the top or bottom loses
    /// on each side; empty for square corners.
    pub corner: &'static [i32],
    pub square_bottom: bool,
    pub square_top: bool,
    pub square_left: bool,
    pub square_right: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    /// The glass. Shapes must not overlap: each draws on its own.
    pub shapes: Vec<PaneShape>,
    pub holes: Vec<Rect>,
}

impl Pane {
    fn extent(&self) -> Size<i32, Logical> {
        let (w, h) = self.shapes.iter().fold((0, 0), |(w, h), s| {
            (w.max(s.rect.right()), h.max(s.rect.bottom()))
        });
        (w, h).into()
    }
}

pub fn frame_pane(geom: &FrameGeometry, corner: &'static [i32], maximized: bool) -> Pane {
    Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(0, 0, geom.total.0, geom.total.1),
            corner: if maximized { &[] } else { corner },
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        }],
        holes: vec![geom.client],
    }
}

pub fn sheet_pane(size: (i32, i32), corner: &'static [i32]) -> Pane {
    Pane {
        shapes: vec![PaneShape {
            rect: Rect::new(0, 0, size.0, size.1),
            corner,
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        }],
        holes: vec![],
    }
}

fn flyout_pane(size: (i32, i32), border: i32, corner: &'static [i32]) -> Pane {
    let all = Rect::new(0, 0, size.0, size.1);
    Pane {
        shapes: vec![PaneShape {
            rect: all,
            corner,
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        }],
        holes: vec![all.inset(border)],
    }
}

pub fn flyout_glass(config: &Config, size: (i32, i32)) -> Option<Pane> {
    let theme = &config.theme;
    reprisekit::flyout::look(theme)?;
    let g = theme.glass().filter(|_| wanted(config))?;
    Some(flyout_pane(
        size,
        reprisekit::flyout::border(theme),
        g.corner,
    ))
}

/// Show a flyout canvas with its shadow in `buffer`; only the `size` panel takes the pointer.
pub fn place_flyout(
    scene: &mut DeskScene,
    buffer: reprisescene::BufferId,
    theme: &reprisekit::theme::Theme,
    size: (i32, i32),
) {
    let m = reprisekit::flyout::margin(theme);
    scene.set_position(buffer, -m.left, -m.top);
    scene.set_input(
        buffer,
        Input::Rect(Rectangle::new((m.left, m.top).into(), size.into())),
    );
}

/// `pane`'s shapes as drawn at `scale`, with corner radii (tl, tr, br, bl): whole and rounded under
/// Molten or above scale 1, else cut into the table's rows. A corner on a square side stays square
/// in both.
pub(crate) fn drawn_shapes(pane: &Pane, material: Material, scale: f64) -> Vec<(Rect, [f32; 4])> {
    let fine = reprisekit::raster::draw_scale(scale) > 1;
    if material == Material::Molten || fine {
        return round_shapes(pane);
    }
    pane.shapes
        .iter()
        .flat_map(|s| {
            let r = s.rect;
            // Square at one end: the half of a shape twice as long that lies away from that end.
            let span = |lo: bool, hi: bool, len: i32| match (lo, hi) {
                (false, false) => Some((len, 0)),
                (true, false) => Some((2 * len, len)),
                (false, true) => Some((2 * len, 0)),
                (true, true) => None,
            };
            let across = span(s.square_left, s.square_right, r.width);
            let down = span(s.square_top, s.square_bottom, r.height);
            let (corner, (w, sx), (h, sy)) = match (across, down) {
                (Some(x), Some(y)) => (s.corner, x, y),
                _ => (&[][..], (r.width, 0), (r.height, 0)),
            };
            rounded_rects(w, h, corner)
                .into_iter()
                .filter_map(move |p| {
                    let (x0, x1) = (p.x.max(sx), p.right().min(sx + r.width));
                    let (y0, y1) = (p.y.max(sy), p.bottom().min(sy + r.height));
                    (x1 > x0 && y1 > y0).then(|| {
                        let at = Rect::new(r.x + x0 - sx, r.y + y0 - sy, x1 - x0, y1 - y0);
                        (at, [0.0; 4])
                    })
                })
        })
        .collect()
}

/// `pane`'s shapes whole, with corner radii (tl, tr, br, bl) from their tables.
fn round_shapes(pane: &Pane) -> Vec<(Rect, [f32; 4])> {
    pane.shapes
        .iter()
        .map(|s| {
            let c = corner_radius(s.corner);
            let round = |a: bool, b: bool| if a || b { 0.0 } else { c };
            let (t, b, l, r) = (s.square_top, s.square_bottom, s.square_left, s.square_right);
            (s.rect, [round(t, l), round(t, r), round(b, r), round(b, l)])
        })
        .collect()
}

/// `r` in physical pixels with each edge rounded on its own, so neighbouring rects meet without a
/// gap.
pub fn physical(
    r: Rect,
    location: Point<f64, Physical>,
    scale: Scale<f64>,
) -> Rectangle<i32, Physical> {
    let x = |v: i32| (location.x + f64::from(v) * scale.x).round() as i32;
    let y = |v: i32| (location.y + f64::from(v) * scale.y).round() as i32;
    let (x0, y0) = (x(r.x), y(r.y));
    Rectangle::new(
        (x0, y0).into(),
        (x(r.right()) - x0, y(r.bottom()) - y0).into(),
    )
}

pub struct Backdrop {
    glass: Rc<Glass>,
    /// The node, the tree it is in and its pane, which a new pane updates in place.
    node: Option<(CustomId, TreeId, Rc<RefCell<Pane>>)>,
    pane: Option<Pane>,
    surface: Rc<Cell<Surface>>,
}

impl Backdrop {
    pub fn new(ctx: &GlassCtx) -> Backdrop {
        let glass = Rc::new(Glass::new());
        ctx.glasses.borrow_mut().push(Rc::downgrade(&glass));
        Backdrop {
            glass,
            node: None,
            pane: None,
            surface: Rc::new(Cell::new(Surface::Active)),
        }
    }

    /// Whose chrome lies over the glass, for the lift of its backdrop: a focused or unfocused
    /// frame, or the taskbar. Focused until set; takes effect with the next frame drawn.
    pub fn set_surface(&self, surface: Surface) {
        self.surface.set(surface);
    }

    #[cfg(test)]
    pub fn pane(&self) -> Option<&Pane> {
        self.pane.as_ref()
    }

    pub fn set(
        &mut self,
        scene: &mut DeskScene,
        ctx: &Rc<GlassCtx>,
        tree: TreeId,
        pane: Option<Pane>,
    ) {
        if pane == self.pane {
            return;
        }
        if let (Some(p), Some((node, t, shared))) = (&pane, &self.node)
            && *t == tree
            && scene.is_alive(*node)
        {
            *shared.borrow_mut() = p.clone();
            self.pane = pane;
            return;
        }
        if let Some((node, _, _)) = self.node.take() {
            scene.destroy(node);
        }
        // Only shown glass is listed: a hidden one kept stale would ask for frames forever.
        ctx.glasses
            .borrow_mut()
            .retain(|g| !std::ptr::eq(g.as_ptr(), Rc::as_ptr(&self.glass)));
        if let Some(p) = &pane {
            // A glass kept from an earlier node blurs its first frame afresh rather than holding.
            self.glass.refresh();
            ctx.glasses.borrow_mut().push(Rc::downgrade(&self.glass));
            let shared = Rc::new(RefCell::new(p.clone()));
            let node = scene.custom_create(
                tree,
                Box::new(GlassNode {
                    ctx: ctx.clone(),
                    glass: self.glass.clone(),
                    beneath: Glass::new(),
                    pane: shared.clone(),
                    surface: self.surface.clone(),
                }),
            );
            scene.set_input(node, Input::Passthrough);
            ctx.nodes.borrow_mut().push(Placed {
                node,
                glass: Rc::downgrade(&self.glass),
                pane: shared.clone(),
            });
            self.node = Some((node, tree, shared));
        }
        self.pane = pane;
    }
}

struct GlassNode {
    ctx: Rc<GlassCtx>,
    glass: Rc<Glass>,
    /// The glass drawn into the backdrops of glass above it: its own handle, so its damage and its
    /// downscaled key stay apart from the screen's.
    beneath: Glass,
    pane: Rc<RefCell<Pane>>,
    surface: Rc<Cell<Surface>>,
}

impl CustomNode<GlesRenderer> for GlassNode {
    fn size(&self) -> Size<i32, Logical> {
        self.pane.borrow().extent()
    }

    fn in_backdrop_below(&self) -> bool {
        true
    }

    fn draws_in(&self, area: Rectangle<i32, Logical>) -> bool {
        let pane = self.pane.borrow();
        let logical = |r: Rect| Rectangle::new((r.x, r.y).into(), (r.width, r.height).into());
        let holes: Vec<Rectangle<i32, Logical>> = pane.holes.iter().map(|&h| logical(h)).collect();
        (pane.shapes.iter())
            .filter_map(|s| logical(s.rect).intersection(area))
            .any(|part| !part.subtract_rects(holes.iter().copied()).is_empty())
    }

    fn reads_beneath(&self, scale: f64) -> Option<Vec<Rectangle<i32, Logical>>> {
        let pass = self.ctx.pass.get();
        Some(reads_beneath(&self.pane.borrow(), &pass, scale))
    }

    fn elements(
        &self,
        renderer: &mut GlesRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<GlesRenderer>> {
        let Some(fx) = self.ctx.glass_fx(renderer) else {
            return Vec::new();
        };
        let pass = self.ctx.pass.get();
        let own = self.ctx.own.borrow();
        let own = own.iter().find(|(g, _)| Rc::ptr_eq(g, &self.glass));
        let shared = self.ctx.source.borrow();
        let source = own.map(|(_, s)| s).or(shared.as_ref());
        // In a backdrop beneath other glass the shapes are laid out on the output and drawn whole:
        // stepped corner rows would be half a pixel tall.
        let beneath = self.ctx.drawing_beneath.get();
        // Its picture is not kept, and the glass this backdrop is for reads none of it.
        if beneath.is_some() && self.ctx.unseen_glass(Rc::as_ptr(&self.glass)) {
            return Vec::new();
        }
        let pane = self.pane.borrow();
        let (glass, downscale, location, scale, drawn) = if let Some(d) = beneath {
            let k = f64::from(d);
            let location = location.upscale(k);
            let scale = Scale::from((scale.x * k, scale.y * k));
            (&self.beneath, d, location, scale, round_shapes(&pane))
        } else {
            let drawn = drawn_shapes(&pane, pass.settings.material, scale.x);
            (&*self.glass, 1, location, scale, drawn)
        };
        let shapes: Vec<Shape> = drawn
            .into_iter()
            .map(|(rect, radii)| Shape {
                rect: physical(rect, location, scale),
                radii: radii.map(|r| r * scale.x as f32),
            })
            .collect();
        let holes: Vec<Rectangle<i32, Physical>> = pane
            .holes
            .iter()
            .map(|&r| physical(r, location, scale))
            .collect();
        let element = glass.element(
            &fx,
            &GlassFrame {
                shapes: &shapes,
                holes: &holes,
                settings: &pass.settings,
                surface: Some(self.surface.get()),
                output: pass.output,
                screen: pass.screen,
                scale: scale.x,
                alpha,
                quality: pass.quality,
                hold: pass.hold.keeps(),
                source,
                downscale,
            },
        );
        if let (Some(e), None) = (&element, beneath) {
            self.ctx.made.borrow_mut().push(e.id().clone());
        }
        element.map(CustomElement::new).into_iter().collect()
    }
}
