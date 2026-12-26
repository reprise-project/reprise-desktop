//! Who gets a key: one ordered table of the compositor's modes. `route` is a pure function of a
//! decoded `KeyPress` and a snapshot of the `Modes`; the order of its steps is the rule.
//!
//! A bind on a modifier key itself ("Shift+Alt_L") is a modifier-only chord: `ChordState` watches
//! every key beside the route and fires on a release, so the keys still reach whoever the route
//! gives them to.

use crate::config::{Action, Keybind};
use crate::desktop::IconMove;
use crate::keys::*;
use crate::popups::Popup;
use reprisekit::selection::Mods;

/// `lower` is `syms` lowercased, which binds and the switcher match on; `mods` has Caps and Num
/// Lock masked out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyPress {
    pub syms: Vec<u32>,
    pub lower: Vec<u32>,
    pub mods: u32,
    pub pressed: bool,
    /// The keysym the key stands for by its place (`keyboard::decode`), when not among `lower`.
    /// Binds match it only when no `lower` keysym is bound.
    pub place: Option<u32>,
    /// The Latin keysym of a key on a non-Latin layout (`Layouts::latin`), for a surface
    /// that takes bare letters as commands.
    pub latin: Option<u32>,
}

impl KeyPress {
    /// `lower`, then `place`.
    fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.lower.iter().chain(&self.place).copied()
    }

    fn has(&self, sym: u32) -> bool {
        self.syms.contains(&sym)
    }

    fn any_super(&self) -> bool {
        self.has(KEY_Super_L) || self.has(KEY_Super_R)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    /// A real seat, not a nested window.
    pub can_switch_vt: bool,
    /// reprise-login's login screen (`Host::Greeter`).
    pub greeter: bool,
    pub locked: bool,
    /// By an InputCapture client.
    pub captured: bool,
    /// A Preview saver is up, or the key being handled ended one (`saverview::holds_keys`).
    pub saver_preview: bool,
    /// From the window menu's Move or Size.
    pub keyboard_interaction: bool,
    /// An edge or width drag of the taskbar (`bardrag`), or a press or drag of a tray icon
    /// (`tray::drag`).
    pub bar_drag: bool,
    /// A selection box is drawn over the desktop's icons.
    pub marquee: bool,
    /// A window's frame is dragged with the button held.
    pub pointer_move: bool,
    /// The Alt+Tab panel or the 3D switcher.
    pub switcher_open: bool,
    /// A Super key went down alone and nothing since.
    pub super_tap_armed: bool,
    pub menus_open: bool,
    /// The one menu under the lock.
    pub lock_menu: bool,
    /// See `State::dialog_has_keyboard`.
    pub dialog_has_keyboard: bool,
    /// A Welcome panel, which keeps even the switcher's bind.
    pub dialog_modal: bool,
    /// `State::dialog_takes_picks`.
    pub dialog_takes_picks: bool,
    pub launcher_open: bool,
    /// `snap_assist_open`: the overview is snap assist, which lets the snap binds and every Super
    /// bind through (`keyboard` closes it ahead of any but a snap or switcher bind).
    pub overview_open: bool,
    pub snap_assist_open: bool,
    /// `snap_picker_keys`: the bind opened it, so it gets every press.
    pub snap_picker_open: bool,
    pub snap_picker_keys: bool,
    /// The display switcher.
    pub projector_open: bool,
    /// `securityview`.
    pub security_open: bool,
    /// The Glass Start menu.
    pub start_panel_open: bool,
    pub clipview_open: bool,
    pub emojiview_open: bool,
    /// The notification history.
    pub notify_center_open: bool,
    pub notify_reply_focused: bool,
    /// Shift+PrtSc's region overlay or the colour picker.
    pub region_open: bool,
    /// The clock's month popup.
    pub calendar_open: bool,
    /// The displays cell's panel.
    pub displays_open: bool,
    /// The seat's between programs (`dnd`), or a program row out of the menus that Reprise kept
    /// (`State::own_menu_drag`).
    pub dragging: bool,
    pub dragging_from_menu: bool,
    pub tray_flyout_open: bool,
    /// `trayflyout::has_keys`.
    pub tray_flyout_keys: bool,
    /// Super+T (`barkeys::BarKeys`).
    pub taskbar_keys: bool,
    pub renaming: bool,
    /// A Start menu row's rename box.
    pub start_renaming: bool,
    pub shortcuts_inhibited: bool,
    /// No window and no layer surface has it.
    pub desktop_has_keyboard: bool,
    pub has_icons: bool,
    /// A letter was typed on the icons just now ([`reprisekit::selection::TypeAhead::under_way`]).
    pub icon_typing: bool,
    pub selected_icon: Option<usize>,
}

