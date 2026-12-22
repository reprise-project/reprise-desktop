//! The 3D switcher (the `flip` bind, Super+Tab) on the scene: `reprisekit::controls::flip` lays the stack out, `reprisefx::flip`
//! draws each card. It lists what Alt+Tab lists plus the desktop, and shows only once the bind is held `OPEN_DELAY_MS`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use reprisekit::anim::{Ease, Tween};
use reprisekit::controls::flip::{self, Card, GEOMETRY, Homography};
use reprisekit::switcher;
use reprisekit::tr;
use reprisescene::{CustomElement, CustomNode, Input, RectId, TreeId};
use smithay::{
    backend::{
        input::InputTime,
        renderer::{Texture, gles::GlesRenderer},
    },
    output::Output,
    reexports::calloop::{
        RegistrationToken,
        timer::{TimeoutAction, Timer},
    },
    utils::{Logical, Physical, Point, Rectangle, Scale, Size},
};

use crate::{
    compositor::{SceneOwner, State},
    glass::GlassCtx,
    livepreview::{TextureSlot, ThumbId},
    offscreen::{Target, physical_size},
    raster::Rect,
    switcherview::Entry,
    taskbar::TaskbarHit,
    window::WindowId,
};

const DIM: f32 = 0.5;

const OPEN_DELAY_MS: u64 = 190;
/// Milliseconds the cards take to fly out of the desktop into the stack,
/// eased out, as the dim fades in evenly.
const OPEN_MS: u32 = 250;
const CLOSE_MS: u32 = 250;
const ROLL_MS: u32 = 150;
const QUEUE_MS: u32 = 200;
const PICK_MS: u32 = 350;

/// A 3D switcher: open (`SwitcherView::stack`), or flying back after a
/// commit or cancel (`SwitcherView::leaving`). The entries, the selected
/// one in front, the bind's modifier mask (releasing it commits) and the
/// stack's scene tree.
pub struct Stack {
    pub entries: Vec<Entry>,
    pub selected: usize,
    pub mods: u32,
    pub output: Output,
    pub area: Rect,
    /// Every output's box as the stack opened: the windows are hidden and
    /// dimmed on all of them, as the stack holds the windows of all.
    screens: Vec<Rect>,
    /// The bounding box of `screens`, which the cards' node covers: a card
    /// flies between the stack and where its window lies on any output.
    /// Cards and `flats` are laid out from its corner.
    whole: Rect,
    /// In `layers.overlay` at the output's corner, tagged
    /// `SceneOwner::Switcher`: the dims, one per screen, which take the
    /// pointer everywhere while the stack is open, then the cards' node.
    tree: TreeId,
    dims: Vec<RectId>,
    /// By entry: the card's size, logical (a window's frame, a dialog,
    /// the output for the desktop).
    sizes: Vec<(i32, i32)>,
    /// By entry: where it lies on the desktop, in the output's own
    /// coordinates; None for one not there (minimized, the desktop).
    flats: Vec<Option<Rect>>,
    /// The entry on top of the desktop: the focused one as the stack
    /// opens, the picked one as it closes.
    top: usize,
    pics: Vec<Pic>,
    /// The scroll position: the entry at the front. Its target runs on
    /// past either end, so a step always rolls its own way.
    roll: Tween,
    out: Tween,
    shade: Tween,
    reveal: Option<RegistrationToken>,
    pick: bool,
    /// The drawn cards, back to front, laid out in the output's own
    /// coordinates, where they are drawn now.
    pub cards: Vec<Card>,
    draws: Rc<RefCell<Vec<Draw>>>,
    hidden: Vec<TreeId>,
    stepping: bool,
    wheel: reprisekit::pointer::WheelCarry,
    /// When the desktop's live picture last drew, and the timer that asks
    /// for the frame that draws it again, `[previews] fps` on.
    desk_drawn: Option<Instant>,
    desk_timer: Option<RegistrationToken>,
}

/// One entry's picture: the card's element Id, kept for the stack's life,
/// and the texture it draws.
struct Pic {
    card: Rc<reprisefx::FlipCard>,
    slot: TextureSlot,
    thumb: Option<ThumbId>,
    /// `thumb`'s size, device pixels.
    px: (i32, i32),
    still: bool,
    /// The desktop's live picture while its card is drawn; `slot` shows
    /// its texture.
    desk: Option<Target>,
}

impl Stack {
    /// `area` in the cards' coordinates, from `whole`'s corner.
    fn local(&self) -> Rect {
        let (a, w) = (self.area, self.whole);
        Rect::new(a.x - w.x, a.y - w.y, a.width, a.height)
    }

    pub fn revealed(&self) -> bool {
        self.reveal.is_none()
    }

    /// The size of entry `k`'s picture against what it shows: 1 for a card that flies to or from
    /// the desktop, else the most the stack draws it at.
    fn picture_scale(&self, k: usize) -> f64 {
        match self.flats[k] {
            Some(_) => 1.0,
            None => flip::stack_scale(self.local(), self.sizes[k], &GEOMETRY).min(1.0),
        }
    }

    fn moving(&self, now: Instant) -> bool {
        !self.out.settled(now) || !self.roll.settled(now) || !self.shade.settled(now)
    }
}

impl Pic {
    fn new() -> Pic {
        Pic {
            card: Rc::new(reprisefx::FlipCard::new()),
            slot: TextureSlot::default(),
            thumb: None,
            px: (0, 0),
            still: false,
            desk: None,
        }
    }
}

/// One drawn card: its element Id and picture, and its map from the
/// picture (logical, `size`) to the output.
struct Draw {
    card: Rc<reprisefx::FlipCard>,
    slot: TextureSlot,
    to_screen: Homography,
    size: (i32, i32),
    alpha: f32,
}

/// Every drawn card on the scene: covering every output (`Stack::whole`),
/// taking no pointer (the dims under it do).
struct CardsNode {
    ctx: Rc<GlassCtx>,
    draws: Rc<RefCell<Vec<Draw>>>,
    extent: Size<i32, Logical>,
}

impl CustomNode<GlesRenderer> for CardsNode {
    fn size(&self) -> Size<i32, Logical> {
        self.extent
    }

    /// Cards draw only their own pictures.
    fn reads_beneath(&self, _scale: f64) -> Option<Vec<Rectangle<i32, Logical>>> {
        Some(Vec::new())
    }

    fn elements(
        &self,
        renderer: &mut GlesRenderer,
        location: Point<f64, Physical>,
        scale: Scale<f64>,
        alpha: f32,
    ) -> Vec<CustomElement<GlesRenderer>> {
        let Some(fx) = self.ctx.flip_fx(renderer) else {
            return Vec::new();
        };
        let view = Homography::affine(scale.x, scale.y, location.x, location.y);
        let draws = self.draws.borrow();
        let mut out = Vec::with_capacity(draws.len());
        for d in draws.iter() {
            let picture = d.slot.borrow();
            let Some(texture) = picture.texture.as_ref() else {
                continue;
            };
            let t = texture.size();
            let (w, h) = (f64::from(d.size.0), f64::from(d.size.1));
            let texels = Homography::affine(w / f64::from(t.w), h / f64::from(t.h), 0.0, 0.0);
            let m = view.after(&d.to_screen).after(&texels);
            out.extend(
                (d.card)
                    .element(&fx, texture, picture.drawn, m, d.alpha * alpha, true)
                    .map(CustomElement::new),
            );
        }
        out
    }
}

