//! A finger held still opens the menu that a right click opens there. Where Reprise has such a menu
//! a finger that lands presses nothing yet: lifted it clicks, moved it drags from where it landed,
//! and held for half a second it right-clicks. A ring closes round it meanwhile.
//!
//! Everywhere else a finger presses as it lands: on what a held button moves or repeats, on a box's
//! buttons, on the lock and login screens, and in a program's window. There the hold is the program's
//! own, unless it offers this one for the press (`reprise_window_v1.hold_opens_menu`).

use std::time::Duration;

use smithay::{
    backend::input::{ButtonState, InputTime},
    reexports::calloop::{RegistrationToken, timer::TimeoutAction},
    utils::{Logical, Point, SERIAL_COUNTER, Serial},
};

use reprisekit::controls::{cliphistory, emojipicker};

use crate::{
    compositor::{Host, State},
    desktop::IconId,
    dialog::DialogHit,
    input::{BTN_LEFT, BTN_RIGHT, Hit},
    locatepointer,
    taskbar::{TaskKey, TaskbarHit},
    window::WindowId,
};

/// How far a finger wanders on either axis and still taps or holds.
const STILL_PX: f64 = 12.0;
/// At least this, for a person who set a fast double click; a slower one lengthens the hold too.
const SHORTEST: Duration = Duration::from_millis(500);
/// The share of the wait that shows no ring, so that a tap draws none.
const UNSEEN: f64 = 0.4;

pub struct Hold {
    at: Point<f64, Logical>,
    on: On,
    timer: Option<RegistrationToken>,
}

enum On {
    /// The finger has pressed nothing yet.
    Ours(Target),
    /// The window's program heard the finger press on this serial.
    Program(WindowId, Serial),
}

#[derive(PartialEq)]
struct Target {
    hit: Hit,
    /// What the row number in `hit` stood for when the finger landed.
    item: Option<Item>,
}

#[derive(PartialEq)]
enum Item {
    Icon(IconId),
    Task(TaskKey<WindowId>),
    Tray(String),
}

impl State {
    /// For a finger that landed at `at`. False where it presses at once.
    pub(crate) fn hold_begin(&mut self, at: Point<f64, Logical>) -> bool {
        let on = self.hold_target(at).map(On::Ours);
        let begins = on.is_some();
        if let Some(on) = on {
            self.hold_arm(at, on);
        }
        begins
    }

    /// `w`'s program opens a menu on a right click where it heard the press `serial`.
    pub(crate) fn hold_offered(&mut self, w: WindowId, serial: Serial) {
        let (at, on) = (self.press_at.into(), On::Program(w, serial));
        if self.devices.touch.hold.is_none() && self.hold_stands(at, &on) {
            self.hold_arm(at, on);
        }
    }

    fn hold_arm(&mut self, at: Point<f64, Logical>, on: On) {
        let wait = self.double_click().max(SHORTEST);
        let unseen = wait.mul_f64(UNSEEN);
        let mut left = Some(wait - unseen);
        let timer = crate::timers::every(&self.handle, unseen, move |state| match left.take() {
            Some(left) => {
                locatepointer::start_hold(state, at, left);
                TimeoutAction::ToDuration(left)
            }
            None => {
                state.hold_over();
                TimeoutAction::Drop
            }
        });
        self.devices.touch.hold = Some(Hold { at, on, timer: Some(timer) });
    }

    /// Whether a held finger that is at `to` drags.
    pub(crate) fn hold_moved(&self, to: Point<f64, Logical>) -> bool {
        (self.devices.touch.hold.as_ref())
            .is_some_and(|h| (to.x - h.at.x).abs().max((to.y - h.at.y).abs()) >= STILL_PX)
    }

    /// Where the held finger landed, for its press. None once that went, was covered or is dragged.
    pub(crate) fn hold_end(&mut self) -> Option<Point<f64, Logical>> {
        let h = self.devices.touch.hold.take()?;
        if let Some(t) = h.timer {
            self.handle.remove(t);
        }
        locatepointer::stop_hold(self);
        self.hold_stands(h.at, &h.on).then_some(h.at)
    }

    fn hold_stands(&self, at: Point<f64, Logical>, on: &On) -> bool {
        match on {
            On::Ours(target) => self.hold_target(at).as_ref() == Some(target),
            // A drag that the press started keeps its serial.
            On::Program(w, serial) => {
                self.shell_leaves_pointer()
                    && self.devices.touch.drives_pointer()
                    && self.pointer().has_grab(*serial)
                    && !self.prompt_window(*w)
                    && matches!(self.scene_hit(at), Hit::Surface { window, .. } if window == Some(*w))
            }
        }
    }