impl Modes {
    pub fn popup_up(&mut self, p: Popup) {
        let flag = match p {
            Popup::TrayFlyout => &mut self.tray_flyout_open,
            // It takes no keys.
            Popup::TaskPreview => return,
            Popup::SnapPicker => &mut self.snap_picker_open,
            Popup::Projector => &mut self.projector_open,
            Popup::NotifyCenter => &mut self.notify_center_open,
            Popup::Calendar => &mut self.calendar_open,
            Popup::Displays => &mut self.displays_open,
            Popup::Menu => &mut self.menus_open,
            Popup::Launcher => &mut self.launcher_open,
            Popup::StartPanel => &mut self.start_panel_open,
            Popup::ClipView => &mut self.clipview_open,
            Popup::EmojiView => &mut self.emojiview_open,
            Popup::Switcher => &mut self.switcher_open,
            Popup::Overview => &mut self.overview_open,
            Popup::Security => &mut self.security_open,
        };
        *flag = true;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyRoute {
    /// `XF86PowerOff`: `[power] power_button`.
    PowerKey,
    /// `XF86Sleep`: `[power] sleep_button`.
    SleepKey,
    /// With no modifier and no config bind of its own.
    Media(Action),
    /// `XF86Switch_VT_n`.
    VtSwitch(u32),
    Lock,
    /// The login screen (`greeterview`).
    Greeter,
    /// Super+Shift+Escape under a capture ends it.
    CaptureEscape,
    /// Raw to the InputCapture receiver.
    Captured,
    /// Super+Shift+Escape under a shortcuts inhibitor suspends it.
    InhibitEscape,
    /// Here and below a `u32` is the press's first keysym.
    Interaction(u32),
    /// Escape drops a drag of the taskbar or a tray icon.
    BarDragCancel,
    /// Escape drops the selection box and brings the old selection back.
    MarqueeCancel,
    /// Escape puts a window dragged by the pointer back.
    MoveCancel,
    SwitcherCancel,
    /// Escape cancels a drag between programs.
    DragCancel,
    SwitcherStep {
        backwards: bool,
    },
    /// Neither a client nor a bind sees it.
    Swallow,
    /// The first keysym that is not Super.
    Menu(u32),
    Dialog,
    Launcher,
    Overview,
    SnapPicker(u32),
    /// The display switcher.
    Projector(u32),
    /// The security page takes the press (its Latin letter, else its first keysym lowercased).
    Security(u32),
    /// The Glass Start menu.
    StartPanel,
    ClipView,
    EmojiView,
    /// The notification history.
    NotifyCenter(u32),
    /// A balloon's reply field.
    NotifyReply,
    /// The region overlay takes the press (its Latin letter, else its first keysym).
    Region(u32),
    /// The clock's month popup.
    Calendar(u32),
    /// The displays cell's panel.
    Displays,
    /// Escape with the flyout open by pointer.
    TrayFlyoutClose,
    TrayFlyout(u32),
    Taskbar(u32),
    Rename,
    /// A Start menu row's rename box.
    StartRename,
    /// Shift extends the selection from its anchor, Ctrl moves the focus alone.
    IconMove(IconMove, Mods),
    /// Ctrl+Space.
    IconToggle,
    /// Type-ahead.
    IconType(char),
    IconOpen(usize),
    /// Alt+Enter.
    IconProperties(usize),
    IconTrash(usize),
    /// Shift+Delete: for good, once asked.
    IconErase(usize),
    IconRename(usize),
    /// The desktop's menu with no icon selected.
    IconMenu(Option<usize>),
    /// Ctrl+A.
    IconSelectAll,
    IconCut(usize),
    IconCopy(usize),
    IconPaste,
    /// The desktop's last New or rename.
    IconUndo,
    /// The icons and the Recycle Bin.
    IconRefresh,
    /// The keybinds the press matched, in keysym order.
    Binds(Vec<Action>),
    /// When no keybind matched.
    Global(Vec<GlobalHit>),
    Client,
}

/// `arm_super`: whether this press arms the Super tap or disarms it. `fire_super`: this release is
/// the tap, which toggles the Start menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Routed {
    pub route: KeyRoute,
    pub arm_super: Option<bool>,
    pub fire_super: bool,
}

/// A `[[global_shortcuts]]` chord whose program holds a shortcuts object
/// (`globalshortcuts::live`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalBind {
    pub mods: u32,
    pub keysym: u32,
    pub app: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalHit {
    pub app: String,
    pub id: String,
}

#[expect(non_upper_case_globals)] // xkb keysym names in patterns
/// Releases mostly pass through so a client never sees a key stuck down; the lock and the switcher
/// take those too. `globals` match after `binds`, in the same place.
pub fn route(modes: &Modes, k: &KeyPress, binds: &[Keybind], globals: &[GlobalBind]) -> Routed {
    let plain = |r| Routed { route: r, arm_super: None, fire_super: false };
    // The login screen runs no machine keys, so the power key goes to it like any other.
    if modes.greeter {
        return plain(match vt_switch(modes, k) {
            Some(n) => KeyRoute::VtSwitch(n),
            None if k.pressed && bound(k, binds).contains(&Action::ScreenReader) => {
                KeyRoute::Binds(vec![Action::ScreenReader])
            }
            None if modes.dialog_has_keyboard && k.pressed => KeyRoute::Dialog,
            None if modes.menus_open && k.pressed => menu_key(k),
            None => KeyRoute::Greeter,
        });
    }
    // The power and sleep buttons are the machine's, not the session's:
    // they work at the lock screen and under a capture, as logind's own
    // handling would have.
    if k.pressed && k.has(KEY_XF86PowerOff) {
        return plain(KeyRoute::PowerKey);
    }
    if k.pressed && k.has(KEY_XF86Sleep) {
        return plain(KeyRoute::SleepKey);
    }
    // The media keys take the same precedence, but a config bind on the bare key replaces the
    // built-in action. At the lock the wifi and airplane-mode keys are the exception: nobody there
    // may take the machine off the network. Some firmware sends the touchpad key with Ctrl+Super
    // held; unless that chord is bound, it routes as the bare key.
    if k.pressed
        && let Some(a) = k.syms.iter().find_map(|&s| media_action_for(s))
        && (k.mods == 0 || (k.mods == MOD_CTRL | MOD_LOGO && matches!(a, Action::Touchpad(_))))
        && !(modes.locked && matches!(a, Action::Wifi | Action::Airplane))
        && !(modes.captured && !modes.locked && follows_capture(&a))
    {
        let bound = |mods| (k.lower.iter()).any(|&l| binds.iter().any(|b| b.on_key(mods, l)));
        if k.mods != 0 && !bound(k.mods) && bound(0) {
            let bare = KeyPress { mods: 0, ..k.clone() };
            return route(modes, &bare, binds, globals);
        }
        if !bound(k.mods) {
            return plain(KeyRoute::Media(a));
        }
    }
    // Always: another VT asks for its own login, and it is the way out of a lock whose password
    // cannot be checked.
    if let Some(n) = vt_switch(modes, k) {
        return plain(KeyRoute::VtSwitch(n));
    }
    if modes.locked {
        // The lock screen publishes a tree: the reader may start and stop there too.
        if k.pressed && bound(k, binds).contains(&Action::ScreenReader) {
            return plain(KeyRoute::Binds(vec![Action::ScreenReader]));
        }
        return plain(match modes.lock_menu && k.pressed {
            true => lock_menu_key(k),
            false => KeyRoute::Lock,
        });
    }
    if modes.captured {
        // The receiver may hang or the portal never release: this chord is the way back. Super was
        // forwarded as pressed, so its release must not fire the Start menu here.
        if k.pressed && k.mods == MOD_LOGO | MOD_SHIFT && k.has(KEY_Escape) {
            return Routed {
                route: KeyRoute::CaptureEscape,
                arm_super: Some(false),
                fire_super: false,
            };
        }
        return plain(KeyRoute::Captured);
    }
    // A program's shortcut on what the key types beats a bind on its place.
    let typed = |b: &Keybind| !b.is_chord() && k.lower.iter().any(|&l| b.on_key(k.mods, l));
    let global = |g: &GlobalBind| g.mods == k.mods && k.lower.contains(&g.keysym);
    if k.place.is_some() && globals.iter().any(global) && !binds.iter().any(typed) {
        let typed = KeyPress { place: None, ..k.clone() };
        return route(modes, &typed, binds, globals);
    }
    // No one's, the press that ends the saver too; a release goes where its press went.
    if modes.saver_preview && k.pressed {
        return Routed { route: KeyRoute::Swallow, arm_super: Some(false), fire_super: false };
    }
    if modes.region_open && k.pressed {
        return plain(match k.latin.or(k.syms.first().copied()) {
            Some(s) => KeyRoute::Region(s),
            None => KeyRoute::Swallow,
        });
    }
    // No client hears a key during a drag, but Reprise's own keys work and the drag runs on. The
    // menus take only their arrows when the drag came out of them. Every other press is swallowed;
    // the releases go through below.
    if modes.dragging && k.pressed {
        let route = if modes.switcher_open {
            switcher_key(k, binds)
        } else if k.has(KEY_Escape) {
            KeyRoute::DragCancel
        } else if modes.menus_open {
            match menu_press(modes, k, binds) {
                KeyRoute::Menu(s) if modes.dragging_from_menu && !is_menu_arrow(s) => {
                    KeyRoute::Swallow
                }
                r => r,
            }
        } else {
            let actions: Vec<Action> =
                bound(k, binds).into_iter().filter(runs_during_drag).collect();
            if actions.is_empty() { KeyRoute::Swallow } else { KeyRoute::Binds(actions) }
        };
        return Routed {
            route,
            arm_super: Some(k.any_super() && k.mods & !MOD_LOGO == 0),
            fire_super: false,
        };
    }
    if modes.keyboard_interaction && k.pressed {
        return plain(match k.syms.first() {
            Some(&s) => KeyRoute::Interaction(s),
            None => KeyRoute::Swallow,
        });
    }
    // An open menu takes the Escape first.
    if modes.bar_drag && !modes.menus_open && k.pressed && k.has(KEY_Escape) {
        return plain(KeyRoute::BarDragCancel);
    }
    if modes.marquee && !modes.menus_open && k.pressed && k.has(KEY_Escape) {
        return plain(KeyRoute::MarqueeCancel);
    }
    if modes.pointer_move && !modes.menus_open && k.pressed && k.has(KEY_Escape) {
        return plain(KeyRoute::MoveCancel);
    }
    if modes.switcher_open {
        // The previously focused client must not see anything else.
        return plain(if k.pressed { switcher_key(k, binds) } else { KeyRoute::Swallow });
    }
    // A client inhibiting shortcuts keeps the Super key, except during a drag, when it hears no
    // key.
    let any_super = k.any_super();
    let (arm_super, fire_super) = if modes.shortcuts_inhibited && !modes.dragging {
        (k.pressed.then_some(false), false)
    } else if k.pressed {
        (Some(any_super && k.mods & !MOD_LOGO == 0), false)
    } else {
        (None, any_super && modes.super_tap_armed)
    };
    let with = |r| Routed { route: r, arm_super, fire_super };
    let switch = || switch_bind(modes, k, binds);
    // No menu or popup uses the PrtSc key; a capture leaves them open for the picture (`keyboard`).
    if k.pressed && owns_presses(modes) && (k.has(KEY_Print) || k.has(KEY_Sys_Req)) {
        let actions = bound(k, binds);
        if !actions.is_empty() {
            return with(KeyRoute::Binds(actions));
        }
    }
    // The security page and its power menu take every press but the screen
    // reader's bind: no other bind, nor the Super tap, reaches past the cover.
    if modes.security_open && k.pressed {
        let route = if bound(k, binds).contains(&Action::ScreenReader) {
            KeyRoute::Binds(vec![Action::ScreenReader])
        } else if modes.menus_open {
            menu_keys(modes, k)
        } else {
            KeyRoute::Security(k.latin.or(k.lower.first().copied()).unwrap_or(0))
        };
        return Routed { route, arm_super: Some(false), fire_super: false };
    }
    if modes.menus_open && modes.start_renaming && k.pressed {
        return with(popup_press(modes, k, binds).unwrap_or(KeyRoute::StartRename));
    }
    if modes.menus_open && k.pressed {
        return with(menu_press(modes, k, binds));
    }
    // Each popup owns every press while open but its own bind, which toggles it shut, and those
    // `popup_press` lets past.
    let own = |action: Action| {
        k.keys().any(|key| binds.iter().any(|b| b.on_key(k.mods, key) && b.action == action))
    };
    // What runs past a surface that keeps only the presses it has a use for: the binds'
    // `actions`, else the global shortcuts on `k`.
    let claimed = |actions: Vec<Action>| {
        if !actions.is_empty() {
            return Some(KeyRoute::Binds(actions));
        }
        let hits = bound_global(k, globals);
        (!hits.is_empty()).then_some(KeyRoute::Global(hits))
    };
    let first =
        |route: fn(u32) -> KeyRoute| (k.syms.first()).map_or(KeyRoute::Swallow, |&sym| route(sym));
    if modes.overview_open && k.pressed {
        let snaps = bound(k, binds);
        return with(if own(Action::Overview) {
            KeyRoute::Binds(vec![Action::Overview])
        } else if own(Action::Security) {
            KeyRoute::Binds(vec![Action::Security])
        } else if let Some(r) = switch() {
            r
        } else if modes.snap_assist_open
            && !snaps.is_empty()
            && (k.mods & MOD_LOGO != 0 || snaps.iter().all(|a| matches!(a, Action::Snap(_))))
        {
            KeyRoute::Binds(snaps)
        } else if !modes.snap_assist_open
            && !snaps.is_empty()
            && snaps.iter().all(|a| matches!(a, Action::Desktop(_) | Action::CarryToDesktop(_)))
        {
            // The overview shows the desktop the bind leads to (`State::overview_step`).
            KeyRoute::Binds(snaps)
        } else {
            KeyRoute::Overview
        });
    }
    // One the pointer opened takes only Escape.
    if modes.snap_picker_keys && k.pressed {
        return with(if own(Action::SnapLayouts) {
            KeyRoute::Binds(vec![Action::SnapLayouts])
        } else if own(Action::Security) {
            KeyRoute::Binds(vec![Action::Security])
        } else if let Some(r) = switch() {
            r
        } else {
            KeyRoute::SnapPicker(k.syms.first().copied().unwrap_or(0))
        });
    }
    if modes.snap_picker_open && k.pressed && k.has(KEY_Escape) {
        return with(KeyRoute::SnapPicker(KEY_Escape));
    }
    // Its own bind moves it on.
    if modes.projector_open && k.pressed {
        return with(if own(Action::DisplaySwitcher) {
            KeyRoute::Binds(vec![Action::DisplaySwitcher])
        } else if own(Action::Security) {
            KeyRoute::Binds(vec![Action::Security])
        } else {
            KeyRoute::Projector(k.syms.first().copied().unwrap_or(0))
        });
    }
    if modes.start_panel_open && k.pressed {
        return with(if own(Action::StartMenu) {
            KeyRoute::Binds(vec![Action::StartMenu])
        } else {
            popup_press(modes, k, binds).unwrap_or(KeyRoute::StartPanel)
        });
    }
    // Binds and global shortcuts run past the clock's popup and close it first (`keyboard`).
    if modes.calendar_open && k.pressed {
        return with(claimed(bound(k, binds)).unwrap_or_else(|| first(KeyRoute::Calendar)));
    }
    // The flyout the bar's keys opened; one the pointer opened takes only Escape.
    if modes.tray_flyout_keys && k.pressed {
        return with(claimed(bound(k, binds)).unwrap_or_else(|| first(KeyRoute::TrayFlyout)));
    }
    if modes.tray_flyout_open && k.pressed && k.has(KEY_Escape) {
        return with(KeyRoute::TrayFlyoutClose);
    }
    // Lock and screenshot binds work over it, as over the notification history.
    if modes.displays_open && k.pressed {
        return with(claimed(bound(k, binds)).unwrap_or(KeyRoute::Displays));
    }
    if modes.launcher_open && k.pressed {
        return with(if own(Action::Launcher) {
            KeyRoute::Binds(vec![Action::Launcher])
        } else {
            popup_press(modes, k, binds).unwrap_or(KeyRoute::Launcher)
        });
    }
    if modes.clipview_open && k.pressed {
        return with(if own(Action::ClipboardHistory) {
            KeyRoute::Binds(vec![Action::ClipboardHistory])
        } else {
            popup_press(modes, k, binds).unwrap_or(KeyRoute::ClipView)
        });
    }
    if modes.emojiview_open && k.pressed {
        return with(if own(Action::EmojiPicker) {
            KeyRoute::Binds(vec![Action::EmojiPicker])
        } else {
            popup_press(modes, k, binds).unwrap_or(KeyRoute::EmojiView)
        });
    }
    // As a dialog's field does.
    if modes.notify_reply_focused && k.pressed {
        let pickers: Vec<Action> = bound(k, binds).into_iter().filter(opens_picker).collect();
        return with(match pickers.is_empty() {
            true => switch().unwrap_or(KeyRoute::NotifyReply),
            false => KeyRoute::Binds(pickers),
        });
    }
    // It has no field, so binds and global shortcuts keep working over it.
    if modes.notify_center_open && k.pressed {
        return with(claimed(bound(k, binds)).unwrap_or_else(|| first(KeyRoute::NotifyCenter)));
    }
    // The taskbar with the keyboard takes every press that is not a bind or a
    // global shortcut: the arrows walk it, Enter and the Menu key act on its
    // item, Escape gives the keyboard back.
    if modes.taskbar_keys && k.pressed {
        let actions = desktop_close(bound(k, binds), modes);
        return with(claimed(actions).unwrap_or_else(|| first(KeyRoute::Taskbar)));
    }
    // The dialog's field wants the text, so only binds that move no focus (`passes_dialog`) pass,
    // with the switchers', the security page's (which a shortcuts inhibitor keeps for its client)
    // and the close bind, which closes the dialog.
    if modes.dialog_has_keyboard && k.pressed {
        let actions = bound(k, binds);
        let switches = actions.iter().any(opens_switcher);
        let passing: Vec<Action> = (actions.into_iter())
            .filter(|a| {
                passes_dialog(a)
                    || matches!(a, Action::Close | Action::Security)
                    || modes.dialog_takes_picks && opens_picker(a)
            })
            .collect();
        if !passing.is_empty() {
            return with(KeyRoute::Binds(passing));
        }
        if modes.dialog_modal && switches {
            return with(KeyRoute::Swallow);
        }
        return with(switch().unwrap_or(KeyRoute::Dialog));
    }
    // Binds and global shortcuts act as on the desktop; the rename waits while what they open has
    // the keyboard.
    if modes.renaming && modes.desktop_has_keyboard && k.pressed {
        return with(claimed(desktop_close(bound(k, binds), modes)).unwrap_or(KeyRoute::Rename));
    }
    // The desktop icons when nothing else has the keyboard. A bound key goes to its bind or global
    // shortcut, so Super+Ctrl+arrows switch desktops from an empty one.
    if k.pressed
        && modes.desktop_has_keyboard
        && bound(k, binds).is_empty()
        && bound_global(k, globals).is_empty()
    {
        if modes.has_icons
            && let Some(dir) = k.syms.iter().find_map(|&s| icon_move_for(s))
        {
            let mods = Mods { ctrl: k.mods & MOD_CTRL != 0, shift: k.mods & MOD_SHIFT != 0 };
            return with(KeyRoute::IconMove(dir, mods));
        }
        for key in k.keys() {
            match (key, k.mods) {
                (KEY_Menu, 0) | (KEY_F10, MOD_SHIFT) => {
                    return with(KeyRoute::IconMenu(modes.selected_icon));
                }
                (KEY_a, MOD_CTRL) if modes.has_icons => return with(KeyRoute::IconSelectAll),
                (KEY_space, MOD_CTRL) if modes.has_icons => return with(KeyRoute::IconToggle),
                (KEY_v, MOD_CTRL) => return with(KeyRoute::IconPaste),
                (KEY_z, MOD_CTRL) => return with(KeyRoute::IconUndo),
                (KEY_F5, 0) => return with(KeyRoute::IconRefresh),
                _ => {}
            }
        }
        if let Some(i) = modes.selected_icon {
            for sym in k.keys() {
                match sym {
                    KEY_Return | KEY_KP_Enter if k.mods & MOD_ALT != 0 => {
                        return with(KeyRoute::IconProperties(i));
                    }
                    KEY_Return | KEY_KP_Enter => return with(KeyRoute::IconOpen(i)),
                    KEY_Delete | KEY_KP_Delete if k.mods == MOD_SHIFT => {
                        return with(KeyRoute::IconErase(i));
                    }
                    KEY_Delete | KEY_KP_Delete if k.mods == 0 => {
                        return with(KeyRoute::IconTrash(i));
                    }
                    KEY_F2 => return with(KeyRoute::IconRename(i)),
                    KEY_x if k.mods == MOD_CTRL => return with(KeyRoute::IconCut(i)),
                    KEY_c if k.mods == MOD_CTRL => return with(KeyRoute::IconCopy(i)),
                    _ => {}
                }
            }
        }
        let typed = (k.syms.first()).and_then(|&s| key_char(s));
        if modes.has_icons
            && k.mods & (MOD_CTRL | MOD_ALT | MOD_LOGO) == 0
            && let Some(c) = typed
                .filter(|&c| reprisekit::selection::types_ahead(c) || c == ' ' && modes.icon_typing)
        {
            return with(KeyRoute::IconType(c));
        }
    }
    if modes.shortcuts_inhibited {
        // It ends a capture too, so it is the one way back to the binds whatever took them.
        if k.pressed && k.mods == MOD_LOGO | MOD_SHIFT && k.has(KEY_Escape) {
            return with(KeyRoute::InhibitEscape);
        }
        if k.pressed {
            let passing: Vec<Action> = bound(k, binds).into_iter().filter(passes_dialog).collect();
            if !passing.is_empty() {
                return with(KeyRoute::Binds(passing));
            }
        }
        return with(KeyRoute::Client);
    }
    if k.pressed
        && let Some(r) = claimed(desktop_close(bound(k, binds), modes))
    {
        return with(r);
    }
    with(KeyRoute::Client)
}

/// Whether an open menu or popup takes every press but a few binds of its own.
pub(crate) fn owns_presses(m: &Modes) -> bool {
    m.menus_open
        || m.security_open
        || m.overview_open
        || m.snap_picker_keys
        || m.projector_open
        || m.start_panel_open
        || m.launcher_open
        || m.clipview_open
        || m.emojiview_open
        || m.notify_reply_focused
}

/// Anything it has no use for (the arrows too) is swallowed.
fn switcher_key(k: &KeyPress, binds: &[Keybind]) -> KeyRoute {
    for key in k.keys() {
        if key == KEY_Escape {
            return KeyRoute::SwitcherCancel;
        }
        if let Some(backwards) = switcher_step_for(key, k.mods, binds) {
            return KeyRoute::SwitcherStep { backwards };
        }
    }
    KeyRoute::Swallow
}

/// What a pick of which goes into the field with the keyboard.
fn opens_picker(a: &Action) -> bool {
    matches!(a, Action::EmojiPicker | Action::ClipboardHistory)
}

pub fn opens_switcher(a: &Action) -> bool {
    matches!(a, Action::Cycle | Action::CycleApp | Action::Flip)
}

/// None while a Welcome panel has the keyboard: it keeps even those.
fn switch_bind(modes: &Modes, k: &KeyPress, binds: &[Keybind]) -> Option<KeyRoute> {
    if modes.dialog_has_keyboard && modes.dialog_modal {
        return None;
    }
    let a = bound(k, binds).into_iter().find(opens_switcher)?;
    Some(KeyRoute::Binds(vec![a]))
}

/// `keyboard` closes the popup first. A switcher's bind, or one with Ctrl, Alt or Super, as over a
/// menu (`menu_press`).
fn popup_press(modes: &Modes, k: &KeyPress, binds: &[Keybind]) -> Option<KeyRoute> {
    let welcome = modes.dialog_has_keyboard && modes.dialog_modal;
    if !welcome && k.mods & !MOD_SHIFT != 0 {
        let actions = bound(k, binds);
        if !actions.is_empty() {
            return Some(KeyRoute::Binds(actions));
        }
    }
    switch_bind(modes, k, binds)
}

/// A bind with Ctrl, Alt or Super runs, and `keyboard` closes the menus first unless it
/// `reads_screen`. During a drag only those `runs_during_drag` allows.
fn menu_press(modes: &Modes, k: &KeyPress, binds: &[Keybind]) -> KeyRoute {
    let welcome = modes.dialog_has_keyboard && modes.dialog_modal;
    if !welcome && k.mods & !MOD_SHIFT != 0 {
        let actions: Vec<Action> = bound(k, binds)
            .into_iter()
            .filter(|a| !modes.dragging || runs_during_drag(a))
            .collect();
        if !actions.is_empty() {
            return KeyRoute::Binds(actions);
        }
    }
    menu_keys(modes, k)
}

/// A letter or digit under Super, or under Ctrl outside a drag (where Ctrl picks the drop action),
/// is no access key, and Delete under Ctrl or Alt deletes no row.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
fn menu_keys(modes: &Modes, k: &KeyPress) -> KeyRoute {
    let held = if modes.dragging { MOD_LOGO } else { MOD_LOGO | MOD_CTRL };
    match menu_key(k) {
        KeyRoute::Menu(sym)
            if k.mods & held != 0 && key_char(sym).is_some_and(char::is_alphanumeric) =>
        {
            KeyRoute::Swallow
        }
        KeyRoute::Menu(KEY_Delete | KEY_KP_Delete) if k.mods & (MOD_CTRL | MOD_ALT) != 0 => {
            KeyRoute::Swallow
        }
        r => r,
    }
}

/// The keys the menus take during a drag out of them.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
fn is_menu_arrow(sym: u32) -> bool {
    matches!(
        sym,
        KEY_Up
            | KEY_Down
            | KEY_Left
            | KEY_Right
            | KEY_KP_Up
            | KEY_KP_Down
            | KEY_KP_Left
            | KEY_KP_Right
            | KEY_Home
            | KEY_End
    )
}

/// The first keysym that is not Super; Shift+F10 is the Menu key.
fn menu_key(k: &KeyPress) -> KeyRoute {
    if k.mods == MOD_SHIFT && k.has(KEY_F10) {
        return KeyRoute::Menu(KEY_Menu);
    }
    k.syms
        .iter()
        .copied()
        .find(|&s| s != KEY_Super_L && s != KEY_Super_R)
        .map_or(KeyRoute::Swallow, KeyRoute::Menu)
}

/// Arrows, Enter and Escape only: a letter meant for the password must not pick a row that ends the
/// session.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
fn lock_menu_key(k: &KeyPress) -> KeyRoute {
    match menu_key(k) {
        KeyRoute::Menu(
            s @ (KEY_Up | KEY_Down | KEY_KP_Up | KEY_KP_Down | KEY_Home | KEY_End | KEY_Return
            | KEY_KP_Enter | KEY_Escape),
        ) => KeyRoute::Menu(s),
        _ => KeyRoute::Swallow,
    }
}

/// Where a plain letter would go: an edit field shows the keyboard only while this is its route.
pub fn letter_route(modes: &Modes) -> KeyRoute {
    let a =
        KeyPress { syms: vec![KEY_a], lower: vec![KEY_a], pressed: true, ..KeyPress::default() };
    route(modes, &a, &[], &[]).route
}

/// The held modifiers a press spends during a drag, so they pick no drop action until released (the
/// Alt of Alt+Tab). A menu's keys spend none, so Ctrl held from before Start opened still copies.
pub fn drag_spends(route: &KeyRoute, mods: u32) -> u32 {
    match route {
        KeyRoute::Swallow | KeyRoute::DragCancel | KeyRoute::Menu(_) => 0,
        _ => mods,
    }
}

/// Those that bring another window, the desktop or a field within reach of the drop, and the
/// magnifier.
pub fn runs_during_drag(a: &Action) -> bool {
    matches!(
        a,
        Action::Cycle
            | Action::CycleApp
            | Action::Flip
            | Action::StartMenu
            | Action::Launcher
            | Action::Run
            | Action::ShowDesktop
            | Action::MinimizeAll
            | Action::Minimize
            | Action::Maximize
            | Action::Snap(_)
            | Action::Desktop(_)
            | Action::Zoom(_)
    )
}

/// So a reader that stops answering never holds the keyboard.
pub(crate) fn outranks_reader(route: &KeyRoute) -> bool {
    match route {
        KeyRoute::PowerKey | KeyRoute::SleepKey | KeyRoute::VtSwitch(_) => true,
        KeyRoute::Binds(actions) => actions.iter().any(|a| {
            matches!(
                a,
                Action::ScreenReader
                    | Action::Lock
                    | Action::Security
                    | Action::LogOff
                    | Action::TurnOff
                    | Action::Exit
                    | Action::TaskManager
            )
        }),
        _ => false,
    }
}

/// Those that leave the dialog its focus; a Welcome panel's included.
pub(crate) fn passes_dialog(a: &Action) -> bool {
    matches!(
        a,
        Action::Zoom(_)
            | Action::ColorFilter
            | Action::ScreenReader
            | Action::Lock
            | Action::NextLayout
            | Action::DoNotDisturb
            | Action::NightLight
            | Action::Screenshot
            | Action::ScreenshotWindow
            | Action::ScreenshotRegion
            | Action::ScreenshotContent
            | Action::RecordScreen
            | Action::RecordRegion
            | Action::ColorPicker
            | Action::VolumeUp
            | Action::VolumeDown
            | Action::Mute
            | Action::MicMute
            | Action::BrightnessUp
            | Action::BrightnessDown
            | Action::KbdBrightnessUp
            | Action::KbdBrightnessDown
            | Action::PlayPause
            | Action::Next
            | Action::Prev
            | Action::Stop
            | Action::Wifi
            | Action::Touchpad(_)
            | Action::Airplane
            | Action::RotationLock
    )
}

/// Takes a picture or a colour off the screen: an open menu stays open for it.
pub fn reads_screen(a: &Action) -> bool {
    matches!(
        a,
        Action::Screenshot
            | Action::ScreenshotWindow
            | Action::ScreenshotRegion
            | Action::ScreenshotContent
            | Action::RecordScreen
            | Action::RecordRegion
            | Action::ColorPicker
    )
}

/// Opens or shuts a surface of Reprise's own that takes the pointer: a held pointer gesture ends
/// before it runs (`State::cancel_interaction`).
pub fn opens_surface(a: &Action) -> bool {
    matches!(
        a,
        Action::StartMenu
            | Action::WindowMenu
            | Action::Launcher
            | Action::ClipboardHistory
            | Action::EmojiPicker
            | Action::SnapLayouts
            | Action::Overview
            | Action::Cycle
            | Action::CycleApp
            | Action::Flip
            | Action::ScreenshotRegion
            | Action::RecordRegion
            | Action::ColorPicker
            | Action::FocusTaskbar
            | Action::FocusTray
            | Action::Notifications
            | Action::Run
            | Action::LogOff
            | Action::TurnOff
            | Action::Exit
            | Action::Lock
            | Action::Security
    )
}

impl KeyRoute {
    pub fn opens_surface(&self) -> bool {
        matches!(self, KeyRoute::Binds(a) if a.iter().any(opens_surface))
    }
}

/// With no window to close (the desktop or the taskbar has the keyboard), the close bind opens Turn
/// Off.
pub(crate) fn desktop_close(mut actions: Vec<Action>, modes: &Modes) -> Vec<Action> {
    if modes.desktop_has_keyboard {
        for a in &mut actions {
            if *a == Action::Close {
                *a = Action::TurnOff;
            }
        }
    }
    actions
}

fn bound(k: &KeyPress, binds: &[Keybind]) -> Vec<Action> {
    let on = |mods: u32, sym: u32| binds.iter().find(|b| !b.is_chord() && b.on_key(mods, sym));
    let found: Vec<Action> =
        (k.lower.iter()).filter_map(|&lower| on(k.mods, lower).map(|b| b.action.clone())).collect();
    if !found.is_empty() {
        return found;
    }
    if let Some(b) = k.place.and_then(|p| on(k.mods, p)) {
        return vec![b.action.clone()];
    }
    // Shift added to a bind that `reverses_with_shift` runs it backwards.
    if k.mods & MOD_SHIFT == 0 {
        return Vec::new();
    }
    let unshifted = k.mods & !MOD_SHIFT;
    k.keys()
        .find_map(|sym| on(unshifted, sym).filter(|b| reverses_with_shift(&b.action)))
        .map(|b| b.action.clone())
        .into_iter()
        .collect()
}

pub fn reverses_with_shift(a: &Action) -> bool {
    opens_switcher(a) || *a == Action::FocusTaskbar
}

/// Like `bound`, `place` counts only when no `lower` keysym has one.
fn bound_global(k: &KeyPress, globals: &[GlobalBind]) -> Vec<GlobalHit> {
    let on = |syms: &[u32]| -> Vec<GlobalHit> {
        (globals.iter())
            .filter(|g| g.mods == k.mods && syms.contains(&g.keysym))
            .map(|g| GlobalHit { app: g.app.clone(), id: g.id.clone() })
            .collect()
    };
    let hits = on(&k.lower);
    match k.place {
        Some(p) if hits.is_empty() => on(&[p]),
        _ => hits,
    }
}

/// With its modifier bit. Meta is Alt: xkb gives the left Alt key Meta_L while Shift is held.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
pub fn modifier_key(sym: u32) -> Option<(u32, u32)> {
    Some(match sym {
        KEY_Shift_L | KEY_Shift_R => (sym, MOD_SHIFT),
        KEY_Control_L | KEY_Control_R => (sym, MOD_CTRL),
        KEY_Alt_L | KEY_Alt_R => (sym, MOD_ALT),
        KEY_Meta_L => (KEY_Alt_L, MOD_ALT),
        KEY_Meta_R => (KEY_Alt_R, MOD_ALT),
        KEY_Super_L | KEY_Super_R => (sym, MOD_LOGO),
        _ => return None,
    })
}

/// A press of Alt, or of any key under a held Alt, which brings out the access-key underlines.
pub fn alt_press(syms: &[u32], mods: u32) -> bool {
    mods & MOD_ALT != 0
        || (syms.iter()).any(|&s| modifier_key(s).is_some_and(|(_, m)| m == MOD_ALT))
}

/// The modifier-only chords. A chord bind (`Keybind::is_chord`) fires on the release of any of its
/// keys when the held modifier keys are exactly its own and nothing else went down in between. With
/// the chord still held, pressing the released key again arms it again, so each Shift tap under a
/// held Alt fires once.
#[derive(Debug, Default)]
pub struct ChordState {
    /// (keycode, keysym as `modifier_key` counts it, modifier bit).
    held: Vec<(u32, u32, u32)>,
    /// What the next release fires.
    armed: Option<Action>,
    /// Something else went down since the first held key; cleared once every modifier key is up.
    spoiled: bool,
}

impl ChordState {
    /// Returns the action of the chord a release completes.
    pub fn key(&mut self, keycode: u32, k: &KeyPress, binds: &[Keybind]) -> Option<Action> {
        if !k.pressed {
            let before = self.held.len();
            self.held.retain(|h| h.0 != keycode);
            let fired =
                if self.held.len() < before && !self.spoiled { self.armed.take() } else { None };
            if self.held.is_empty() {
                self.spoiled = false;
                self.armed = None;
            }
            return fired;
        }
        let Some((sym, bit)) = k.syms.iter().find_map(|&s| modifier_key(s)) else {
            self.spoil();
            return None;
        };
        if self.held.is_empty() {
            self.spoiled = false;
        }
        if !self.held.iter().any(|h| h.0 == keycode) {
            self.held.push((keycode, sym, bit));
        }
        let hit = self.matching(binds);
        if self.armed.is_some() && hit.is_none() {
            self.spoiled = true;
        }
        self.armed = if self.spoiled { None } else { hit };
        None
    }

