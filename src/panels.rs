use std::time::{Duration, Instant};

use reprisekit::access::{Tree, accesskit::Role};
use reprisekit::controls::cliphistory::ClipHistory;
use reprisekit::controls::emojipicker::EmojiPicker;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::scrollbar::HeldBar;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::Preedit;
use reprisekit::theme::Theme;
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::TimeoutAction;

use crate::caret::Editor;
use crate::compositor::{SceneOwner, State};
use crate::glass::{self, Backdrop};
use crate::input::Interaction;
use crate::raster::{Canvas, Rect, Target};
use crate::window::WindowId;

#[derive(Default)]
pub struct Panels {
    /// Kept across opens.
    pub emoji: crate::emojiview::Emoji,
    pub emojiview: Option<Flyout<EmojiPicker>>,
    pub history: crate::cliphistory::Recorder,
    pub clipview: Option<Flyout<ClipHistory>>,
    pub region: Option<crate::regionview::RegionView>,
    pub colorpick: Option<crate::colorpickview::ColorPickView>,
    /// A picker's bind waits for the focused client's caret report ([`State::open_at_caret`]).
    pub caret_wait: Option<(Picker, RegistrationToken)>,
    /// The window whose keyboard a picker took, while no other popup took it since.
    pub over: Option<WindowId>,
    /// The wheel's carry over the emoji picker or the clipboard history.
    pub wheel: reprisekit::pointer::WheelCarry,
}

/// Then the picker opens without the caret.
const CARET_WAIT: Duration = Duration::from_millis(100);

/// A panel that inserts text, so opens at the text caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Emoji,
    Clip,
}

/// The open panel of a [`Picker`], on the menu layer.
pub struct Flyout<M> {
    pub model: M,
    /// Layout coordinates.
    pub origin: (i32, i32),
    /// What it last drew for, at the scale it opened at.
    pub target: Target,
    pub output: Option<Output>,
    pub tree: TreeId,
    glass_tree: TreeId,
    glass: Backdrop,
    pub buffer: BufferId,
}

/// What a [`Picker`]'s model gives its [`Flyout`].
pub trait PickerModel: HeldBar + Sized + 'static {
    const PICKER: Picker;
    const EDITOR: Editor;
    const OWNER: SceneOwner;
    fn flyout(panels: &mut Panels) -> &mut Option<Flyout<Self>>;
    fn size(&self, cm: &ControlMetrics) -> (i32, i32);
    fn draw(&self, s: &State, theme: &Theme, text: &TextRenderer, p: Option<&Preedit>) -> Canvas;
}

impl<M: PickerModel> Flyout<M> {
    /// Layout (`x`, `y`) in the panel.
    pub fn local(&self, x: f64, y: f64) -> (i32, i32) {
        (x.floor() as i32 - self.origin.0, y.floor() as i32 - self.origin.1)
    }

    pub fn access_root(&self, title: &str, cm: &ControlMetrics) -> Tree {
        let ((x, y), (w, h)) = (self.origin, self.model.size(cm));
        crate::access::root(Role::Window, title, Rect::new(x, y, w, h))
    }
}

impl Panels {
    pub fn waits_for(&self, picker: Picker) -> bool {
        self.caret_wait.is_some_and(|(p, _)| p == picker)
    }

    /// Takes the keys as well.
    pub fn takes_pointer(&self) -> bool {
        self.region.is_some() || self.colorpick.is_some()
    }
}

impl State {
    /// At the caret, else at the pointer. None when a key opened the picker with the pointer on
    /// another screen than the keys' ([`State::input_output`]): it centres on the keys' screen.
    pub fn panel_anchor(&self) -> Option<Rect> {
        if let Some(caret) = self.text_caret() {
            return Some(caret);
        }
        let p = self.pointer_location();
        let keys = self.input_output();
        // A copy has its source's box, so a mirrored pair counts as one screen.
        let shared = (self.output_at(p.x, p.y))
            .is_some_and(|o| self.layout_box(Some(&o)) == self.layout_box(keys.as_ref()));
        (keys.is_none() || shared).then(|| Rect::new(p.x as i32, p.y as i32, 1, 1))
    }

