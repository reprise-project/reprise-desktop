//! Shift+PrtSc's region select on the scene: `reprisekit`'s `regionselect`
//! over every output, on top of the overlay layer. Its dim and border are
//! solid scene rects, its size and mode tips a buffer each. While it is open
//! it takes the pointer (`repoint`, `handle_button`, the wheel) and every key
//! press (`keyroute`), and the pointer shows a crosshair. Tab steps through
//! the windows shown when it opened, topmost first, and S through the
//! screens. On release the overlay goes first, so the still `screenshot`
//! renders is clean; in Record mode the pick starts a recording
//! (`screenrecord`) instead. Opened for the Screenshot portal's Area target,
//! the pick goes to its `reprise_area_pick_v1`.

use reprisekit::controls::form::CONSENT_ARM;
use reprisekit::controls::regionselect::{self, BORDER, DIM, Event, RegionSelect};
use reprisekit::tr;
use reprisescene::{BufferId, RectId, TreeId};
use smithay::backend::input::InputTime;
use smithay::output::Output;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Logical, Rectangle};
use std::time::Instant;

use crate::compositor::State;
use crate::input::Hit;
use crate::inputproto::PickData;
use crate::inputproto::proto::reprise_area_pick_v1::RepriseAreaPickV1;
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::screenshot::Take;
use crate::window::WindowId;

const BTN_LEFT: u32 = 0x110;

pub struct RegionView {
    pub model: RegionSelect,
    tree: TreeId,
    /// Filled with `DIM`, one per rect `layout` can give.
    dim: [RectId; 4],
    /// Filled with `BORDER`, above the dim.
    border: [RectId; 4],
    readout: BufferId,
    mode: BufferId,
    /// The windows `model` lists, in its order.
    windows: Vec<WindowId>,
    /// The portal's object that hears the pick, for an app's screenshot.
    asker: Option<RepriseAreaPickV1>,
    /// When an overlay a program asked for opened: the program picks the moment, so presses
    /// count only [`CONSENT_ARM`] later.
    opened: Option<Instant>,
}

impl RegionView {
    pub(crate) fn armed(&self, now: Instant) -> bool {
        self.opened
            .is_none_or(|t| now.saturating_duration_since(t) >= CONSENT_ARM)
    }

    /// The app id of the app that asked for it, where the portal gave one.
    pub(crate) fn asker_app(&self) -> Option<&str> {
        PickData::asker_of(self.asker.as_ref()?)
    }

    /// The overlay as it is [`CONSENT_ARM`] after it opened.
    #[cfg(test)]
    pub(crate) fn arm(&mut self) {
        self.opened = Some(Instant::now() - CONSENT_ARM);
    }

    /// Whether a program asked for it, through the portal or over the bus.
    pub(crate) fn asked(&self) -> bool {
        self.opened.is_some()
    }
}

/// `argb` (premultiplied) as the scene's float colour.
fn rgba(argb: u32) -> [f32; 4] {
    let c = |shift: u32| ((argb >> shift) & 0xff) as f32 / 255.0;
    [c(16), c(8), c(0), c(24)]
}

impl State {
    /// The bind: open the overlay, in Record mode for `record`. No-op while locked or already
    /// open; Shift+PrtSc while a screenshot waits for its delay cancels that one instead.
    pub fn open_region(&mut self, record: bool) {
        if self.panels.region.is_some() || self.desktop_locked() {
            return;
        }
        if !record && self.cancel_waiting_shot() {
            return;
        }
        let (windows, frames) = self.shown_frames().into_iter().unzip();
        let model = RegionSelect::new(self.region_start(), record)
            .with_windows(frames)
            .with_screens(self.screen_boxes());
        self.show_region(model, windows, None);
    }

    /// Where the overlay's tips start: the pointer, unless a key opened it on another screen
    /// ([`State::input_output`]), then that screen's middle.
    fn region_start(&self) -> (i32, i32) {
        let p = self.pointer_location();
        let at = (p.x as i32, p.y as i32);
        match self.input_output().map(|o| self.layout_box(Some(&o))) {
            Some(b) if !b.contains(at.0, at.1) => (b.x + b.width / 2, b.y + b.height / 2),
            _ => at,
        }
    }