    pub fn spoil(&mut self) {
        if !self.held.is_empty() {
            self.spoiled = true;
        }
        self.armed = None;
    }

    fn matching(&self, binds: &[Keybind]) -> Option<Action> {
        let mask = self.held.iter().fold(0, |m, h| m | h.2);
        binds
            .iter()
            .find(|b| {
                b.key().and_then(modifier_key).is_some_and(|(sym, bit)| {
                    b.mods | bit == mask && self.held.iter().any(|h| h.1 == sym)
                })
            })
            .map(|b| b.action.clone())
    }
}

/// Whether a chord's action may run under `modes`: never under a capture
/// or a shortcuts inhibitor, whose client gets the keys, nor during a drag,
/// whose modifiers pick its action, and at the lock
/// only the layout switch, so the password can be typed in any layout.
/// The security page, a screen saver preview, the region overlay and a
/// keyboard move or size let the screen reader's chord through as well.
/// A dialog with the keyboard passes what it passes a bind.
pub fn chord_allowed(modes: &Modes, a: &Action) -> bool {
    let covered = modes.security_open
        || modes.saver_preview
        || modes.region_open
        || modes.keyboard_interaction;
    !modes.captured
        && !modes.shortcuts_inhibited
        && !modes.dragging
        && (!(modes.locked || modes.greeter) || *a == Action::NextLayout)
        && (!covered || matches!(a, Action::NextLayout | Action::ScreenReader))
        && (!modes.dialog_has_keyboard || passes_dialog(a))
}

/// `XF86Switch_VT_n`, when the seat can switch.
fn vt_switch(modes: &Modes, k: &KeyPress) -> Option<u32> {
    let sym = k.syms.iter().find(|s| (KEY_XF86Switch_VT_1..=KEY_XF86Switch_VT_12).contains(s))?;
    (k.pressed && modes.can_switch_vt).then(|| sym - KEY_XF86Switch_VT_1 + 1)
}

/// Not in xkbcommon 0.9's keysym table.
const KEY_XF86WWAN: u32 = 0x1008_ffb4;
pub(crate) const KEY_XF86RFKILL: u32 = 0x1008_ffb5;
pub(crate) const KEY_XF86ROTATION_LOCK_TOGGLE: u32 = 0x1008_ffb7;

/// Ctrl+Alt+End also opens the security page, as the client's own computer keeps Ctrl+Alt+Delete
/// for itself. A bind of the user's on Ctrl+Alt+End (or KP_End) wins for that key.
pub fn remote_binds(binds: &[Keybind]) -> std::borrow::Cow<'_, [Keybind]> {
    if !binds.iter().any(|b| b.action == Action::Security) {
        return binds.into();
    }
    let security: Vec<Keybind> = [KEY_End, KEY_KP_End]
        .into_iter()
        .filter(|&key| !binds.iter().any(|b| b.on_key(MOD_CTRL | MOD_ALT, key)))
        .map(|key| Keybind {
            mods: MOD_CTRL | MOD_ALT,
            trigger: crate::config::Trigger::Key(key),
            action: Action::Security,
        })
        .collect();
    if security.is_empty() {
        return binds.into();
    }
    binds.iter().cloned().chain(security).collect()
}

