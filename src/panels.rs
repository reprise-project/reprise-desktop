use std::time::{Duration, Instant};

use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::compositor::State;
use crate::raster::Rect;

#[derive(Default)]
pub struct Panels {
    /// The emoji font, catalog and recent picks, kept across opens.
    pub emoji: crate::emojiview::Emoji,
    pub emojiview: Option<crate::emojiview::EmojiView>,
    pub history: crate::cliphistory::Recorder,
    pub clipview: Option<crate::clipview::ClipView>,
    pub region: Option<crate::regionview::RegionView>,
    pub colorpick: Option<crate::colorpickview::ColorPickView>,
    /// A picker's bind waits for the focused client's caret report ([`State::open_at_caret`]).
    pub caret_wait: Option<(Picker, RegistrationToken)>,
    /// The wheel's carry over the emoji picker or the clipboard history.
    pub wheel: reprisekit::pointer::WheelCarry,
}

/// How long a picker's bind waits for the focused client's caret before opening without it.
const CARET_WAIT: Duration = Duration::from_millis(100);

/// A panel that inserts text, so opens at the text caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    Emoji,
    Clip,
}

impl Panels {
    pub fn waits_for(&self, picker: Picker) -> bool {
        self.caret_wait.is_some_and(|(p, _)| p == picker)
    }

    /// The region overlay or the colour picker is up, taking the pointer and the keys.
    pub fn takes_pointer(&self) -> bool {
        self.region.is_some() || self.colorpick.is_some()
    }
}

impl State {
    /// Where a picker opens: at the caret, else at the pointer, unless a key opened it with the
    /// pointer on another screen than the keys' ([`State::input_output`]). None then: the picker
    /// centres on the keys' screen ([`State::picker_origin`]).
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

    /// The output a picker at `anchor` ([`Self::panel_anchor`]) opens on.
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