    fn hold_over(&mut self) {
        if let Some(h) = &mut self.devices.touch.hold {
            h.timer = None;
        }
        let at = self.hold_end();
        let pressed = self.devices.touch.drives_pointer();
        if at.is_some() || !pressed {
            self.devices.touch.ignore_held();
        }
        let Some(at) = at else {
            return;
        };
        let time = InputTime::now();
        if pressed {
            // The program hears its pointer leave, which ends the press there without a click.
            self.pointer().unset_grab(self, SERIAL_COUNTER.next_serial(), time);
            self.pointer_motion(None, at, time);
            self.handle_button(BTN_LEFT, ButtonState::Released, time);
        }
        self.pointer_to(at, time);
        self.handle_button(BTN_RIGHT, ButtonState::Pressed, time);
        self.handle_button(BTN_RIGHT, ButtonState::Released, time);
        crate::access::touch(self);
    }

    /// What lies at `at`, where a right click opens a menu there and no left press has to come
    /// first.
    fn hold_target(&self, at: Point<f64, Logical>) -> Option<Target> {
        if !self.shell_leaves_pointer()
            || self.host == Host::Greeter
            || self.console_holds_input()
            || self.inputproto.gated()
        {
            return None;
        }
        let hit = self.scene_hit(at);
        let menu = match hit {
            Hit::Desktop { index } => index.is_some() || !self.stir_takes(at),
            Hit::DeskWidget { .. } => true,
            Hit::Taskbar { bar, hit } => self.taskbar_has_menu(bar, hit),
            Hit::TrayFlyout { cell } => crate::trayflyout::is_item(self, cell),
            Hit::Menu { depth, row } => row.is_some_and(|row| self.row_has_menu(depth, row)),
            Hit::StartPanel { spot } => self.start_spot_has_menu(spot),
            Hit::Launcher { hit } => hit.has_menu(),
            Hit::ClipView { hit } => hit == cliphistory::Hit::Field,
            Hit::EmojiView { hit } => hit == emojipicker::Hit::Field,
            Hit::Notification => crate::notifyview::on_field(self, at.x, at.y),
            Hit::NotifyCenter => crate::notifycenter::has_menu(self, at.x, at.y),
            Hit::Dialog { button: Some(DialogHit::Control(h)), .. } => h.is_text(),
            Hit::Nothing
            | Hit::Dialog { .. }
            | Hit::Surface { .. }
            | Hit::Frame { .. }
            | Hit::Osd
            | Hit::Switcher { .. }
            | Hit::Overview { .. }
            | Hit::TaskPreview { .. }
            | Hit::SnapPicker { .. }
            | Hit::Projector { .. }
            | Hit::Security { .. }
            | Hit::Calendar { .. }
            | Hit::Displays { .. }
            | Hit::MiniView { .. } => false,
        };
        menu.then(|| Target { item: self.held_item(&hit), hit })
    }

