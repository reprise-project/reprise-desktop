//! A live picture of one window for the task button panel (`taskpreview`),
//! Alt+Tab and the 3D switcher (`flipview`).
//!
//! Each thumb is a texture of its own (`offscreen::Target`) that the
//! window's `content` subtree is rendered into at thumbnail size, or a
//! cell of a texture shared by thumbs made together ([`State::thumbs_create`]),
//! drawn in one render: the
//! client surface, its veil while hung, and its popups without the frame (but for the frame's
//! glass under the client's blur region, laid on the colour that glass has
//! with transparency off), drawn even while the
//! window is covered, minimized or on another desktop (the subtree's own
//! and its ancestors' enabled flags are ignored). A scene buffer in the
//! host's tree shows the texture, which later renders update in place: no
//! pixels pass through the CPU.
//!
//! A framed well thumb ([`Framing::Framed`]) renders a server-decorated window whole over its
//! frame rect, into its well: `content` (none while shaded), the client glass and the frame
//! strips, each subtree's own flags ignored the same way, so a peek fading or hiding them never
//! reaches the picture. The frame's glass, its shadow and the peek's sheets stay out: the panel
//! shows through the glass and outside the frame's rounded corners.
//!
//! A whole-window thumb ([`State::whole_thumb_create`]) renders the window whole the same way,
//! at a pixel size the host picks, and hands the texture to the host's [`TextureSlot`] instead
//! of a scene buffer.
//!
//! The pictures follow the window's commits at `[previews] fps` at most
//! (100 ms by default): a commit or a change of its hung veil (`dim`) marks
//! the window's thumbs (a new focus or title marks its whole-window ones,
//! `thumbs_frame`), and one timer
//! draws every marked thumb a period after the last draw. A render draws
//! only what changed since the thumb's last (the target's damage
//! tracker), so a busy window costs its changed pixels and an idle one
//! nothing. Each draw sends the window's frame callbacks, which keeps a
//! minimized client, or one on another desktop, drawing while shown.
//!
//! Hosts keep a [`ThumbId`] and drop it with [`State::thumb_drop`] before
//! the tree it lives in goes.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use reprisekit::controls::taskpreview::fit;
use reprisescene::{BufferId, NodeId, SceneElement, TreeId, View};
use smithay::{
    backend::renderer::{
        Renderer,
        element::{
            Element, Id, Kind, RenderElement, UnderlyingStorage,
            solid::{SolidColorBuffer, SolidColorRenderElement},
            utils::CropRenderElement,
        },
        gles::{GlesRenderer, GlesTexture},
        utils::{CommitCounter, DamageSet, OpaqueRegions, with_renderer_surface_state},
    },
    output::Output,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
    utils::{Buffer, Physical, Point, Rectangle, Scale, Transform, user_data::UserDataMap},
};

use crate::{
    compositor::State,
    config::PREVIEW_FPS_MAX,
    offscreen::Target,
    raster::Rect,
    window::{Window, WindowId},
};

/// Where a whole-window thumb puts its texture for the host to draw: the
/// same texture, drawn into again by every later render, until a new
/// size makes a new one.
pub type TextureSlot = Rc<RefCell<SlotPicture>>;

/// A slot's texture, and a count of the changes to what it shows: the
/// host redraws the picture only when the count moves.
#[derive(Debug, Default)]
pub struct SlotPicture {
    pub texture: Option<GlesTexture>,
    pub drawn: u64,
}

impl SlotPicture {
    pub fn set(&mut self, texture: Option<GlesTexture>) {
        self.texture = texture;
        self.drawn += 1;
    }

    /// The texture was drawn into.
    pub fn touch(&mut self) {
        self.drawn += 1;
    }
}

/// Names a live picture for as long as its host keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThumbId(u64);

/// Every live picture, and the timer that draws them.
#[derive(Default)]
pub struct LivePreviews {
    thumbs: Vec<Thumb>,
    sheets: Vec<Sheet>,
    next: u64,
    /// Fires a period after the last draw while a thumb waits for one.
    timer: Option<RegistrationToken>,
    /// When the marked thumbs were last drawn.
    drawn: Option<Instant>,
    /// The widest and tallest a sheet's texture grows, read from the renderer once.
    sheet_cap: Option<i32>,
}

/// One live picture: where it shows and the texture behind.
struct Thumb {
    id: ThumbId,
    window: WindowId,
    show: Show,
    /// The texture, sized to `mode`; None until the first draw or after
    /// one failed.
    target: Option<Target>,
    /// The picture's size in device pixels and the size it maps.
    mode: (i32, i32, i32, i32),
    /// The window committed since the last draw.
    marked: bool,
    /// The shared texture the picture is a cell of, and the cell's page
    /// and top-left there (None until laid out). `target` stays None.
    sheet: Option<u64>,
    cell: Option<(usize, Point<i32, Physical>)>,
}

/// Textures shared by well thumbs made together: one render per page, one
/// GPU submit, draws them all.
struct Sheet {
    id: u64,
    /// Empty until the first draw or after one failed.
    pages: Vec<Target>,
}

/// Device pixels left clear between two cells of a sheet, so a filtered
/// draw of one cell never samples its neighbour.
const SHEET_GAP: i32 = 2;
/// The widest a sheet page grows before its cells start a new row, and the
/// tallest before they start a new page, unless the renderer's
/// `GL_MAX_TEXTURE_SIZE` is smaller.
const SHEET_MAX: i32 = 4096;

/// What a well thumb shows of its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    Client,
    /// The window as it shows on screen: its server-side frame round the client while it has one,
    /// else the client alone.
    Framed,
}

impl Framing {
    /// Whether a picture of `x` shows its frame.
    fn frames(self, x: &Window) -> bool {
        self == Framing::Framed && x.has_frame()
    }

    /// The logical size a picture of `x` shows: its frame's or its client's.
    pub fn size(self, x: &Window) -> (i32, i32) {
        match self.frames(x) {
            true => (x.geom.total.0, x.geom.total.1),
            false => (x.client_w, x.client_h),
        }
    }
}

/// What a thumb pictures and where the picture goes.
enum Show {
    /// The client, or the window per `framing`, fitted to `well` (logical, relative to the
    /// buffer's parent) at `scale` device pixels per logical pixel, in `buffer`.
    Well {
        buffer: BufferId,
        well: Rect,
        scale: i32,
        framing: Framing,
    },
    /// The whole window, `px` device pixels large, into `slot`, with
    /// mipmaps (the 3D switcher draws it smaller).
    Whole { px: (i32, i32), slot: TextureSlot },
}

