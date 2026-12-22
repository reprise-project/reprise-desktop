use std::rc::Rc;
use std::sync::{Arc, Weak};

use reprisekit::classic::frame::{FrameGeometry, FrameHit, FrameState, frame_canvas_size};
use reprisekit::controls::captiontabs::{self, CaptionTabs, TabEntry};
use reprisekit::frame::FRAME_CANVAS_MAX;
use reprisekit::glass::{Material, shadow, tint};
use reprisekit::look::Sheet;
use reprisekit::paint::Look;
use reprisescene::{BufferId, Input, NodeId, TreeId};
use smithay::backend::renderer::{Color32F, element::solid::SolidColorBuffer};
use smithay::utils::{Logical, Rectangle};

use crate::compositor::{DeskScene, State};
use crate::glass::{frame_pane, sheet_pane};
use crate::output::upload_scaled;
use crate::raster::{Canvas, Rect};

use super::{ClientGlass, ClientGlassKey, SheetNodes, Window, WindowId};

/// Glass shadow pieces per (scale, active, square corners), drawn once and shared; each window's
/// nodes take their own pixel copy.
#[derive(Default)]
pub struct ShadowCache(pub(super) Vec<(ShadowKey, Rc<[Canvas; 8]>)>);

pub(super) type ShadowKey = (i32, bool, bool);

impl ShadowCache {
    pub fn pieces(&mut self, scale: i32, active: bool, square: bool) -> Rc<[Canvas; 8]> {
        let key = (scale, active, square);
        if let Some((_, p)) = self.0.iter().find(|(k, _)| *k == key) {
            return p.clone();
        }
        let p: Rc<[Canvas; 8]> = Rc::new(std::array::from_fn(|i| {
            if square {
                reprisekit::glass::square::shadow_piece(active, i, scale)
            } else {
                shadow::piece(active, i, scale)
            }
        }));
        self.0.push((key, p.clone()));
        p
    }
}

/// The frames `redraw_frame` put off inside `State::batch_frames`, each once, in the order first
/// asked for.
#[derive(Default)]
pub struct FrameBatch(Option<Vec<WindowId>>);

impl FrameBatch {
    /// Start a batch; false if one is open already (the outer one draws).
    pub(super) fn begin(&mut self) -> bool {
        if self.0.is_some() {
            return false;
        }
        self.0 = Some(Vec::new());
        true
    }

    /// Whether `w`'s redraw waits for the batch's end.
    pub(super) fn put_off(&mut self, w: WindowId) -> bool {
        let Some(batch) = self.0.as_mut() else {
            return false;
        };
        if !batch.contains(&w) {
            batch.push(w);
        }
        true
    }

    pub(super) fn end(&mut self) -> Vec<WindowId> {
        self.0.take().unwrap_or_default()
    }
}

/// Whether (`x`, `y`) takes the pointer: clear pixels of a styled caption's cut corner pass
/// through.
fn frame_takes(
    look: &reprisekit::paint::Look,
    geom: &FrameGeometry,
    active: bool,
    maximized: bool,
    x: i32,
    y: i32,
) -> bool {
    match look.style() {
        Some(style) => {
            reprisekit::style::frame::frame_opaque_at(style, geom, active, maximized, x, y)
        }
        None => true,
    }
}

impl State {
    pub fn redraw_frame(&mut self, w: WindowId) {
        if self.frame_batch.put_off(w) {
            return;
        }
        crate::peek::take_sheet(self, w);
        self.place_backdrop(w);
        crate::access::frame_changed(self);
        let pose = self.peek.pose(w);
        let sheet = pose.and_then(|p| p.sheet);
        let Some(framed) = self.win(w).map(Window::has_frame) else {
            return;
        };
        if framed || sheet.is_some() {
            let target = self.target_for_window(w);
            if let Some(win) = self.win_mut(w) {
                win.frame_target = target;
            }
        }
        self.place_shadow(w);
        for kind in [Sheet::Glass, Sheet::Outline] {
            match pose.is_some_and(|p| p.share(kind) > 0.0 || p.sheet == Some(kind)) {
                true => self.draw_sheet(w, kind),
                false => self.unsheet(w, kind),
            }
        }
        // A sheet at rest hides the strips; the fade back draws them first.
        if framed && !pose.is_some_and(|p| p.rest() && sheet.is_some()) {
            self.draw_strips(w, false);
        }
        self.pose_peek(w);
    }