    /// `anchor` as [`Self::panel_anchor`] gives.
    pub(crate) fn picker_output(&self, anchor: Option<Rect>) -> Option<Output> {
        match anchor {
            Some(a) => self.output_at(f64::from(a.x + a.width / 2), f64::from(a.y + a.height / 2)),
            None => self.input_output(),
        }
    }

    /// The top-left of a `size` picker on `out`: against `anchor`, or centred in the work area.
    pub(crate) fn picker_origin(
        &self,
        anchor: Option<Rect>,
        size: (i32, i32),
        out: Option<&Output>,
    ) -> (i32, i32) {
        let area = self.usable_area(out);
        match anchor {
            Some(a) => crate::textinput::popup_origin(a, size, area),
            None => (
                (area.x + (area.width - size.0) / 2).max(area.x),
                (area.y + (area.height - size.1) / 2).max(area.y),
            ),
        }
    }

    /// Opens `picker` at [`Self::panel_anchor`]. With no input method running, a client that just
    /// got the keyboard has its caret yet to report: open on the report, or without it after [`CARET_WAIT`].
    pub fn open_at_caret(&mut self, picker: Picker) {
        // A bind that closed a menu or the clock's popup gives the window its text input back.
        self.follow_client_keyboard();
        if let Some((waiting, _)) = self.panels.caret_wait {
            self.end_caret_wait(waiting);
        }
        if !self.wait_for_caret(picker) {
            self.open_picker(picker, self.panel_anchor());
        }
    }

    fn open_picker(&mut self, picker: Picker, anchor: Option<Rect>) {
        match picker {
            Picker::Emoji => self.open_emoji(anchor),
            Picker::Clip => self.open_clipview(anchor),
        }
    }

    fn wait_for_caret(&mut self, picker: Picker) -> bool {
        use smithay::reexports::wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::ZwpTextInputV3;
        use smithay::reexports::wayland_server::Resource;
        use smithay::wayland::{input_method::InputMethodSeat, text_input::TextInputSeat};
        if self.text_caret().is_some() || self.seat.input_method().has_instance() {
            return false;
        }
        let Some(surface) = self.seat.text_input().focus().filter(|s| s.is_alive()) else {
            return false;
        };
        if !crate::textinput::client_has::<ZwpTextInputV3>(self, &surface) {
            return false;
        }
        let token = crate::timers::once(&self.handle, CARET_WAIT, move |state| {
            state.panels.caret_wait = None;
            state.open_picker(picker, state.panel_anchor());
        });
        self.panels.caret_wait = Some((picker, token));
        true
    }

    /// The caret a picker waits for may have come.
    pub fn picker_caret_heard(&mut self) {
        let Some((picker, _)) = self.panels.caret_wait else {
            return;
        };
        let Some(caret) = self.text_caret() else {
            return;
        };
        self.end_caret_wait(picker);
        self.open_picker(picker, Some(caret));
    }

    /// True when it was waiting.
    pub fn end_caret_wait(&mut self, picker: Picker) -> bool {
        if !self.panels.waits_for(picker) {
            return false;
        }
        if let Some((_, token)) = self.panels.caret_wait.take() {
            self.handle.remove(token);
        }
        true
    }

    pub(crate) fn show_picker<M: PickerModel>(
        &mut self,
        model: M,
        anchor: Option<Rect>,
        output: Option<Output>,
    ) {
        let target = self.target_at(output.as_ref());
        let size = model.size(&self.config.theme.controls());
        let origin = self.picker_origin(anchor, size, output.as_ref());
        let tree = self.scene.tree_create(self.layers.menu);
        glass::leave_out(&mut self.scene, tree);
        if let Some(o) = &output {
            crate::output::keep_on(&mut self.scene, tree, o);
        }
        self.scene.set_data(tree, Some(M::OWNER));
        self.scene.set_position(tree, origin.0, origin.1);
        // Before the buffer, so it lies beneath it.
        let glass_tree = self.scene.tree_create(tree);
        let buffer = self.scene.buffer_create(tree);
        let glass = Backdrop::new();
        *M::flyout(&mut self.panels) =
            Some(Flyout { model, origin, target, output, tree, glass_tree, glass, buffer });
        self.panels.wheel = Default::default();
        self.restart_caret();
        self.redraw_picker::<M>();
    }

