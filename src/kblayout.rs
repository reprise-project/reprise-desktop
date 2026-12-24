//! The `[keyboard] layout` list at run time: which layout is active and the switch between them
//! (`Action::NextLayout`, the tray indicator's menu).
//!
//! The active layout is the xkb group of the seat's one keyboard. A switch sets the group on its xkb
//! state, which the focused client hears with the modifiers. A switch xkb makes on its own (a `grp:`
//! option) shows up in that state after the key, and `follow_layout` picks it up.

use reprisefs::xkb::Described;
use reprisekit::tr;
use smithay::output::Output;

use crate::compositor::State;
use crate::menuview::{MenuFrom, MenuKind};
use crate::raster::Rect;
use crate::startmenu::{MenuItem, MenuStyle};
use crate::window::WindowId;

const SETTINGS: [&str; 3] = ["reprise-settings", "--page", "keyboard"];

/// A row of the tray indicator's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Layout(u32),
    Settings,
}

#[derive(Debug, Default)]
pub struct Layouts {
    /// What each configured layout shows, in group order. Empty for a single layout: then nothing switches.
    pub labels: Vec<Described>,
    pub current: u32,
}

impl Layouts {
    pub fn switchable(&self) -> bool {
        self.labels.len() > 1
    }

    pub fn active(&self) -> Option<&Described> {
        self.labels.get(self.current as usize)
    }
}

/// The labels `kb`, `[keyboard]` with the system's layout filled in, gives: one per configured layout, from the xkb registry, or none when fewer than two are configured.
pub fn labels(kb: &crate::config::KeyboardConfig) -> Vec<Described> {
    let pairs = reprisefs::xkb::split(&kb.layout, &kb.variant);
    if pairs.len() < 2 {
        return Vec::new();
    }
    let reg = reprisefs::xkb::load(&kb.rules);
    pairs
        .iter()
        .map(|(l, v)| reprisefs::xkb::describe(&reg, l, v))
        .collect()
}