/// The machine's own keys, which no app's input may press.
#[expect(non_upper_case_globals)] // xkb keysym names in patterns
pub fn machine_key(syms: &[u32]) -> bool {
    syms.iter().any(|&s| {
        matches!(
            s,
            KEY_XF86PowerOff
                | KEY_XF86Sleep
                | KEY_XF86Suspend
                | KEY_XF86Hibernate
                | KEY_XF86WLAN
                | KEY_XF86Bluetooth
                | KEY_XF86UWB
                | KEY_XF86WWAN
                | KEY_XF86RFKILL
                | KEY_XF86TouchpadToggle
                | KEY_XF86TouchpadOn
                | KEY_XF86TouchpadOff
                | KEY_XF86ROTATION_LOCK_TOGGLE
        ) || (KEY_XF86Switch_VT_1..=KEY_XF86Switch_VT_12).contains(&s)
    })
}

/// Those that act on the computer the pointer is on; the rest are this machine's hardware.
fn follows_capture(a: &Action) -> bool {
    matches!(
        a,
        Action::VolumeUp
            | Action::VolumeDown
            | Action::Mute
            | Action::MicMute
            | Action::BrightnessUp
            | Action::BrightnessDown
            | Action::PlayPause
            | Action::Next
            | Action::Prev
            | Action::Stop
    )
}