    /// Set `w`'s nodes to its peek fade (`peek::Pose`): the content, frame strips, client glass
    /// and an outline's glass and shadow fade out as the sheets fade in.
    pub(crate) fn pose_peek(&mut self, w: WindowId) {
        let pose = self.peek.pose(w);
        let on = self.peek.content_was_on(w);
        let State { scene, windows, .. } = self;
        let Some(win) = windows.iter().find(|x| x.id == w) else {
            return;
        };
        let (k, sheet, hidden, rest) = pose.map_or((0.0, None, false, false), |p| {
            (p.k, p.sheet, p.hidden, p.rest())
        });
        let pass = |through: bool| match through {
            true => Input::Passthrough,
            false => Input::All,
        };
        scene.set_opacity(win.content, if rest { 1.0 } else { 1.0 - k });
        scene.set_input(win.content, pass(hidden));
        if hidden {
            scene.set_enabled(win.content, on && !rest);
        }
        let frame = if sheet.is_some() { 1.0 - k } else { 1.0 };
        scene.set_opacity(win.frame_tree, frame);
        scene.set_enabled(win.frame_tree, !(sheet.is_some() && rest));
        scene.set_input(win.frame_tree, pass(sheet.is_some() && hidden));
        for g in &win.client_glass {
            scene.set_opacity(g.buffer, frame);
        }
        for kind in [Sheet::Glass, Sheet::Outline] {
            let nodes = &win.sheets[SheetNodes::of(kind)];
            let share = pose.map_or(0.0, |p| p.share(kind));
            let target = hidden && sheet == Some(kind);
            scene.set_opacity(nodes.tree, k * share);
            scene.set_enabled(nodes.tree, nodes.drawn && (target || k * share > 0.0));
            scene.set_input(nodes.tree, pass(!target));
        }
        let glass = pose.map_or(1.0, |p| 1.0 - k * p.share(Sheet::Outline));
        scene.set_opacity(win.backdrop, glass);
        for sb in win.shadow {
            scene.set_opacity(sb, glass);
        }
    }

    /// The sheet `w`'s glass and shadow are placed for: the glass sheet's while it shows or is
    /// faded to, and an outline's (none) only once nothing else shows.
    fn placed_sheet(&self, w: WindowId) -> Option<Sheet> {
        let pose = self.peek.pose(w)?;
        match pose.sheet? {
            Sheet::Outline if pose.share(Sheet::Glass) == 0.0 => {
                pose.rest().then_some(Sheet::Outline)
            }
            _ => Some(Sheet::Glass),
        }
    }

    /// Run `f` with `redraw_frame` put off: each frame it asked for draws once afterwards, in its
    /// final state. The frames drawn afterwards ask for frames as `redraw_changed` does: a
    /// `redraw_changed` inside `f` ends before they draw.
    pub fn batch_frames(&mut self, f: impl FnOnce(&mut Self)) {
        self.redraw_changed(|s| {
            let outer = s.frame_batch.begin();
            f(s);
            if outer {
                for w in s.frame_batch.end() {
                    s.redraw_frame(w);
                }
            }
        });
    }

    /// Whether `w` shows as a sheet: peek hides it, it is not fullscreen, and the look draws a
    /// sheet (opaque with transparency off).
    pub(crate) fn is_sheet(&self, w: WindowId) -> bool {
        self.sheet_of(w).is_some()
    }

    /// The sheet `w` shows as while [`Self::is_sheet`].
    pub(crate) fn sheet_of(&self, w: WindowId) -> Option<Sheet> {
        let sheet = self.peek.sheet();
        (self.peek.hides(w)
            && self.win(w).is_some_and(|x| !x.fullscreen)
            && reprisekit::look::sheet_edge(&self.config.theme, sheet).is_some())
        .then_some(sheet)
    }