/// What a draw needs of the thumb's window: the subtrees rendered and the rect they cover, in
/// layout coordinates (the client's, or the frame's for the whole window).
struct Shot {
    /// Front to back, each rendered as its own root, so the flags a peek sets on `content` and
    /// the frame to fade them out never reach a picture.
    roots: Vec<NodeId>,
    rect: Rect,
    /// The roots are the whole window's: its content, the client glass and the frame strips, but
    /// not the frame's glass, shadow or peek sheets.
    whole: bool,
    /// A client's frame glass ([`crate::window::ClientGlass`]), drawn under it over its backing.
    glass: Vec<(BufferId, SolidColorBuffer)>,
    surface: smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
}

impl Shot {
    /// `x`'s client, or with `whole` the whole window; None while `x` is not in the scene.
    fn of(scene: &crate::compositor::DeskScene, x: &Window, whole: bool) -> Option<Shot> {
        let surface = x.wl_surface().clone();
        if whole {
            // As a root, `content` would draw past the flag shading turns off.
            let content = (!x.shaded).then_some(NodeId::from(x.content));
            let glass = x.client_glass().iter().rev().map(|g| g.buffer.into());
            return Some(Shot {
                roots: content
                    .into_iter()
                    .chain(glass)
                    .chain([x.frame_tree.into()])
                    .collect(),
                rect: x.frame_rect(),
                whole,
                glass: Vec::new(),
                surface,
            });
        }
        let (at, _) = scene.coords(x.content)?;
        Some(Shot {
            roots: vec![x.content.into()],
            rect: Rect::new(at.x, at.y, x.client_w, x.client_h),
            whole,
            glass: (x.client_glass().iter())
                .map(|g| (g.buffer, g.backing.clone()))
                .collect(),
            surface,
        })
    }

    fn at(&self) -> Point<i32, smithay::utils::Logical> {
        (self.rect.x, self.rect.y).into()
    }
}

impl LivePreviews {
    /// Whether a live picture of `w` exists.
    pub fn shows(&self, w: WindowId) -> bool {
        self.thumbs.iter().any(|t| t.window == w)
    }
}