    pub fn close_picker<M: PickerModel>(&mut self) {
        if self.end_caret_wait(M::PICKER) {
            return;
        }
        let Some(v) = M::flyout(&mut self.panels).take() else {
            return;
        };
        self.destroy_redrawn(v.tree);
        self.end_panel_caret();
        crate::access::touch(self);
    }

    /// After a press: the pointer keeps the bar it took hold of.
    pub(crate) fn hold_picker_bar<M: PickerModel>(&mut self) {
        let v = M::flyout(&mut self.panels).as_ref();
        if v.is_some_and(|v| v.model.holding()) {
            self.interaction = Interaction::PanelBar;
            self.repeat_panel_bar(|state, now| {
                let Some(v) = M::flyout(&mut state.panels) else {
                    return false;
                };
                let (moved, held) = (v.model.tick(now), v.model.holding());
                if moved {
                    state.redraw_picker::<M>();
                }
                held
            });
        }
    }

    pub fn drag_picker_bar<M: PickerModel>(&mut self, lx: f64, ly: f64) {
        let cm = self.config.theme.controls();
        let Some(v) = M::flyout(&mut self.panels) else {
            return;
        };
        let (x, y) = v.local(lx, ly);
        if v.model.drag(x, y, &cm) {
            self.redraw_picker::<M>();
        }
    }

    pub fn release_picker_bar<M: PickerModel>(&mut self) {
        if let Some(v) = M::flyout(&mut self.panels) {
            v.model.release();
        }
    }

    /// The output's text target moved under the open panel, as after a turn.
    pub fn retarget_picker<M: PickerModel>(&mut self) {
        let shown = M::flyout(&mut self.panels).as_ref().map(|v| (v.output.clone(), v.target));
        if shown.is_some_and(|(o, was)| self.target_keeping(o.as_ref(), was) != was) {
            self.redraw_picker::<M>();
        }
    }

    /// The caret blink lands here too.
    pub fn redraw_picker<M: PickerModel>(&mut self) {
        // Read before the panel is taken out: only an open one is the editor.
        let preedit = self.ime_field_preedit(M::EDITOR);
        let Some(mut v) = M::flyout(&mut self.panels).take() else {
            return;
        };
        let was = self.scene.outputs_of(v.tree);
        v.target = self.target_keeping(v.output.as_ref(), v.target);
        let (scale, theme) = (v.target.scale(), &self.config.theme);
        let text = self.text.for_target(v.target);
        let mut canvas = v.model.draw(self, &theme.scaled(scale), text, preedit.as_ref());
        let size = v.model.size(&theme.controls());
        let pane = glass::flyout_glass(&self.config, size);
        crate::output::upload_scaled(&mut self.scene, v.buffer, &canvas, scale);
        glass::place_flyout(&mut self.scene, v.buffer, theme, size);
        v.glass.set(&mut self.scene, &self.glass, v.glass_tree, pane);
        let m = reprisekit::flyout::margin(theme);
        let (tree, origin) = (v.tree, (v.origin.0 - m.left, v.origin.1 - m.top));
        *M::flyout(&mut self.panels) = Some(v);
        self.ime_field_drawn(M::EDITOR, canvas.take_spot(), origin, scale);
        self.redraw_nodes(was, &[tree.into()]);
        crate::access::touch(self);
    }

    /// A field under the closed panel (a dialog's) gets the blink back.
    pub fn end_panel_caret(&mut self) {
        if self.editor().is_some() {
            self.restart_caret();
        } else {
            self.stop_caret();
        }
    }