#[expect(non_upper_case_globals)] // xkb keysym names in patterns
pub fn media_action_for(sym: u32) -> Option<Action> {
    Some(match sym {
        KEY_XF86AudioRaiseVolume => Action::VolumeUp,
        KEY_XF86AudioLowerVolume => Action::VolumeDown,
        KEY_XF86AudioMute => Action::Mute,
        KEY_XF86AudioMicMute => Action::MicMute,
        KEY_XF86MonBrightnessUp => Action::BrightnessUp,
        KEY_XF86MonBrightnessDown => Action::BrightnessDown,
        KEY_XF86KbdBrightnessUp => Action::KbdBrightnessUp,
        KEY_XF86KbdBrightnessDown => Action::KbdBrightnessDown,
        KEY_XF86AudioPlay | KEY_XF86AudioPause => Action::PlayPause,
        KEY_XF86AudioNext => Action::Next,
        KEY_XF86AudioPrev => Action::Prev,
        KEY_XF86AudioStop => Action::Stop,
        KEY_XF86WLAN => Action::Wifi,
        KEY_XF86TouchpadToggle => Action::Touchpad(None),
        KEY_XF86TouchpadOn => Action::Touchpad(Some(true)),
        KEY_XF86TouchpadOff => Action::Touchpad(Some(false)),
        KEY_XF86RFKILL => Action::Airplane,
        KEY_XF86ROTATION_LOCK_TOGGLE => Action::RotationLock,
        _ => return None,
    })
}