    /// The windows on screen and their frames, topmost first, less those the windows above hide.
    fn shown_frames(&self) -> Vec<(WindowId, Rect)> {
        let l = &self.layers;
        let area = crate::console::desk_box(self);
        let trees = [l.fullscreen, l.on_top, l.windows]
            .into_iter()
            .flat_map(|l| self.scene.children(l).iter().rev());
        let logical =
            |r: Rect| Rectangle::<i32, Logical>::new((r.x, r.y).into(), (r.width, r.height).into());
        let mut above = Vec::new();
        let mut shown = Vec::new();
        let frames = trees
            .filter_map(|&t| self.windows.iter().find(|w| w.tree.node() == t))
            .filter(|w| w.mapped && self.scene.enabled(w.tree))
            .filter(|w| self.on_current_desktop(w.id) && !self.minimized_along_chain(w.id))
            .map(|w| (w.id, w.frame_rect()));
        for (w, r) in frames {
            let seen = r.intersect(&area);
            if !seen.is_empty()
                && !logical(seen)
                    .subtract_rects(above.iter().copied())
                    .is_empty()
            {
                shown.push((w, r));
            }
            above.push(logical(r));
        }
        shown
    }

    /// [`Self::open_region`] for a screenshot a program asked for over the bus.
    pub fn open_region_for_program(&mut self) {
        let was_open = self.panels.region.is_some();
        self.open_region(false);
        if let Some(v) = self.panels.region.as_mut().filter(|_| !was_open) {
            v.opened = Some(Instant::now());
        }
    }

    /// The portal's Area target: open the overlay for a screenshot that goes to `app`. An open
    /// overlay, colour picker or the desktop's lock answer cancelled.
    pub fn pick_area(&mut self, asker: RepriseAreaPickV1, app: String) {
        let open = self.panels.region.is_some() || self.panels.colorpick.is_some();
        if open || self.desktop_locked() {
            return asker.cancelled();
        }
        let model =
            RegionSelect::for_app(self.region_start(), &app).with_screens(self.screen_boxes());
        self.show_region(model, Vec::new(), Some(asker));
    }

    fn show_region(
        &mut self,
        model: RegionSelect,
        windows: Vec<WindowId>,
        asker: Option<RepriseAreaPickV1>,
    ) {
        // The overlay takes the pointer, so held buttons are let go here: what they held ends
        // and the client hears each release. Before `panels.region` is set, which would take them.
        self.release_all_buttons(InputTime::now());
        let tree = self.scene.tree_create(self.layers.overlay);
        crate::glass::leave_out(&mut self.scene, tree);
        self.scene.raise_to_top(tree);
        let mut rects = |argb: u32| {
            let color = rgba(argb);
            [(); 4].map(|_| self.scene.rect_create(tree, (0, 0), color))
        };
        let dim = rects(DIM);
        let border = rects(BORDER);
        let readout = self.scene.buffer_create(tree);
        let mode = self.scene.buffer_create(tree);
        self.panels.region = Some(RegionView {
            model,
            tree,
            dim,
            border,
            readout,
            mode,
            windows,
            opened: asker.is_some().then(Instant::now),
            asker,
        });
        self.clear_pointer_focus();
        self.set_cursor("crosshair");
        self.redraw_region();
        crate::access::touch(self);
    }

    /// Close the overlay; a portal asking hears cancelled.
    pub fn close_region(&mut self) {
        if let Some(a) = self.take_region().and_then(|v| v.asker) {
            a.cancelled();
        }
    }

    fn take_region(&mut self) -> Option<RegionView> {
        let v = self.panels.region.take()?;
        self.scene.destroy(v.tree);
        self.set_cursor("default");
        self.redraw_all();
        crate::access::touch(self);
        Some(v)
    }

    /// The portal's object went before its answer: the overlay closes unheard.
    pub fn area_pick_gone(&mut self, r: &RepriseAreaPickV1) {
        let asked = self.panels.region.as_ref().and_then(|v| v.asker.as_ref());
        if asked.is_some_and(|a| a.id() == r.id()) {
            self.take_region();
        }
    }