impl State {
    /// Whether the `flip` bind opens the 3D switcher: `[switcher] flip`
    /// under Glass. Otherwise it opens the Alt+Tab panel.
    pub fn flip_wanted(&self) -> bool {
        self.config.switcher.flip
            && self.config.interface == reprisekit::interface::Interface::Glass
    }

    /// Whether `w` draws as a card (inactive, no shadow): a stack is up or
    /// flying back, which hides the windows of every output.
    pub(crate) fn carded(&self, w: WindowId) -> bool {
        self.switcher.cards && self.win(w).is_some()
    }

    fn flip_entries(&self) -> Vec<Entry> {
        let mut entries = self.switch_entries();
        if !entries.contains(&Entry::Desktop) {
            entries.push(Entry::Desktop);
        }
        entries
    }

    /// Open the 3D switcher on the keys' output ([`State::input_output`]), on its front
    /// entry; no-op with no window or dialog. It takes the keys and pointer
    /// now and shows after `OPEN_DELAY_MS` (`flip_reveal`); releasing `mods`
    /// commits, or before it shows, closes it unseen. A stack still flying
    /// back ends first.
    pub fn open_flip(&mut self, mods: u32) {
        let entries = self.flip_entries();
        if entries.iter().all(|&e| e == Entry::Desktop) {
            return;
        }
        let Some(output) = self.input_output() else {
            return;
        };
        if let Some(st) = self.switcher.leaving.take() {
            self.destroy_flip(st);
        }
        // The stack takes over: a drag or held button under way ends
        // without its release.
        self.cancel_interaction();
        let area = self.layout_box(Some(&output));
        let screens = self.output_boxes();
        let whole = screens.iter().fold(area, |a, s| a.union(s));
        let tree = self.scene.tree_create(self.layers.overlay);
        self.scene.set_data(tree, Some(SceneOwner::Switcher));
        crate::glass::leave_out(&mut self.scene, tree);
        self.scene.set_position(tree, area.x, area.y);
        let dims = (screens.iter())
            .map(|s| {
                let dim = (self.scene).rect_create(tree, (s.width, s.height), [0.0, 0.0, 0.0, DIM]);
                self.scene.set_position(dim, s.x - area.x, s.y - area.y);
                self.scene.set_opacity(dim, 0.0);
                dim
            })
            .collect();
        let draws = Rc::new(RefCell::new(Vec::new()));
        let node = self.scene.custom_create(
            tree,
            Box::new(CardsNode {
                ctx: self.glass.clone(),
                draws: draws.clone(),
                extent: Size::from((whole.width, whole.height)),
            }),
        );
        self.scene
            .set_position(node, whole.x - area.x, whole.y - area.y);
        self.scene.set_input(node, Input::Passthrough);
        let sizes = entries.iter().map(|&e| self.entry_size(e, area)).collect();
        let flats = self.flip_flats(&entries, whole);
        let pics = entries.iter().map(|_| Pic::new()).collect();
        let reveal = self.handle.insert_source(
            Timer::from_duration(Duration::from_millis(OPEN_DELAY_MS)),
            |_, _, state| {
                state.flip_reveal();
                TimeoutAction::Drop
            },
        );
        let reveal = match reveal {
            Ok(t) => Some(t),
            Err(e) => {
                log::warn!("3D switcher: no open timer: {}", e.error);
                return;
            }
        };
        self.switcher.stack = Some(Stack {
            entries,
            selected: 0,
            mods,
            output,
            area,
            screens,
            whole,
            tree,
            dims,
            sizes,
            flats,
            top: 0,
            pics,
            roll: Tween::at(0.0),
            out: Tween::at(0.0),
            shade: Tween::at(0.0),
            reveal,
            pick: false,
            cards: Vec::new(),
            draws,
            hidden: Vec::new(),
            stepping: false,
            wheel: Default::default(),
            desk_drawn: None,
            desk_timer: None,
        });
        // A window the preview panel or the overview showed stays awake until the stack shows
        // or closes.
        crate::taskpreview::hold(self);
        crate::taskpreview::hide(self);
        crate::snappickerview::hide(self);
        self.taskbar_hover(None, TaskbarHit::Nothing);
        // The keys stay with the switcher, so an open X11 menu closes here.
        crate::xwayland::menus::dismiss(self);
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
    }

    /// The bind is still held `OPEN_DELAY_MS` on: show the stack. The
    /// windows go off and their frames draw as cards show them, and the
    /// cards fly out as the dim fades in.
    fn flip_reveal(&mut self) {
        let Some(st) = self.switcher.stack.as_mut() else {
            return;
        };
        if st.reveal.take().is_none() {
            return;
        }
        let now = Instant::now();
        st.out = Tween::new(
            0.0,
            1.0,
            now,
            self.config.effects.motion_ms(OPEN_MS),
            Ease::Out,
        );
        st.shade = Tween::new(
            0.0,
            1.0,
            now,
            self.config.effects.motion_ms(OPEN_MS),
            Ease::Linear,
        );
        st.stepping = true;
        let whole = st.whole;
        let hidden = self.hide_for_flip(whole);
        if let Some(st) = self.switcher.stack.as_mut() {
            st.hidden = hidden;
        }
        if !self.switcher.cards {
            self.switcher.cards = true;
            self.cards_changed();
        }
        self.keep_textures();
        self.flip_moved();
        crate::taskpreview::release(self);
        self.overview_drop_held();
    }

    /// Every output's box, in the scene's order.
    fn output_boxes(&self) -> Vec<Rect> {
        (self.scene.outputs().iter())
            .map(|o| self.layout_box(Some(o)))
            .collect()
    }

    /// Turn the windows off on every output, all inside `whole`: their
    /// layers, and every dialog's tree, which it returns.
    fn hide_for_flip(&mut self, whole: Rect) -> Vec<TreeId> {
        let area = Some(logical(whole));
        for layer in self.flip_layers() {
            self.scene.set_hidden_in(layer, area);
        }
        let dialogs: Vec<TreeId> = self.dialogs.views.iter().map(|v| v.tree()).collect();
        for &t in &dialogs {
            self.scene.set_hidden_in(t, area);
        }
        dialogs
    }

    fn flip_layers(&self) -> [TreeId; 4] {
        let l = &self.layers;
        [l.windows, l.on_top, l.popups, l.fullscreen]
    }

    fn show_after_flip(&mut self, hidden: &[TreeId]) {
        for layer in self.flip_layers() {
            self.scene.set_hidden_in(layer, None);
        }
        for &t in hidden {
            self.scene.set_hidden_in(t, None);
        }
        self.redraw_all();
    }

    /// A dialog shown while the stack is up or flying back stays under
    /// it: its tree goes off the stack's output until the cards land.
    pub(crate) fn flip_hide_dialog(&mut self, tree: TreeId) {
        let sw = &mut self.switcher;
        let open = sw.stack.as_mut().filter(|st| st.revealed());
        let Some(st) = open.or(sw.leaving.as_mut()) else {
            return;
        };
        st.hidden.push(tree);
        let area = Some(logical(st.whole));
        self.scene.set_hidden_in(tree, area);
    }