    /// Draw `w`'s `sheet` over its whole rect: edges in four strips, the plain middle stretched
    /// in between. The sheet takes the pointer (`scene_hit` swallows it) except at its clear corners.
    fn draw_sheet(&mut self, w: WindowId, sheet: Sheet) {
        self.thumbs_frame(w);
        let Some(scale) = self.win(w).map(|x| x.frame_target.scale()) else {
            return;
        };
        let theme = self.config.theme.scaled(scale);
        let Some(edge) = reprisekit::look::sheet_edge(&theme, sheet) else {
            self.unsheet(w, sheet);
            return;
        };
        let Some(win) = self.win_mut(w) else {
            return;
        };
        let nodes = &mut win.sheets[SheetNodes::of(sheet)];
        nodes.drawn = true;
        let (edges, middle) = (nodes.edges, nodes.middle);
        let (fw, fh) = win.geom.total;
        let e = edge.min(fw / 2).min(fh / 2);
        let pieces = [
            Rect::new(0, 0, fw, e),
            Rect::new(0, e, e, fh - 2 * e),
            Rect::new(fw - e, e, e, fh - 2 * e),
            Rect::new(0, fh - e, fw, e),
        ];
        let whole = |at: (i32, i32)| Rect::new(-at.0, -at.1, fw * scale, fh * scale);
        for (sb, r) in edges.into_iter().zip(pieces) {
            if r.is_empty() {
                self.scene.set_enabled(sb, false);
                continue;
            }
            let (cw, ch) = frame_canvas_size((r.width * scale, r.height * scale));
            let mut c = Canvas::new(cw, ch);
            reprisekit::look::draw_sheet(&mut c, &theme, whole((r.x * scale, r.y * scale)), sheet);
            upload_scaled(&mut self.scene, sb, &c, scale);
            self.scene.set_position(sb, r.x, r.y);
            let look = self.config.theme.look.clone();
            self.scene.set_input(
                sb,
                Input::Test(Box::new(move |p| {
                    let (x, y) = (p.x.floor() as i32 + r.x, p.y.floor() as i32 + r.y);
                    reprisekit::look::sheet_takes(&look, sheet, (fw, fh), x, y)
                })),
            );
            self.scene.set_enabled(sb, true);
        }
        let inside = Rect::new(e, e, fw - 2 * e, fh - 2 * e);
        if inside.is_empty() {
            self.scene.set_enabled(middle, false);
            return;
        }
        let mut c = Canvas::new(1, 1);
        let middle_at = whole((fw * scale / 2, fh * scale / 2));
        reprisekit::look::draw_sheet(&mut c, &theme, middle_at, sheet);
        self.scene.buffer_set_canvas(middle, &c.pixels, 1, 1);
        self.scene
            .buffer_set_dest_size(middle, Some((inside.width, inside.height).into()));
        self.scene.set_position(middle, inside.x, inside.y);
        self.scene.set_enabled(middle, true);
    }

    /// Turn off the `sheet` `draw_sheet` drew.
    fn unsheet(&mut self, w: WindowId, sheet: Sheet) {
        let Some(nodes) = self
            .win_mut(w)
            .map(|x| &mut x.sheets[SheetNodes::of(sheet)])
            .filter(|n| n.drawn)
        else {
            return;
        };
        nodes.drawn = false;
        let tree = nodes.tree;
        self.scene.set_enabled(tree, false);
    }

    /// The 3D switcher's cards came up or went: while up, every frame draws inactive and
    /// their shadows hide (`carded`).
    pub(crate) fn cards_changed(&mut self) {
        let ids: Vec<(WindowId, bool)> = (self.windows.iter())
            .map(|x| (x.id, x.minimized || Some(x.id) == self.focused))
            .collect();
        for (w, redraw) in ids {
            if redraw {
                self.redraw_frame(w);
            } else {
                self.place_shadow(w);
            }
        }
    }

    /// Whether `w`'s frame draws active: focused, and no shell surface holds its keys.
    pub(crate) fn draws_active(&self, w: WindowId) -> bool {
        self.focused == Some(w) && !self.shell_holds_keys()
    }