    pub fn region_motion(&mut self, x: f64, y: f64) {
        if let Some(v) = self.panels.region.as_mut() {
            let e = v.model.motion((x as i32, y as i32));
            self.apply_region(e);
        }
    }

    /// A button went down or came up: the left one selects, a press of
    /// any other cancels. An app's overlay takes no left press until it is armed.
    pub fn region_button(&mut self, button: u32, pressed: bool) {
        let p = self.pointer_location();
        let p = (p.x as i32, p.y as i32);
        let Some(v) = self.panels.region.as_mut() else {
            return;
        };
        let e = match (button == BTN_LEFT, pressed) {
            (true, true) if !v.armed(Instant::now()) => Event::None,
            (true, true) => v.model.press(p),
            (true, false) => v.model.release(p),
            (false, true) => v.model.escape(),
            (false, false) => Event::None,
        };
        self.apply_region(e);
    }

    /// A key press while open, `mods` the `MOD_*` mask held: `RegionSelect::key`. An app's
    /// overlay takes no pick until it is armed.
    pub fn region_key(&mut self, sym: u32, mods: u32) {
        let shift = mods & crate::keys::MOD_SHIFT != 0;
        let area = crate::console::desk_box(self);
        let Some(out) = self
            .panels
            .region
            .as_ref()
            .map(|v| self.region_output(&v.model))
        else {
            return;
        };
        let screen = self.layout_box(out.as_ref());
        let Some(v) = self.panels.region.as_mut() else {
            return;
        };
        let e = match v.model.key(sym, shift, screen, area) {
            Event::Region(_) | Event::Window(_) if !v.armed(Instant::now()) => Event::None,
            e => e,
        };
        if e == Event::None {
            return;
        }
        self.apply_region(e);
        crate::access::touch(self);
    }

    fn apply_region(&mut self, e: Event) {
        match e {
            Event::None => return,
            Event::Redraw => return self.redraw_region(),
            Event::Cancel | Event::Region(_) | Event::Window(_) | Event::Point(..) => {}
        }
        let Some(v) = self.take_region() else {
            return;
        };
        // The give-back idle runs after the still below, which would catch the caption inactive.
        self.follow_client_keyboard();
        let pick = match e {
            Event::Region(r) => Some(Take::Area(r)),
            Event::Window(i) => v.windows.get(i).copied().map(Take::Picked),
            Event::Point(x, y) => Some(self.clicked(x, y)),
            _ => None,
        };
        match (pick, v.asker) {
            // An app's overlay lists no window and takes no click.
            (Some(Take::Area(r)), Some(a)) => match r.intersect(&crate::console::desk_box(self)) {
                r if r.is_empty() => a.cancelled(),
                r => a.picked(r.x, r.y, r.width, r.height),
            },
            (_, Some(a)) => a.cancelled(),
            (Some(take), None) if v.model.records() => match self.recorded_area(take) {
                Some(r) => self.record_area(r),
                None => self.not_recorded(&tr!("recording-window-closed")),
            },
            (Some(take), None) => self.shoot(take),
            (None, None) => {}
        }
        self.repoint(self.pointer_location(), InputTime::now());
    }

    /// The area a recording of `take` covers: the recorder takes a screen or an area of one, so a
    /// window's is the place it has now.
    fn recorded_area(&self, take: Take) -> Option<Rect> {
        match take {
            Take::Area(r) => Some(r),
            Take::Picked(w) => (self.win(w).filter(|w| w.mapped)).map(|w| w.frame_rect()),
            _ => None,
        }
    }

    /// What a click at (`x`, `y`) takes: the window there, frame and all,
    /// or else the whole output. The overlay is closed by now.
    fn clicked(&self, x: i32, y: i32) -> Take {
        let (lx, ly) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let window = match self.scene_hit((lx, ly).into()) {
            Hit::Surface { window, .. } => window,
            Hit::Frame { window, .. } => Some(window),
            _ => None,
        };
        match window.filter(|&w| self.win(w).is_some()) {
            Some(w) => Take::Picked(w),
            None => Take::Area(self.layout_box(self.output_at(lx, ly).as_ref())),
        }
    }