impl State {
    /// Whether `w` has something to show: a mapped surface with a buffer
    /// and a size.
    pub fn has_picture(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|x| {
            x.mapped
                && x.client_w > 0
                && x.client_h > 0
                && with_renderer_surface_state(x.wl_surface(), |s| s.buffer().is_some())
                    .unwrap_or(false)
        })
    }

    /// Show `w` live in `well` (logical, relative to `parent`), at `scale`
    /// device pixels per logical pixel, and draw its first picture now.
    /// None when the window has nothing to show.
    pub fn thumb_create(
        &mut self,
        w: WindowId,
        parent: TreeId,
        well: Rect,
        scale: i32,
        framing: Framing,
    ) -> Option<ThumbId> {
        if !self.has_picture(w) {
            return None;
        }
        let buffer = self.scene.buffer_create(parent);
        let show = Show::Well {
            buffer,
            well,
            scale: scale.max(1),
            framing,
        };
        let id = self.thumb_push(w, show, None);
        self.draw_thumbs(Some(&[id]));
        Some(id)
    }

    /// [`State::thumb_create`] for each (window, well) of `wants`, all
    /// under `parent` at `scale`, drawn together into one shared texture.
    pub fn thumbs_create(
        &mut self,
        parent: TreeId,
        wants: &[(WindowId, Rect)],
        scale: i32,
        framing: Framing,
    ) -> Vec<Option<ThumbId>> {
        let sheet = self.live_previews.next;
        self.live_previews.next += 1;
        self.live_previews.sheets.push(Sheet {
            id: sheet,
            pages: Vec::new(),
        });
        let mut seen = Vec::new();
        let ids: Vec<Option<ThumbId>> = wants
            .iter()
            .map(|&(w, well)| {
                if !self.has_picture(w) {
                    return None;
                }
                let buffer = self.scene.buffer_create(parent);
                let show = Show::Well {
                    buffer,
                    well,
                    scale: scale.max(1),
                    framing,
                };
                // A window's elements appear once per render: a second
                // picture of it gets its own texture.
                let shared = (!seen.contains(&w)).then_some(sheet);
                seen.push(w);
                Some(self.thumb_push(w, show, shared))
            })
            .collect();
        let drawn: Vec<ThumbId> = ids.iter().flatten().copied().collect();
        self.sheet_forget_unused();
        self.draw_thumbs(Some(&drawn));
        ids
    }

    /// Live pictures for `cells`, a window and its well each, under `parent` at `scale` per
    /// `framing`: a picture of `old` already showing that window there is kept, the rest are made
    /// together ([`State::thumbs_create`]), and what no cell kept is dropped after.
    pub fn place_thumbs(
        &mut self,
        old: Vec<Option<ThumbId>>,
        parent: TreeId,
        cells: &[Option<(WindowId, Rect)>],
        scale: i32,
        framing: Framing,
    ) -> Vec<Option<ThumbId>> {
        let (thumbs, unused) = self.place_thumbs_keeping(old, parent, cells, scale, framing);
        for id in unused {
            self.thumb_drop(id);
        }
        thumbs
    }

    /// [`State::place_thumbs`] that returns what no cell kept instead of dropping it, for a host
    /// placing several sets whose windows may move between them.
    pub fn place_thumbs_keeping(
        &mut self,
        old: Vec<Option<ThumbId>>,
        parent: TreeId,
        cells: &[Option<(WindowId, Rect)>],
        scale: i32,
        framing: Framing,
    ) -> (Vec<Option<ThumbId>>, Vec<ThumbId>) {
        let mut old = old;
        let mut thumbs = Vec::with_capacity(cells.len());
        let mut wants = Vec::new();
        for (i, &cell) in cells.iter().enumerate() {
            let Some((w, well)) = cell else {
                thumbs.push(None);
                continue;
            };
            let kept = old
                .iter()
                .position(|t| t.is_some_and(|id| self.thumb_shows(id, w, well, scale, framing)))
                .and_then(|i| old[i].take());
            if kept.is_none() {
                wants.push((i, (w, well)));
            }
            thumbs.push(kept);
        }
        if !wants.is_empty() {
            let (at, wants): (Vec<usize>, Vec<_>) = wants.into_iter().unzip();
            for (i, id) in at
                .into_iter()
                .zip(self.thumbs_create(parent, &wants, scale, framing))
            {
                thumbs[i] = id;
            }
        }
        (thumbs, old.into_iter().flatten().collect())
    }

    /// Show the whole of `w` live, `px` device pixels large, in `slot`,
    /// and draw its first picture now. None when the window has nothing to
    /// show.
    pub fn whole_thumb_create(
        &mut self,
        w: WindowId,
        px: (i32, i32),
        slot: TextureSlot,
    ) -> Option<ThumbId> {
        if !self.has_picture(w) {
            return None;
        }
        let id = self.thumb_push(w, Show::Whole { px, slot }, None);
        self.draw_thumbs(Some(&[id]));
        Some(id)
    }

    fn thumb_push(&mut self, w: WindowId, show: Show, sheet: Option<u64>) -> ThumbId {
        let p = &mut self.live_previews;
        let id = ThumbId(p.next);
        p.next += 1;
        p.thumbs.push(Thumb {
            id,
            window: w,
            show,
            target: None,
            mode: (0, 0, 0, 0),
            marked: false,
            sheet,
            cell: None,
        });
        if self.mark_suspended(w) {
            self.send_configure(w);
        }
        id
    }

    /// Drop the sheets no thumb is a cell of.
    fn sheet_forget_unused(&mut self) {
        let p = &mut self.live_previews;
        let thumbs = &p.thumbs;
        p.sheets
            .retain(|s| thumbs.iter().any(|t| t.sheet == Some(s.id)));
    }

    pub fn thumb_drop(&mut self, id: ThumbId) {
        let p = &mut self.live_previews;
        let Some(i) = p.thumbs.iter().position(|t| t.id == id) else {
            return;
        };
        let t = p.thumbs.remove(i);
        if !p.thumbs.iter().any(|t| t.marked)
            && let Some(token) = p.timer.take()
        {
            self.handle.remove(token);
        }
        if let Show::Well { buffer, .. } = t.show {
            self.scene.destroy(buffer);
        }
        if t.sheet.is_some() {
            self.sheet_forget_unused();
        }
        if self.mark_suspended(t.window) {
            self.send_configure(t.window);
        }
    }

    /// Stack the well pictures `ids`, which share a parent, bottom to top in that order.
    pub fn thumbs_restack(&mut self, ids: &[ThumbId]) {
        let buffers: Vec<NodeId> = (ids.iter())
            .filter_map(|id| self.live_previews.thumbs.iter().find(|t| t.id == *id))
            .filter_map(|t| match t.show {
                Show::Well { buffer, .. } => Some(buffer.into()),
                Show::Whole { .. } => None,
            })
            .collect();
        self.scene.reorder_in_place(&buffers);
    }

    pub fn thumb_shows(
        &self,
        id: ThumbId,
        w: WindowId,
        well: Rect,
        scale: i32,
        framing: Framing,
    ) -> bool {
        self.live_previews.thumbs.iter().any(|t| {
            t.id == id
                && t.window == w
                && matches!(t.show, Show::Well { well: at, scale: s, framing: f, .. }
                    if at == well && s == scale.max(1) && f == framing)
        })
    }

    /// The shared texture picture `id` is a cell of.
    #[cfg(test)]
    pub(crate) fn thumb_sheet(&self, id: ThumbId) -> Option<u64> {
        (self.live_previews.thumbs.iter())
            .find(|t| t.id == id)?
            .sheet
    }

    /// The scene buffer well picture `id` shows in.
    #[cfg(test)]
    pub(crate) fn thumb_buffer(&self, id: ThumbId) -> Option<BufferId> {
        let t = self.live_previews.thumbs.iter().find(|t| t.id == id)?;
        match t.show {
            Show::Well { buffer, .. } => Some(buffer),
            Show::Whole { .. } => None,
        }
    }

    /// Whether picture `id` waits to draw what its window committed.
    #[cfg(test)]
    pub(crate) fn thumb_marked(&self, id: ThumbId) -> bool {
        (self.live_previews.thumbs.iter()).any(|t| t.id == id && t.marked)
    }

    /// The shortest time between two draws of a live picture: one frame
    /// of `[previews] fps`.
    pub fn preview_period(&self) -> Duration {
        let fps = self.config.previews.fps.clamp(1, PREVIEW_FPS_MAX);
        Duration::from_millis(1000 / u64::from(fps))
    }

    /// `w` committed or its veil changed (`dim`): its pictures draw again within `[previews] fps`.
    pub fn thumbs_commit(&mut self, w: WindowId) {
        self.thumbs_mark(w, false);
    }

    /// `w`'s frame changed (focus, title): its pictures that show the frame draw
    /// again within `[previews] fps`.
    pub fn thumbs_frame(&mut self, w: WindowId) {
        self.thumbs_mark(w, true);
    }

    /// Mark `w`'s thumbs, only those showing its frame with `frame`, and
    /// arm the timer that draws them.
    fn thumbs_mark(&mut self, w: WindowId, frame: bool) {
        let p = &mut self.live_previews;
        let mut any = false;
        for t in p.thumbs.iter_mut().filter(|t| t.window == w) {
            let shows_frame = matches!(
                t.show,
                Show::Whole { .. }
                    | Show::Well {
                        framing: Framing::Framed,
                        ..
                    }
            );
            if frame && !shows_frame {
                continue;
            }
            t.marked = true;
            any = true;
        }
        if !any || p.timer.is_some() {
            return;
        }
        let wait = preview_wait(p.drawn, Instant::now(), self.preview_period());
        let token = self
            .handle
            .insert_source(Timer::from_duration(wait), |_, _, state| {
                state.live_previews.timer = None;
                state.draw_thumbs(None);
                TimeoutAction::Drop
            });
        match token {
            Ok(t) => self.live_previews.timer = Some(t),
            Err(e) => log::warn!("live preview timer: {}", e.error),
        }
    }

    /// Draw the thumbs `only`, or every marked thumb for None, and every
    /// other cell of their sheets: fit the picture's current size, render
    /// what changed and send the window's frame callbacks.
    fn draw_thumbs(&mut self, only: Option<&[ThumbId]>) {
        let picked = |t: &Thumb| only.map_or(t.marked, |ids| ids.contains(&t.id));
        let thumbs = &self.live_previews.thumbs;
        let sheets: Vec<u64> = thumbs
            .iter()
            .filter(|t| picked(t))
            .filter_map(|t| t.sheet)
            .collect();
        let jobs: Vec<(usize, Shot)> = thumbs
            .iter()
            .enumerate()
            .filter(|(_, t)| picked(t) || t.sheet.is_some_and(|s| sheets.contains(&s)))
            .filter_map(|(i, t)| {
                let x = self.win(t.window)?;
                let whole = match t.show {
                    Show::Well { framing, .. } => framing.frames(x),
                    Show::Whole { .. } => true,
                };
                Some((i, Shot::of(&self.scene, x, whole)?))
            })
            .collect();
        if only.is_none() {
            self.live_previews.drawn = Some(Instant::now());
        }
        let now = self.now();
        let output = self.scene.outputs().first().cloned();
        let shown_on = self.thumb_outputs(jobs.iter().map(|(i, _)| *i));
        let State {
            backend,
            scene,
            live_previews,
            glass,
            config,
            ..
        } = self;
        let Some(renderer) = backend.as_mut().map(|b| &mut b.renderer) else {
            return;
        };
        if crate::gpufence::ready(renderer).is_err() {
            return;
        }
        let cap = *live_previews
            .sheet_cap
            .get_or_insert_with(|| sheet_cap(renderer));
        // No glass in a whole-window picture: it would blur the
        // transparency it is drawn over. The next screen frame begins its
        // own pass.
        let whole = jobs.iter().any(|(_, shot)| shot.whole);
        if whole && let Some(o) = &output {
            let settings = reprisekit::glass::Settings {
                transparency: false,
                ..config.glass
            };
            glass.begin(
                o,
                settings,
                reprisefx::Quality::default(),
                crate::glass::Hold::No,
            );
        }
        let mut drew = false;
        for sheet in live_previews.sheets.iter_mut() {
            let cells: Vec<(usize, &Shot)> = jobs
                .iter()
                .filter(|(i, _)| live_previews.thumbs[*i].sheet == Some(sheet.id))
                .map(|(i, shot)| (*i, shot))
                .collect();
            if !cells.is_empty() {
                drew |= draw_sheet(
                    renderer,
                    scene,
                    sheet,
                    &mut live_previews.thumbs,
                    &cells,
                    cap,
                );
            }
        }
        for (i, shot) in jobs {
            let t = &mut live_previews.thumbs[i];
            t.marked = false;
            if t.sheet.is_none() {
                drew |= draw(renderer, scene, t, &shot);
            }
            // Wanted or not, the picture is the client's frame: a hidden
            // window's surface gets no other.
            if let Some(o) = &output {
                smithay::desktop::utils::send_frames_surface_tree(
                    &shot.surface,
                    o,
                    now,
                    None,
                    |_, _| Some(o.clone()),
                );
            }
        }
        if drew {
            // A picture over glass changes nothing the glass blurs.
            match shown_on {
                Some(outputs) => {
                    crate::backend::schedule_on(self, &outputs, crate::backend::Ask::Content)
                }
                None => self.redraw_content(),
            }
        }
    }

    /// The outputs showing the thumbs at `indices`: those their wells overlap. None when one is a
    /// whole-window picture, which its host draws wherever it shows it.
    fn thumb_outputs(&self, indices: impl Iterator<Item = usize>) -> Option<Vec<Output>> {
        let mut out: Vec<Output> = Vec::new();
        for i in indices {
            let Show::Well { buffer, .. } = self.live_previews.thumbs[i].show else {
                return None;
            };
            for o in self.scene.outputs_of(buffer) {
                if !out.contains(&o) {
                    out.push(o);
                }
            }
        }
        Some(out)
    }
}