    pub fn redraw_caption(&mut self, w: WindowId) {
        if self.is_sheet(w) {
            return;
        }
        if self.win(w).is_some_and(Window::has_frame) {
            self.draw_strips(w, true);
            self.redraw_window(w);
        }
        let shown = self.tabs.groups.shown_of(w);
        if shown != w && self.win(shown).is_some_and(Window::has_frame) {
            self.draw_strips(shown, true);
            self.redraw_window(shown);
        }
    }

    /// Ask for frames on the outputs showing `w`'s tree, for an edit of its frame.
    pub fn redraw_window(&mut self, w: WindowId) {
        let Some(tree) = self.win(w).map(|x| x.tree) else {
            return;
        };
        let outputs = self.outputs_of_nodes(&[tree.into()]);
        crate::backend::schedule_on(self, &outputs, crate::backend::Ask::Scene);
    }

    fn draw_strips(&mut self, w: WindowId, only_top: bool) {
        self.thumbs_frame(w);
        let Some(target) = self.win(w).map(|x| x.frame_target) else {
            return;
        };
        let scale = target.scale();
        let theme = self.config.theme.scaled(scale);
        let icon = {
            let State {
                windows,
                icons,
                app_index,
                ..
            } = self;
            windows
                .iter()
                .find(|x| x.id == w)
                .and_then(|win| crate::icon::window_icon(icons, app_index, win, theme.icon_size()))
        };
        let strip = self.strip_for(w, theme.icon_size());
        let Some(win) = self.win(w) else {
            return;
        };
        let now = crate::animclock::now();
        let geom = win.geom.scaled(scale);
        let title = win.shown_title();
        let active = self.draws_active(w) && !self.carded(w);
        let state = FrameState {
            title: &title,
            active,
            maximized: win.maximized,
            pressed: win.pressed,
            glow: reprisekit::frame::Glow(std::array::from_fn(|i| win.glow[i].level(now))),
            icon: icon.as_deref(),
            tabbed: strip.is_some() || win.bare_caption,
        };
        let tabs = strip.as_ref().map(|st| CaptionTabs {
            tabs: (st.tabs.iter())
                .map(|t| TabEntry {
                    title: &t.title,
                    icon: t.icon.as_deref(),
                })
                .collect(),
            selected: st.selected,
            hot: st.hot,
            held: st.held,
            ghost: st.ghost,
        });
        let strips = win.geom.strips();
        let count = if only_top { 1 } else { strips.len() };
        let mut drawn = Vec::new();
        for (i, r) in geom.strips().iter().enumerate().take(count) {
            if r.is_empty() {
                drawn.push((i, None));
                continue;
            }
            let (cw, ch) = frame_canvas_size((r.width, r.height));
            let mut canvas = Canvas::new(cw, ch);
            let at = geom.translated(r.x, r.y);
            reprisekit::look::draw_frame(
                &mut canvas,
                &theme,
                self.text.for_target(target),
                self.caption_text.for_target(target),
                &at,
                &state,
            );
            if let Some(tabs) = &tabs {
                captiontabs::draw(
                    &mut canvas,
                    &theme,
                    self.text.for_target(target),
                    self.caption_text.for_target(target),
                    &at,
                    tabs,
                    active,
                );
            }
            drawn.push((i, Some(canvas)));
        }
        let (frame, logical, maximized) = (win.frame, win.geom, win.maximized);
        for (i, canvas) in drawn {
            let sb = frame[i];
            let Some(canvas) = canvas else {
                self.scene.buffer_clear(sb);
                continue;
            };
            upload_scaled(&mut self.scene, sb, &canvas, scale);
            self.scene.set_position(sb, strips[i].x, strips[i].y);
            if i == 0 || i == 3 {
                let look = self.config.theme.look.clone();
                let geom = logical;
                let at = strips[i];
                self.scene.set_input(
                    sb,
                    Input::Test(Box::new(move |p| {
                        frame_takes(
                            &look,
                            &geom,
                            active,
                            maximized,
                            p.x.floor() as i32 + at.x,
                            p.y.floor() as i32 + at.y,
                        )
                    })),
                );
            }
        }
    }