    /// The output the tips sit on: the one under the pointer, or under the corner of what the
    /// keys marked.
    fn region_output(&self, m: &RegionSelect) -> Option<Output> {
        let (x, y) = m.spot(&self.screen_boxes());
        self.output_at(f64::from(x), f64::from(y))
    }

    /// The boxes of the screens S steps through and the tips sit on: [`State::carry_outputs`].
    fn screen_boxes(&self) -> Vec<Rect> {
        (self.carry_outputs().iter())
            .map(|o| self.layout_box(Some(o)))
            .collect()
    }

    pub(crate) fn redraw_region(&mut self) {
        let Some(v) = self.panels.region.as_ref() else {
            return;
        };
        let area = crate::console::desk_box(self);
        let out = self.region_output(&v.model);
        let screen = self.layout_box(out.as_ref());
        let target = self.target_at(out.as_ref());
        let scale = target.scale();
        let State {
            panels,
            config,
            scene,
            text,
            ..
        } = self;
        let Some(v) = panels.region.as_mut() else {
            return;
        };
        let theme = &config.theme;
        let lay = regionselect::layout(&v.model, text, theme, area, screen, scale);
        v.model.keep_mode(&lay);
        let mut place = |nodes: &[RectId; 4], rects: &[Rect]| {
            for (i, &n) in nodes.iter().enumerate() {
                match rects.get(i) {
                    Some(r) => {
                        scene.rect_set_size(n, (r.width, r.height));
                        scene.set_position(n, r.x, r.y);
                        scene.set_enabled(n, true);
                    }
                    None => scene.set_enabled(n, false),
                }
            }
        };
        place(&v.dim, &lay.dim);
        place(&v.border, &lay.border);
        let (theme, text) = (theme.scaled(scale), text.for_target(target));
        let tip = regionselect::draw_readout(&theme, text, &v.model);
        match (lay.readout, tip) {
            (Some(r), Some(canvas)) => {
                upload_scaled(scene, v.readout, &canvas, scale);
                scene.set_position(v.readout, r.x, r.y);
            }
            _ => scene.buffer_clear(v.readout),
        }
        let mode = regionselect::draw_mode(&theme, text, &lay);
        upload_scaled(scene, v.mode, &mode, scale);
        scene.set_position(v.mode, lay.mode.x, lay.mode.y);
        self.redraw_all();
    }
}

/// The overlay as a reader sees it: a window over the screen of its tips naming the mode, its tips
/// as labels.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let v = state.panels.region.as_ref()?;
    let area = state.layout_box(None);
    let out = state.region_output(&v.model);
    let screen = state.layout_box(out.as_ref());
    let scale = state.target_at(out.as_ref()).scale();
    let lay = regionselect::layout(
        &v.model,
        &state.text,
        &state.config.theme,
        area,
        screen,
        scale,
    );
    let title = if v.model.records() {
        tr!("region-title-record")
    } else {
        tr!("region-title-screenshot")
    };
    let local = |r: Rect| Rect::new(r.x - screen.x, r.y - screen.y, r.width, r.height);
    let lay = regionselect::Layout {
        readout: lay.readout.map(local),
        mode: local(lay.mode),
        ..lay
    };
    let mut tree = crate::access::root(Role::Window, &title, screen);
    regionselect::access(&v.model, &lay, &mut tree, ROOT);
    Some(tree)
}

#[cfg(test)]
mod tests {
    use reprisekit::textedit::keysym;

    use super::*;
    use crate::harness::screenshot::Heard;
    use crate::harness::{Harness, LEFT};
    use crate::screenshot::Take;

    const KEY_ESC: u32 = 1;
    const KEY_V: u32 = 47;

    fn tap(h: &mut Harness, code: u32) {
        h.key(code, true);
        h.key(code, false);
    }

    fn heard(log: &crate::harness::screenshot::Log) -> Vec<Heard> {
        std::mem::take(&mut *log.lock().unwrap())
    }

    fn drag(h: &mut Harness, from: (f64, f64), to: (f64, f64)) {
        h.pointer_to(from.0, from.1);
        h.button(LEFT, true);
        h.pointer_to(to.0, to.1);
        h.button(LEFT, false);
    }