/// How long after `now` a live picture last drawn at `drawn` (None for
/// never) may draw again, `period` apart: zero when it may draw now.
pub fn preview_wait(drawn: Option<Instant>, now: Instant, period: Duration) -> Duration {
    drawn.map_or(Duration::ZERO, |d| {
        period.saturating_sub(now.saturating_duration_since(d))
    })
}

/// Render `shot` into `t`'s texture and show it in `t`'s buffer or slot.
/// True when what shows changed.
fn draw(
    renderer: &mut GlesRenderer,
    scene: &mut crate::compositor::DeskScene,
    t: &mut Thumb,
    shot: &Shot,
) -> bool {
    let Some(Fit {
        size,
        pic,
        mode,
        scale,
    }) = fit_shot(t, shot)
    else {
        return false;
    };
    let (cw, ch) = (shot.rect.width, shot.rect.height);
    let fresh = mode != t.mode || t.target.is_none();
    if fresh {
        t.target = match Target::new(renderer, size.into(), scale) {
            Ok(target) => Some(target),
            Err(e) => {
                log::warn!("live preview: could not size the picture to {size:?}: {e}");
                None
            }
        };
        t.mode = mode;
        if let (Show::Well { buffer, .. }, Some(pic)) = (&t.show, pic) {
            scene.set_position(*buffer, pic.x, pic.y);
            scene.buffer_set_dest_size(*buffer, Some((pic.width, pic.height).into()));
        }
    }
    let Some(target) = t.target.as_mut() else {
        return false;
    };
    let view = View::new(Rectangle::new(shot.at(), (cw, ch).into()), scale);
    let elements = shot_elements(renderer, scene, shot, &view);
    let damage = match target.render(renderer, &elements) {
        Ok(d) => d,
        Err(e) => {
            log::warn!("live preview: {e}");
            return false;
        }
    };
    match &t.show {
        Show::Whole { slot, .. } => {
            let changed = fresh || !damage.is_empty();
            if fresh {
                slot.borrow_mut().set(Some(target.texture().clone()));
            } else if changed {
                slot.borrow_mut().touch();
            }
            // The 3D switcher draws the picture smaller, from its mipmaps.
            if changed && let Err(e) = reprisefx::mipmaps(renderer, target.texture()) {
                log::warn!("live preview: no mipmaps: {e}");
            }
            changed
        }
        Show::Well { buffer, .. } if fresh => {
            scene.buffer_set_texture(*buffer, renderer, target.texture().clone());
            true
        }
        Show::Well { buffer, .. } if !damage.is_empty() => {
            scene.buffer_set_texture_with_damage(
                *buffer,
                renderer,
                target.texture().clone(),
                &damage,
            );
            true
        }
        Show::Well { .. } => false,
    }
}

/// What `view` shows of `shot`, front to back: its roots, then a client's frame glass over that
/// glass's backing, so the band reads as the frame does with no backdrop behind it.
fn shot_elements(
    renderer: &mut GlesRenderer,
    scene: &crate::compositor::DeskScene,
    shot: &Shot,
    view: &View,
) -> Vec<SceneElement<GlesRenderer>> {
    let mut out: Vec<_> = (shot.roots.iter())
        .flat_map(|&root| scene.render_elements_of(renderer, root, view))
        .collect();
    for (buffer, _) in &shot.glass {
        out.extend(scene.render_elements_of(renderer, *buffer, view));
    }
    for (buffer, backing) in &shot.glass {
        let Some((at, _)) = scene.coords(*buffer) else {
            continue;
        };
        out.push(SceneElement::Solid(SolidColorRenderElement::from_buffer(
            backing,
            view.to_physical(at).to_i32_round(),
            view.scale,
            1.0,
            Kind::Unspecified,
        )));
    }
    out
}

/// A thumb's picture for the window's current size.
#[derive(Clone, Copy)]
struct Fit {
    /// Device pixels.
    size: (i32, i32),
    /// Where a well's picture sits in its well, logical.
    pic: Option<Rect>,
    mode: (i32, i32, i32, i32),
    /// The window drawn straight at the picture's size.
    scale: f64,
}

