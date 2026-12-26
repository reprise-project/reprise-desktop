//! The one owner of a normal window's place and size across layout changes ([`super::way`]).

use std::borrow::Cow;

use reprisekit::classic::frame::FrameGeometry;
use smithay::output::Output;

use super::way::{self, Laid, RESTORES, Screen, Way};
use super::{Window, WindowId, keep_inside};
use crate::compositor::State;
use crate::raster::Rect;

/// What a pass decided for one frame.
struct Plan {
    frame: Rect,
    area: Rect,
    bounds: way::Bounds,
    /// The user's place, translated; for a lodged frame, centred on the output it is lodged on.
    base: (i32, i32),
    lodged: bool,
    /// It starts from the spot an earlier pass gave it, or it was displaced: it keeps that spot.
    spot: bool,
    /// The frame derived from the user's place, and whether an output lies past the room's left
    /// edge at its rows ([`way::Spot`]).
    from: Rect,
    left: bool,
    /// It lands off where it started, so it is spaced from other windows along these axes.
    displaced: Option<(bool, bool)>,
    chrome: (i32, i32),
    /// The client size to ask for, when it differs from the one it has or was last asked for.
    ask: Option<(i32, i32)>,
}

impl Window {
    /// Restore rect `i` of `saved`, `saved_fullscreen` and `snapped`, as [`Window::restore_ways`].
    pub(crate) fn restore_rect(&mut self, i: usize) -> &mut Option<Rect> {
        match i {
            0 => &mut self.saved,
            1 => &mut self.saved_fullscreen,
            _ => &mut self.snapped,
        }
    }

    /// Restore rect `i`, as [`Window::restore_rect`] names it.
    pub(crate) fn restore(&self, i: usize) -> Option<Rect> {
        [self.saved, self.saved_fullscreen, self.snapped][i]
    }

    /// The frame its normal state has at the user's place: [`Window::normal_frame`] with each
    /// rect a layout change moved or cut taken back to where the user had it.
    pub fn user_normal_frame(&self) -> Rect {
        let normal = self.normal_frame();
        let Some(k) = self.user_way() else {
            return normal;
        };
        let r = k.user_frame();
        // An uncut window's size is its own, which its program may have changed since.
        match self.maximized || self.fullscreen || k.cut {
            true => r,
            false => Rect::new(r.x, r.y, normal.width, normal.height),
        }
    }

    /// The user's hand let go without [`State::user_placed`]: a way a change met under it goes,
    /// so the window stays where the hand left it.
    pub(crate) fn drop_spanned_way(&mut self) {
        self.way = self.way.take().filter(|k| !k.spanned);
    }

    /// The way of the frame its normal state has, when a layout change keeps it from there and
    /// nothing moved it since.
    pub fn user_way(&self) -> Option<&Way> {
        let k = match (self.fullscreen, self.maximized) {
            (true, false) => self.restore_ways[1].as_ref(),
            (_, true) => self.restore_ways[0].as_ref(),
            _ => self.way.as_ref(),
        };
        let normal = self.normal_frame();
        k.filter(|k| k.put.is_none_or(|(p, _)| (p.x, p.y) == (normal.x, normal.y)))
    }
}

impl State {
    /// Each output in the layout but copies (in lock mode only the Remote ones), as ways see it.
    pub(crate) fn laid_now(&self) -> Vec<Laid> {
        let remote = crate::console::remote_side(self);
        (self.monitors().into_iter())
            .filter(|(o, _)| reprisescene::copied(o).is_none())
            .filter(|(o, _)| !remote || crate::virtualout::is_remote(o))
            .map(|(o, id)| Laid {
                screen: Screen { id: id.0, connector: o.name() },
                b: self.layout_box(Some(&o)),
                area: self.usable_area(Some(&o)),
            })
            .collect()
    }

    /// The layout and text size of the last pass, against which ways read where windows were;
    /// before the first pass, the ones now.
    fn laid_before(&self) -> (Vec<Laid>, u32) {
        match self.laid.is_empty() {
            true => (self.laid_now(), self.config.accessibility.text_size),
            false => (self.laid.clone(), self.laid_text),
        }
    }

    /// The output a window whose home went is lodged on: the one the pointer is on (in the
    /// layout before the change, while that output stays), else the nearest to it.
    pub(crate) fn lodge_on(&self, now: &[Laid]) -> Option<Screen> {
        let pos = self.pointer_location();
        let (px, py) = (pos.x.floor() as i32, pos.y.floor() as i32);
        let was = (self.laid.iter()).find(|l| l.b.contains(px, py));
        if let Some(l) = was.and_then(|l| way::find(now, &l.screen)) {
            return Some(l.screen.clone());
        }
        let boxes: Vec<Rect> = now.iter().map(|l| l.b).collect();
        let (x, y) = crate::output::closest_point(&boxes, (pos.x, pos.y))?;
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        (now.iter().find(|l| l.b.contains(x, y))).or_else(|| now.first()).map(|l| l.screen.clone())
    }

