use smithay::{
    backend::input::{ButtonState, InputTime},
    input::pointer::ButtonEvent,
    reexports::wayland_server::Resource,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use reprisekit::classic::frame::FrameHit;
use reprisekit::fluid::Source;
use reprisekit::pointer::{Click, DoubleClick};

use crate::{
    clipboard::PasteTarget,
    compositor::{Host, State},
    keys,
    menuview::MenuRoot,
    popups::{Popup, PressAt},
    taskbar::TaskbarHit,
    window::WindowId,
};

use super::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Hit, Interaction};

#[cfg(test)]
pub(super) fn press_closes_start_panel(hit: &Hit) -> bool {
    let p = Popup::StartPanel;
    !p.hit_is(hit) && !p.keeps_on(hit, PressAt::default())
}

impl State {
    /// A button went down or up: a press focuses what it lands on and may
    /// start a move, size or caption button press; the last release ends it.
    /// In lock mode the computer's own goes to the console's lock (`console::pointer`). A press
    /// that woke the screen reaches nothing, nor does its release (`wake`); one on Reprise's own
    /// drawing reaches no client.
    pub(crate) fn handle_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        let pressed = state == ButtonState::Pressed;
        if crate::wake::swallows(self, crate::wake::Press::Button(button), pressed) {
            return;
        }
        (self.key_input.ctrl_tap).button(button, pressed);
        if crate::console::physical(self) {
            crate::console::pointer::button(self, button, pressed);
            return;
        }
        self.redraw_changed(|s| s.apply_button(button, state, time));
        self.follow_field_keyboard();
        if !pressed && button == BTN_LEFT {
            self.settle_pick();
        }
    }

    fn apply_button(&mut self, button: u32, state: ButtonState, time: InputTime) {
        self.settle_pointer();
        // Every press ends the last; one a client hears records itself below.
        if state == ButtonState::Pressed {
            self.last_press.end();
            let under = (self.seat.get_pointer())
                .and_then(|p| p.current_focus())
                .and_then(|f| f.surface().and_then(|s| s.client()));
            self.pressed_into(under.as_ref());
        }
        if self.capture_button(button, state) || self.mouse_bind_button(button, state) {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        let pos = self.pointer_location();
        if state == ButtonState::Pressed && self.interaction.is_keyboard() {
            self.end_interaction();
            // As in `cancel_interaction`.
            crate::access::sync(self);
            self.repoint(pos, time);
            self.commit_buttons.push(button);
            return;
        }
        if state == ButtonState::Released && self.commit_buttons.contains(&button) {
            self.commit_buttons.retain(|&b| b != button);
            return;
        }
        // Under the desktop's lock a press goes to the lock screen (`press`), never to what is
        // open under it.
        let locked = self.desktop_locked();
        if !locked && self.consent_refuses_pick(button != BTN_LEFT) {
            if state == ButtonState::Pressed {
                crate::promptnotice::show(self, crate::promptnotice::At::Pick);
            }
            return;
        }
        if !locked && self.panels.region.is_some() {
            self.region_button(button, state == ButtonState::Pressed);
            self.redraw_all();
            return;
        }
        if !locked && self.panels.colorpick.is_some() {
            self.color_pick_button(button, state == ButtonState::Pressed);
            return;
        }
        if !locked && state == ButtonState::Pressed && self.switcher.is_open() {
            // The Alt+Tab panel owns the pointer: the press is its alone.
            self.buttons_down += 1;
            self.press_at = (pos.x, pos.y);
            self.press_on = None;
            self.keys_saw_button();
            self.switcher_press(button);
            return;
        }
        // A press on a window closes snap assist and goes on to that window, so a drag on its
        // title bar, ours or one the program draws, moves it.
        if !locked
            && state == ButtonState::Pressed
            && self.snap_assist_open()
            && matches!(
                self.scene_hit(pos),
                Hit::Frame { .. }
                    | Hit::Surface {
                        window: Some(_),
                        ..
                    }
            )
        {
            self.close_overview();
        }
        if !locked && state == ButtonState::Pressed && self.overview.view.is_some() {
            self.buttons_down += 1;
            self.press_at = (pos.x, pos.y);
            self.press_on = None;
            self.keys_saw_button();
            self.overview_press(button);
            return;
        }
        if self.consent_refuses_button(button, state == ButtonState::Pressed, pos) {
            return;
        }
        let mut shell_press = false;
        if state == ButtonState::Pressed {
            shell_press = !matches!(self.scene_hit(pos), Hit::Surface { .. });
            if !locked && self.buttons_down == 0 && !self.over_x11(pos) {
                crate::xwayland::menus::dismiss(self);
            }
            // A press takes the keyboard from the taskbar.
            self.end_bar_keys();
            self.buttons_down += 1;
            self.press_at = (pos.x, pos.y);
            self.press_on = self.window_origin_at(pos);
            self.press(button, pos, time);
        } else {
            self.buttons_down = self.buttons_down.saturating_sub(1);
            if self.buttons_down == 0 {
                self.start_panel_release();
            }
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        // A press on Reprise's own drawing reaches no client, nor does its release: the seat
        // hears it with no focus, which its click grab keeps until the release. The focus can
        // still be a window's when a box opened from the keys under a resting pointer, or when
        // the press closed the box or moved the outputs and so put a window under the pointer.
        if shell_press && !pointer.is_grabbed() {
            let at = self.pointer_location();
            self.pointer_motion(None, at, time);
        }
        // A press the seat never saw (the Alt+Tab panel's), or one already let go
        // (`release_all_buttons`), sends no release to a client either.
        let theirs = state == ButtonState::Released
            && (self.switcher_release(button) | self.overview_release(button));
        let let_go = state == ButtonState::Released && !self.seat_buttons.contains(&button);
        if !theirs && !let_go {
            if state == ButtonState::Pressed {
                self.seat_buttons.push(button);
            } else {
                self.seat_buttons.retain(|&b| b != button);
                self.drag_refocus_before_drop(time);
            }
            pointer.button(
                self,
                &ButtonEvent {
                    button,
                    state,
                    serial,
                    time,
                },
            );
            pointer.frame(self);
            if state == ButtonState::Pressed {
                let heard = (pointer.current_focus())
                    .and_then(|f| f.surface().and_then(|s| s.client()))
                    .map(|c| c.id());
                self.last_press.heard(heard, serial);
            }
        }
        if state == ButtonState::Pressed {
            self.keys_saw_button();
        }
        // A keyboard move or size outlives the release of the click that picked it from the
        // window menu; the next press or Enter commits it.
        if state == ButtonState::Released
            && self.buttons_down == 0
            && self.interaction != Interaction::Idle
            && !self.interaction.is_keyboard()
        {
            self.end_interaction();
            self.repoint(pos, time);
        }
    }

    /// Let go of every held button when the seat loses the device (a session
    /// pause, the lock), an overlay takes the pointer or a reader clicks: the gesture they hold is
    /// cancelled, not finished, and the client under the pointer hears each release, once.
    pub(crate) fn release_all_buttons(&mut self, time: InputTime) {
        if self.interaction != Interaction::Idle {
            self.cancel_interaction();
        }
        self.overview_cancel_press();
        for button in self.seat_buttons.clone() {
            self.handle_button(button, ButtonState::Released, time);
        }
        self.buttons_down = 0;
        self.seat_buttons.clear();
        self.key_input.ctrl_tap.buttons_released();
        self.mousekeys_buttons_released();
    }

    /// Whether `pos` is on an X11 program's surface, where Xwayland gets the press itself.
    fn over_x11(&self, pos: Point<f64, Logical>) -> bool {
        matches!(
            self.scene_hit(pos),
            Hit::Surface { window: Some(w), .. } if self.win(w).is_some_and(|w| w.x11().is_some())
        )
    }

    pub(crate) fn press(&mut self, button: u32, pos: Point<f64, Logical>, time: InputTime) {
        if self.host == Host::Greeter
            && !matches!(self.scene_hit(pos), Hit::Dialog { .. } | Hit::Menu { .. })
        {
            crate::greeterview::button(self, button, pos);
            return;
        }
        if self.desktop_locked() {
            crate::lockview::desk_button(self, button, pos);
            return;
        }
        if self.drag_running() {
            return;
        }
        // A second button ends the gesture another button holds before it
        // acts, so a surface it opens or a gesture it starts never runs
        // beside a held move, size, drag or press.
        if self.interaction.ends_on_press() {
            self.cancel_interaction();
        }
        let mods = self.held_mods();
        let hit = self.scene_hit(pos);
        if log::log_enabled!(log::Level::Debug)
            && !matches!(hit, Hit::Taskbar { .. })
            && let Some(bar) =
                (self.bars.iter()).find(|b| self.scene.node_at(b.tree, pos).is_some())
        {
            log::debug!(
                "a press on taskbar {} at {:.0},{:.0} went to {}",
                bar.output.name(),
                pos.x,
                pos.y,
                crate::inputdump::describe_hit(self, &hit)
            );
        }
        let at = (pos.x as i32, pos.y as i32);
        // `closed` lets a click on what opened a menu shut it without
        // reopening it.
        let closed = self.menu_root();
        crate::tooltip::press(self);
        let flyout_was_on = crate::trayflyout::open_on(self);
        let calendar_was_open = crate::calendarview::is_open(self);
        let press_at = PressAt {
            edit_menu: matches!(hit, Hit::Menu { .. }) && self.edit_menu_open(),
            displays_cell: match hit {
                Hit::Taskbar {
                    bar,
                    hit: TaskbarHit::Tray(i),
                } => crate::tray::is_displays_cell(self, bar, i),
                _ => false,
            },
        };
        // A press off the balloon takes the keyboard from its reply field,
        // which stays open; a field's edit menu over it keeps the keyboard there.
        if !matches!(hit, Hit::Notification) && !press_at.edit_menu {
            crate::notifyview::blur(self);
        }
        // A task button brings its window up on the press or the release, after the press takes
        // its preview panel down: the panel's pictures go once the taskbar is done with it.
        if let Hit::Taskbar {
            bar,
            hit: TaskbarHit::Task(i),
        } = hit
        {
            crate::taskpreview::hold(self);
            crate::taskpreview::pressed(self, bar, i);
        }
        // A press off a popup closes it and goes on to what it landed on.
        for p in Popup::ALL {
            if !p.hit_is(&hit) && !p.keeps_on(&hit, press_at) {
                p.close(self);
            }
        }
        match hit {
            // A window under a modal dialog takes no press on its frame
            // either: the press brings the dialog up.
            Hit::Frame { window, .. } if self.modal_target(window) != window => {
                self.focus_window(window);
            }
            Hit::Surface {
                window, surface, ..
            } => {
                let Some(window) = window else {
                    crate::layer::press(self, &surface);
                    return;
                };
                // Asked before the press moves the focus: a window without the keyboard did not
                // hear Super go down.
                let inhibited = self.focused == Some(window) && self.key_input.inhibit.active();
                if self.focuses_on_press(window) {
                    self.focus_window(window);
                }
                if mods == keys::MOD_LOGO && button == BTN_LEFT && !inhibited {
                    self.begin_move(window, false);
                }
            }
            Hit::Frame { window, hit } => {
                let click = (self.config.theme.metrics).click(at.0, at.1, time.millis());
                let double = caption_double(&mut self.caption_clicks, window, hit, button, click);
                if hit == FrameHit::Title
                    && let Some((tab, member)) = self.tab_at(window, pos.x, pos.y)
                {
                    self.tab_press(window, tab, member, button, at, double);
                    return;
                }
                self.focus_window(window);
                if button == BTN_RIGHT && matches!(hit, FrameHit::Title | FrameHit::Icon) {
                    self.open_window_menu(window, at, false);
                    return;
                }
                if button != BTN_LEFT {
                    return;
                }
                match hit {
                    FrameHit::Icon => {
                        // A second click on the icon closed the menu above.
                        if double {
                            self.close(window);
                        } else if closed == Some(MenuRoot::Window(window)) {
                            self.caption_clicks.reset();
                        } else {
                            self.open_window_menu_below(window, false);
                        }
                    }
                    FrameHit::Title => {
                        if double {
                            self.title_double_click(window);
                        } else {
                            self.begin_move(window, true);
                        }
                    }
                    FrameHit::Button(b) => {
                        if let Some(w) = self.win_mut(window) {
                            w.pressed = Some(b);
                        }
                        self.redraw_frame(window);
                        self.interaction = Interaction::PressButton { window, button: b };
                    }
                    FrameHit::Resize(edges) => self.begin_resize(window, edges),
                    FrameHit::Help | FrameHit::Client | FrameHit::Outside => {}
                }
            }
            Hit::Taskbar {
                bar,
                hit: TaskbarHit::Tray(i),
            } => {
                // A client popup mapping soon after holds an auto-hidden bar.
                if let Some(o) = self.bar(bar).map(|b| b.output.clone()) {
                    crate::autohideview::tray_pressed(self, &o);
                }
                crate::tray::press(self, bar, i, button);
            }
            Hit::Taskbar {
                bar,
                hit: TaskbarHit::Chevron,
            } => {
                // The tray arrow slides the hidden icons out in place, on
                // the release; the ^ cell opens them in the flyout on the
                // press.
                if !crate::trayreveal::slides(self, bar) {
                    crate::trayflyout::chevron_press(self, bar, button, flyout_was_on);
                } else if button == BTN_LEFT {
                    crate::trayreveal::press(self, bar);
                }
            }
            Hit::Taskbar {
                bar,
                hit: TaskbarHit::Clock,
            } if button == BTN_LEFT => {
                crate::calendarview::clock_press(self, bar, at, time.millis(), calendar_was_open)
            }
            // An icon takes the press as on the bar; the panel keeps it.
            Hit::TrayFlyout { cell } => {
                if let Some(o) = &flyout_was_on {
                    crate::autohideview::tray_pressed(self, o);
                }
                crate::trayflyout::press(self, cell, button);
            }
            Hit::Calendar { hit } => crate::calendarview::clicked(self, hit),
            Hit::Displays { .. } => {
                if button == BTN_LEFT {
                    crate::displaysview::press(self, pos.x, pos.y);
                }
            }
            // A left click on a cell activates its window; any other
            // press on the panel just closes it.
            Hit::TaskPreview { cell } if button == BTN_LEFT => {
                crate::taskpreview::clicked(self, cell)
            }
            Hit::TaskPreview { .. } => crate::taskpreview::hide(self),
            Hit::MiniView { id, part } if button == BTN_LEFT => {
                crate::miniview::press(self, id, part, (pos.x, pos.y), time.millis());
            }
            Hit::MiniView { .. } => {}
            Hit::SnapPicker { zone } => crate::snappickerview::press(self, zone, button),
            Hit::Projector { tile } => crate::projectorview::press(self, tile, button),
            Hit::Security { part } => crate::securityview::press(self, part, button),
            Hit::Notification => {
                if crate::notifyview::press(self, pos.x, pos.y, button) {
                    self.interaction = Interaction::NotifyPress;
                }
            }
            Hit::NotifyCenter => {
                if crate::notifycenter::press(self, pos.x, pos.y, button) {
                    self.interaction = Interaction::NotifyPress;
                }
            }
            // The bar leaves the focus where it is: a task button acts
            // on the focused window.
            Hit::Taskbar { bar, hit } => {
                // A bar not all the way out only comes back for it.
                if !crate::autohideview::line_pressed(self, bar) {
                    let shift = mods & keys::MOD_SHIFT != 0;
                    self.taskbar_press(bar, hit, button, at, shift, closed);
                }
                // A held button lets them go when its press ends or is cancelled.
                if !matches!(self.interaction, Interaction::TaskPress { .. }) {
                    crate::taskpreview::release(self);
                }
            }
            // A menu row acts on the press; a program row or a Start menu
            // row of the file may be dragged and acts on the release.
            Hit::Menu { depth, row } => self.menu_row_press(depth, row, button),
            Hit::Dialog {
                index,
                button: dialog_button,
            } => match button {
                BTN_LEFT => self.dialog_press(index, dialog_button, time.millis()),
                BTN_RIGHT => self.dialog_right_press(index, dialog_button, at),
                BTN_MIDDLE => self.dialog_middle_press(index, dialog_button),
                _ => {}
            },
            // The desktop takes the keyboard from the windows. Any button on
            // an icon may become a drag (middle drops as left does); a right
            // press that stays put opens the icon's menu on the release.
            Hit::Desktop { index } => {
                self.focus_desktop();
                if button == BTN_RIGHT && self.rename_right_press(pos.x, pos.y) {
                    self.open_edit_menu(Some(at));
                    return;
                }
                if button == BTN_MIDDLE && self.rename_middle_press(pos.x, pos.y) {
                    return;
                }
                // During a rename a press in its box moves the caret (and
                // may drag-select); anywhere else commits the name first.
                if self.rename_press(pos.x, pos.y, time.millis()) {
                    self.interaction = Interaction::FieldDrag {
                        editor: crate::caret::Editor::Rename,
                    };
                    return;
                }
                match (button, index) {
                    (BTN_LEFT, _) => {
                        let mods = reprisekit::selection::Mods {
                            ctrl: mods & keys::MOD_CTRL != 0,
                            shift: mods & keys::MOD_SHIFT != 0,
                        };
                        let double = self.desktop_press(index, at, time.millis(), mods);
                        match desktop_left(self.stir_takes(pos), index, double) {
                            DesktopLeft::Icon => {}
                            DesktopLeft::Marquee => {
                                self.interaction = Interaction::Marquee;
                                self.water_click(pos);
                            }
                            DesktopLeft::Stir => {
                                self.interaction = Interaction::Stir;
                                self.stir_down(Source::Pointer, pos);
                            }
                            DesktopLeft::Clear => {
                                self.end_marquee();
                                self.stir_clear(pos);
                            }
                        }
                    }
                    (BTN_RIGHT, None) => self.open_desktop_menu(at),
                    (BTN_RIGHT, Some(i)) => self.desktop_right_press(i),
                    _ => {}
                }
                if let (Some(i), BTN_LEFT | BTN_RIGHT | BTN_MIDDLE) = (index, button) {
                    let sources = self.drag_sources(i);
                    self.drag_arm(sources, button);
                }
            }
            // A left press holds a widget for a drag; a right press opens its menu.
            Hit::DeskWidget { kind } => {
                self.focus_desktop();
                match button {
                    BTN_LEFT => self.widget_press(kind, (pos.x, pos.y)),
                    BTN_RIGHT => self.open_widget_menu(kind, at),
                    _ => {}
                }
            }
            // The panel is not a target: the click takes it away and
            // stops there rather than falling through to what it covers.
            Hit::Osd => self.hide_osd(),
            // Likewise: a row starts it, the rest keeps it open.
            Hit::Launcher {
                hit: reprisekit::controls::launcher::Hit::Field,
            }
            | Hit::ClipView {
                hit: reprisekit::controls::cliphistory::Hit::Field,
            }
            | Hit::EmojiView {
                hit: reprisekit::controls::emojipicker::Hit::Field,
            } if button == BTN_RIGHT => {
                self.restart_caret();
                self.open_edit_menu(Some(at));
            }
            // These fields place no caret under the pointer: the text pastes at the caret.
            Hit::Launcher {
                hit: reprisekit::controls::launcher::Hit::Field,
            } if button == BTN_MIDDLE => {
                let target = self
                    .launcher
                    .as_ref()
                    .map(|v| PasteTarget::Launcher(v.tree));
                self.middle_paste(target);
            }
            Hit::ClipView {
                hit: reprisekit::controls::cliphistory::Hit::Field,
            } if button == BTN_MIDDLE => {
                let target = (self.panels.clipview.as_ref()).map(|v| PasteTarget::ClipView(v.tree));
                self.middle_paste(target);
            }
            Hit::EmojiView {
                hit: reprisekit::controls::emojipicker::Hit::Field,
            } if button == BTN_MIDDLE => {
                let target =
                    (self.panels.emojiview.as_ref()).map(|v| PasteTarget::EmojiView(v.tree));
                self.middle_paste(target);
            }
            Hit::Launcher { hit } => match button {
                BTN_LEFT => self.launcher_clicked(hit),
                BTN_RIGHT => self.launcher_right_clicked(hit),
                _ => {}
            },
            Hit::StartPanel { spot } => self.start_panel_press(spot, button),
            Hit::ClipView { hit } => {
                if button == BTN_LEFT {
                    self.clipview_clicked(hit);
                }
            }
            Hit::EmojiView { hit } => {
                if button == BTN_LEFT {
                    self.emoji_clicked(hit);
                }
            }
            // The panel's presses go to `switcher_press`.
            Hit::Switcher { .. } | Hit::Overview { .. } | Hit::Nothing => {}
        }
    }

    /// A middle press on the search field of the panel `target` names: the primary selection's
    /// text goes in at its caret.
    fn middle_paste(&mut self, target: Option<PasteTarget>) {
        self.restart_caret();
        if let Some(target) = target {
            self.clip_paste_primary(target);
        }
    }
}

/// What a left press on the desktop starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DesktopLeft {
    Icon,
    Marquee,
    Stir,
    Clear,
}