    fn place_backdrop(&mut self, w: WindowId) {
        let kind = self.placed_sheet(w);
        let sheet = kind.is_some();
        let rest = self
            .peek
            .pose(w)
            .is_some_and(|p| p.sheet.is_some() && p.rest());
        self.place_client_glass(w, rest);
        let opaque_max = self.config.glass.opaque_when_maximized;
        let pane = match self.config.theme.glass() {
            _ if kind == Some(Sheet::Outline) => None,
            Some(g) if self.config.glass.see_through() => self
                .win(w)
                .filter(|win| sheet || win.has_frame())
                .filter(|win| sheet || !(win.maximized && opaque_max))
                .map(|win| match sheet {
                    true => sheet_pane(win.geom.total, g.corner),
                    false => {
                        let mut p = frame_pane(&win.geom, g.corner, win.maximized);
                        p.holes = client_holes(win.geom.client, &win.blur);
                        p
                    }
                }),
            _ => None,
        };
        let over =
            self.config.glass.see_through() && self.config.glass.material == Material::Molten;
        let active = self.draws_active(w) && !self.carded(w);
        let surface = match sheet || active {
            true => tint::Surface::Active,
            false => tint::Surface::Inactive,
        };
        let State {
            scene,
            windows,
            glass,
            ..
        } = self;
        if let Some(win) = windows.iter_mut().find(|x| x.id == w) {
            win.glass.set_surface(surface);
            win.glass.set(scene, glass, win.backdrop, pane);
            stack_shadow(scene, &win.shadow, win.backdrop, over);
        }
    }

    /// Lay the frame's glass under the client's blur region when the look has it and the window
    /// shows its frame; the client is then left out of what glass blurs, so its own glass reads
    /// what lies behind the window. A sheet hides it on screen and keeps it for pictures of the
    /// client.
    fn place_client_glass(&mut self, w: WindowId, sheet: bool) {
        let active = self.draws_active(w) && !self.carded(w);
        let scale = self.target_for_window(w).scale();
        let theme = crate::theme::Theme {
            active,
            ..self.config.theme.scaled(scale)
        };
        let opens = reprisekit::look::client_glass(&theme, active).is_some();
        let surface = match active {
            true => tint::Surface::Active,
            false => tint::Surface::Inactive,
        };
        // A High Contrast scheme fills it in the caption colour its client glass part wears.
        let backing = match self.config.glass.contrast.map(|c| c.colors()) {
            Some(cs) if active => [cs.active_title.r, cs.active_title.g, cs.active_title.b],
            Some(cs) => [
                cs.inactive_title.r,
                cs.inactive_title.g,
                cs.inactive_title.b,
            ],
            None => tint::backing(&self.config.glass, surface),
        };
        let [r, g, b] = backing.map(|v| f32::from(v) / 255.0);
        let fill = Color32F::new(r, g, b, 1.0);
        let State { scene, windows, .. } = self;
        let Some(win) = windows.iter_mut().find(|x| x.id == w) else {
            return;
        };
        let rects: Vec<Rect> = match opens {
            true if win.has_frame() => {
                let size = (win.geom.client.width, win.geom.client.height);
                client_glass_rects(size, &win.blur, scale)
            }
            _ => Vec::new(),
        };
        while win.client_glass.len() > rects.len() {
            if let Some(g) = win.client_glass.pop() {
                scene.destroy(g.buffer);
            }
        }
        while win.client_glass.len() < rects.len() {
            let buffer = scene.buffer_create(win.chrome);
            scene.set_input(buffer, Input::Passthrough);
            let backing = SolidColorBuffer::new((0, 0), fill);
            win.client_glass.push(ClientGlass {
                buffer,
                backing,
                drawn: None,
                #[cfg(test)]
                draws: 0,
            });
        }
        let c = win.geom.client;
        let style = match &theme.look {
            Look::Styled(s) => Arc::downgrade(s),
            Look::Classic => Weak::new(),
        };
        for (g, r) in win.client_glass.iter_mut().zip(&rects) {
            let key = ClientGlassKey {
                style: style.clone(),
                scale,
                rect: *r,
                client: (c.width, c.height),
                active,
                maximized: win.maximized,
            };
            if g.drawn.as_ref() != Some(&key) {
                // A maximized window's glass is one colour all over: a pixel of it, stretched.
                let (cw, ch) = match win.maximized {
                    true => (1, 1),
                    false => (r.width * scale, r.height * scale),
                };
                let mut canvas = Canvas::new(cw as u32, ch as u32);
                let band = Rect::new(-r.x, -r.y, c.width, r.bottom()).scaled(scale);
                let client_h = c.height * scale;
                reprisekit::look::draw_client_glass(
                    &mut canvas,
                    &theme,
                    band,
                    client_h,
                    win.maximized,
                );
                scene.buffer_set_canvas(g.buffer, &canvas.pixels, cw, ch);
                scene.buffer_set_dest_size(g.buffer, Some((r.width, r.height).into()));
                g.drawn = Some(key);
                #[cfg(test)]
                {
                    g.draws += 1;
                }
            }
            scene.set_position(g.buffer, c.x + r.x, c.y + r.y);
            scene.set_enabled(g.buffer, !sheet);
            g.backing.update((r.width, r.height), fill);
        }
        let leave_out = !rects.is_empty() && crate::glass::wanted(&self.config);
        scene.set_in_backdrop(win.content, !leave_out);
    }