    /// Where each of `entries` lies on the desktop, relative to `area`'s corner: a
    /// shown window's frame, a dialog; None for a minimized window and the
    /// desktop.
    fn flip_flats(&self, entries: &[Entry], area: Rect) -> Vec<Option<Rect>> {
        let local = |r: Rect| Rect::new(r.x - area.x, r.y - area.y, r.width, r.height);
        (entries.iter())
            .map(|&e| match e {
                Entry::Window(w) => self
                    .win(w)
                    .filter(|x| x.mapped && !x.hidden())
                    .map(|x| local(x.frame_rect())),
                Entry::Dialog(id) => (self.dialogs.views.iter())
                    .find(|v| v.id == id)
                    .map(|v| local(v.rect())),
                Entry::Desktop => None,
            })
            .collect()
    }

    /// The size `e`'s card pictures, logical: the window's frame, the
    /// dialog, or `area` for the desktop; at least 1x1.
    fn entry_size(&self, e: Entry, area: Rect) -> (i32, i32) {
        let (w, h) = match e {
            Entry::Window(w) => self
                .win(w)
                .map_or((1, 1), |x| (x.geom.total.0, x.geom.total.1)),
            Entry::Dialog(id) => (self.dialogs.views.iter())
                .find(|v| v.id == id)
                .map_or((1, 1), |v| v.layout.size),
            Entry::Desktop => (area.width, area.height),
        };
        (w.max(1), h.max(1))
    }

    /// Step the stack's selection, wrapping; `backwards` takes the previous
    /// entry. The stack rolls from where it is drawn, after the steps still
    /// rolling; before it shows, it stands there at once.
    pub fn flip_step(&mut self, backwards: bool) {
        let Some(st) = self.switcher.stack.as_mut().filter(|st| !st.pick) else {
            return;
        };
        st.selected = switcher::step(st.selected, st.entries.len(), backwards);
        let to = st.roll.target() + if backwards { -1.0 } else { 1.0 };
        if st.revealed() {
            st.roll.queue(
                to,
                Instant::now(),
                self.config.effects.motion_ms(ROLL_MS),
                self.config.effects.motion_ms(QUEUE_MS),
            );
        } else {
            st.roll = Tween::at(to);
        }
        self.flip_moved();
    }

    /// Entry `k` rolls to the front as that many steps would, committing nothing.
    pub fn flip_select(&mut self, k: usize) {
        let Some(st) = self.switcher.stack.as_mut().filter(|st| !st.pick) else {
            return;
        };
        let n = st.entries.len();
        if k >= n {
            return;
        }
        let ahead = (k + n - st.selected) % n;
        if ahead == 0 {
            return;
        }
        st.selected = k;
        let to = st.roll.target() + ahead as f64;
        if st.revealed() {
            st.roll.queue(
                to,
                Instant::now(),
                self.config.effects.motion_ms(ROLL_MS),
                self.config.effects.motion_ms(QUEUE_MS),
            );
        } else {
            st.roll = Tween::at(to);
        }
        self.flip_moved();
    }

    /// A click on entry `k`'s card: the front one commits at once; a
    /// card further back rolls to the front over `PICK_MS` and commits
    /// there (`flip_frame`).
    pub fn flip_pick(&mut self, k: usize) {
        let Some(st) = self.switcher.stack.as_mut() else {
            return;
        };
        let n = st.entries.len();
        if st.pick || !st.revealed() || k >= n {
            return;
        }
        let ahead = (k + n - st.selected) % n;
        if ahead == 0 {
            self.switcher_commit();
            return;
        }
        st.selected = k;
        st.pick = true;
        let to = st.roll.target() + ahead as f64;
        st.roll
            .retarget(to, Instant::now(), self.config.effects.motion_ms(PICK_MS));
        self.flip_moved();
    }

    /// The wheel over the open stack: each notch up brings the entry
    /// before to the front, each one down the next.
    pub fn flip_wheel(&mut self, discrete: i32, continuous: f64) {
        let Some(st) = self.switcher.stack.as_mut() else {
            return;
        };
        let notches = st.wheel.notches(discrete, continuous);
        for _ in 0..notches.unsigned_abs() {
            self.flip_step(notches < 0);
        }
    }

    pub fn flip_hit(&self, lx: f64, ly: f64) -> Option<usize> {
        let st = self.switcher.stack.as_ref()?;
        let inside = st.area.contains(lx.floor() as i32, ly.floor() as i32);
        let (x, y) = (lx - f64::from(st.whole.x), ly - f64::from(st.whole.y));
        inside.then(|| flip::hit(&st.cards, x, y)).flatten()
    }

    /// The open stack's selection or list changed, or it began to move:
    /// draw it where it is now, and ask its output for the frames that
    /// move it on.
    pub(crate) fn flip_moved(&mut self) {
        let Some(output) = self.switcher.stack.as_ref().map(|st| st.output.clone()) else {
            return;
        };
        self.flip_draw(false, Instant::now());
        crate::backend::schedule(self, &output);
        crate::access::touch(self);
    }

    /// `output` is about to render a frame: put the open or leaving
    /// stack on it where it is due now and ask for the next frame while it
    /// moves. A leaving stack that has landed goes, and the windows show
    /// again in this frame, under where its cards were.
    pub fn flip_frame(&mut self, output: &Output) {
        let now = Instant::now();
        for leaving in [false, true] {
            let sw = &self.switcher;
            let st = if leaving { &sw.leaving } else { &sw.stack };
            let Some(st) = st.as_ref().filter(|st| &st.output == output) else {
                continue;
            };
            if !leaving && st.pick && st.roll.settled(now) {
                self.switcher_commit();
                continue;
            }
            let moving = st.moving(now);
            if leaving && !moving {
                if let Some(st) = self.switcher.leaving.take() {
                    self.destroy_flip(st);
                }
                continue;
            }
            if moving || st.stepping {
                self.flip_draw(leaving, now);
                if !moving && !leaving {
                    crate::access::touch(self);
                }
            }
            self.flip_desktop_tick(leaving);
            if moving {
                crate::backend::schedule(self, output);
                // The other outputs' dims fade with this one's, and cards cross them.
                let others: Vec<Output> = (self.scene.outputs().iter())
                    .filter(|o| *o != output)
                    .cloned()
                    .collect();
                crate::backend::schedule_on(self, &others, crate::backend::Ask::Content);
            }
        }
    }

    /// Lay the open stack, or the leaving one, out for `now` and update
    /// its node and the dims: the drawn entries get their pictures, the
    /// rest drop their live ones.
    fn flip_draw(&mut self, leaving: bool, now: Instant) {
        let sw = &mut self.switcher;
        let Some(st) = (if leaving {
            &mut sw.leaving
        } else {
            &mut sw.stack
        })
        .as_mut() else {
            return;
        };
        if !st.revealed() {
            return;
        }
        let local = st.local();
        let out = st.out.value(now);
        st.stepping = st.moving(now);
        let cards = flip::fly(
            local,
            &st.sizes,
            &st.flats,
            st.top,
            st.roll.value(now),
            out,
            &GEOMETRY,
        );
        let scale = st.output.current_scale().fractional_scale();
        let (entries, dims) = (st.entries.clone(), st.dims.clone());
        let pictures: Vec<(i32, i32)> = (st.sizes.iter().enumerate())
            .map(|(k, &size)| {
                let px = physical_size(size.into(), scale * st.picture_scale(k));
                (px.w, px.h)
            })
            .collect();
        let shade = st.shade.value(now) as f32;
        for dim in dims {
            self.scene.set_opacity(dim, shade);
        }
        for (k, (&e, px)) in entries.iter().zip(pictures).enumerate() {
            let drawn = cards.iter().any(|c| c.entry == k);
            self.place_flip_picture(leaving, k, e, drawn, px);
        }
        let sw = &mut self.switcher;
        let Some(st) = (if leaving {
            &mut sw.leaving
        } else {
            &mut sw.stack
        })
        .as_mut() else {
            return;
        };
        *st.draws.borrow_mut() = (cards.iter().rev())
            .map(|c| {
                let pic = &st.pics[c.entry];
                Draw {
                    card: pic.card.clone(),
                    slot: pic.slot.clone(),
                    to_screen: c.to_screen,
                    size: c.size,
                    alpha: c.alpha,
                }
            })
            .collect();
        st.cards = cards;
    }