fn fit_shot(t: &Thumb, shot: &Shot) -> Option<Fit> {
    let (cw, ch) = (shot.rect.width, shot.rect.height);
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let (size, pic) = match &t.show {
        Show::Well { well, scale, .. } => {
            let pic = fit(cw, ch, *well, 1);
            ((pic.width * scale, pic.height * scale), Some(pic))
        }
        Show::Whole { px, .. } => (*px, None),
    };
    if size.0 <= 0 || size.1 <= 0 {
        return None;
    }
    Some(Fit {
        size,
        pic,
        mode: (size.0, size.1, cw, ch),
        scale: cover_scale(size, (cw, ch)),
    })
}

/// Render the `cells` (thumb index, shot) of `sheet` into its pages, one
/// pass each, and show each cell in its thumb's buffer. A new size of any
/// cell lays the sheet out again. True when what shows changed.
fn draw_sheet(
    renderer: &mut GlesRenderer,
    scene: &mut crate::compositor::DeskScene,
    sheet: &mut Sheet,
    thumbs: &mut [Thumb],
    cells: &[(usize, &Shot)],
    cap: i32,
) -> bool {
    let fits: Vec<Option<Fit>> = cells
        .iter()
        .map(|(i, shot)| fit_shot(&thumbs[*i], shot))
        .collect();
    let fresh = sheet.pages.is_empty()
        || cells.iter().zip(&fits).any(|((i, _), f)| {
            f.is_some_and(|f| f.mode != thumbs[*i].mode || thumbs[*i].cell.is_none())
        });
    if fresh {
        let sizes: Vec<(i32, i32)> = fits.iter().map(|f| f.map_or((0, 0), |f| f.size)).collect();
        let (at, pages) = pack(&sizes, cap);
        let made: Result<Vec<Target>, _> = (pages.iter())
            .map(|&size| Target::new(renderer, size.into(), 1.0))
            .collect();
        sheet.pages = match made {
            Ok(made) => made,
            Err(e) => {
                log::warn!("live preview: could not size the sheet to {pages:?}: {e}");
                Vec::new()
            }
        };
        for (((i, _), f), (page, at)) in cells.iter().zip(&fits).zip(at) {
            let t = &mut thumbs[*i];
            t.cell = f
                .filter(|_| !sheet.pages.is_empty())
                .map(|_| (page, at.into()));
            let (Some(f), Show::Well { buffer, .. }) = (f, &t.show) else {
                continue;
            };
            t.mode = f.mode;
            if let Some(pic) = f.pic {
                scene.set_position(*buffer, pic.x, pic.y);
                scene.buffer_set_dest_size(*buffer, Some((pic.width, pic.height).into()));
            }
        }
    }
    let mut changed = false;
    for (page, target) in sheet.pages.iter_mut().enumerate() {
        let on_page: Vec<(usize, &Shot, Fit, Point<i32, Physical>)> = cells
            .iter()
            .zip(&fits)
            .filter_map(|((i, shot), f)| match (f, thumbs[*i].cell) {
                (Some(f), Some((p, cell))) if p == page => Some((*i, *shot, *f, cell)),
                _ => None,
            })
            .collect();
        if on_page.is_empty() {
            continue;
        }
        changed |= draw_page(renderer, scene, target, thumbs, &on_page, fresh);
    }
    changed
}

/// Render the cells (thumb index, shot, fit, top-left) of one sheet page into
/// `target` and show each in its thumb's buffer. True when what shows changed.
fn draw_page(
    renderer: &mut GlesRenderer,
    scene: &mut crate::compositor::DeskScene,
    target: &mut Target,
    thumbs: &[Thumb],
    cells: &[(usize, &Shot, Fit, Point<i32, Physical>)],
    fresh: bool,
) -> bool {
    let mut elements = Vec::new();
    for &(_, shot, f, cell) in cells {
        let (cw, ch) = (shot.rect.width, shot.rect.height);
        let view = View::new(Rectangle::new(shot.at(), (cw, ch).into()), f.scale);
        let crop = Rectangle::new(cell, f.size.into());
        elements.extend(
            shot_elements(renderer, scene, shot, &view)
                .into_iter()
                .filter_map(|e| {
                    let placed = Placed {
                        inner: e,
                        scale: f.scale.into(),
                        offset: cell,
                    };
                    CropRenderElement::from_element(placed, 1.0, crop)
                }),
        );
    }
    let damage = match target.render(renderer, &elements) {
        Ok(d) => d,
        Err(e) => {
            log::warn!("live preview: {e}");
            return false;
        }
    };
    let mut changed = false;
    for &(i, _, f, cell) in cells {
        let Show::Well { buffer, .. } = &thumbs[i].show else {
            continue;
        };
        let rect = Rectangle::<i32, Buffer>::new((cell.x, cell.y).into(), f.size.into());
        if fresh {
            scene.buffer_set_texture(*buffer, renderer, target.texture().clone());
            scene.buffer_set_source_box(*buffer, Some(rect.to_f64()));
            changed = true;
            continue;
        }
        let hit: Vec<_> = damage.iter().filter_map(|d| d.intersection(rect)).collect();
        if !hit.is_empty() {
            scene.buffer_set_texture_with_damage(*buffer, renderer, target.texture().clone(), &hit);
            changed = true;
        }
    }
    changed
}

/// The largest sheet page side: `SHEET_MAX`, or the renderer's texture limit when smaller.
fn sheet_cap(renderer: &mut GlesRenderer) -> i32 {
    crate::offscreen::max_texture_side(renderer).map_or(SHEET_MAX, |max| max.min(SHEET_MAX))
}

/// A cell's page and top-left on it.
type Cell = (usize, (i32, i32));

/// The page and top-left of a cell for each picture of `sizes` (device
/// pixels), in rows left to right on pages no wider or taller than `cap`, and
/// each page's size. An empty size takes no room.
fn pack(sizes: &[(i32, i32)], cap: i32) -> (Vec<Cell>, Vec<(i32, i32)>) {
    let mut pages = vec![(1, 1)];
    let (mut x, mut y, mut row) = (0, 0, 0);
    let at = sizes
        .iter()
        .map(|&(w, h)| {
            if w <= 0 || h <= 0 {
                return (0, (0, 0));
            }
            if x > 0 && x + w > cap {
                (x, y, row) = (0, y + row + SHEET_GAP, 0);
            }
            if y > 0 && y + h > cap {
                (x, y, row) = (0, 0, 0);
                pages.push((1, 1));
            }
            let page = pages.len() - 1;
            let at = (x, y);
            row = row.max(h);
            let size = &mut pages[page];
            *size = (size.0.max(x + w), size.1.max(y + row));
            x += w + SHEET_GAP;
            (page, at)
        })
        .collect();
    (at, pages)
}

/// An element drawn at its own `scale` and moved by `offset`, at whatever
/// scale the target asks: cells of one sheet each draw at their own.
struct Placed<E> {
    inner: E,
    scale: Scale<f64>,
    offset: Point<i32, Physical>,
}