/// A left press on icon `index` (None: empty desktop), `double` when it pairs with the last one
/// there. Where the fluid takes a stir, empty desktop stirs and a double click clears the fluid.
pub(super) fn desktop_left(stirs: bool, index: Option<usize>, double: bool) -> DesktopLeft {
    match (index, stirs, double) {
        (Some(_), _, _) => DesktopLeft::Icon,
        (None, false, _) => DesktopLeft::Marquee,
        (None, true, false) => DesktopLeft::Stir,
        (None, true, true) => DesktopLeft::Clear,
    }
}

impl State {
    /// A double click on `w`'s title bar does what `[windows] title_double_click` says.
    pub(crate) fn title_double_click(&mut self, w: WindowId) {
        use crate::config::TitleDoubleClick;
        let Some(win) = self.win(w) else {
            return;
        };
        let (maximized, shaded) = (win.maximized, win.shaded);
        match self.config.title_double_click {
            TitleDoubleClick::Maximize => self.set_maximized(w, !maximized),
            TitleDoubleClick::Shade => self.set_shaded(w, !shaded),
            TitleDoubleClick::Minimize => self.set_minimized(w, true),
            TitleDoubleClick::None => {}
        }
    }
}

/// Whether a press on frame part `hit` completes a double click on the caption or icon. Only left
/// presses there pair; another button forgets the last.
pub(super) fn caption_double(
    clicks: &mut DoubleClick<(WindowId, FrameHit)>,
    window: WindowId,
    hit: FrameHit,
    button: u32,
    click: Click,
) -> bool {
    if button != BTN_LEFT {
        clicks.reset();
        return false;
    }
    matches!(hit, FrameHit::Title | FrameHit::Icon) && clicks.press((window, hit), click)
}

/// An interaction on `window` was cancelled: a caption or icon click on it no longer pairs, one on
/// another window still does.
pub(crate) fn caption_cancelled(clicks: &mut DoubleClick<(WindowId, FrameHit)>, window: WindowId) {
    clicks.forget_if(|(w, _)| *w == window);
}