    /// Give entry `k` (`e`) its picture at `px` device pixels when its
    /// card is `drawn`, or take a live one down when not: a window or
    /// the desktop live, a dialog as a still made once. A window's is made
    /// again when `px` grew past it (a minimized one that is to land).
    fn place_flip_picture(
        &mut self,
        leaving: bool,
        k: usize,
        e: Entry,
        drawn: bool,
        px: (i32, i32),
    ) {
        let Some(pic) = self.flip_pic(leaving, k) else {
            return;
        };
        if !drawn {
            if let Some(id) = pic.thumb.take() {
                pic.slot.borrow_mut().set(None);
                self.thumb_drop(id);
            } else if pic.desk.take().is_some() {
                pic.slot.borrow_mut().set(None);
            }
            return;
        }
        let small = pic.px.0 < px.0 || pic.px.1 < px.1;
        if (pic.thumb.is_some() && !small) || pic.still || pic.desk.is_some() {
            return;
        }
        let slot = pic.slot.clone();
        match e {
            Entry::Window(w) => {
                let Some(thumb) = self.whole_thumb_create(w, px, slot) else {
                    return;
                };
                let mut old = None;
                if let Some(pic) = self.flip_pic(leaving, k) {
                    old = pic.thumb.replace(thumb);
                    pic.px = px;
                }
                // After the new picture, so a hidden window is never suspended in between.
                if let Some(old) = old {
                    self.thumb_drop(old);
                }
            }
            Entry::Dialog(id) => {
                let Some((tree, rect)) = (self.dialogs.views.iter())
                    .find(|v| v.id == id)
                    .map(|v| (v.tree(), v.rect()))
                else {
                    return;
                };
                let scale = f64::from(px.0) / f64::from(rect.width.max(1));
                let still = self.flip_still(tree, rect, scale);
                slot.borrow_mut().set(still);
                if let Some(pic) = self.flip_pic(leaving, k) {
                    pic.still = true;
                }
            }
            Entry::Desktop => {
                let Some((area, scale)) = self.flip_desktop_view(leaving) else {
                    return;
                };
                let Some(target) = self.tree_target(area, scale, true) else {
                    return;
                };
                slot.borrow_mut().set(Some(target.texture().clone()));
                if let Some(pic) = self.flip_pic(leaving, k) {
                    pic.desk = Some(target);
                }
                self.flip_desktop_draw(leaving);
            }
        }
    }

    fn flip_still(
        &mut self,
        tree: TreeId,
        rect: Rect,
        scale: f64,
    ) -> Option<smithay::backend::renderer::gles::GlesTexture> {
        let texture = self.tree_still(tree, rect, scale, false)?;
        let renderer = &mut self.backend.as_mut()?.renderer;
        if let Err(e) = reprisefx::mipmaps(renderer, &texture) {
            log::warn!("3D switcher: no mipmaps: {e}");
        }
        Some(texture)
    }

    /// What the desktop's picture covers for the open stack, or the
    /// leaving one: the output's layout box, and the scale it draws at.
    fn flip_desktop_view(&self, leaving: bool) -> Option<(Rect, f64)> {
        let sw = &self.switcher;
        let st = if leaving { &sw.leaving } else { &sw.stack };
        let st = st.as_ref()?;
        let k = st.entries.iter().position(|&e| e == Entry::Desktop)?;
        let scale = st.output.current_scale().fractional_scale();
        Some((st.area, scale * st.picture_scale(k)))
    }

    /// A frame of the stack's output: the desktop's live picture of the
    /// open stack, or the leaving one, draws now when its last draw is
    /// `[previews] fps` behind, else a timer draws it then and asks for a
    /// frame if the desktop changed meanwhile.
    fn flip_desktop_tick(&mut self, leaving: bool) {
        let period = self.preview_period();
        let now = Instant::now();
        let sw = &self.switcher;
        let st = if leaving { &sw.leaving } else { &sw.stack };
        let Some(st) = st.as_ref() else {
            return;
        };
        if st.desk_timer.is_some() || !st.pics.iter().any(|p| p.desk.is_some()) {
            return;
        }
        let wait = crate::livepreview::preview_wait(st.desk_drawn, now, period);
        if wait.is_zero() {
            self.flip_desktop_draw(leaving);
            return;
        }
        let output = st.output.clone();
        let timer = self
            .handle
            .insert_source(Timer::from_duration(wait), move |_, _, state| {
                for leaving in [false, true] {
                    let sw = &mut state.switcher;
                    let st = if leaving {
                        &mut sw.leaving
                    } else {
                        &mut sw.stack
                    };
                    let Some(st) = st.as_mut().filter(|st| st.output == output) else {
                        continue;
                    };
                    st.desk_timer = None;
                    if state.flip_desktop_draw(leaving) {
                        crate::backend::schedule(state, &output);
                    }
                }
                TimeoutAction::Drop
            });
        let timer = match timer {
            Ok(t) => t,
            Err(e) => {
                log::warn!("3D switcher: no desktop timer: {}", e.error);
                return;
            }
        };
        let sw = &mut self.switcher;
        if let Some(st) = (if leaving {
            &mut sw.leaving
        } else {
            &mut sw.stack
        })
        .as_mut()
        {
            st.desk_timer = Some(timer);
        }
    }

    /// Bring the desktop's live picture of the open stack, or the leaving
    /// one, up to date, while its card is drawn: draw what changed in the
    /// background layer since its last draw, and its mipmaps after. Whether
    /// anything changed.
    fn flip_desktop_draw(&mut self, leaving: bool) -> bool {
        let sw = &self.switcher;
        let st = if leaving { &sw.leaving } else { &sw.stack };
        let Some(k) =
            (st.as_ref()).and_then(|st| st.entries.iter().position(|&e| e == Entry::Desktop))
        else {
            return false;
        };
        let Some((area, scale)) = self.flip_desktop_view(leaving) else {
            return false;
        };
        let Some(mut target) = self.flip_pic(leaving, k).and_then(|p| p.desk.take()) else {
            return false;
        };
        let tree = self.layers.background;
        let drew = self.tree_render(tree, area, scale, &mut target) == Some(true);
        if drew
            && let Some(b) = self.backend.as_mut()
            && let Err(e) = reprisefx::mipmaps(&mut b.renderer, target.texture())
        {
            log::warn!("3D switcher: no mipmaps: {e}");
        }
        if let Some(pic) = self.flip_pic(leaving, k) {
            pic.desk = Some(target);
            if drew {
                pic.slot.borrow_mut().touch();
            }
        }
        let sw = &mut self.switcher;
        if let Some(st) = (if leaving {
            &mut sw.leaving
        } else {
            &mut sw.stack
        })
        .as_mut()
        {
            st.desk_drawn = Some(Instant::now());
        }
        drew
    }