impl<E: Element> Element for Placed<E> {
    fn id(&self) -> &Id {
        self.inner.id()
    }
    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }
    fn location(&self, _: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(self.scale) + self.offset
    }
    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }
    fn transform(&self) -> Transform {
        self.inner.transform()
    }
    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        let mut g = self.inner.geometry(self.scale);
        g.loc += self.offset;
        g
    }
    fn damage_since(
        &self,
        _: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(self.scale, commit)
    }
    fn opaque_regions(&self, _: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(self.scale)
    }
    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }
    fn kind(&self) -> Kind {
        self.inner.kind()
    }
    fn is_framebuffer_effect(&self) -> bool {
        self.inner.is_framebuffer_effect()
    }
}

impl<R: Renderer, E: RenderElement<R>> RenderElement<R> for Placed<E> {
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), R::Error> {
        self.inner
            .draw(frame, src, dst, damage, opaque_regions, cache)
    }
    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
    fn capture_framebuffer(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        cache: &UserDataMap,
    ) -> Result<(), R::Error> {
        self.inner.capture_framebuffer(frame, src, dst, cache)
    }
}

/// The scale that draws a `client` (w, h) onto a `size` picture with no
/// empty row or column: `fit` floors the picture's shorter side, so the
/// larger of the two ratios fills both and crops under a pixel.
fn cover_scale(size: (i32, i32), client: (i32, i32)) -> f64 {
    let sx = f64::from(size.0) / f64::from(client.0);
    let sy = f64::from(size.1) / f64::from(client.1);
    sx.max(sy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Rect;

    #[test]
    fn the_picture_fills_both_sides_of_its_box() {
        // A 696x496 terminal in a well whose inside is 106 rows high: the
        // box is 148x106, and 496 rows at 148/696 would cover only 105.47.
        let well = Rect::new(0, 0, 200, 110);
        let pic = fit(696, 496, well, 1);
        assert_eq!((pic.width, pic.height), (148, 106));
        let s = cover_scale((pic.width, pic.height), (696, 496));
        assert!(696.0 * s >= 148.0, "width covered: {}", 696.0 * s);
        assert!(496.0 * s >= 106.0, "height covered: {}", 496.0 * s);
    }

    #[test]
    fn cells_of_a_sheet_lie_apart_in_rows_no_wider_than_the_sheet() {
        let sizes = [(2000, 100), (2000, 150), (0, 0), (2000, 80), (50, 50)];
        let (at, pages) = pack(&sizes, SHEET_MAX);
        assert_eq!(
            at,
            vec![
                (0, (0, 0)),
                (0, (2002, 0)),
                (0, (0, 0)),
                (0, (0, 152)),
                (0, (2002, 152))
            ],
            "two 2000 wide per row, 2 apart; the empty one takes no room"
        );
        assert_eq!(pages, vec![(4002, 232)]);
        assert_eq!(
            pack(&[], SHEET_MAX).1,
            vec![(1, 1)],
            "an empty sheet is still a texture"
        );
    }

    #[test]
    fn a_sheet_taller_than_its_cap_goes_on_to_another_page() {
        for (cell, cap) in [((180, 135), 1024), ((360, 270), SHEET_MAX)] {
            let (at, pages) = pack(&[cell; 200], cap);
            assert!(
                pages.len() > 1,
                "200 {cell:?} cells overflow one {cap} page"
            );
            for &(w, h) in &pages {
                assert!(w <= cap && h <= cap, "page {w}x{h} within {cap}");
            }
            for &(page, (x, y)) in &at {
                let (w, h) = pages[page];
                assert!(
                    x + cell.0 <= w && y + cell.1 <= h,
                    "cell at ({x}, {y}) on its page"
                );
            }
        }
    }

    #[test]
    fn a_cell_of_a_sheet_has_the_pixels_of_a_texture_of_its_own() {
        use smithay::backend::{
            allocator::Fourcc,
            renderer::{ImportMem, element::texture::TextureRenderElement},
        };
        let Some(mut r) = reprisefx::headless::renderer()
            .map_err(|e| reprisekit::pins::skipped(&e))
            .ok()
        else {
            return;
        };
        // Red, green / blue, white, B G R A bytes; drawn 3x3 logical at
        // scale 3, so the 6x6 picture crops it.
        let bytes = [
            0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255,
        ];
        let texture = r
            .import_memory(&bytes, Fourcc::Argb8888, (2, 2).into(), false)
            .unwrap();
        let context = r.context_id();
        let element = || {
            TextureRenderElement::from_static_texture(
                Id::new(),
                context.clone(),
                (0.0, 0.0),
                texture.clone(),
                1,
                Transform::Normal,
                None,
                None,
                Some((3, 3).into()),
                None,
                Kind::Unspecified,
            )
        };
        let mut own = Target::new(&mut r, (6, 6).into(), 3.0).unwrap();
        own.render(&mut r, &[element()]).unwrap();
        let own = own.read(&mut r).unwrap();

        let cell = Point::from((9, 2));
        let placed = Placed {
            inner: element(),
            scale: 3.0.into(),
            offset: cell,
        };
        let crop = Rectangle::new(cell, (6, 6).into());
        let placed = CropRenderElement::from_element(placed, 1.0, crop).unwrap();
        let mut sheet = Target::new(&mut r, (20, 10).into(), 1.0).unwrap();
        sheet.render(&mut r, &[placed]).unwrap();
        let sheet = sheet.read(&mut r).unwrap();

        for y in 0..10 {
            for x in 0..20 {
                let got = sheet.pixels[y * 20 + x];
                let (cx, cy) = (x as i32 - 9, y as i32 - 2);
                let want = if (0..6).contains(&cx) && (0..6).contains(&cy) {
                    own.pixels[cy as usize * 6 + cx as usize]
                } else {
                    0
                };
                assert_eq!(got, want, "sheet pixel ({x}, {y})");
            }
        }
        assert_ne!(
            own.pixels[0], own.pixels[35],
            "the picture is not one colour"
        );
    }

    /// The frame's glass under a 300x200 window's 30-row blur band, as a picture of the
    /// client shows it at scale 1, the client's own pixels left out; with `peeked`, while a
    /// desktop peek shows the window as a sheet.
    fn band_picture(
        r: &mut GlesRenderer,
        transparency: bool,
        peeked: bool,
    ) -> crate::raster::Canvas {
        let (mut h, _c, t) = band_window(transparency, peeked);
        let s = &mut h.state;
        let x = s.win(t).unwrap();
        let glass: Vec<_> = (x.client_glass().iter())
            .map(|g| (g.buffer, g.backing.clone()))
            .collect();
        assert_eq!(glass.len(), 1, "the frame's glass runs under the band");
        let (origin, _) = s.scene.coords(x.content).unwrap();
        let surface = x.wl_surface().clone();
        let shot = Shot {
            roots: Vec::new(),
            rect: Rect::new(origin.x, origin.y, 300, 30),
            whole: false,
            glass,
            surface,
        };
        let view = View::new(Rectangle::new(origin, (300, 30).into()), 1.0);
        let elements = shot_elements(r, &s.scene, &shot, &view);
        let mut target = Target::new(r, (300, 30).into(), 1.0).unwrap();
        target.render(r, &elements).unwrap();
        target.read(r).unwrap()
    }

    /// A 300x200 window with a 30-row blur band under Glass, sheeted by a desktop peek when
    /// `peeked`.
    fn band_window(
        transparency: bool,
        peeked: bool,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        WindowId,
    ) {
        let text = format!(
            "[appearance]\ninterface = \"glass\"\n[glass]\ntransparency = {transparency}\n"
        );
        let config = crate::config::Config::parse(&text).unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let s = &mut h.state;
        s.win_mut(t.id).unwrap().blur = vec![Rect::new(0, 0, 300, 30)];
        s.redraw_frame(t.id);
        if peeked {
            crate::peek::key_down(s);
            let end = std::time::Instant::now() + std::time::Duration::from_secs(1);
            crate::animclock::step(s, end);
            assert!(s.is_sheet(t.id), "the peek shows the window as a sheet");
        }
        (h, c, t.id)
    }

    #[test]
    fn a_sheet_keeps_its_client_glass_for_pictures_and_hides_it_on_screen() {
        let (mut h, _c, w) = band_window(true, true);
        let glass = |h: &crate::harness::Harness| {
            let x = h.state.win(w).unwrap();
            (x.client_glass().iter())
                .map(|g| h.state.scene.enabled(g.buffer))
                .collect::<Vec<_>>()
        };
        assert_eq!(glass(&h), [false], "kept for pictures, off on screen");
        crate::peek::key_up(&mut h.state);
        assert_eq!(glass(&h), [true], "back on screen once the peek ends");
    }

    #[test]
    fn a_sheets_picture_draws_its_glass_band_as_it_does_unpeeked() {
        let Some(mut r) = reprisefx::headless::renderer()
            .map_err(|e| reprisekit::pins::skipped(&e))
            .ok()
        else {
            return;
        };
        let (peeked, shown) = (
            band_picture(&mut r, true, true),
            band_picture(&mut r, true, false),
        );
        assert!(
            peeked.pixels == shown.pixels,
            "the sheet's band is the window's"
        );
    }

    #[test]
    fn a_pictures_glass_band_is_the_frames_glass_with_transparency_off() {
        let Some(mut r) = reprisefx::headless::renderer()
            .map_err(|e| reprisekit::pins::skipped(&e))
            .ok()
        else {
            return;
        };
        let (on, off) = (
            band_picture(&mut r, true, false),
            band_picture(&mut r, false, false),
        );
        for (i, (&a, &b)) in on.pixels.iter().zip(&off.pixels).enumerate() {
            let (x, y) = (i % 300, i / 300);
            assert_eq!(a >> 24, 0xFF, "({x}, {y}) is opaque: {a:#010x}");
            let near = (0..3).all(|k| ((a >> (8 * k)) & 0xFF).abs_diff((b >> (8 * k)) & 0xFF) <= 1);
            assert!(near, "({x}, {y}): {a:#010x}, the opaque frame's {b:#010x}");
        }
    }

    /// The whole-window picture of `band_window`'s server-decorated window at scale 1, taken
    /// `peek` into a desktop peek, or with no peek for None.
    fn whole_picture(r: &mut GlesRenderer, peek: Option<Duration>) -> crate::raster::Canvas {
        let (mut h, _c, t) = band_window(true, false);
        let s = &mut h.state;
        if let Some(d) = peek {
            crate::peek::key_down(s);
            crate::animclock::step(s, Instant::now() + d);
            let k = s.peek.pose(t).expect("the peek hides the window").k;
            match d.as_millis() {
                0..500 => assert!(k > 0.0 && k < 1.0, "partway into the fade: {k}"),
                _ => assert!(s.is_sheet(t), "the peek shows the window as a sheet"),
            }
        }
        let x = s.win(t).unwrap();
        assert!(Framing::Framed.frames(x), "the window has a server frame");
        assert_eq!(
            x.client_glass().len(),
            1,
            "the frame's glass runs under the band"
        );
        let shot = Shot::of(&s.scene, x, true).unwrap();
        let size = (shot.rect.width, shot.rect.height);
        let view = View::new(Rectangle::new(shot.at(), size.into()), 1.0);
        let elements = shot_elements(r, &s.scene, &shot, &view);
        let mut target = Target::new(r, size.into(), 1.0).unwrap();
        target.render(r, &elements).unwrap();
        target.read(r).unwrap()
    }

    #[test]
    fn a_peeked_windows_whole_picture_is_the_one_it_has_unpeeked() {
        let Some(mut r) = reprisefx::headless::renderer()
            .map_err(|e| reprisekit::pins::skipped(&e))
            .ok()
        else {
            return;
        };
        let shown = whole_picture(&mut r, None);
        assert!(
            shown.pixels.iter().any(|&p| p >> 24 == 0xFF),
            "the unpeeked picture shows the window"
        );
        for (when, d) in [("mid-fade", 60), ("at rest", 1000)] {
            let peeked = whole_picture(&mut r, Some(Duration::from_millis(d)));
            assert!(
                peeked.pixels == shown.pixels,
                "{when}: the unpeeked window's picture"
            );
        }
    }

    #[test]
    fn a_shaded_windows_whole_picture_leaves_its_content_out() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200).id;
        let s = &mut h.state;
        s.set_shaded(t, true);
        let x = s.win(t).unwrap();
        assert!(x.shaded, "the window is rolled up");
        let shot = Shot::of(&s.scene, x, true).unwrap();
        assert_eq!(
            shot.roots,
            [NodeId::from(x.frame_tree)],
            "the frame alone, no content"
        );
    }

    #[test]
    fn a_picture_draws_again_a_period_after_its_last_draw() {
        let t0 = Instant::now();
        let period = Duration::from_millis(100);
        let ms = Duration::from_millis;
        assert_eq!(
            preview_wait(None, t0, period),
            Duration::ZERO,
            "never drawn"
        );
        assert_eq!(preview_wait(Some(t0), t0 + ms(30), period), ms(70));
        assert_eq!(preview_wait(Some(t0), t0 + ms(100), period), Duration::ZERO);
        assert_eq!(preview_wait(Some(t0), t0 + ms(250), period), Duration::ZERO);
    }

    #[test]
    fn a_picture_asks_for_frames_only_on_the_outputs_its_well_is_on() {
        let mut h = crate::harness::Harness::new();
        let a = h.output("TEST-1", 1024, 768);
        let b = h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        let s = &mut h.state;
        let tree = s.scene.tree_create(s.scene.root());
        let id = s.thumb_create(t.id, tree, Rect::new(0, 0, 100, 80), 1, Framing::Client);
        assert!(id.is_some(), "the window has a picture");
        let Show::Well { buffer, .. } = s.live_previews.thumbs[0].show else {
            panic!("a well thumb");
        };
        s.scene.buffer_set_dest_size(buffer, Some((100, 80).into()));
        let b_at = reprisescene::output_rect(&b).expect("TEST-2's place").loc;
        s.scene.set_position(tree, b_at.x + 10, b_at.y + 10);
        assert_eq!(s.thumb_outputs(0..1), Some(vec![b.clone()]));
        s.scene.set_position(tree, b_at.x - 50, b_at.y + 10);
        assert_eq!(s.thumb_outputs(0..1), Some(vec![a, b]), "across the border");
        let slot = TextureSlot::default();
        s.whole_thumb_create(t.id, (100, 80), slot);
        assert_eq!(
            s.thumb_outputs(0..2),
            None,
            "a whole-window picture shows where its host puts it"
        );
    }

    const CLIENT: u32 = 0xFF30_6090;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Case {
        Live,
        Dimmed,
        Hung,
    }

    /// A 200x100 window drawn `CLIENT` under Classic with animations off while another program's
    /// window has the focus: shaded by `dim_inactive` when `Dimmed`, hung when `Hung`.
    fn client_window(
        case: Case,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        crate::harness::TestClient,
        WindowId,
    ) {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.config.effects.window_animation = false;
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "test.app", "Notes", (200, 100));
        h.draw_self(&mut c, t, CLIENT);
        let mut other = h.connect();
        let b = h.map_titled(&mut other, "test.other", "Other", (200, 100));
        h.state.focus_window(b.id);
        match case {
            Case::Live => {}
            Case::Dimmed => {
                h.state.config.dim_inactive = 30;
                crate::dim::frame(&mut h.state);
                let dim = h.state.win(t.id).unwrap().dim;
                assert!(h.state.scene.enabled(dim), "dimmed on screen");
            }
            Case::Hung => {
                hang(&mut h.state, t.id);
                assert!(h.state.win(t.id).unwrap().not_responding, "hung");
            }
        }
        (h, c, other, t.id)
    }

    /// Input pings `w`'s client, and the ping runs out unanswered.
    fn hang(s: &mut State, w: WindowId) {
        s.input_reached(w);
        s.ping_runs_out(w);
    }

    /// The pixel at the client's centre in `w`'s picture at `scale`: a well's client
    /// (`Framing::Client`: task previews, the mini view, snap assist, the overview), the whole
    /// window (`Framing::Framed` and whole thumbs: Alt+Tab, the 3D switcher) or the still the
    /// open and close animations take.
    fn picture_centre(r: &mut GlesRenderer, s: &State, w: WindowId, path: &str, scale: f64) -> u32 {
        let x = s.win(w).unwrap();
        let (roots, rect) = match path {
            "client" | "whole" => {
                let shot = Shot::of(&s.scene, x, path == "whole").unwrap();
                (shot.roots, shot.rect)
            }
            _ => (vec![x.tree.into()], x.frame_rect()),
        };
        let view = View::new(
            Rectangle::new((rect.x, rect.y).into(), (rect.width, rect.height).into()),
            scale,
        );
        let elements: Vec<_> = (roots.iter())
            .flat_map(|&root| s.scene.render_elements_of(r, root, &view))
            .collect();
        let size = crate::offscreen::physical_size((rect.width, rect.height).into(), scale);
        let mut target = Target::new(r, size, scale).unwrap();
        target.render(r, &elements).unwrap();
        let canvas = target.read(r).unwrap();
        let (cx, cy) = (x.client_origin().0 + 100, x.client_origin().1 + 50);
        let px = |v: i32, o: i32| (f64::from(v - o) * scale) as usize;
        let (px, py) = (px(cx, rect.x), px(cy, rect.y));
        canvas.pixels[py * size.w as usize + px]
    }

    #[test]
    fn every_picture_of_a_hung_window_shows_its_veil_and_a_live_or_dimmed_ones_none() {
        let Some(mut r) = reprisefx::headless::renderer()
            .map_err(|e| reprisekit::pins::skipped(&e))
            .ok()
        else {
            return;
        };
        let near = |a: u32, b: u32| {
            (0..4).all(|k| ((a >> (8 * k)) & 0xFF).abs_diff((b >> (8 * k)) & 0xFF) <= 2)
        };
        for case in [Case::Live, Case::Dimmed, Case::Hung] {
            let (h, _c, _o, w) = client_window(case);
            let want = match case {
                Case::Hung => {
                    let v = reprisekit::look::hung_veil(&h.state.config.theme).premultiplied();
                    let over = |k: usize| {
                        let c = f32::from((CLIENT >> (16 - 8 * k)) as u8) / 255.0;
                        ((v[k] + c * (1.0 - v[3])) * 255.0).round() as u32
                    };
                    0xFF00_0000 | over(0) << 16 | over(1) << 8 | over(2)
                }
                _ => CLIENT,
            };
            for path in ["client", "whole", "still"] {
                for scale in [1.0, 2.0] {
                    let got = picture_centre(&mut r, &h.state, w, path, scale);
                    assert!(
                        near(got, want),
                        "{case:?} {path} at {scale}: {want:#010x}, got {got:#010x}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_veil_coming_and_going_redraws_the_windows_pictures_and_the_dim_shade_does_not() {
        let unmark = |s: &mut State| s.live_previews.thumbs[0].marked = false;
        for level in [0, 20] {
            let (mut h, mut c, _o, w) = client_window(Case::Live);
            h.roundtrip(&mut c);
            let s = &mut h.state;
            let tree = s.scene.tree_create(s.scene.root());
            let id = s.thumb_create(w, tree, Rect::new(0, 0, 100, 80), 1, Framing::Client);
            let id = id.expect("the window has a picture");
            let dim = s.win(w).unwrap().dim;
            unmark(s);
            s.config.dim_inactive = level;
            crate::dim::frame(s);
            assert_eq!(s.scene.enabled(dim), level > 0, "{level}: the dim shade");
            assert!(!s.thumb_marked(id), "{level}: leaves the pictures alone");
            hang(s, w);
            assert!(
                s.thumb_marked(id),
                "{level}: the veil redraws the picture of a window that draws nothing"
            );
            unmark(s);
            h.roundtrip(&mut c);
            let s = &h.state;
            assert!(!s.win(w).unwrap().not_responding, "{level}: answered");
            assert_eq!(
                s.scene.enabled(dim),
                level > 0,
                "{level}: the dim shade back"
            );
            assert!(
                s.thumb_marked(id),
                "{level}: the answer redraws the picture"
            );
        }
    }
}