    /// Opens `picker` at [`Self::panel_anchor`]. With no input method running, a client reports
    /// its caret only once its text input is entered: enter it and open on the report, or without
    /// it after [`CARET_WAIT`].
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
        use smithay::reexports::wayland_server::Resource;
        use smithay::wayland::{input_method::InputMethodSeat, text_input::TextInputSeat};
        let ti = self.seat.text_input();
        if self.text_caret().is_some()
            || ti.compositor_input_method()
            || self.seat.input_method().has_instance()
        {
            return false;
        }
        let Some(surface) = ti.focus().filter(|s| s.is_alive()) else {
            return false;
        };
        if !crate::textinput::has_text_input(self, &surface) {
            return false;
        }
        let timer =
            self.handle
                .insert_source(Timer::from_duration(CARET_WAIT), move |_, _, state| {
                    state.panels.caret_wait = None;
                    state.sync_caret_reports();
                    state.open_picker(picker, state.panel_anchor());
                    TimeoutAction::Drop
                });
        let Ok(token) = timer else {
            return false;
        };
        self.panels.caret_wait = Some((picker, token));
        self.sync_caret_reports();
        true
    }

    /// A text input committed: the caret a picker waits for, if it now has one.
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

    /// Stops `picker`'s wait for the caret; true when it was waiting.
    pub fn end_caret_wait(&mut self, picker: Picker) -> bool {
        if !self.panels.waits_for(picker) {
            return false;
        }
        if let Some((_, token)) = self.panels.caret_wait.take() {
            self.handle.remove(token);
        }
        self.sync_caret_reports();
        true
    }

    /// A panel's field went away: a field under it (a dialog's) gets the
    /// blink back, else the blink stops.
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
        let added =
            self.handle.insert_source(
                Timer::from_duration(every),
                move |now, _, state| match step(state, now) {
                    true => TimeoutAction::ToDuration(every),
                    false => TimeoutAction::Drop,
                },
            );
        if let Err(e) = added {
            log::warn!("panel: no scroll timer: {}", e.error);
        }
    }

    pub fn close_panels(&mut self) {
        self.close_emoji();
        self.close_clipview();
        self.close_region();
        self.cancel_color_pick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{Harness, TestClient};
    use reprisekit::controls::{cliphistory, emojipicker};

    /// A focused window whose client made a text input, and the pointer parked away from it.
    fn window_with_text_input() -> (Harness, TestClient, usize) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let ti = c.text_input();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        h.pointer_to(1000.0, 740.0);
        (h, c, ti)
    }

    fn reports_caret(h: &Harness) -> bool {
        use smithay::wayland::text_input::TextInputSeat;
        h.state.seat.text_input().compositor_input_method()
    }

    fn toggle(h: &mut Harness, picker: Picker) {
        match picker {
            Picker::Emoji => h.state.toggle_emoji(),
            Picker::Clip => h.state.toggle_clipview(),
        }
    }

    /// Where `picker`'s panel sits, while open.
    fn origin_of(s: &State, picker: Picker) -> Option<(i32, i32)> {
        match picker {
            Picker::Emoji => s.panels.emojiview.as_ref().map(|v| v.origin),
            Picker::Clip => s.panels.clipview.as_ref().map(|v| v.origin),
        }
    }

    fn origin(h: &Harness, picker: Picker) -> Option<(i32, i32)> {
        origin_of(&h.state, picker)
    }

    /// The top-left `picker`'s panel takes against `anchor`.
    fn placed(h: &Harness, picker: Picker, anchor: Rect) -> (i32, i32) {
        let cm = h.state.config.theme.controls();
        let size = match picker {
            Picker::Emoji => (emojipicker::width(&cm), emojipicker::layout(&cm).height),
            Picker::Clip => {
                let v = h.state.panels.clipview.as_ref().expect("the history opens");
                (
                    cliphistory::width(&cm),
                    cliphistory::layout(&v.model, &cm).height,
                )
            }
        };
        let usable = h
            .state
            .usable_area(h.state.output_at(500.0, 400.0).as_ref());
        crate::textinput::popup_origin(anchor, size, usable)
    }

    #[test]
    fn a_centred_picker_taller_and_wider_than_the_work_area_keeps_its_top_left_in_it() {
        let mut h = Harness::new();
        let o = h.output("TEST-1", 400, 300);
        let area = h.state.usable_area(Some(&o));
        let at = h
            .state
            .picker_origin(None, (area.width + 200, area.height + 100), Some(&o));
        assert_eq!(at, (area.x, area.y));
    }

    #[test]
    fn with_no_input_method_each_picker_opens_at_the_caret_the_client_reports() {
        for picker in [Picker::Emoji, Picker::Clip] {
            let (mut h, mut c, ti) = window_with_text_input();
            toggle(&mut h, picker);
            assert_eq!(origin(&h, picker), None, "{picker:?} waits for the caret");
            assert!(reports_caret(&h), "the client's text input is entered");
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
            assert!(!reports_caret(&h), "the text input is left once heard");
        }
    }

    #[test]
    fn a_bind_over_the_clocks_popup_or_a_window_menu_opens_each_picker_at_the_windows_caret() {
        const KEY_LEFTMETA: u32 = 125;
        let opens: [fn(&mut Harness); 2] = [
            |h| {
                let bar = h.state.bars[0].tree;
                crate::calendarview::clock_press(&mut h.state, bar, (0, 0), 0, false);
            },
            |h| {
                let w = h.state.windows[0].id;
                h.state.open_window_menu_below(w, false);
            },
        ];
        for (open, (picker, key)) in opens
            .into_iter()
            .flat_map(|o| [(o, (Picker::Clip, 47)), (o, (Picker::Emoji, 52))])
        {
            let (mut h, mut c, ti) = window_with_text_input();
            h.state.config.clipboard.history = true;
            open(&mut h);
            h.run_for(20);
            h.key(KEY_LEFTMETA, true);
            h.key(key, true);
            h.key(key, false);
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
            assert!(!reports_caret(&h), "the text input is left");
        }
    }

    /// An input method that binds while the picker waits loses the client's text input with the
    /// keyboard while the picker is up, and is active on it again once the picker closes.
    #[test]
    fn an_input_method_bound_during_the_wait_types_into_the_text_input_once_the_picker_closes() {
        const KEY_ESC: u32 = 1;
        let (mut h, mut c, ti) = window_with_text_input();
        h.state.toggle_emoji();
        h.roundtrip(&mut c);
        assert!(c.side.text_input_entered[ti], "entered for the wait");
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
        assert!(!reports_caret(&h), "the compositor stops reporting");
        assert!(!c.side.text_input_entered[ti], "left with the keyboard");

        h.roundtrip(&mut m);
        m.side.ims[0].events.clear();
        h.key(KEY_ESC, true);
        h.key(KEY_ESC, false);
        h.roundtrip(&mut c);
        assert!(
            c.side.text_input_entered[ti],
            "entered again with the keyboard"
        );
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
            assert!(!reports_caret(&h), "the text input is left");
            h.run_for(2 * CARET_WAIT.as_millis() as u64);
            assert_eq!(origin(&h, picker), None, "no {picker:?} opens");
        }
    }
}