    /// Tick a panel's held scrollbar arrow every [`REPEAT_EVERY`] while `step`, which steps the
    /// panel's model and redraws it, says the bar is still held.
    ///
    /// [`REPEAT_EVERY`]: reprisekit::controls::scrollbar::REPEAT_EVERY
    pub fn repeat_panel_bar(&mut self, step: fn(&mut State, Instant) -> bool) {
        let every = reprisekit::controls::scrollbar::REPEAT_EVERY;
        crate::timers::every(&self.handle, every, move |state| match step(state, Instant::now()) {
            true => TimeoutAction::ToDuration(every),
            false => TimeoutAction::Drop,
        });
    }

    pub fn close_panels(&mut self) {
        self.close_picker::<EmojiPicker>();
        self.close_picker::<ClipHistory>();
        self.close_region();
        self.cancel_color_pick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::keys::*;
    use crate::harness::{Harness, TestClient};
    use reprisekit::controls::{cliphistory, emojipicker};

    /// The pointer is parked away from the window.
    fn window_with_text_input() -> (Harness, TestClient, usize) {
        let (mut h, mut c) = Harness::new().screen_and_client();
        let ti = c.text_input();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        h.pointer_to(1000.0, 740.0);
        (h, c, ti)
    }

    fn toggle(h: &mut Harness, picker: Picker) {
        match picker {
            Picker::Emoji => h.state.toggle_emoji(),
            Picker::Clip => h.state.toggle_clipview(),
        }
    }

    /// While open.
    fn origin_of(s: &State, picker: Picker) -> Option<(i32, i32)> {
        match picker {
            Picker::Emoji => s.panels.emojiview.as_ref().map(|v| v.origin),
            Picker::Clip => s.panels.clipview.as_ref().map(|v| v.origin),
        }
    }

    fn origin(h: &Harness, picker: Picker) -> Option<(i32, i32)> {
        origin_of(&h.state, picker)
    }

    fn placed(h: &Harness, picker: Picker, anchor: Rect) -> (i32, i32) {
        let cm = h.state.config.theme.controls();
        let size = match picker {
            Picker::Emoji => (emojipicker::width(&cm), emojipicker::layout(&cm).height),
            Picker::Clip => {
                let v = h.state.panels.clipview.as_ref().expect("the history opens");
                (cliphistory::width(&cm), cliphistory::layout(&v.model, &cm).height)
            }
        };
        let usable = h.state.usable_area(h.state.output_at(500.0, 400.0).as_ref());
        crate::textinput::popup_origin(anchor, size, usable)
    }

    #[test]
    fn a_centred_picker_taller_and_wider_than_the_work_area_keeps_its_top_left_in_it() {
        let mut h = Harness::new();
        let o = h.output("TEST-1", 400, 300);
        let area = h.state.usable_area(Some(&o));
        let at = h.state.picker_origin(None, (area.width + 200, area.height + 100), Some(&o));
        assert_eq!(at, (area.x, area.y));
    }

    #[test]
    fn with_no_input_method_each_picker_opens_at_the_caret_the_client_reports() {
        for picker in [Picker::Emoji, Picker::Clip] {
            let (mut h, mut c, ti) = window_with_text_input();
            toggle(&mut h, picker);
            assert_eq!(origin(&h, picker), None, "{picker:?} waits for the caret");
            let text_input = &c.side.text_inputs[ti];
            text_input.enable();
            text_input.set_cursor_rectangle(40, 30, 0, 18);
            text_input.commit();
            h.roundtrip(&mut c);
            let window = h.state.windows[0].wl_surface().clone();
            let scene = &h.state.scene;
            let (at, _) = scene
                .coords(scene.surface_node(&window).expect("the window's node"))
                .expect("the window is placed");
            let caret = Rect::new(at.x + 40, at.y + 30, 0, 18);
            assert_eq!(
                origin(&h, picker),
                Some(placed(&h, picker, caret)),
                "{picker:?} sits at the caret"
            );
        }
    }

    #[test]
    fn a_bind_over_the_clocks_popup_or_a_window_menu_opens_each_picker_at_the_windows_caret() {
        let opens: [fn(&mut Harness); 2] = [
            |h| {
                let bar = h.state.bars[0].tree;
                crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
            },
            |h| {
                let w = h.state.windows[0].id;
                h.state.open_window_menu_below(w);
            },
        ];
        for (open, (picker, key)) in
            opens.into_iter().flat_map(|o| [(o, (Picker::Clip, 47)), (o, (Picker::Emoji, 52))])
        {
            let (mut h, mut c, ti) = window_with_text_input();
            h.state.config.clipboard.history = true;
            open(&mut h);
            h.run_for(20);
            h.key(KEY_LEFTMETA, true);
            h.tap_key(key);
            h.key(KEY_LEFTMETA, false);
            assert!(
                !crate::calendarview::is_open(&h.state) && h.state.menus.is_empty(),
                "{picker:?}'s bind closed it"
            );
            assert_eq!(origin(&h, picker), None, "{picker:?} waits for the caret");
            let text_input = &c.side.text_inputs[ti];
            text_input.enable();
            text_input.set_cursor_rectangle(40, 30, 0, 18);
            text_input.commit();
            h.roundtrip(&mut c);
            let window = h.state.windows[0].wl_surface().clone();
            let scene = &h.state.scene;
            let (at, _) = scene
                .coords(scene.surface_node(&window).expect("the window's node"))
                .expect("the window is placed");
            let caret = Rect::new(at.x + 40, at.y + 30, 0, 18);
            assert_eq!(
                origin(&h, picker),
                Some(placed(&h, picker, caret)),
                "{picker:?} sits at the caret"
            );
        }
    }

    #[test]
    fn a_client_that_reports_no_caret_gets_each_picker_at_the_pointer() {
        for picker in [Picker::Emoji, Picker::Clip] {
            let (mut h, _c, _) = window_with_text_input();
            toggle(&mut h, picker);
            h.until("the picker opens", |s| origin_of(s, picker).is_some());
            let pointer = Rect::new(1000, 740, 1, 1);
            assert_eq!(
                origin(&h, picker),
                Some(placed(&h, picker, pointer)),
                "{picker:?} sits at the pointer"
            );
        }
    }

    #[test]
    fn an_input_method_bound_during_the_wait_types_into_the_text_input_once_the_picker_closes() {
        let (mut h, mut c, ti) = window_with_text_input();
        h.state.toggle_emoji();
        h.roundtrip(&mut c);
        assert!(c.side.text_input_entered[ti], "entered with the keyboard");
        let mut m = h.connect();
        m.input_method();
        h.roundtrip(&mut m);
        let text_input = &c.side.text_inputs[ti];
        text_input.enable();
        text_input.commit();
        h.roundtrip(&mut c);
        h.roundtrip(&mut m);
        h.until("the picker opens", |s| s.panels.emojiview.is_some());
        h.roundtrip(&mut c);
        assert!(!c.side.text_input_entered[ti], "left with the keyboard");

        h.roundtrip(&mut m);
        m.side.ims[0].events.clear();
        h.tap_key(KEY_ESC);
        h.roundtrip(&mut c);
        assert!(c.side.text_input_entered[ti], "entered again with the keyboard");
        let text_input = &c.side.text_inputs[ti];
        text_input.enable();
        text_input.commit();
        h.roundtrip(&mut c);
        h.roundtrip(&mut m);
        assert!(
            (m.side.ims[0].events).contains(&crate::harness::ImHeard::Activate),
            "the input method is active on it: {:?}",
            m.side.ims[0].events
        );
    }

    #[test]
    fn a_second_press_while_waiting_opens_nothing() {
        for picker in [Picker::Emoji, Picker::Clip] {
            let (mut h, _c, _) = window_with_text_input();
            toggle(&mut h, picker);
            toggle(&mut h, picker);
            h.run_for(2 * CARET_WAIT.as_millis() as u64);
            assert_eq!(origin(&h, picker), None, "no {picker:?} opens");
        }
    }
}