    /// Show the shadow under Glass; none for maximized, frameless or non-Glass windows or an
    /// outline, and a glass sheet shows the unfocused one.
    fn place_shadow(&mut self, w: WindowId) {
        let spec = self.config.theme.glass();
        let glass = spec.is_some();
        let square = spec.is_some_and(|g| g.corner.is_empty());
        let active = self.draws_active(w);
        let Some(win) = self.win(w) else {
            return;
        };
        let shadow = win.shadow;
        if !glass && shadow.iter().all(|&sb| !self.scene.enabled(sb)) {
            return;
        }
        let sheet = self.placed_sheet(w);
        let on = glass
            && (win.has_frame() || sheet.is_some())
            && sheet != Some(Sheet::Outline)
            && !self.carded(w);
        let (fw, fh) = win.geom.total;
        let active = active && sheet.is_none();
        let placed = shadow::place(Rect::new(0, 0, fw, fh), active, win.maximized || !on);
        let scale = win.frame_target.scale();
        let key = (scale, active, square);
        // Upload only on a key change; all eight repaint, hidden ones too, since the key is kept
        // for all.
        let repaint = on && win.shadow_key != Some(key);
        let pieces = repaint.then(|| self.shadows.pieces(scale, active, square));
        for (i, p) in placed.iter().enumerate() {
            let sb = shadow[i];
            if let Some(pieces) = &pieces {
                let piece = &pieces[i];
                self.scene.buffer_set_canvas(
                    sb,
                    &piece.pixels,
                    piece.width as i32,
                    piece.height as i32,
                );
            }
            if !on || p.dest.is_empty() {
                self.scene.set_enabled(sb, false);
                continue;
            }
            let s = f64::from(scale);
            self.scene.buffer_set_source_box(
                sb,
                Some(Rectangle::new(
                    (f64::from(p.src.x) * s, f64::from(p.src.y) * s).into(),
                    (f64::from(p.src.width) * s, f64::from(p.src.height) * s).into(),
                )),
            );
            self.scene
                .buffer_set_dest_size(sb, Some((p.dest.width, p.dest.height).into()));
            self.scene.set_position(sb, p.dest.x, p.dest.y);
            self.scene.set_enabled(sb, true);
        }
        if repaint && let Some(win) = self.win_mut(w) {
            win.shadow_key = Some(key);
        }
    }

    pub fn refit_scale(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        if !win.mapped || !win.has_frame() {
            return;
        }
        if self.target_for_window(w) != win.frame_target {
            self.redraw_frame(w);
        }
    }