/// Whether Shift among `mods` turns a switcher round: not when a switcher is bound with it.
pub fn shift_reverses(mods: u32, binds: &[Keybind]) -> bool {
    let own = |b: &Keybind| b.mods == mods && opens_switcher(&b.action);
    mods & MOD_SHIFT != 0 && !binds.iter().any(own)
}

/// True goes backwards ([`shift_reverses`]), for Tab or a switcher's bind; None for any other key.
pub fn switcher_step_for(sym_lower: u32, mods: u32, binds: &[Keybind]) -> Option<bool> {
    let backwards = shift_reverses(mods, binds);
    if sym_lower == KEY_Tab || sym_lower == KEY_ISO_Left_Tab {
        return Some(backwards);
    }
    let held = if backwards { mods & !MOD_SHIFT } else { mods };
    binds
        .iter()
        .any(|b| b.on_key(held, sym_lower) && opens_switcher(&b.action))
        .then_some(backwards)
}

#[expect(non_upper_case_globals)] // xkb keysym names in patterns
pub fn icon_move_for(sym: u32) -> Option<IconMove> {
    use IconMove::*;
    Some(match sym {
        KEY_Up | KEY_KP_Up => Up,
        KEY_Down | KEY_KP_Down => Down,
        KEY_Left | KEY_KP_Left => Left,
        KEY_Right | KEY_KP_Right => Right,
        KEY_Home | KEY_KP_Home => Home,
        KEY_End | KEY_KP_End => End,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