    fn flip_pic(&mut self, leaving: bool, k: usize) -> Option<&mut Pic> {
        let sw = &mut self.switcher;
        let st = if leaving {
            &mut sw.leaving
        } else {
            &mut sw.stack
        };
        st.as_mut()?.pics.get_mut(k)
    }

    /// Close the open stack: its cards fly back to the desktop as the dims
    /// fades. `picked` is the entry a commit switched to, which lands on top;
    /// None for a cancel.
    pub(crate) fn flip_leave(&mut self, mut st: Stack, picked: Option<usize>) {
        st.sizes = (st.entries.iter())
            .map(|&e| self.entry_size(e, st.area))
            .collect();
        st.flats = self.flip_flats(&st.entries, st.whole);
        if let Some(k) = picked {
            st.top = k;
        }
        let now = Instant::now();
        st.out = Tween::new(
            st.out.value(now),
            0.0,
            now,
            self.config.effects.motion_ms(CLOSE_MS),
            Ease::InOut,
        );
        st.shade
            .retarget(0.0, now, self.config.effects.motion_ms(CLOSE_MS));
        st.pick = false;
        for &dim in &st.dims {
            self.scene.set_input(dim, Input::Passthrough);
        }
        // The one it replaces goes with this one in place, so the frames
        // stay drawn for the cards.
        if let Some(old) = self.switcher.leaving.replace(st) {
            self.destroy_flip(old);
        }
        crate::backend::schedule_all(self, crate::backend::Ask::Content);
        crate::access::touch(self);
    }

    /// Take a stack down at once: its timer, its tree, and show the
    /// windows again; with no other stack left, the frames draw for the
    /// desktop again. The pointer finds what lies under it before the live
    /// pictures go, so a task button it rests on keeps the windows they
    /// show awake for its panel (`taskpreview::hover`).
    pub(crate) fn destroy_flip(&mut self, st: Stack) {
        for t in [st.reveal, st.desk_timer].into_iter().flatten() {
            self.handle.remove(t);
        }
        self.scene.destroy(st.tree);
        self.show_after_flip(&st.hidden);
        let sw = &self.switcher;
        if sw.cards && sw.stack.is_none() && sw.leaving.is_none() {
            self.switcher.cards = false;
            self.cards_changed();
            self.free_textures();
        }
        crate::access::touch(self);
        let p = self.pointer_location();
        self.repoint(p, InputTime::now());
        for id in st.pics.iter().filter_map(|p| p.thumb) {
            self.thumb_drop(id);
        }
        if !st.revealed() {
            crate::taskpreview::release(self);
            self.overview_drop_held();
        }
    }

    /// Drop `entry` from the open stack and the leaving one
    /// (`switcher_forget`): its card goes and the cards behind it move up
    /// into its place. False when it was not one of the open stack's.
    pub(crate) fn flip_forget(&mut self, entry: Entry) -> bool {
        let now = Instant::now();
        let roll_ms = self.config.effects.motion_ms(ROLL_MS);
        let leaving = self.switcher.leaving.as_mut();
        if let Some(pic) = leaving.and_then(|st| forget_entry(st, entry, now, roll_ms)) {
            if let Some(id) = pic.thumb {
                self.thumb_drop(id);
            }
            self.flip_draw(true, now);
            if let Some(o) = self.switcher.leaving.as_ref().map(|st| st.output.clone()) {
                crate::backend::schedule(self, &o);
            }
        }
        let open = self.switcher.stack.as_mut();
        let Some(pic) = open.and_then(|st| forget_entry(st, entry, now, roll_ms)) else {
            return false;
        };
        if let Some(id) = pic.thumb {
            self.thumb_drop(id);
        }
        true
    }

    /// Whether the open or leaving stack's output went, or any output came, went or moved, since
    /// the stack was laid out; any other layout pass (a config reload) keeps the stack.
    pub(crate) fn flip_misplaced(&self) -> bool {
        let sw = &self.switcher;
        let screens = self.output_boxes();
        [&sw.stack, &sw.leaving].into_iter().flatten().any(|st| {
            !self.scene.outputs().contains(&st.output)
                || self.layout_box(Some(&st.output)) != st.area
                || screens != st.screens
        })
    }

    /// A window or dialog opened (`map_window`, `open_dialog`) or came to this desktop (`desktops_changed`): one the open
    /// stack lists but does not hold joins it before the desktop
    /// (`flip::insert_roll`), shown as its card.
    pub(crate) fn flip_join(&mut self) {
        let Some(st) = self.switcher.stack.as_ref() else {
            return;
        };
        let (area, whole) = (st.area, st.whole);
        let fresh: Vec<Entry> = (self.flip_entries().into_iter())
            .filter(|e| !st.entries.contains(e))
            .collect();
        if fresh.is_empty() {
            return;
        }
        let now = Instant::now();
        let roll_ms = self.config.effects.motion_ms(ROLL_MS);
        for e in fresh {
            let size = self.entry_size(e, area);
            let flat = self.flip_flats(&[e], whole)[0];
            let Some(st) = self.switcher.stack.as_mut() else {
                return;
            };
            join_entry(st, e, size, flat, now, roll_ms);
        }
        self.flip_moved();
    }

    /// `heir` takes `gone`'s card in the open and leaving stacks, at its size with a new picture
    /// (`switcher_forget`). False when `gone` was not one of the open stack's.
    pub(crate) fn flip_replace(&mut self, gone: Entry, heir: Entry) -> bool {
        let mut open = false;
        for leaving in [false, true] {
            let sw = &self.switcher;
            let st = if leaving { &sw.leaving } else { &sw.stack };
            let Some((k, area, whole)) = st.as_ref().and_then(|st| {
                let k = st.entries.iter().position(|&x| x == gone)?;
                Some((k, st.area, st.whole))
            }) else {
                continue;
            };
            let size = self.entry_size(heir, area);
            let flat = self.flip_flats(&[heir], whole)[0];
            let sw = &mut self.switcher;
            let st = if leaving {
                &mut sw.leaving
            } else {
                &mut sw.stack
            };
            let Some(st) = st.as_mut() else {
                continue;
            };
            st.entries[k] = heir;
            st.sizes[k] = size;
            st.flats[k] = flat;
            let pic = std::mem::replace(&mut st.pics[k], Pic::new());
            let output = st.output.clone();
            if let Some(id) = pic.thumb {
                self.thumb_drop(id);
            }
            if leaving {
                self.flip_draw(true, Instant::now());
                crate::backend::schedule(self, &output);
            }
            open |= !leaving;
        }
        open
    }