    /// The layout of the last pass (each change of outputs or work areas runs one); before the
    /// first pass, the one now. Read by what runs on every move or resizing commit of a frame.
    fn laid_last(&self) -> Cow<'_, [Laid]> {
        match self.laid.is_empty() {
            true => Cow::Owned(self.laid_now()),
            false => Cow::Borrowed(&self.laid),
        }
    }

    /// The output `w`'s way puts it on, when it has a way and that output is laid out.
    pub(crate) fn way_output(&self, w: WindowId) -> Option<Output> {
        let way = self.win(w)?.way.as_ref()?;
        let now = self.laid_last();
        let on = (way.home.as_ref().and_then(|s| way::find(&now, s)))
            .or_else(|| way.lodged.as_ref().and_then(|s| way::find(&now, s)))?;
        let name = &on.screen.connector;
        self.scene.outputs().iter().find(|o| o.name() == *name).cloned()
    }

    /// The point of frame `r` that stands for `win`'s caption buttons: its title bar's right
    /// end, or the top right corner of a frame the client draws.
    fn buttons(&self, win: &Window, r: Rect) -> (i32, i32) {
        if !win.has_frame() {
            return (r.right() - 8.min(r.width / 2), r.y + 8.min(r.height / 2));
        }
        let m = &self.config.theme.metrics;
        let (bar, edge) = (m.caption_height, m.frame_width);
        (r.right() - edge - bar / 2, r.y + edge + bar / 2)
    }

    fn shown_now(&self, w: &Window) -> bool {
        !w.minimized && self.on_current_desktop(w.id) && !self.tabs.groups.is_hidden(w.id)
    }

    /// The caption-button points of the normal windows drawn now, but `except`.
    fn held_buttons(&self, except: &[WindowId]) -> Vec<(i32, i32)> {
        (self.windows.iter())
            .filter(|x| x.mapped && !x.override_redirect && !except.contains(&x.id))
            .filter(|x| !x.maximized && !x.fullscreen && self.shown_now(x))
            .map(|x| self.buttons(x, x.unshaded_frame()))
            .collect()
    }

    /// The windows a pass places: mapped, not X11 menus, not held by lock mode.
    fn placeable(&self) -> Vec<WindowId> {
        (self.windows.iter())
            .filter(|w| w.mapped && !w.override_redirect)
            .filter(|w| !crate::console::homes::is_held(self, w.id))
            .map(|w| w.id)
            .collect()
    }

    /// `w`'s way, from its frame against `laid` when it has none or is no longer where the last
    /// pass put it (it was moved since).
    fn kept_way(&self, w: WindowId, laid: &[Laid], text: u32) -> Option<Way> {
        let win = self.win(w)?;
        let r = win.unshaded_frame();
        let at = (win.way.as_ref()).filter(|k| k.put.is_none_or(|(p, _)| (p.x, p.y) == (r.x, r.y)));
        if let Some(k) = at {
            return Some(k.clone());
        }
        let client = (win.client_w, win.client_h);
        // A fitted frame belongs to the output at its origin: its size may be an unanswered ask
        // behind, its centre off that output.
        let fitted = (win.maximized || win.fullscreen)
            .then(|| laid.iter().find(|l| fitted_at(l, (r.x, r.y))))
            .flatten();
        let r = fitted.map_or(r, |l| match win.fullscreen {
            true => l.b,
            false => l.area,
        });
        Some(Way::of(r, client, text, laid, self.buttons(win, r)))
    }

    /// Give `w` a way at `frame` for a client of `client`: a place the user picked before the
    /// client answered the size ask, which its commit then keeps.
    pub(crate) fn way_at(&mut self, w: WindowId, frame: Rect, client: (i32, i32)) {
        let (now, text) = (self.laid_now(), self.config.accessibility.text_size);
        let Some(win) = self.win(w) else {
            return;
        };
        let way = Way::of(frame, client, text, &now, self.buttons(win, frame));
        if let Some(win) = self.win_mut(w) {
            win.way = Some(way);
        }
    }

    /// Give `w` a way against the layout of the last pass, as [`State::note_ways`] does.
    pub(crate) fn note_way(&mut self, w: WindowId) {
        let (laid, text) = self.laid_before();
        self.note_way_on(w, &laid, text);
    }

    /// Give each placeable window a way against the layout of the last pass, before a change
    /// moves or grows its frame (a look or text size change relayouts them first).
    pub(crate) fn note_ways(&mut self) {
        let (laid, text) = self.laid_before();
        for w in self.placeable() {
            self.note_way_on(w, &laid, text);
        }
    }

    /// `w`'s way against `laid`; a hidden tab, which no pass places, keeps the one it has.
    fn note_way_on(&mut self, w: WindowId, laid: &[Laid], text: u32) {
        if self.tabs.groups.is_hidden(w) {
            return;
        }
        let way = self.kept_way(w, laid, text);
        if let Some(win) = self.win_mut(w) {
            win.way = way;
        }
    }

    /// The way of `w`'s restore rect `i`: its own while the rect is where the last pass put it,
    /// else one from the rect against `laid`. None when it has no such rect.
    fn kept_restore_way(&self, w: WindowId, i: usize, laid: &[Laid], text: u32) -> Option<Way> {
        let win = self.win(w)?;
        let r = win.restore(i)?;
        let kept = (win.restore_ways[i].as_ref()).filter(|k| k.put.is_some_and(|(p, _)| p == r));
        if let Some(k) = kept {
            return Some(k.clone());
        }
        let m = &self.config.theme.metrics;
        let chrome = win.normal_chrome();
        let client = FrameGeometry::client_size_for_total(m, r.width, r.height, false, chrome);
        Some(Way::of(r, client, text, laid, self.buttons(win, r)))
    }

    /// [`State::note_way`] for `w`'s restore rect `i`.
    pub(crate) fn note_restore_way(&mut self, w: WindowId, i: usize) {
        let (laid, text) = self.laid_before();
        let way = self.kept_restore_way(w, i, &laid, text);
        if let Some(win) = self.win_mut(w) {
            win.restore_ways[i] = way;
        }
    }

    /// The pass after a change of outputs, scales, work areas or look ([`super::way`]). Returns the
    /// xdg windows asked for a size; the caller sends their configure.
    pub(crate) fn place_all(&mut self) -> Vec<WindowId> {
        fn boxes(l: &[Laid]) -> impl Iterator<Item = (&Screen, Rect)> {
            l.iter().map(|l| (&l.screen, l.b))
        }
        let now = self.laid_now();
        let lock = crate::console::remote_side(self);
        if lock && !boxes(&self.laid).eq(boxes(&now)) {
            // Homes moved windows into the new boxes: their ways are read against them. A work
            // area change alone is fitted as outside lock mode.
            self.laid.clear();
        }
        self.note_ways();
        let (before, text) = self.laid_before();
        let pointer = self.lodge_on_unless_locked(&now);
        let changed = before != now;
        let homed = self.homed(&now);
        let mut asked = Vec::new();
        let mut displaced = Vec::new();
        for w in self.placeable() {
            let resnapped = self.snap_again(w, &now);
            self.place_restores(w, (&before, text), &now, &pointer);
            let Some(win) = self.win(w) else {
                continue;
            };
            if self.tabs.groups.is_hidden(w) {
                continue;
            }
            if self.interaction.acts_on(w) || win.resize_anchor.is_some() {
                if let Some(k) = self.win_mut(w).and_then(|x| x.way.as_mut()) {
                    k.spanned |= changed;
                }
                continue;
            }
            if win.maximized || win.fullscreen {
                self.lodge_fitted(w, &now, &pointer);
                continue;
            }
            let Some(mut way) = win.way.clone() else {
                continue;
            };
            let r = win.unshaded_frame();
            // A lone snapped window a carry or restore took off its zone goes as a free one.
            let zoned = win.zone.as_ref().is_some_and(|z| z.at == (r.x, r.y));
            let snapped = (win.snapped.is_some() && zoned) || self.wm.snap.group_of(w).is_some();
            if snapped && !resnapped {
                // Lock mode's homes put zones without a way, their size maybe still on its way:
                // then a group goes by its output, a snapped window by its frame's origin.
                let home = way.home.as_ref().and_then(|s| way::find(&now, s));
                let origin_on = (before.iter())
                    .find(|l| l.b.contains(r.x, r.y))
                    .is_some_and(|l| way::find(&now, &l.screen).is_some());
                let live = home.is_some()
                    || match self.wm.snap.group_output(w) {
                        Some(o) => now.iter().any(|l| l.screen.connector == o),
                        None => origin_on,
                    };
                if live {
                    // Its zone holds it, and an unsnap takes the way from before the snap.
                    if let Some(win) = self.win_mut(w) {
                        win.way = None;
                    }
                    // `refit_snapped` refits the zone after the pass.
                    continue;
                }
                let groups = self.wm.snap.take_out(&[w]);
                if let Some(win) = self.win_mut(w) {
                    let (from, from_way) = (win.snapped.take(), win.restore_ways[2].take());
                    way.snap = Some(Box::new(way::LeftSnap { groups, from, from_way }));
                    win.way = Some(way.clone());
                }
            }
            let Some(plan) = self.plan(w, &mut way, &now, &pointer, true) else {
                // In lock mode a window off the Remote outputs is homes' to move.
                if lock && let Some(win) = self.win_mut(w) {
                    win.way = None;
                }
                continue;
            };
            match plan.displaced {
                Some(_) => displaced.push((w, way, plan)),
                None => {
                    if self.apply(w, way, &plan) {
                        asked.push(w);
                    }
                }
            }
        }
        let movers: Vec<WindowId> = displaced.iter().map(|d| d.0).collect();
        let mut held = self.held_buttons(&movers);
        for (w, way, mut plan) in displaced {
            self.space(w, &mut plan, &held);
            if let Some(win) = self.win(w)
                && self.shown_now(win)
            {
                held.push(self.buttons(win, plan.frame));
            }
            if self.apply(w, way, &plan) {
                asked.push(w);
            }
        }
        self.bring_dialogs(&homed);
        self.laid = now;
        self.laid_text = self.config.accessibility.text_size;
        asked
    }

    /// The lodged windows whose home `now` has again: where each is, and its home's work area.
    fn homed(&self, now: &[Laid]) -> Vec<(WindowId, (i32, i32), Rect)> {
        (self.windows.iter())
            .filter_map(|x| {
                let way = x.way.as_ref().filter(|k| k.lodged.is_some())?;
                Some((x.id, (x.x, x.y), way::find(now, way.home.as_ref()?)?.area))
            })
            .collect()
    }

    /// A dialog that opened while its owner was lodged goes home with it.
    fn bring_dialogs(&mut self, homed: &[(WindowId, (i32, i32), Rect)]) {
        let mut brought: Vec<WindowId> = homed.iter().map(|h| h.0).collect();
        for &(w, was, area) in homed {
            let Some(to) = self.win(w).map(|x| (x.x - was.0, x.y - was.1)) else {
                continue;
            };
            for d in self.with_chain_below(w) {
                let free =
                    |x: &&Window| x.mapped && !x.maximized && !x.fullscreen && x.snapped.is_none();
                let Some(r) = self.win(d).filter(free).map(Window::unshaded_frame) else {
                    continue;
                };
                if brought.contains(&d) || self.interaction.acts_on(d) {
                    continue;
                }
                brought.push(d);
                let (x, y) = keep_inside((r.x + to.0, r.y + to.1), (r.width, r.height), area);
                self.move_to(d, x, y);
            }
        }
    }

    /// Snaps `w` as it was when its home went, once that is back and `w` was not moved since.
    /// Returns whether it did; the pass puts `w` in its place.
    fn snap_again(&mut self, w: WindowId, now: &[Laid]) -> bool {
        let Some(win) = self.win_mut(w) else {
            return false;
        };
        let Some((on, left)) = win.way.as_mut().and_then(|k| {
            let on = way::find(now, k.home.as_ref()?)?;
            Some((on, k.snap.take()?))
        }) else {
            return false;
        };
        win.snapped = left.from;
        win.restore_ways[2] = left.from_way;
        self.wm.snap.put_back(left.groups, &[w]);
        self.wm.snap.move_group(w, &on.screen.connector);
        true
    }

    /// [`State::lodge_on`], except in lock mode, where homes moves windows between outputs.
    fn lodge_on_unless_locked(&self, now: &[Laid]) -> Option<Screen> {
        match crate::console::remote_side(self) {
            true => None,
            false => self.lodge_on(now),
        }
    }

    /// Steps `plan`'s displaced frame clear of the caption buttons in `held` ([`way::spaced`]).
    fn space(&self, w: WindowId, plan: &mut Plan, held: &[(i32, i32)]) {
        let (Some(win), Some(axes)) = (self.win(w), plan.displaced) else {
            return;
        };
        let step = self.config.theme.metrics.cascade_step;
        let buttons = |r| self.buttons(win, r);
        let spot = way::spaced(plan.frame, axes, &plan.bounds, step, held, buttons);
        plan.spot = true;
        plan.frame = spot;
    }

    /// A frame larger than work area `area`, held at its top left, steps down clear of the other
    /// windows' caption buttons as spacing steps one ([`way::spaced`]).
    pub(crate) fn opened_clear(
        &self,
        w: WindowId,
        at: (i32, i32),
        size: (i32, i32),
        output: Rect,
        area: Rect,
    ) -> (i32, i32) {
        let Some(win) = self.win(w) else {
            return at;
        };
        if size.0 <= area.width && size.1 <= area.height {
            return at;
        }
        let frame = Rect::new(at.0, at.1, size.0, size.1);
        let bounds = way::Bounds {
            room: Rect { width: area.width.max(frame.right() - area.x), ..area },
            screens: Vec::new(),
            output,
            left: (self.laid_now().iter())
                .filter(|l| l.b != output && l.b.x < area.x)
                .map(|l| l.b)
                .collect(),
        };
        let step = self.config.theme.metrics.cascade_step;
        let held = self.held_buttons(&[w]);
        let r = way::spaced(frame, (false, true), &bounds, step, &held, |r| self.buttons(win, r));
        (r.x, r.y)
    }

    /// Where a frame goes for `way` on `now` (`cuts`: may it be cut to its room, as when
    /// the layout or work area changes; one that its program grew is moved back in whole).
    fn plan(
        &self,
        w: WindowId,
        way: &mut Way,
        now: &[Laid],
        pointer: &Option<Screen>,
        cuts: bool,
    ) -> Option<Plan> {
        let win = self.win(w)?;
        let usable = |l: &&Laid| l.area.width > 0 && l.area.height > 0;
        let home = (way.home.as_ref()).and_then(|s| way::find(now, s)).filter(usable);
        let lodged = match home {
            Some(_) => None,
            None => (way.lodged.as_ref())
                .and_then(|s| way::find(now, s))
                .filter(usable)
                .or_else(|| pointer.as_ref().and_then(|s| way::find(now, s)).filter(usable)),
        };
        way.lodged = lodged.map(|l| l.screen.clone());
        let on = home.or(lodged)?;
        if let Some(h) = home {
            way.home_box = h.b;
        }
        let mut over = if home.is_some() { way.over } else { [0; 4] };
        let cur = win.unshaded_frame();
        let own = (win.client_w, win.client_h);
        let pending = win.pending_size().unwrap_or(own);
        let chrome = (cur.width - own.0, cur.height - own.1);
        let now_size = (pending.0 + chrome.0, pending.1 + chrome.1);
        let same_room = way.under == Some((on.area, chrome));
        let cut = cuts && !same_room;
        // A room change at the text size the user's size was taken at gives that size back.
        let regrow = cut && way.text == self.config.accessibility.text_size;
        let want = match regrow {
            true => (way.client.0 + chrome.0, way.client.1 + chrome.1),
            false => now_size,
        };
        // A client that answered this ask with another size keeps that one.
        let refused = |client| win.last_ask == Some((client, on.area)) && !win.size_pending();
        let most = super::area_client(&self.config.theme.metrics, on.area, win.chrome());
        let sized = |room: Rect| {
            let size = way::fitted(want, room, cut);
            if size == now_size {
                return (size, None);
            }
            let client = (size.0 - chrome.0, size.1 - chrome.1);
            let client = crate::snap::commit_size(client, win.limits_within(most));
            if client != pending && refused(client) {
                return (now_size, None);
            }
            let size = (client.0 + chrome.0, client.1 + chrome.1);
            (size, (client != pending).then_some(client))
        };
        let mut room = way::room(on.area, over);
        let (mut size, mut ask) = sized(room);
        let centred = |size: (i32, i32)| {
            let a = on.area;
            (a.x + (a.width - size.0) / 2, a.y + (a.height - size.1) / 2)
        };
        let base = match home {
            Some(h) => (h.b.x + way.at.0, h.b.y + way.at.1),
            None => centred(size),
        };
        let on_screen = |p: (i32, i32)| now.iter().any(|l| l.b.contains(p.0, p.1));
        let frame = |at: (i32, i32), size: (i32, i32)| Rect::new(at.0, at.1, size.0, size.1);
        // The frame derived from the user's place.
        let mut at = way::held(base, size, room, way.grown);
        let title = |r: Rect| way::title_end(r, self.buttons(win, r));
        if home.is_some() && way.title {
            over = way::title_over(over, |o| {
                let room = way::room(on.area, o);
                let (size, _) = sized(room);
                on_screen(title(frame(way::held(base, size, room, way.grown), size)))
            });
            room = way::room(on.area, over);
            (size, ask) = sized(room);
            at = way::held(base, size, room, way.grown);
        }
        let reach = way.reach && !way.grown;
        if home.is_some() && reach && !on_screen(self.buttons(win, frame(at, size))) {
            room = way::room(on.area, [over[0], 0, 0, over[3]]);
            (size, ask) = sized(room);
            at = way::held(base, size, room, way.grown);
        }
        let from = frame(at, size);
        // A grown frame's caption buttons lie past the room's right edge, and stay there.
        if way.grown {
            room.width = room.width.max(from.right() - room.x);
        }
        let bounds = way::Bounds {
            room,
            screens: match home.is_some() && reach {
                true => now.iter().map(|l| l.b).collect(),
                false => Vec::new(),
            },
            output: on.b,
            left: way::left_of(now, &on.screen, room.x),
        };
        let left = bounds.left_at(from);
        // A spot is kept at the size it was put at; a lodged frame resized since is held from
        // it, its centre where it was. A lodged spot's `from` is its size centred on the area,
        // then held in the room.
        let fresh = way.put.is_some_and(|(p, _)| (p.width, p.height) == size);
        let derived = |s: &way::Spot| match home {
            Some(_) => fresh && s.from == from,
            None => {
                let size = (s.from.width, s.from.height);
                (s.from.x, s.from.y) == way::held(centred(size), size, room, way.grown)
            }
        };
        let kept = (way.spot.as_ref())
            .filter(|s| derived(s) && s.left == left)
            .map(|s| match fresh {
                true => s.at,
                false => way::held(s.at, size, room, way.grown),
            })
            .filter(|&s| {
                let r = frame(s, size);
                r == from || bounds.takes(r, from, self.buttons(win, r))
            });
        if let Some(s) = kept {
            at = s;
        }
        let lodged = home.is_none();
        let displaced = match kept {
            Some(_) => None,
            None => Some((at.0 != base.0, at.1 != base.1))
                .filter(|a| a.0 || a.1)
                .or(lodged.then_some((true, true))),
        };
        Some(Plan {
            frame: frame(at, size),
            area: on.area,
            bounds,
            from,
            left,
            base,
            lodged,
            spot: kept.is_some(),
            displaced,
            chrome,
            ask,
        })
    }

    /// Keeps `way` while `w` is off the user's place. Returns whether an xdg size was asked.
    fn apply(&mut self, w: WindowId, mut way: Way, plan: &Plan) -> bool {
        let Some(win) = self.win(w) else {
            return false;
        };
        let cur = win.unshaded_frame();
        let asked = plan.ask.is_some_and(|c| self.ask_size(w, c, plan.area));
        if let Some(c) = plan.ask {
            way.cut = c.0 < way.client.0 || c.1 < way.client.1;
        }
        let origin = (plan.frame.x, plan.frame.y);
        way.put = Some((plan.frame, plan.area));
        way.under = Some((plan.area, plan.chrome));
        way.spot = (plan.lodged || plan.spot).then_some(way::Spot {
            at: origin,
            from: plan.from,
            left: plan.left,
        });
        let back = !plan.lodged && !way.cut && origin == plan.base;
        if let Some(win) = self.win_mut(w) {
            win.way = (!back || way.spanned || way.taken.is_some()).then_some(way);
        }
        if origin != (cur.x, cur.y) {
            self.move_to(w, origin.0, origin.1);
        }
        asked
    }

    /// Outside a pass: spaced clear of the others' caption buttons, then [`State::apply_now`].
    fn place_now(&mut self, w: WindowId, way: Way, mut plan: Plan) {
        if plan.displaced.is_some() {
            let held = self.held_buttons(&[w]);
            self.space(w, &mut plan, &held);
        }
        self.apply_now(w, way, &plan);
    }

    /// [`State::apply`] outside a pass: the move, the bounds and any ask go in one configure.
    fn apply_now(&mut self, w: WindowId, way: Way, plan: &Plan) {
        let was = std::mem::replace(&mut self.placing, true);
        let asked = self.apply(w, way, plan);
        self.set_bounds(w);
        self.placing = was;
        self.send_placed(w, asked);
    }

    /// Asks nothing when the last ask under `area` was the same: a client that took another size
    /// keeps it. Returns whether an xdg configure waits to be sent.
    fn ask_size(&mut self, w: WindowId, size: (i32, i32), area: Rect) -> bool {
        let Some(win) = self.win_mut(w) else {
            return false;
        };
        if win.last_ask == Some((size, area)) {
            return false;
        }
        win.last_ask = Some((size, area));
        win.x11_kept = None;
        win.x11_unkept = None;
        win.fit_on_hints = false;
        if win.x11().is_some() {
            self.configure_x11(w, size.0, size.1);
            return false;
        }
        let Some(t) = self.win(w).and_then(Window::xdg) else {
            return false;
        };
        t.with_pending_state(|s| s.size = Some(size.into()));
        true
    }

    /// Send `w` the configure a pass left pending: its bounds, and the size it was asked
    /// (`asked`), whose serial an ack then answers.
    pub(crate) fn send_placed(&mut self, w: WindowId, asked: bool) {
        let Some(t) = self.win(w).and_then(Window::xdg) else {
            return;
        };
        if !t.is_initial_configure_sent() {
            return;
        }
        let sent = t.send_pending_configure();
        if asked
            && let Some(serial) = sent
            && let Some(win) = self.win_mut(w)
        {
            win.size_serial = Some(serial);
            win.ask_open = true;
        }
    }

    /// A maximized or fullscreen `w` stays on its home, or goes to the output it is lodged on
    /// while that is gone; `refit_maximized` then fits it there.
    fn lodge_fitted(&mut self, w: WindowId, now: &[Laid], pointer: &Option<Screen>) {
        let Some(win) = self.win(w) else {
            return;
        };
        let Some(mut way) = win.way.clone() else {
            return;
        };
        let home = (way.home.as_ref()).and_then(|s| way::find(now, s));
        let lodged = match home {
            Some(_) => None,
            None => (way.lodged.as_ref())
                .and_then(|s| way::find(now, s))
                .or_else(|| pointer.as_ref().and_then(|s| way::find(now, s))),
        };
        let Some(on) = home.or(lodged) else {
            return;
        };
        way.lodged = lodged.map(|l| l.screen.clone());
        let to = if win.fullscreen { on.b } else { on.area };
        // The fit puts the frame at `to`'s origin: a frame found elsewhere later was moved.
        way.put = Some((Rect::new(to.x, to.y, to.width, to.height), to));
        let moved = (win.x, win.y) != (to.x, to.y);
        if let Some(win) = self.win_mut(w) {
            win.way = lodged.is_some().then_some(way);
        }
        if moved {
            self.move_to(w, to.x, to.y);
        }
    }

    /// Place `w`'s restore rects as frames (no spacing, no asks), from their own ways. A restore
    /// at the size the window has asks nothing, so no commit's `place_one` moves it afterwards.
    fn place_restores(
        &mut self,
        w: WindowId,
        (before, text): (&[Laid], u32),
        now: &[Laid],
        pointer: &Option<Screen>,
    ) {
        for i in 0..RESTORES {
            let Some(mut way) = self.kept_restore_way(w, i, before, text) else {
                if let Some(win) = self.win_mut(w) {
                    win.restore_ways[i] = None;
                }
                continue;
            };
            let Some(win) = self.win(w) else {
                return;
            };
            let home = (way.home.as_ref()).and_then(|s| way::find(now, s));
            let lodged = match home {
                Some(_) => None,
                None => (way.lodged.as_ref())
                    .and_then(|s| way::find(now, s))
                    .or_else(|| pointer.as_ref().and_then(|s| way::find(now, s))),
            };
            way.lodged = lodged.map(|l| l.screen.clone());
            let Some(on) = home.or(lodged) else {
                if let Some(win) = self.win_mut(w) {
                    win.restore_ways[i] = Some(way);
                }
                continue;
            };
            let start = home.map(|h| (h.b.x + way.at.0, h.b.y + way.at.1));
            let (to, left_over) = match (home, start) {
                (Some(h), Some(start)) => {
                    way.home_box = h.b;
                    let put = |over| {
                        let room = way::room(h.area, over);
                        let size = way::fitted(way.size, room, true);
                        let at = way::held(start, size, room, false);
                        Rect::new(at.0, at.1, size.0, size.1)
                    };
                    let on_screen = |(x, y): (i32, i32)| now.iter().any(|l| l.b.contains(x, y));
                    let shows = |o| {
                        let to = put(o);
                        on_screen(way::title_end(to, self.buttons(win, to)))
                    };
                    let over = match way.title {
                        true => way::title_over(way.over, shows),
                        false => way.over,
                    };
                    let to = put(over);
                    let to = match way.reach && !on_screen(self.buttons(win, to)) {
                        true => put([over[0], 0, 0, over[3]]),
                        false => to,
                    };
                    (to, over[0])
                }
                _ => {
                    let (fw, fh) = way::fitted(way.size, on.area, true);
                    let a = on.area;
                    let to = Rect::new(a.x + (a.width - fw) / 2, a.y + (a.height - fh) / 2, fw, fh);
                    (to, 0)
                }
            };
            way.put = Some((to, on.area));
            way.cut = to.width < way.size.0 || to.height < way.size.1;
            let chrome = (way.size.0 - way.client.0, way.size.1 - way.client.1);
            way.under = Some((on.area, chrome));
            // Recorded as a pass records a derived frame, so the first pass after the restore
            // keeps it.
            let room_x = on.area.x - left_over;
            let left = way::at_rows(&way::left_of(now, &on.screen, room_x), to);
            way.spot = (start != Some((to.x, to.y))).then_some(way::Spot {
                at: (to.x, to.y),
                from: to,
                left,
            });
            let back = home.is_some() && to == way.user_frame();
            if let Some(win) = self.win_mut(w) {
                *win.restore_rect(i) = Some(to);
                win.restore_ways[i] = (!back || way.taken.is_some()).then_some(way);
            }
        }
    }

    /// Whether a state or arrangement holds `w`'s size.
    pub(crate) fn layout_holds(&self, w: WindowId) -> bool {
        self.win(w).is_some_and(|win| win.maximized || win.fullscreen || win.snapped.is_some())
            || self.wm.snap.group_of(w).is_some()
            || self.tabs.groups.is_hidden(w)
            || crate::console::homes::is_held(self, w)
    }

    /// After `w` committed a size of its own: moved back where its way allows, never cut, unless
    /// the user is sizing it, a state fits it or it is at its [`Window::x11_kept`] size. `was`,
    /// `client` and `sized_at` are from before the commit.
    pub(super) fn place_one(
        &mut self,
        w: WindowId,
        was: Rect,
        client: (i32, i32),
        sized_at: Option<((i32, i32), u32)>,
    ) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        // A program following the new scale answers its kept X size with its layout size; until
        // then, or until `cut_kept` stops waiting, the window holds its place.
        if win.at_x11_kept() {
            win.x11_unkept.get_or_insert((was, client));
            return;
        }
        let (was, client) = win.x11_unkept.take().unwrap_or((was, client));
        self.place_own(w, was, client, sized_at, false);
    }

    /// Ends the wait for the X sizes a scale change kept. A window still at one is cut to the room
    /// as a layout change cuts, never grown to an earlier cut's size.
    pub(crate) fn cut_kept(&mut self) {
        let mut kept = Vec::new();
        for x in &mut self.windows {
            let now = (x.unshaded_frame(), (x.client_w, x.client_h));
            let was = x.x11_unkept.take().unwrap_or(now);
            if x.mapped && x.at_x11_kept() {
                kept.push((x.id, was));
            } else {
                x.x11_kept = None;
            }
        }
        for (w, (was, client)) in kept {
            self.place_own(w, was, client, None, true);
        }
    }

    /// [`State::place_one`] past its wait for a kept X size; `kept` places `w` at that size.
    fn place_own(
        &mut self,
        w: WindowId,
        was: Rect,
        client: (i32, i32),
        sized_at: Option<((i32, i32), u32)>,
        kept: bool,
    ) {
        let Some(win) = self.win(w) else {
            return;
        };
        let user = win.resize_anchor.is_some()
            || self.layout_holds(w)
            || self.interaction.acts_on(w)
            || self.wm.snap.follows_drag(w);
        if user {
            return;
        }
        // An arranged window keeps its slot at whatever size its client draws, as one a minimum
        // made larger than the ask does.
        if self.arranged_at(w, (was.x, was.y)) {
            let own = (win.client_w, win.client_h);
            let frame = Rect::new(
                was.x,
                was.y,
                was.width - client.0 + own.0,
                was.height - client.1 + own.1,
            );
            self.way_at(w, frame, own);
        }
        let Some(win) = self.win(w) else {
            return;
        };
        let now = self.laid_last();
        debug_assert_eq!(*now, self.laid_now(), "a layout change ran no pass");
        let at = |k: &&Way| k.put.is_none_or(|(p, _)| (p.x, p.y) == (was.x, was.y));
        let text = self.config.accessibility.text_size;
        let own = (win.client_w, win.client_h);
        // A new way is the frame before the commit, as a pass would have read it.
        let laid_text = if self.laid.is_empty() { text } else { self.laid_text };
        let was_text = sized_at.filter(|(s, _)| *s == client).map_or(laid_text, |(_, t)| t);
        let mut way = (win.way.as_ref().filter(at).cloned()).unwrap_or_else(|| Way {
            own: true,
            ..Way::of(was, client, was_text, &now, self.buttons(win, was))
        });
        let grown = (was.width - client.0 + own.0, was.height - client.1 + own.1);
        way.grown |= way.own
            && (way.home.as_ref())
                .and_then(|h| way::find(&now, h))
                .is_some_and(|l| grown.0 > l.area.width || grown.1 > l.area.height);
        // At the way's text size the program's new size is its own; a cut one keeps the larger
        // of the two.
        if way.text == text {
            way.client = match way.cut && !kept {
                true => (way.client.0.max(own.0), way.client.1.max(own.1)),
                false => own,
            };
            way.cut = own.0 < way.client.0 || own.1 < way.client.1;
        }
        if kept {
            way.under = None;
        }
        let pointer = self.lodge_on_unless_locked(&now);
        if let Some(plan) = self.plan(w, &mut way, &now, &pointer, kept) {
            self.place_now(w, way, plan);
        }
        // Placed: a later commit at this size is the program's own. An ask already cleared it.
        if kept && let Some(win) = self.win_mut(w) {
            win.x11_kept = None;
        }
    }

    /// A press that moved or sized nothing keeps the way, a move or size drops it; one a change met
    /// mid-move keeps its home and the smaller overhang per edge. The frame's size is the client's
    /// answer to the pass, not the ask, unless the user sized it ([`Way::sized`]).
    pub(crate) fn user_placed(&mut self, w: WindowId) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        win.bare_restore = false;
        win.places_itself = false;
        if win.at_x11_kept() {
            win.x11_kept = None;
        }
        win.x11_unkept = None;
        win.fit_on_hints = false;
        let Some(mut old) = win.way.take() else {
            return;
        };
        let r = win.unshaded_frame();
        let now = self.laid_now();
        let pointer = self.lodge_on_unless_locked(&now);
        let at = old.put.map_or(old.user_frame(), |(p, _)| p);
        if (at.x, at.y) == (r.x, r.y) && !old.sized {
            if !std::mem::take(&mut old.spanned) {
                if let Some(win) = self.win_mut(w) {
                    win.way = Some(old);
                }
                return;
            }
            if let Some(plan) = self.plan(w, &mut old, &now, &pointer, true) {
                self.place_now(w, old, plan);
            }
            return;
        }
        if !old.spanned {
            return;
        }
        let Some(win) = self.win(w) else {
            return;
        };
        let r = win.unshaded_frame();
        let text = self.config.accessibility.text_size;
        let mut way = Way::of(r, (win.client_w, win.client_h), text, &now, self.buttons(win, r));
        let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
        let home = (old.home.as_ref()).and_then(|s| way::find(&now, s));
        if let Some(h) = home.filter(|h| h.b.contains(cx, cy)) {
            let over = way::overhang(r, h.area);
            way.home = old.home.clone();
            way.home_box = h.b;
            way.at = (r.x - h.b.x, r.y - h.b.y);
            way.over = std::array::from_fn(|i| over[i].min(old.over[i]));
        }
        // The layout changed under the user's hand: the frame takes the room it has now.
        way.under = None;
        if let Some(plan) = self.plan(w, &mut way, &now, &pointer, true) {
            self.place_now(w, way, plan);
        }
    }

    /// Lock mode ends and homes put windows into the coming layout themselves: the ways and the
    /// last pass's layout go, so the next pass takes every frame as placed there.
    pub(crate) fn forget_layout(&mut self) {
        self.laid.clear();
        for win in self.windows.iter_mut() {
            win.way = None;
            win.restore_ways = Default::default();
        }
    }

    /// `to` took over `from`'s box (standby): ways and the last pass's layout name `to` instead.
    pub(crate) fn inherit_homes(&mut self, to: &Output, from: &Output) {
        let ids = crate::outputlayouts::monitor_ids(&[to]);
        let to = Screen {
            id: ids.into_iter().next().unwrap_or_else(|| to.name()),
            connector: to.name(),
        };
        let from = from.name();
        let Some(was) = (self.laid.iter()).find(|l| l.screen.connector == from) else {
            return;
        };
        let was = was.screen.clone();
        let swap = |s: &mut Option<Screen>| {
            if s.as_ref() == Some(&was) {
                *s = Some(to.clone());
            }
        };
        for win in self.windows.iter_mut() {
            for k in std::iter::once(&mut win.way).chain(win.restore_ways.iter_mut()).flatten() {
                swap(&mut k.home);
                swap(&mut k.lodged);
            }
        }
        for l in self.laid.iter_mut().filter(|l| l.screen == was) {
            l.screen = to.clone();
        }
    }
}

/// Whether a frame at `at` is fitted to `l`: at its box's or its work area's origin, as
/// [`State::fit_output`] reads a maximized or fullscreen frame.
fn fitted_at(l: &Laid, at: (i32, i32)) -> bool {
    (l.b.x, l.b.y) == at || (l.area.x, l.area.y) == at
}