    fn held_item(&self, hit: &Hit) -> Option<Item> {
        match *hit {
            Hit::Desktop { index } => {
                let entry = self.desktop.as_ref()?.entries.get(index?)?;
                Some(Item::Icon(entry.id()))
            }
            Hit::Taskbar { bar, hit: TaskbarHit::Task(i) } => {
                crate::taskbar::task_key(&self.bar(bar)?.slots, i).map(Item::Task)
            }
            Hit::Taskbar { bar, hit: TaskbarHit::Tray(i) } => {
                let item = self.tray.as_ref()?.item_at(&crate::tray::row(self, bar), i)?;
                Some(Item::Tray(item.id.clone()))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::touchscreen::TestDevice;
    use crate::harness::{Harness, TestClient, Toplevel};
    use crate::input::Interaction;
    use crate::menuview::{MenuKind, MenuRoot};
    use reprisefs::program::{Asked, Question};

    const BARE: (f64, f64) = (600.0, 500.0);

    /// Past the end of a hold, or past where one would have ended.
    fn wait(h: &mut Harness) {
        h.run_for(SHORTEST.as_millis() as u64 + 50);
    }

    fn touchscreen() -> (Harness, TestClient) {
        let (mut h, c) = Harness::new().screen_and_client();
        h.add_touchscreen();
        (h, c)
    }

    fn task_button(h: &Harness) -> (f64, f64) {
        h.bar_centre(0, h.state.bars[0].layout.tasks[0])
    }

    #[test]
    fn a_finger_held_still_right_clicks_and_its_lift_picks_nothing() {
        let (mut h, mut c) = touchscreen();
        let w = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
        let button = task_button(&h);
        for (at, wanders, root) in [
            (BARE, 0.0, MenuRoot::Other),
            (BARE, STILL_PX - 1.0, MenuRoot::Other),
            (button, 0.0, MenuRoot::Window(w.id)),
        ] {
            h.finger_down(0, at.0, at.1);
            h.finger_to(0, at.0 + wanders, at.1);
            assert!(!h.state.locate_rings.showing(), "a tap draws no ring");
            h.run_for(350);
            assert!(h.state.locate_rings.showing());
            assert!(h.state.menus.is_empty(), "not yet");
            wait(&mut h);
            assert_eq!(h.state.menu_root(), Some(root), "{at:?}");
            assert!(!h.state.locate_rings.showing());
            h.finger_up(0);
            assert_eq!(h.state.menu_root(), Some(root), "{at:?} lifted");
            assert!(!h.state.win(w.id).unwrap().minimized);
            h.state.close_menu();
        }
    }

    #[test]
    fn a_hold_on_what_acts_as_it_is_pressed_opens_its_menu_alone() {
        let (mut h, _c) = touchscreen();
        let hold = |h: &mut Harness, (x, y): (f64, f64)| {
            h.finger_down(0, x, y);
            wait(h);
            h.finger_up(0);
        };
        let tree = h.state.bars[0].tree;
        let start = h.bar_centre(0, h.state.bars[0].layout.start);
        hold(&mut h, start);
        assert!(matches!(h.state.menus[0].kind, MenuKind::Taskbar { .. }), "not the Start menu");
        h.state.close_menu();

        h.state.open_start_menu(tree);
        h.run_for(300);
        let m = &h.state.menus[0];
        let own = (0..m.items.len()).find(|&row| h.state.row_has_menu(0, row));
        let r = own.and_then(|row| m.row_rect(row)).expect("a row with a menu");
        let row = (f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        hold(&mut h, row);
        assert_eq!(h.state.menus.len(), 2, "the row's own menu over the open one");
        h.state.close_menu();

        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        let field = h.dialog_field();
        hold(&mut h, field);
        assert!(h.state.edit_menu_open());
    }

    #[test]
    fn a_finger_that_taps_clicks_and_one_that_moves_drags() {
        let (mut h, mut c) = touchscreen();
        let w = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
        let button = task_button(&h);
        h.tap(button.0, button.1);
        wait(&mut h);
        assert!(h.state.win(w.id).unwrap().minimized, "the active window's button was clicked");
        assert!(h.state.menus.is_empty());

        h.finger_down(0, BARE.0, BARE.1);
        assert_eq!(h.state.interaction, Interaction::Idle, "nothing is pressed yet");
        h.finger_to(0, BARE.0 + STILL_PX, BARE.1);
        assert_eq!(h.state.interaction, Interaction::Marquee);
        assert_eq!(h.state.press_at, BARE, "from where it landed");
        wait(&mut h);
        assert_eq!(h.state.interaction, Interaction::Marquee, "a drag stays one");
        h.finger_up(0);
        assert!(h.state.menus.is_empty());
    }

    #[test]
    fn a_finger_presses_at_once_and_opens_nothing_where_the_hold_is_not_ours() {
        let (mut h, mut c) = touchscreen();
        c.bind_window();
        let w = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
        let inside = h.centre(w.id);
        h.finger_down(0, inside.0, inside.1);
        wait(&mut h);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons.len(), 1, "the program hears the left press alone");
        h.finger_up(0);
        h.click(inside.0, inside.1);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons.len(), 4);
        assert_eq!(c.side.finger_presses, [0], "told before the finger's press, not the mouse's");

        let frame = h.state.win(w.id).unwrap().frame_rect();
        let title = (f64::from(frame.x + frame.width / 2), f64::from(frame.y + 10));
        h.finger_down(0, title.0, title.1);
        assert!(matches!(h.state.interaction, Interaction::Move { .. }), "a title bar moves");
        wait(&mut h);
        assert!(matches!(h.state.interaction, Interaction::Move { .. }));
        assert!(h.state.menus.is_empty());
        h.finger_up(0);

        let file = std::path::PathBuf::from("/d/tool.sh");
        h.state.open_dialog(crate::dialog::Dialog::ask_open(
            file.clone(),
            None,
            false,
            &Question::new(&file, Asked::Typed),
        ));
        wait(&mut h);
        let v = h.state.dialogs.views.last().unwrap();
        let b = v.dialog.form().unwrap().open_page().rect("btn0").expect("Open");
        let allow = (f64::from(v.x + b.x + b.width / 2), f64::from(v.y + b.y + b.height / 2));
        h.finger_down(0, allow.0, allow.1);
        assert_eq!(h.state.interaction, Interaction::DialogPress);
        wait(&mut h);
        assert_eq!(h.state.dialogs.views.len(), 1, "a held permission question is not answered");
        assert!(h.state.menus.is_empty());
        h.finger_to(0, BARE.0, BARE.1);
        h.finger_up(0);

        crate::lockview::lock(&mut h.state);
        h.finger_down(0, BARE.0, BARE.1);
        assert!(h.state.devices.touch.hold.is_none(), "the lock screen");
    }

    #[test]
    fn a_palm_or_an_unplugged_screen_ends_a_hold_without_a_click() {
        type Act = fn(&mut Harness);
        let ends: [(&str, Act); 2] = [
            ("a palm", |h| h.finger_cancel(0)),
            ("unplugged", |h| h.state.touch_removed(&TestDevice::Touchscreen)),
        ];
        for (what, act) in ends {
            let (mut h, mut c) = touchscreen();
            let w = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
            let at = task_button(&h);
            h.finger_down(0, at.0, at.1);
            act(&mut h);
            wait(&mut h);
            assert!(h.state.menus.is_empty(), "{what}");
            assert!(!h.state.win(w.id).unwrap().minimized, "{what}");
            assert!(!h.state.locate_rings.showing(), "{what}");
        }
    }

    #[test]
    fn a_tap_on_a_task_button_that_became_another_windows_does_nothing() {
        let (mut h, mut c) = touchscreen();
        let first = h.map_titled(&mut c, "test.one", "One", (300, 200));
        let second = h.map_titled(&mut c, "test.two", "Two", (300, 200));
        let at = task_button(&h);
        h.finger_down(0, at.0, at.1);
        c.destroy(first);
        h.roundtrip(&mut c);
        assert_eq!(h.state.bars[0].slots.len(), 1);
        h.finger_up(0);
        assert!(!h.state.win(second.id).unwrap().minimized);
    }

    #[test]
    fn a_program_that_offers_the_hold_hears_its_press_end_and_a_right_click() {
        type Act = fn(&mut Harness, &mut TestClient, Toplevel, (f64, f64));
        const STILL: Act = |_, _, _, _| {};
        // The offer names the press this many serials before the finger's.
        let rows: [(&str, u32, Act, bool); 7] = [
            ("held", 0, STILL, true),
            ("another press", 1, STILL, false),
            ("wanders", 0, |h, _, _, at| h.finger_to(0, at.0 + STILL_PX - 1.0, at.1), true),
            ("moves away", 0, |h, _, _, at| h.finger_to(0, at.0 + STILL_PX, at.1), false),
            ("drags", 0, |_, c, w, _| c.start_text_drag(w.shell), false),
            ("lifts", 0, |h, _, _, _| h.finger_up(0), false),
            ("a prompt", 0, |h, _, w, _| h.state.win_mut(w.id).unwrap().prompt = true, false),
        ];
        for (what, before, act, opens) in rows {
            let (mut h, mut c) = touchscreen();
            let m = c.bind_window();
            let w = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
            let at = h.centre(w.id);
            h.finger_down(0, at.0, at.1);
            h.roundtrip(&mut c);
            let serial = c.side.button_serial - before;
            m.hold_opens_menu(&c.side.shells[w.shell].toplevel, serial);
            h.roundtrip(&mut c);
            let enters = c.side.pointer_enters;
            act(&mut h, &mut c, w, at);
            h.roundtrip(&mut c);
            wait(&mut h);
            h.roundtrip(&mut c);
            let rights = [(BTN_LEFT, true), (BTN_RIGHT, true), (BTN_RIGHT, false)];
            assert_eq!(c.side.buttons == rights, opens, "{what}: {:?}", c.side.buttons);
            assert!(opens || c.side.buttons.iter().all(|b| b.0 != BTN_RIGHT), "{what}");
            if opens {
                assert_eq!(c.side.pointer_enters, enters + 1, "{what}: left, and entered anew");
                h.finger_up(0);
                h.roundtrip(&mut c);
                assert_eq!(c.side.buttons.len(), 3, "{what}: the lift is no button");
            }
        }
    }

    #[test]
    fn a_finger_beside_one_that_waits_reaches_no_program() {
        let (mut h, mut c) = touchscreen();
        c.bind_touch();
        let w = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
        let (x, y) = h.centre(w.id);
        h.finger_down(0, BARE.0, BARE.1);
        h.finger_down(1, x, y);
        h.roundtrip(&mut c);
        assert_eq!(c.side.touch_down_serial, 0);
        h.finger_up(1);
        h.finger_up(0);
        h.finger_down(0, x, y);
        h.roundtrip(&mut c);
        assert_ne!(c.side.touch_down_serial, 0);
    }
}