    /// Light the caption button `hit` is on and put out any other window's; fades only when the hot
    /// button changes. Classic lights nothing.
    pub fn frame_hover(&mut self, window: Option<WindowId>, hit: FrameHit) {
        let styled = self.config.theme.look.style().is_some();
        let want = match hit {
            FrameHit::Button(b) if styled && window.is_some() => Some(b),
            _ => None,
        };
        if let Some(old) = self.hot_frame
            && Some(old) != window
            && self.win(old).is_some_and(|o| o.hot.is_some())
        {
            if let Some(o) = self.win_mut(old) {
                o.hot = None;
            }
            self.glow_to_hot(old);
        }
        self.hot_frame = None;
        let Some(window) = window else {
            return;
        };
        if self.win(window).is_some_and(|x| x.hot != want) {
            if let Some(x) = self.win_mut(window) {
                x.hot = want;
            }
            self.glow_to_hot(window);
        }
        if want.is_some() {
            self.hot_frame = Some(window);
        }
    }
}

/// The most device px the glass under one window's client covers, all its rects together.
const CLIENT_GLASS_AREA: i64 = FRAME_CANVAS_MAX as i64 * 2048;

/// The `blur` rects (client coordinates) the frame's glass draws at `scale` under a client of
/// `size`: each clipped to the client, its sides cut at [`FRAME_CANVAS_MAX`] device px, and from
/// the top down cut at the bottom to what [`CLIENT_GLASS_AREA`] has left, so a client's own
/// geometry cannot size a canvas. Never cut at the outputs' size.
pub(super) fn client_glass_rects(size: (i32, i32), blur: &[Rect], scale: i32) -> Vec<Rect> {
    let scale = scale.max(1);
    let side = FRAME_CANVAS_MAX / scale;
    let mut left = CLIENT_GLASS_AREA / i64::from(scale * scale);
    let client = Rect::new(0, 0, size.0, size.1);
    let mut rects: Vec<Rect> = blur.iter().map(|b| b.intersect(&client)).collect();
    rects.sort_by_key(|r| r.y);
    rects
        .into_iter()
        .filter(|r| !r.is_empty())
        .map(|r| {
            let width = r.width.min(side);
            let rows = i32::try_from(left / i64::from(width)).unwrap_or(i32::MAX);
            let height = r.height.min(side).min(rows);
            left -= i64::from(width) * i64::from(height);
            Rect::new(r.x, r.y, width, height)
        })
        .filter(|r| !r.is_empty())
        .collect()
}

/// The parts of `client` (frame coordinates) the frame's glass leaves clear: all of it but the
/// `blur` rects (client coordinates).
pub(super) fn client_holes(client: Rect, blur: &[Rect]) -> Vec<Rect> {
    let r = |x: Rect| Rectangle::<i32, Logical>::new((x.x, x.y).into(), (x.width, x.height).into());
    let glass = blur
        .iter()
        .map(|b| r(Rect::new(client.x + b.x, client.y + b.y, b.width, b.height)));
    r(client)
        .subtract_rects(glass)
        .into_iter()
        .map(|h| Rect::new(h.loc.x, h.loc.y, h.size.w, h.size.h))
        .collect()
}

/// Stack the shadow pieces just under the glass `backdrop` or (`over`) just above it, frame strips
/// on top. Molten's lens reads past the frame edge, so a shadow under the glass bends into the
/// caption as a dark line.
pub(super) fn stack_shadow(
    scene: &mut DeskScene,
    shadow: &[BufferId; 8],
    backdrop: TreeId,
    over: bool,
) {
    let Some(parent) = scene.parent(backdrop) else {
        return;
    };
    let children = scene.children(parent);
    let at = |n: NodeId| children.iter().position(|c| *c == n);
    let (Some(b), Some(first)) = (at(backdrop.into()), at(shadow[0].into())) else {
        return;
    };
    if (first > b) == over {
        return;
    }
    if over {
        let mut below: NodeId = backdrop.into();
        for &sb in shadow {
            scene.place_above(sb, below);
            below = sb.into();
        }
    } else {
        for &sb in shadow {
            scene.place_below(sb, backdrop);
        }
    }
}