    /// `w`'s frame changed size or place (`relayout`): its card in the
    /// open or leaving stack takes the new size, with a new picture at
    /// it, and flies from or to where the window now lies.
    pub(crate) fn flip_window_changed(&mut self, w: WindowId) {
        let e = Entry::Window(w);
        for leaving in [false, true] {
            let sw = &self.switcher;
            let st = if leaving { &sw.leaving } else { &sw.stack };
            let Some((k, area, whole)) = st.as_ref().and_then(|st| {
                let k = st.entries.iter().position(|&x| x == e)?;
                Some((k, st.area, st.whole))
            }) else {
                continue;
            };
            let size = self.entry_size(e, area);
            let flat = self.flip_flats(&[e], whole)[0];
            let sw = &mut self.switcher;
            let Some(st) = (if leaving {
                &mut sw.leaving
            } else {
                &mut sw.stack
            })
            .as_mut() else {
                continue;
            };
            if st.sizes[k] == size && st.flats[k] == flat {
                continue;
            }
            st.flats[k] = flat;
            let mut drop = None;
            if st.sizes[k] != size {
                st.sizes[k] = size;
                drop = st.pics[k].thumb.take();
                st.pics[k].slot.borrow_mut().set(None);
            }
            let output = st.output.clone();
            self.flip_draw(leaving, Instant::now());
            // After the new picture, so a hidden window is never suspended in between.
            if let Some(id) = drop {
                self.thumb_drop(id);
            }
            crate::backend::schedule(self, &output);
        }
    }

    pub fn flip_access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{ROOT, accesskit::Role};
        let st = self.switcher.stack.as_ref()?;
        let titles: Vec<String> = st.entries.iter().map(|&e| self.entry_title(e)).collect();
        let mut tree = crate::access::root(Role::Window, &tr!("bar-switcher-name"), st.whole);
        let focus = flip::access(&titles, st.selected, &st.cards, st.local(), &mut tree, ROOT);
        tree.set_focus(focus);
        Some(tree)
    }
}

fn logical(r: Rect) -> Rectangle<i32, Logical> {
    Rectangle::new((r.x, r.y).into(), (r.width, r.height).into())
}

/// Put `entry` (`size`, lying at `flat`) into `st` at `now`, before the
/// desktop: the position, the selection and the top entry move so every
/// card keeps its place (`flip::insert_roll`). A step rolling onto the
/// desktop ends on `entry`, which takes the selection; a pick does not.
fn join_entry(
    st: &mut Stack,
    entry: Entry,
    size: (i32, i32),
    flat: Option<Rect>,
    now: Instant,
    roll_ms: u32,
) {
    let n = st.entries.len();
    let i = (st.entries.iter())
        .position(|&e| e == Entry::Desktop)
        .unwrap_or(n);
    let (at, to) = flip::insert_roll(st.roll.value(now), st.roll.target(), n, i, !st.pick);
    st.roll = Tween::at(at);
    if to != at {
        st.roll.retarget(to, now, roll_ms);
    }
    if st.selected > i || (st.selected == i && to.rem_euclid((n + 1) as f64) != i as f64) {
        st.selected += 1;
    }
    if st.top >= i {
        st.top += 1;
    }
    st.entries.insert(i, entry);
    st.sizes.insert(i, size);
    st.flats.insert(i, flat);
    st.pics.insert(i, Pic::new());
}