impl State {
    /// Compile the keymap from [`State::keyboard_config`] and put it, with the repeat settings, on the seat's keyboard. Runs again when the config file changes.
    pub fn apply_keyboard(&mut self) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let kb = self.keyboard_config();
        let layout = if kb.layout.is_empty() {
            "default"
        } else {
            kb.layout.as_str()
        };
        self.ime.vk.forget_keymap();
        match keyboard.set_xkb_config(self, crate::config::xkb_config(&kb)) {
            Ok(()) => {
                log::info!("keyboard layout {layout}");
                self.layouts_configured();
            }
            Err(e) => log::error!(
                "could not compile the xkb keymap for layout {layout} ({e}); the keyboard keeps its keymap"
            ),
        }
        keyboard.change_repeat_info(kb.repeat_rate, kb.repeat_delay);
        self.eis_readvertise();
    }

    /// The keymap was just compiled from `[keyboard]`: relabel, read the group back (a new keymap
    /// starts on the first layout), and forget the windows' layouts, which named the old list. The
    /// labels go as far as the keymap's layouts: us stands in for a list that did not compile.
    pub fn layouts_configured(&mut self) {
        for w in &mut self.windows {
            w.layout = None;
        }
        let mut labels = labels(&self.keyboard_config());
        labels.truncate(self.keymap_layouts());
        if labels.len() < 2 {
            labels.clear();
        }
        self.key_input.layouts.labels = labels;
        self.key_input.layouts.current = self.active_layout();
        self.redraw_taskbars();
        crate::lockview::update(self);
        crate::greeterview::update(self);
        crate::console::keys::keymap_changed(self);
    }

    /// How many layouts the keymap in force has.
    fn keymap_layouts(&mut self) -> usize {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return 0;
        };
        keyboard.with_xkb_state(self, |ctx| ctx.xkb().lock().unwrap().layouts().count())
    }

    pub fn active_layout(&mut self) -> u32 {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return 0;
        };
        keyboard.with_xkb_state(self, |ctx| ctx.xkb().lock().unwrap().active_layout().0)
    }

    /// The keyboard's state changed: follow a layout switch, whoever made it. The focused window
    /// keeps it under `layout_per_window`, unless an input method's keymap is in force.
    pub fn follow_layout(&mut self) {
        let group = self.active_layout();
        if self.config.keyboard.layout_per_window
            && !self.ime.vk.foreign()
            && let Some(w) = self.focused.and_then(|w| self.win_mut(w))
        {
            w.layout = Some(group);
        }
        let layouts = &mut self.key_input.layouts;
        if layouts.current == group {
            return;
        }
        layouts.current = group;
        if layouts.switchable() {
            self.redraw_taskbars();
            crate::lockview::update(self);
            crate::greeterview::update(self);
        }
    }

    /// The login screen's layout badge: the active layout's short name, None while nothing
    /// switches (the taskbar cell's rule).
    pub fn layout_badge(&self) -> Option<String> {
        let layouts = &self.key_input.layouts;
        (layouts.switchable())
            .then(|| layouts.active().map(|d| d.short.clone()))
            .flatten()
    }

    /// The layout a key locks; a key that switches only while held, or for the next key, leaves it.
    pub fn locked_layout(&mut self) -> u32 {
        self.xkb_mask().map_or(0, |(mask, _)| mask.layout_locked)
    }

    /// The active layout's name in the keymap in force.
    pub fn keymap_layout(&mut self) -> Option<String> {
        let keyboard = self.seat.get_keyboard()?;
        Some(keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            xkb.layout_name(xkb.active_layout()).to_string()
        }))
    }

    /// Show the active layout's name on screen, as `[osd]` asks, after a switch the person made.
    /// The login screen has its own badge.
    pub fn show_layout_osd(&mut self) {
        if !self.config.osd.layout || self.greeter.login.is_some() || self.ime.vk.foreign() {
            return;
        }
        let name = (self
            .key_input
            .layouts
            .active()
            .map(|d| d.description.clone()))
        .or_else(|| self.keymap_layout());
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            self.show_osd(&crate::media::Report::Layout(name));
        }
    }

    /// [`State::apply_keyboard`] for a config file that changed from `old`: the layout in use stays
    /// while the list is the same, and one that takes another's place shows its name.
    pub fn keyboard_reconfigured(&mut self, old: &crate::config::KeyboardConfig) {
        let old = self.key_input.system.fill(old);
        self.key_input.system.follow(&self.config.keyboard);
        if self.recompile_keyboard(&old) {
            self.show_layout_osd();
        }
    }

    /// Compile the keymap again after [`State::keyboard_config`] was `old`: the layout in use stays
    /// while the list is the same. Whether another one is active then.
    pub fn recompile_keyboard(&mut self, old: &crate::config::KeyboardConfig) -> bool {
        // A virtual keyboard's keymap names none of the person's layouts.
        self.vk_restore();
        let (was, group) = (self.keymap_layout(), self.locked_layout());
        self.apply_keyboard();
        let kb = self.keyboard_config();
        if (&kb.layout, &kb.variant) == (&old.layout, &old.variant) {
            self.set_layout(group);
        }
        self.keymap_layout() != was
    }

    /// Switch to layout `idx` as the person asked, and show its name.
    pub fn pick_layout(&mut self, idx: u32) {
        let was = self.active_layout();
        self.set_layout(idx);
        if self.active_layout() != was {
            self.show_layout_osd();
        }
    }

    /// Lock layout `idx`; the focused client and an input method's grab hear it in their modifiers.
    pub fn set_layout(&mut self, idx: u32) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        keyboard.with_xkb_state(self, |mut ctx| {
            ctx.set_layout(smithay::input::keyboard::Layout(idx))
        });
        self.ime_grab_modifiers();
        self.follow_layout();
    }

    /// Under `layout_per_window`, `w` taking the keyboard brings back its layout; a window that
    /// never had one starts on its owner's, or on the first.
    pub fn restore_layout(&mut self, w: WindowId) {
        if !self.config.keyboard.layout_per_window || !self.key_input.layouts.switchable() {
            return;
        }
        let kept = |w| self.win(w).and_then(|x| x.layout);
        let group = kept(w)
            .or_else(|| self.owner(w).and_then(kept))
            .unwrap_or(0);
        if let Some(x) = self.win_mut(w) {
            x.layout = Some(group);
        }
        if group != self.key_input.layouts.current {
            self.set_layout(group);
        }
    }

    pub fn next_layout(&mut self) {
        let layouts = &self.key_input.layouts;
        if !layouts.switchable() {
            return;
        }
        let n = layouts.labels.len() as u32;
        self.pick_layout((layouts.current + 1) % n);
    }

    /// The indicator's menu: every layout by its description, the active one bulleted, then
    /// Settings... for the Keyboard page. It opens from the cell at `cell` (layout coordinates) on
    /// `output`, on the screen side of the bar.
    pub fn open_layout_menu(&mut self, output: &Output, cell: Rect) {
        let layouts = &self.key_input.layouts;
        if !layouts.switchable() || self.layout_box(Some(output)).width <= 0 {
            return;
        }
        let (mut items, mut rows): (Vec<_>, Vec<_>) = (0..)
            .zip(&layouts.labels)
            .map(|(i, d)| {
                let item = MenuItem::entry(&d.description)
                    .radio(true)
                    .checked(i == layouts.current);
                (item, Some(Row::Layout(i)))
            })
            .unzip();
        items.extend([
            MenuItem::Separator,
            MenuItem::item(&tr!("layout-menu-settings")),
        ]);
        rows.extend([None, Some(Row::Settings)]);
        let usable = self.usable_area(Some(output));
        let layout = MenuStyle::context_for(&self.config.theme, &items)
            .at_scale(self.draw_scale_at(Some(output)))
            .layout_in(&self.config.theme, &self.text, &items, usable);
        let (x, y) = crate::barplace::bar_popup(
            &self.bar_placement(output),
            cell,
            (layout.width, layout.height),
            usable,
        );
        self.push_menu(
            0,
            (x, y),
            layout,
            items,
            output.clone(),
            MenuKind::Layouts(rows),
            MenuFrom::Bar,
        );
        self.redraw_menu(0);
    }

    pub fn pick_layout_row(&mut self, row: Row) {
        match row {
            Row::Layout(i) => self.pick_layout(i),
            Row::Settings => self.spawn_argv_activated(&SETTINGS),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_layout_or_the_default_offers_no_switch() {
        let mut kb = crate::config::KeyboardConfig::default();
        assert!(labels(&kb).is_empty());
        kb.layout = "us".into();
        assert!(labels(&kb).is_empty());
        let layouts = Layouts {
            labels: labels(&kb),
            current: 0,
        };
        assert!(!layouts.switchable());
    }

    #[test]
    fn layouts_that_do_not_compile_as_the_session_starts_show_no_badge() {
        let text = "[keyboard]\nlayout = \"de,nosuch\"\n";
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(text).unwrap());
        h.output("TEST-1", 1024, 768);
        h.state.layouts_configured();
        assert_eq!(h.state.keymap_layout().as_deref(), Some("English (US)"));
        assert_eq!(h.state.layout_badge(), None);
        assert!(!h.state.key_input.layouts.switchable());
    }

    /// Two windows under `[keyboard] layout = "us,hu"`, the second focused, the first on hu.
    fn two_windows(
        per_window: bool,
    ) -> (
        crate::harness::Harness,
        crate::harness::TestClient,
        WindowId,
        WindowId,
    ) {
        let text = format!("[keyboard]\nlayout = \"us,hu\"\nlayout_per_window = {per_window}\n");
        let mut h =
            crate::harness::Harness::with_config(crate::config::Config::parse(&text).unwrap());
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "test.a", 300, 200).id;
        h.state.set_layout(1);
        let b = h.map_toplevel(&mut c, "test.b", 300, 200).id;
        h.dispatch();
        assert_eq!(h.state.focused, Some(b));
        (h, c, a, b)
    }

    #[test]
    fn each_window_gets_back_its_layout_and_a_new_one_starts_on_the_first() {
        let (mut h, mut c, a, b) = two_windows(true);
        assert_eq!(
            h.state.key_input.layouts.current, 0,
            "a new window starts on us"
        );
        h.roundtrip(&mut c);
        assert_eq!(c.side.group, 0, "the client hears us");
        h.state.focus_window(a);
        assert_eq!(h.state.key_input.layouts.current, 1, "a gets hu back");
        h.roundtrip(&mut c);
        assert_eq!(c.side.group, 1, "the client hears hu");
        h.state.focus_window(b);
        assert_eq!(h.state.key_input.layouts.current, 0);
        h.roundtrip(&mut c);
        assert_eq!(c.side.group, 0, "the client hears us again");
        h.state.set_layout(1);
        h.state.focus_window(a);
        h.state.next_layout();
        h.state.focus_window(b);
        assert_eq!(h.state.key_input.layouts.current, 1, "b kept hu");
        h.state.focus_window(a);
        assert_eq!(h.state.key_input.layouts.current, 0, "a kept us");
    }

    #[test]
    fn a_windows_dialogs_start_on_its_layout_and_keep_their_own_switch() {
        let (mut h, mut c, ..) = two_windows(true);
        let current = |h: &crate::harness::Harness| h.state.key_input.layouts.current;
        let main = h.map_toplevel(&mut c, "test.a", 300, 200);
        h.state.set_layout(1);
        let find = h.map_dialog(&mut c, "test.a", Some(main), "find", (200, 100));
        assert_eq!(h.state.focused, Some(find.id));
        assert_eq!(current(&h), 1, "Find starts on its window's hu");
        let asks = h.map_dialog(&mut c, "test.a", Some(find), "asks", (200, 100));
        assert_eq!(h.state.focused, Some(asks.id));
        assert_eq!(current(&h), 1, "so does a box over Find");
        h.state.set_layout(0);
        h.state.focus_window(find.id);
        assert_eq!(current(&h), 1, "a switch in the box stays in it");
    }

    #[test]
    fn with_the_setting_off_one_layout_follows_the_focus() {
        let (mut h, _c, a, b) = two_windows(false);
        assert_eq!(h.state.key_input.layouts.current, 1);
        h.state.focus_window(a);
        h.state.next_layout();
        h.state.focus_window(b);
        assert_eq!(h.state.key_input.layouts.current, 0);
    }

    /// A desktop on `[keyboard]` `keys` with nothing on screen.
    fn desk(keys: &str) -> crate::harness::Harness {
        let config = crate::config::Config::parse(&format!("[keyboard]\n{keys}\n")).unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        assert_eq!(h.state.osd.layout(), None, "nothing as the session starts");
        h
    }

    const ALT: u32 = 56;
    const SHIFT: u32 = 42;
    const RIGHT_ALT: u32 = 100;

    fn alt_shift(h: &mut crate::harness::Harness) {
        for (code, down) in [(ALT, true), (SHIFT, true), (SHIFT, false), (ALT, false)] {
            h.key(code, down);
        }
    }

    #[test]
    fn a_switch_by_key_or_menu_names_the_layout_on_screen() {
        for options in ["", "grp:alt_shift_toggle"] {
            let mut h = desk(&format!("layout = \"us,de\"\noptions = \"{options}\""));
            alt_shift(&mut h);
            assert_eq!(h.state.osd.layout(), Some("German"), "options {options:?}");
            alt_shift(&mut h);
            assert_eq!(h.state.osd.layout(), Some("English (US)"));
        }
        let mut h = desk("layout = \"us,de\"");
        h.state.pick_layout(0);
        assert_eq!(h.state.osd.layout(), None, "the layout already active");
        h.state.pick_layout_row(Row::Layout(1));
        assert_eq!(h.state.osd.layout(), Some("German"));
        h.until("the panel goes", |s| s.osd.layout().is_none());
    }

    #[test]
    fn either_button_on_the_tray_cell_opens_the_layouts_and_the_way_to_their_settings() {
        use crate::input::{BTN_LEFT, BTN_RIGHT};
        use crate::menuview::MenuPick;
        use crate::tray::builtin::{self, Builtin};
        assert_eq!(repriseconf::pages::Page::Keyboard.slug(), SETTINGS[2]);
        for button in [BTN_LEFT, BTN_RIGHT] {
            let mut h = desk("layout = \"us,de\"");
            let output = h.state.scene.outputs()[0].clone();
            let cell = Rect::new(900, 740, 24, 24);
            builtin::click(&mut h.state, &output, Builtin::Layout, cell, button);
            assert!(builtin::menu_open(&h.state, Builtin::Layout), "{button:#x}");
            let kind = &h.state.menus[0].kind;
            let picks = [0, 1, 2, 3].map(|i| kind.pick(i));
            let [us, de, settings] =
                [Row::Layout(0), Row::Layout(1), Row::Settings].map(MenuPick::Layout);
            assert_eq!(picks, [us, de, MenuPick::Nothing, settings]);
            crate::spawn::record();
            h.state.pick_layout_row(Row::Settings);
            assert_eq!(crate::spawn::recorded(), ["reprise-settings"]);
        }
    }

    #[test]
    fn a_layout_held_by_a_key_shows_no_name() {
        let mut h = desk("layout = \"us,de\"\noptions = \"grp:switch\"");
        h.key(RIGHT_ALT, true);
        assert_eq!(h.state.active_layout(), 1, "de while the key is held");
        assert_eq!(h.state.osd.layout(), None);
        h.key(RIGHT_ALT, false);
        assert_eq!((h.state.active_layout(), h.state.osd.layout()), (0, None));
    }

    #[test]
    fn a_focus_change_a_lock_or_the_setting_off_shows_no_name() {
        let (mut h, _c, a, b) = two_windows(true);
        h.state.hide_osd();
        h.state.focus_window(a);
        assert_eq!(h.state.key_input.layouts.current, 1, "a gets hu back");
        h.state.focus_window(b);
        assert_eq!(h.state.osd.layout(), None, "a window's own layout");

        h.state.config.osd.layout = false;
        h.state.next_layout();
        assert_eq!(h.state.osd.layout(), None, "turned off");

        let mut h = desk("layout = \"us,de\"");
        crate::lockview::lock(&mut h.state);
        h.state.next_layout();
        assert_eq!(h.state.active_layout(), 1);
        assert_eq!(h.state.osd.layout(), None, "the lock screen has its badge");
    }

    #[test]
    fn a_changed_layout_list_names_the_layout_it_switches_to_and_other_edits_name_none() {
        let mut h = desk("layout = \"us\"");
        let mut set = |edit: fn(&mut crate::config::KeyboardConfig)| {
            let old = h.state.config.keyboard.clone();
            edit(&mut h.state.config.keyboard);
            h.state.keyboard_reconfigured(&old);
            let shown = h.state.osd.layout().map(str::to_string);
            h.state.hide_osd();
            shown
        };
        assert_eq!(set(|k| k.repeat_rate = 30), None);
        assert_eq!(set(|k| k.layout = "us,de".into()), None, "us stays active");
        assert_eq!(
            set(|k| k.layout = "de,us".into()).as_deref(),
            Some("German")
        );
        assert_eq!(
            set(|k| k.layout = "us".into()).as_deref(),
            Some("English (US)")
        );
    }

    #[test]
    fn an_edit_that_leaves_the_layout_list_alone_keeps_the_second_layout() {
        let mut h = desk("layout = \"us,de\"");
        h.state.set_layout(1);
        let edits: [fn(&mut crate::config::KeyboardConfig); 2] = [
            |k| k.repeat_rate = 30,
            |k| k.options = "compose:ralt".into(),
        ];
        for edit in edits {
            let old = h.state.config.keyboard.clone();
            edit(&mut h.state.config.keyboard);
            h.state.keyboard_reconfigured(&old);
            assert_eq!(h.state.active_layout(), 1, "de stays");
            assert_eq!(h.state.key_input.layouts.current, 1, "and its tray cell");
            assert_eq!(h.state.osd.layout(), None);
        }
    }

    #[test]
    fn a_reader_hears_the_layout_as_an_alert_while_its_panel_shows() {
        use reprisekit::access::accesskit::{Live, Role};
        let mut h = desk("layout = \"us,de\"");
        assert!(crate::osdview::access(&h.state).is_none());
        h.state.next_layout();
        let t = crate::osdview::access(&h.state).expect("a tree with the panel");
        let mut published = reprisekit::access::Published::default();
        let u = published.update(t);
        let alert = (u.nodes.iter().map(|(_, n)| n))
            .find(|n| n.role() == Role::Alert)
            .expect("the alert");
        assert_eq!(alert.label(), Some("Keyboard layout: German"));
        assert_eq!(alert.live(), Some(Live::Polite));
        h.state
            .show_osd(&crate::media::Report::Touchpad { on: true });
        assert!(crate::osdview::access(&h.state).is_none());
    }
}