    /// The overlay as it is [`CONSENT_ARM`] after it opened.
    fn armed(h: &mut Harness) {
        let v = h.state.panels.region.as_mut().expect("open");
        v.opened = Some(Instant::now() - CONSENT_ARM);
    }

    #[test]
    fn a_portal_area_pick_hears_a_drag_made_once_armed_and_no_click() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = h.connect_portal();
        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        let v = h.state.panels.region.as_ref().expect("the overlay opens");
        assert_eq!(v.model.app(), Some("Paint"));
        tap(&mut h, KEY_V);
        let v = h.state.panels.region.as_ref().expect("V leaves it open");
        assert!(!v.model.records(), "V does not switch to a recording");
        drag(&mut h, (100.0, 100.0), (300.0, 200.0));
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [], "a drag right after it opens picks nothing");
        armed(&mut h);
        h.button(LEFT, true);
        h.button(LEFT, false);
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [], "a click picks nothing");
        assert!(h.state.panels.region.is_some(), "a click leaves it open");
        drag(&mut h, (100.0, 100.0), (300.0, 200.0));
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [Heard::Picked(100, 100, 200, 100)]);
        assert!(h.state.panels.region.is_none(), "the pick closes it");
    }

    #[test]
    fn app_input_does_not_answer_a_portal_area_pick() {
        use crate::inputproto::InputSource;
        use smithay::backend::input::ButtonState;
        let source_button = |h: &mut Harness, source, button: u32, down: bool| {
            let state = match down {
                true => ButtonState::Pressed,
                false => ButtonState::Released,
            };
            h.from(source, |s| s.handle_button(button, state, InputTime::now()));
        };
        let source_to = |h: &mut Harness, source, x: f64, y: f64| {
            h.from(source, |s| s.pointer_to((x, y).into(), InputTime::now()));
        };
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = h.connect_portal();
        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        armed(&mut h);
        let app = InputSource::App;
        source_to(&mut h, app, 100.0, 100.0);
        source_button(&mut h, app, LEFT, true);
        source_to(&mut h, app, 300.0, 200.0);
        source_button(&mut h, app, LEFT, false);
        source_button(&mut h, app, LEFT, true);
        source_button(&mut h, app, LEFT, false);
        for code in [28, KEY_V] {
            h.from(app, |s| {
                s.handle_key((code + 8).into(), true, InputTime::now());
                s.handle_key((code + 8).into(), false, InputTime::now());
            });
        }
        h.roundtrip(&mut portal);
        assert_eq!(
            heard(&log),
            [],
            "an app's drag, click and keys pick nothing"
        );
        let v = h.state.panels.region.as_ref().expect("it stays open");
        assert!(!v.model.records(), "an app's V leaves it a screenshot");
        source_button(&mut h, app, 0x111, true);
        h.roundtrip(&mut portal);
        assert_eq!(
            heard(&log),
            [Heard::Cancelled],
            "an app's right press cancels"
        );

        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        armed(&mut h);
        let remote = InputSource::Remote;
        source_to(&mut h, remote, 100.0, 100.0);
        source_button(&mut h, remote, LEFT, true);
        source_to(&mut h, remote, 300.0, 200.0);
        source_button(&mut h, remote, LEFT, false);
        h.roundtrip(&mut portal);
        assert_eq!(
            heard(&log),
            [Heard::Picked(100, 100, 200, 100)],
            "a remote drag picks"
        );
    }

    const KEY_TAB: u32 = 15;
    const KEY_ENTER: u32 = 28;
    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_RIGHT: u32 = 106;
    const KEY_DOWN: u32 = 108;

    fn shifted(h: &mut Harness, code: u32) {
        h.key(KEY_LEFTSHIFT, true);
        tap(h, code);
        h.key(KEY_LEFTSHIFT, false);
    }

    #[test]
    fn shift_print_by_key_starts_on_the_focused_windows_screen() {
        const KEY_PRINT: u32 = 99;
        let mut h = Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 800, 600);
        let (a, b) = (
            h.state.layout_box(Some(&one)),
            h.state.layout_box(Some(&two)),
        );
        h.pointer_to(f64::from(a.x + 500), 400.0);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.roundtrip(&mut c);
        h.state.focus_window(t.id);
        h.pointer_to(f64::from(b.x + 700), 500.0);
        shifted(&mut h, KEY_PRINT);
        h.dispatch();
        let screens = [a, b];
        let spot = |h: &Harness| {
            let v = h.state.panels.region.as_ref().expect("open");
            v.model.spot(&screens)
        };
        let p = spot(&h);
        assert!(a.contains(p.0, p.1), "the tips start on TEST-1: {p:?}");
        shifted(&mut h, KEY_RIGHT);
        let v = h.state.panels.region.as_ref().expect("open");
        let (cx, cy) = (a.x + a.width / 2, a.y + a.height / 2);
        assert_eq!(
            v.model.selection(),
            Some(Rect::new(cx, cy, regionselect::KEY_STEP, 0)),
            "the keyed area grows from the middle of TEST-1"
        );
        h.state.close_region();
        h.button(LEFT, true);
        h.button(LEFT, false);
        h.state.open_region(false);
        assert_eq!(
            spot(&h),
            (b.x + 700, 500),
            "after a click, the tips start under the pointer"
        );
    }

    #[test]
    fn s_then_enter_takes_the_screen_under_the_pointer_and_s_again_the_other() {
        const KEY_S: u32 = 31;
        let mut h = Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 800, 600);
        let (a, b) = (
            h.state.layout_box(Some(&one)),
            h.state.layout_box(Some(&two)),
        );
        h.pointer_to(f64::from(b.x + 100), 100.0);
        h.state.open_region(false);
        tap(&mut h, KEY_S);
        tap(&mut h, KEY_ENTER);
        h.state.open_region(false);
        tap(&mut h, KEY_S);
        tap(&mut h, KEY_S);
        tap(&mut h, KEY_ENTER);
        assert_eq!(
            h.state.shots.taken,
            [Take::Area(b), Take::Area(a)],
            "the pointer's screen, then the other one"
        );
    }

    #[test]
    fn s_marks_the_screen_holding_the_window_tab_marked() {
        const KEY_S: u32 = 31;
        let mut h = Harness::new();
        let one = h.output("TEST-1", 1024, 768);
        let two = h.output("TEST-2", 800, 600);
        let (a, b) = (
            h.state.layout_box(Some(&one)),
            h.state.layout_box(Some(&two)),
        );
        h.pointer_to(f64::from(b.x + 100), 100.0);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        h.roundtrip(&mut c);
        h.pointer_to(f64::from(a.x + 100), 100.0);
        h.state.open_region(false);
        tap(&mut h, KEY_TAB);
        tap(&mut h, KEY_S);
        tap(&mut h, KEY_ENTER);
        assert_eq!(h.state.shots.taken, [Take::Area(b)]);
    }

    #[test]
    fn tab_marks_each_shown_window_topmost_first() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let low = h.map_toplevel(&mut c, "low.app", 300, 200);
        let top = h.map_toplevel(&mut c, "top.app", 200, 100);
        let frame = |h: &Harness, id| h.state.win(id).expect("mapped").frame_rect();
        let (low, top) = (frame(&h, low.id), frame(&h, top.id));
        h.state.open_region(false);
        tap(&mut h, KEY_TAB);
        let marked = |h: &Harness| {
            h.state
                .panels
                .region
                .as_ref()
                .expect("open")
                .model
                .selection()
        };
        assert_eq!(marked(&h), Some(top));
        tap(&mut h, KEY_TAB);
        assert_eq!(marked(&h), Some(low));
        tap(&mut h, KEY_TAB);
        assert_eq!(marked(&h), Some(top), "Tab goes round");
    }

    #[test]
    fn a_click_or_enter_on_a_window_takes_that_window_and_a_recording_its_place() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let low = h.map_toplevel(&mut c, "low.app", 300, 200);
        let top = h.map_toplevel(&mut c, "top.app", 300, 200);
        h.state.move_to(low.id, 100, 100);
        h.state.move_to(top.id, 140, 140);
        h.roundtrip(&mut c);
        let click = |h: &mut Harness| {
            h.pointer_to(110.0, 160.0);
            h.state.region_button(BTN_LEFT, true);
            h.state.region_button(BTN_LEFT, false);
        };
        h.state.open_region(false);
        click(&mut h);
        h.state.open_region(false);
        for key in [KEY_TAB, KEY_TAB, KEY_ENTER] {
            tap(&mut h, key);
        }
        assert_eq!(h.state.shots.taken, [Take::Picked(low.id); 2]);
        let f = h.state.win(low.id).expect("mapped").frame_rect();
        assert_eq!(h.state.recorded_area(Take::Picked(low.id)), Some(f));
    }

    #[test]
    fn a_recording_of_a_window_that_closed_under_the_overlay_says_so() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.open_region(true);
        tap(&mut h, KEY_TAB);
        c.destroy(t);
        h.roundtrip(&mut c);
        tap(&mut h, KEY_ENTER);
        assert!(h.state.panels.region.is_none());
        assert!(h.state.recording.is_none());
        assert_eq!(
            crate::notifyview::last_own_text(&h.state),
            Some((
                "Screen recording failed".into(),
                "The window closed before the recording started.".into()
            ))
        );
    }

    #[test]
    fn in_lock_mode_the_overlay_covers_and_takes_the_remote_screen_only() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        h.state.open_region(false);
        let v = h.state.panels.region.as_ref().expect("open");
        let dim = h.state.scene.position(v.dim[0]);
        assert_eq!(
            dim,
            Some((1920, 0).into()),
            "the dim starts at the remote screen"
        );
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.state.move_to(t.id, 1920 - 300, 100);
        h.roundtrip(&mut c);
        h.remote_pointer_to(2800.0, 600.0);
        for key in [u32::from('s'), u32::from('s'), keysym::RETURN] {
            h.state.region_key(key, 0);
        }
        for (x, y) in [(1950.0, 200.0), (2800.0, 600.0)] {
            h.state.open_region(false);
            h.remote_pointer_to(x, y);
            h.state.region_button(BTN_LEFT, true);
            h.state.region_button(BTN_LEFT, false);
        }
        let screen = Take::Area(Rect::new(1920, 0, 1280, 720));
        assert_eq!(h.state.shots.taken, [screen, Take::Picked(t.id), screen]);
    }

    #[test]
    fn in_lock_mode_a_recording_is_of_the_remote_screen_wherever_most_of_its_area_lies() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        let remote = crate::virtualout::remote_outputs(&h.state)[0].clone();
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 400, 300);
        h.state.move_to(t.id, 1920 - 300, 100);
        h.roundtrip(&mut c);
        let f = h.state.win(t.id).expect("mapped").frame_rect();
        let window = h.state.recorded_area(Take::Picked(t.id)).expect("mapped");
        let drawn = Rect::new(1000, 200, 1000, 300);
        for (area, local) in [
            (window, Rect::new(0, f.y, f.x + f.width - 1920, f.height)),
            (drawn, Rect::new(0, 200, 80, 300)),
        ] {
            let target = h.state.area_target(area).expect("on the remote screen");
            assert_eq!(target.output, remote);
            assert_eq!(target.area, Some(local));
        }
        assert_eq!(h.state.area_target(Rect::new(0, 0, 1920, 1080)), None);
    }

    #[test]
    fn tab_skips_a_window_a_fullscreen_one_hides() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "printer", 200, 100);
        let f = h.map_toplevel(&mut c, "player", 300, 200);
        h.state.set_fullscreen(f.id, true);
        h.roundtrip(&mut c);
        h.state.open_region(false);
        let full = h.state.win(f.id).expect("mapped").frame_rect();
        let marked = |h: &Harness| {
            h.state
                .panels
                .region
                .as_ref()
                .expect("open")
                .model
                .selection()
        };
        tap(&mut h, KEY_TAB);
        assert_eq!(marked(&h), Some(full));
        tap(&mut h, KEY_TAB);
        assert_eq!(marked(&h), Some(full), "the window under it is not listed");
    }

    #[test]
    fn a_portal_area_pick_hears_an_area_marked_by_keys_once_armed() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = h.connect_portal();
        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        shifted(&mut h, KEY_RIGHT);
        shifted(&mut h, KEY_DOWN);
        tap(&mut h, KEY_ENTER);
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [], "Enter right after it opens picks nothing");
        armed(&mut h);
        tap(&mut h, KEY_ENTER);
        h.roundtrip(&mut portal);
        let step = regionselect::KEY_STEP;
        assert_eq!(heard(&log), [Heard::Picked(512, 384, step, step)]);
        assert!(h.state.panels.region.is_none(), "the pick closes it");
    }

    #[test]
    fn a_window_hanging_off_the_shorter_screen_keeps_the_tips_and_keys_on_it() {
        let mut h = Harness::new();
        h.output("TEST-1", 1920, 1080);
        let right = h.add_output("TEST-2", 1280, 1024, Some((1920, 0)));
        h.dispatch();
        assert_eq!(
            h.state.layout_box(Some(&right)),
            Rect::new(1920, 0, 1280, 1024)
        );
        h.state.open_region(false);
        let v = h.state.panels.region.as_mut().expect("open");
        v.model = v
            .model
            .clone()
            .with_windows(vec![Rect::new(2400, 800, 400, 400)]);
        tap(&mut h, KEY_TAB);
        let v = h.state.panels.region.as_ref().expect("open");
        let on = h.state.region_output(&v.model).map(|o| o.name());
        assert_eq!(on.as_deref(), Some("TEST-2"));
        shifted(&mut h, KEY_RIGHT);
        let v = h.state.panels.region.as_ref().expect("open");
        assert_eq!(
            v.model.selection(),
            Some(Rect::new(2560, 512, regionselect::KEY_STEP, 0)),
            "a keyed area starts in the middle of the right screen"
        );
    }

    #[test]
    fn the_bind_s_overlay_takes_a_click_at_once() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.open_region(false);
        let v = h.state.panels.region.as_ref().expect("the overlay opens");
        assert!(v.armed(Instant::now()));
    }

    #[test]
    fn an_area_pick_is_cancelled_by_escape_an_open_overlay_and_the_lock() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = h.connect_portal();
        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        tap(&mut h, KEY_ESC);
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [Heard::Cancelled], "Escape");
        assert!(h.state.panels.region.is_none());

        h.state.open_region(false);
        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        assert_eq!(
            heard(&log),
            [Heard::Cancelled],
            "the bind's overlay is open"
        );
        let v = h
            .state
            .panels
            .region
            .as_ref()
            .expect("the bind's overlay stays");
        assert_eq!(v.model.app(), None);
        h.state.close_region();

        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        crate::lockview::lock(&mut h.state);
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [Heard::Cancelled], "the lock closes it");
        let (_pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [Heard::Cancelled], "locked");
        assert!(h.state.panels.region.is_none());
    }

    #[test]
    fn an_area_pick_destroyed_before_its_answer_closes_the_overlay_unheard() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = h.connect_portal();
        let (pick, log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        assert!(h.state.panels.region.is_some());
        pick.destroy();
        h.roundtrip(&mut portal);
        assert!(h.state.panels.region.is_none());
        assert_eq!(heard(&log), []);
    }

    #[test]
    fn the_active_window_is_the_focused_one_and_none_while_locked() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.refresh_toplevels();
        let id = h
            .state
            .toplevels
            .identifier(t.id)
            .expect("the window is listed");
        let mut portal = h.connect_portal();
        let log = portal.active_window();
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [Heard::Window(id)]);
        crate::lockview::lock(&mut h.state);
        let log = portal.active_window();
        h.roundtrip(&mut portal);
        assert_eq!(heard(&log), [Heard::Window(String::new())]);
    }

    #[test]
    fn a_premultiplied_colour_keeps_its_channels_in_scene_order() {
        assert_eq!(
            rgba(0x80_40_20_10),
            [
                0x40 as f32 / 255.0,
                0x20 as f32 / 255.0,
                0x10 as f32 / 255.0,
                0x80 as f32 / 255.0
            ]
        );
    }
}