/// Take `entry` out of `st` at `now`: the position and selection move so
/// the cards in front stay and the ones behind move up one
/// (`flip::forget_roll`). Returns its picture, for its live thumb to drop;
/// None when it was not one of `st`'s.
fn forget_entry(st: &mut Stack, entry: Entry, now: Instant, roll_ms: u32) -> Option<Pic> {
    let k = st.entries.iter().position(|&e| e == entry)?;
    let n = st.entries.len();
    if st.pick && st.selected == k {
        st.pick = false;
    }
    st.selected = flip::forget(st.selected as f64, n, k).round() as usize;
    let (at, to) = flip::forget_roll(st.roll.value(now), st.roll.target(), n, k);
    st.roll = Tween::at(at);
    if to != at {
        st.roll.retarget(to, now, roll_ms);
    }
    st.entries.remove(k);
    st.sizes.remove(k);
    st.flats.remove(k);
    st.top = match st.top {
        t if t > k => t - 1,
        t if t == k => 0,
        t => t,
    };
    Some(st.pics.remove(k))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crate::config::Config;
    use crate::harness::Harness;
    use crate::switcherview::Entry;

    fn glass() -> Harness {
        let config = Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        let mut h = Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h
    }

    fn stacked(h: &Harness) -> Option<Vec<Entry>> {
        h.state.switcher.stack.as_ref().map(|st| st.entries.clone())
    }

    #[test]
    fn a_window_under_an_opaque_fullscreen_one_asks_no_frames_while_the_stack_opens() {
        use crate::harness::{TestClient, Toplevel};
        fn asks(h: &mut Harness, c: &mut TestClient, t: Toplevel) -> bool {
            crate::backend::take_asks();
            h.draw_self(c, t, 0xff40_4040);
            (crate::backend::take_asks().iter())
                .any(|(_, a)| matches!(a, crate::backend::Ask::Commit(_)))
        }
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "printer", 200, 100);
        let f = h.map_toplevel(&mut c, "player", 300, 200);
        h.state.set_fullscreen(f.id, true);
        h.roundtrip(&mut c);
        h.draw_opaque(&mut c, f, 0xff00_0000);
        assert!(!asks(&mut h, &mut c, t), "covered before the stack");
        h.state.open_flip(crate::keys::MOD_LOGO);
        assert!(stacked(&h).is_some(), "the stack is up");
        assert!(
            !asks(&mut h, &mut c, t),
            "the cards' node over it before they show"
        );
    }

    #[test]
    fn a_reload_that_leaves_the_output_alone_keeps_the_stack_up() {
        let mut h = glass();
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.open_flip(crate::keys::MOD_LOGO);
        assert!(stacked(&h).is_some(), "the stack is up");
        let mut calmer = h.state.config.clone();
        calmer.effects.hover_fade = !calmer.effects.hover_fade;
        crate::configwatch::reload(&mut h.state, calmer);
        h.dispatch();
        assert!(stacked(&h).is_some(), "a reload of another key keeps it");
        let mut wide = h.state.config.clone();
        wide.interface = reprisekit::interface::Interface::Blue;
        crate::configwatch::reload(&mut h.state, wide);
        h.dispatch();
        assert!(stacked(&h).is_none(), "leaving Glass ends it");
    }

    #[test]
    fn under_reduce_motion_the_stack_opens_rolls_and_leaves_at_once() {
        let config =
            Config::parse("[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = true\n")
                .unwrap();
        let mut h = Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.open_flip(crate::keys::MOD_LOGO);
        h.state.flip_reveal();
        let now = Instant::now();
        let st = h.state.switcher.stack.as_ref().expect("the stack is up");
        assert!(!st.moving(now), "the cards stand in the stack at once");
        h.state.flip_step(false);
        let st = h.state.switcher.stack.as_ref().unwrap();
        assert!(!st.moving(now), "a step stands at once");
        h.state.switcher_cancel();
        let gone = h.state.switcher.leaving.as_ref();
        assert!(gone.is_none_or(|st| !st.moving(now)), "no flight back");
    }

    #[test]
    fn a_minimized_window_resizing_itself_under_the_stack_gets_no_configure() {
        let mut h = glass();
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.set_minimized(a.id, true);
        h.state.open_flip(crate::keys::MOD_LOGO);
        h.state.flip_reveal();
        h.roundtrip(&mut c);
        assert!(h.state.live_previews.shows(a.id), "its card shows it live");
        let before = c.side.shells[a.shell].configures;
        h.resize_self(&mut c, a, 400, 300);
        h.roundtrip(&mut c);
        assert!(h.state.live_previews.shows(a.id), "its card still does");
        assert_eq!(c.side.shells[a.shell].configures, before);
    }

    #[test]
    fn opening_the_stack_over_a_minimized_windows_preview_panel_never_suspends_it() {
        // Picked from its card, closed with no pick, released before the stack shows.
        for end in ["pick", "cancel", "unseen"] {
            let mut h = glass();
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            h.map_toplevel(&mut c, "two", 300, 200);
            h.state.set_minimized(a.id, true);
            let bar = &h.state.bars[0];
            let i = (bar.slots.iter().position(|s| s.windows == [a.id])).expect("its task button");
            let tree = bar.tree;
            crate::taskpreview::hover(&mut h.state, tree, crate::taskbar::TaskbarHit::Task(i));
            h.until("the panel", |s| s.task_preview.is_shown());
            h.roundtrip(&mut c);
            let heard = &c.side.shells[a.shell].suspended;
            assert_eq!(
                heard.last(),
                Some(&false),
                "its picture in the panel wakes it"
            );
            let heard = heard.len();
            h.state.open_flip(crate::keys::MOD_LOGO);
            h.roundtrip(&mut c);
            assert!(
                !h.state.task_preview.is_shown(),
                "the stack takes the panel down"
            );
            if end == "unseen" {
                h.state.switcher_commit();
                h.until("the panel faded", |s| !s.task_preview.fading());
                h.roundtrip(&mut c);
                assert_eq!(
                    c.side.shells[a.shell].suspended[heard..],
                    [true],
                    "one Suspended once nothing shows it"
                );
                continue;
            }
            h.state.flip_reveal();
            h.roundtrip(&mut c);
            assert!(h.state.live_previews.shows(a.id), "its card shows it live");
            assert_eq!(
                c.side.shells[a.shell].suspended[heard..],
                [false; 0],
                "the panel's picture hands over to the card's with no configure"
            );
            if end == "pick" {
                let st = h.state.switcher.stack.as_ref().unwrap();
                let k = st.entries.iter().position(|&e| e == Entry::Window(a.id));
                h.state.flip_select(k.expect("its card"));
                h.state.switcher_commit();
                assert!(!h.state.win(a.id).unwrap().minimized, "it came up");
                h.roundtrip(&mut c);
                assert!(
                    !c.side.shells[a.shell].suspended[heard..].contains(&true),
                    "never suspended between the panel and the pick"
                );
                h.state.switcher_cancel();
                h.state.set_minimized(a.id, true);
            } else {
                h.state.switcher_escape();
                h.state.switcher_cancel();
            }
            h.until("the panel faded", |s| !s.task_preview.fading());
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.shells[a.shell].suspended.last(),
                Some(&true),
                "no picture outlives the stack and the panel, {end}"
            );
        }
    }

    #[test]
    fn super_tab_from_the_overview_never_suspends_a_minimized_window() {
        // Picked from its card, closed with no pick, released before the stack shows.
        for end in ["pick", "cancel", "unseen"] {
            let mut h = glass();
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200);
            h.map_toplevel(&mut c, "two", 300, 200);
            h.state.set_minimized(a.id, true);
            h.state.open_overview();
            h.roundtrip(&mut c);
            let heard = &c.side.shells[a.shell].suspended;
            assert_eq!(heard.last(), Some(&false), "its cell wakes it");
            let heard = heard.len();
            h.state
                .run_action(&crate::config::Action::Flip, crate::keys::MOD_LOGO);
            h.roundtrip(&mut c);
            assert!(h.state.overview.view.is_none(), "the stack takes over");
            assert_eq!(
                c.side.shells[a.shell].suspended[heard..],
                [false; 0],
                "awake until the stack shows"
            );
            if end == "unseen" {
                h.state.switcher_commit();
                h.roundtrip(&mut c);
                assert_eq!(
                    c.side.shells[a.shell].suspended[heard..],
                    [true],
                    "one Suspended once nothing shows it"
                );
                continue;
            }
            h.state.flip_reveal();
            h.roundtrip(&mut c);
            assert!(h.state.live_previews.shows(a.id), "its card shows it live");
            assert_eq!(
                c.side.shells[a.shell].suspended[heard..],
                [false; 0],
                "the cell's picture hands over to the card's with no configure"
            );
            if end == "pick" {
                let st = h.state.switcher.stack.as_ref().unwrap();
                let k = st.entries.iter().position(|&e| e == Entry::Window(a.id));
                h.state.flip_select(k.expect("its card"));
                h.state.switcher_commit();
                assert!(!h.state.win(a.id).unwrap().minimized, "it came up");
                h.roundtrip(&mut c);
                assert!(
                    !c.side.shells[a.shell].suspended[heard..].contains(&true),
                    "never suspended between the overview and the pick"
                );
                h.state.switcher_cancel();
                h.state.set_minimized(a.id, true);
                h.roundtrip(&mut c);
                assert_eq!(
                    c.side.shells[a.shell].suspended.last(),
                    Some(&true),
                    "minimized again, nothing shows it"
                );
            } else {
                h.state.switcher_escape();
                h.state.switcher_cancel();
                h.roundtrip(&mut c);
                assert_eq!(
                    c.side.shells[a.shell].suspended[heard..],
                    [true],
                    "one Suspended once nothing shows it"
                );
            }
        }
    }

    #[test]
    fn a_card_that_lands_on_no_window_is_pictured_no_larger_than_the_stack_draws_it() {
        let mut h = glass();
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "one", 300, 200).id;
        let b = h.map_toplevel(&mut c, "two", 300, 200).id;
        h.state.set_minimized(a, true);
        h.state.open_flip(crate::keys::MOD_LOGO);
        h.state.flip_reveal();
        let picture = |h: &Harness, leaving: bool, e: Entry| {
            let sw = &h.state.switcher;
            let st = if leaving { &sw.leaving } else { &sw.stack };
            let st = st.as_ref().expect("a stack");
            let k = st.entries.iter().position(|&x| x == e).expect("its card");
            (st.pics[k].px, st.sizes[k], st.picture_scale(k))
        };
        let half_open = std::time::Duration::from_millis(u64::from(super::OPEN_MS / 2));
        h.state.flip_draw(false, Instant::now() + half_open);
        let (px, size, _) = picture(&h, false, Entry::Window(b));
        assert_eq!(px, size, "the shown one flies from its window at full size");
        let (px, size, _) = picture(&h, false, Entry::Window(a));
        assert!(
            px.0 > size.0 / 2 && px.0 < size.0 * 4 / 5,
            "the minimized one fades in where it stands: {px:?} of {size:?}"
        );
        let (_, _, scale) = picture(&h, false, Entry::Desktop);
        assert!(scale > 0.4 && scale < 0.7, "so does the desktop: {scale}");
        let st = h.state.switcher.stack.as_ref().unwrap();
        let k = st.entries.iter().position(|&e| e == Entry::Window(a));
        h.state.flip_select(k.unwrap());
        h.state.switcher_commit();
        h.state.flip_draw(true, Instant::now());
        let (px, size, _) = picture(&h, true, Entry::Window(a));
        assert_eq!(px, size, "picked, it lands on its window at full size");
        assert_eq!(h.state.thumbs_of(a), 1, "the smaller picture went");
    }

    #[test]
    fn a_closed_stacks_pictures_are_freed_unless_another_shows_first() {
        let mut h = glass();
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        let open = |h: &mut Harness| {
            h.state.open_flip(crate::keys::MOD_LOGO);
            h.state.flip_reveal();
        };
        open(&mut h);
        assert!(h.state.freeing.is_none());
        h.state.switcher_cancel();
        assert!(h.state.freeing.is_some(), "closed");
        h.state.open_flip(crate::keys::MOD_LOGO);
        h.state.switcher_cancel();
        assert!(h.state.freeing.is_some(), "a tap shows no stack");
        open(&mut h);
        assert!(h.state.freeing.is_none(), "open again");
        h.state.switcher_cancel();
    }

    #[test]
    fn a_window_joining_as_a_step_rolls_onto_the_desktop_takes_the_step() {
        let mut h = glass();
        let mut c = h.connect();
        h.map_toplevel(&mut c, "one", 300, 200);
        h.map_toplevel(&mut c, "two", 300, 200);
        h.state.open_flip(crate::keys::MOD_LOGO);
        h.state.flip_reveal();
        h.state.flip_step(false);
        h.state.flip_step(false);
        let st = h.state.switcher.stack.as_ref().expect("the stack is up");
        assert_eq!(st.entries[st.selected], Entry::Desktop);
        let from = st.roll.value(Instant::now());
        let three = h.map_toplevel(&mut c, "three", 300, 200).id;
        let st = h.state.switcher.stack.as_ref().expect("still up");
        assert_eq!(st.entries.len(), 4);
        assert_eq!(st.entries[st.selected], Entry::Window(three));
        let to = st.roll.target();
        assert_eq!(to.rem_euclid(4.0), st.selected as f64);
        assert!(
            to - from <= 2.0 + 1e-9,
            "the roll ends on the new card, 2 steps from {from}: {to}"
        );
    }

    #[test]
    fn a_window_brought_to_this_desktop_joins_the_open_stack() {
        let mut h = glass();
        let mut c = h.connect();
        h.map_toplevel(&mut c, "here", 300, 200);
        let away = h.map_toplevel(&mut c, "away", 300, 200).id;
        h.state.move_to_desktop(&[away], 2);
        h.state.open_flip(crate::keys::MOD_LOGO);
        let before = stacked(&h).expect("the stack is up");
        assert!(!before.contains(&Entry::Window(away)));
        h.state.set_desktop_count(1);
        h.dispatch();
        let after = stacked(&h).expect("still up");
        assert!(
            after.contains(&Entry::Window(away)),
            "its card joins: {after:?}"
        );
    }

    #[test]
    fn the_stack_dims_every_output_and_hides_the_windows_of_each() {
        let mut h = glass();
        let two = h.output("TEST-2", 800, 600);
        let mut c = h.connect();
        let here = h.map_toplevel(&mut c, "here", 300, 200).id;
        let there = h.map_toplevel(&mut c, "there", 300, 200).id;
        h.state.move_to_output(there, &two);
        h.pointer_to(10.0, 10.0);
        h.state.open_flip(crate::keys::MOD_LOGO);
        h.state.flip_reveal();
        let end = Instant::now() + std::time::Duration::from_millis(u64::from(super::OPEN_MS));
        h.state.flip_draw(false, end);
        let st = h.state.switcher.stack.as_ref().expect("the stack is up");
        assert!(
            st.entries.contains(&Entry::Window(there)),
            "it holds both windows"
        );
        let screens: Vec<crate::raster::Rect> = (h.state.scene.outputs().iter())
            .map(|o| h.state.layout_box(Some(o)))
            .collect();
        assert_eq!(screens.len(), 2);
        for (k, &dim) in st.dims.iter().enumerate() {
            let at = h
                .state
                .scene
                .position(dim)
                .expect("the dim is on the scene");
            let s = screens[k];
            assert_eq!(
                (at.x + st.area.x, at.y + st.area.y),
                (s.x, s.y),
                "dim {k} lies on its output"
            );
            assert_eq!(h.state.scene.opacity(dim), Some(1.0), "dim {k} is in full");
        }
        assert_eq!(st.dims.len(), 2, "one dim per output");
        for w in [here, there] {
            let tree = h.state.win(w).unwrap().tree;
            assert!(
                h.state.scene.outputs_of(tree).is_empty(),
                "{w:?} draws live on no output while its card is up"
            );
            assert!(h.state.carded(w), "{w:?} draws as a card");
        }
    }

    #[test]
    fn a_card_flies_out_of_and_back_onto_its_window_on_another_output() {
        let mut h = glass();
        let two = h.output("TEST-2", 800, 600);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "here", 300, 200);
        let there = h.map_toplevel(&mut c, "there", 300, 200).id;
        h.state.move_to_output(there, &two);
        let on_two = h.state.layout_box(Some(&two));
        let frame = h.state.win(there).unwrap().frame_rect();
        // Where the card of `there` lies on the layout, by its centre.
        let centre = |h: &Harness, leaving: bool| {
            let sw = &h.state.switcher;
            let st = if leaving { &sw.leaving } else { &sw.stack };
            let st = st.as_ref().expect("a stack");
            let k = st.entries.iter().position(|&e| e == Entry::Window(there));
            let c = st
                .cards
                .iter()
                .find(|c| Some(c.entry) == k)
                .expect("its card");
            let b = c.bounds;
            (
                st.whole.x + b.x + b.width / 2,
                st.whole.y + b.y + b.height / 2,
            )
        };
        let opened = |h: &mut Harness| {
            h.pointer_to(10.0, 10.0);
            h.state.open_flip(crate::keys::MOD_LOGO);
            h.state.flip_reveal();
            h.state.flip_draw(false, Instant::now());
        };
        let open = std::time::Duration::from_millis(u64::from(super::OPEN_MS));
        let close = std::time::Duration::from_millis(u64::from(super::CLOSE_MS));
        opened(&mut h);
        let (x, y) = centre(&h, false);
        assert!(
            frame.contains(x, y) && on_two.contains(x, y),
            "at reveal the card lies on its window: ({x}, {y}) in {frame:?}"
        );
        h.state.flip_draw(false, Instant::now() + open);
        let st = h.state.switcher.stack.as_ref().unwrap();
        assert!(
            st.area.contains(centre(&h, false).0, centre(&h, false).1),
            "then in the stack"
        );
        h.state.switcher_escape();
        h.state.flip_draw(true, Instant::now() + close);
        let (x, y) = centre(&h, true);
        assert!(
            frame.contains(x, y),
            "a cancel lands it back on its window: ({x}, {y})"
        );
        opened(&mut h);
        h.state.flip_draw(false, Instant::now() + open);
        let k = (h.state.switcher.stack.as_ref().unwrap().entries.iter())
            .position(|&e| e == Entry::Window(there))
            .unwrap();
        h.state.flip_select(k);
        h.state.switcher_commit();
        h.state.flip_draw(true, Instant::now() + close);
        let (x, y) = centre(&h, true);
        assert!(
            frame.contains(x, y),
            "a pick lands it on its window: ({x}, {y})"
        );
    }
}
