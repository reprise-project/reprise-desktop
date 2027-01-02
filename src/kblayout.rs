//! The `[keyboard] layout` list at run time. The active layout is the xkb group of the seat's one
//! keyboard. A switch xkb makes on its own (a `grp:` option) shows there after the key, and
//! `follow_layout` picks it up.

use reprisefs::xkb::Described;
use reprisekit::tr;
use smithay::output::Output;

use crate::compositor::State;
use crate::menuview::MenuKind;
use crate::raster::Rect;
use crate::startmenu::MenuItem;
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
    let reg = reprisefs::xkb::load();
    pairs.iter().map(|(l, v)| reprisefs::xkb::describe(&reg, l, v)).collect()
}

impl State {
    /// Compile the keymap from [`State::keyboard_config`] and put it, with the repeat settings, on the seat's keyboard. Runs again when the config file changes.
    pub fn apply_keyboard(&mut self) {
        let keyboard = self.keyboard();
        let kb = self.keyboard_config();
        let layout = if kb.layout.is_empty() { "default" } else { kb.layout.as_str() };
        self.ime.vk.forget_keymap();
        let num_lock = keyboard.modifier_state().num_lock;
        match keyboard.set_xkb_config(self, crate::config::xkb_config(&kb)) {
            Ok(()) => {
                // A new keymap starts with it off.
                if num_lock {
                    self.lock_num();
                }
                log::info!("keyboard layout {layout}");
                self.layouts_configured();
            }
            Err(e) => {
                log::error!(
                    "could not compile the xkb keymap for layout {layout} ({e}); the keyboard keeps its keymap"
                );
                self.layout_refused();
            }
        }
        keyboard.change_repeat_info(kb.repeat_rate, kb.repeat_delay);
        self.eis_readvertise();
    }

    /// The keymap of config.toml's layouts did not compile. The login screen reads no config.toml.
    pub fn layout_refused(&mut self) {
        let kb = &self.config.keyboard;
        if self.greeter.login.is_some() || kb.layout.is_empty() {
            return;
        }
        let reg = reprisefs::xkb::load();
        let missing = reprisefs::xkb::split(&kb.layout, &kb.variant).into_iter().find(|(l, v)| {
            let layout = reg.iter().find(|known| known.name == *l);
            !layout.is_some_and(|l| v.is_empty() || l.variants.iter().any(|known| known.name == *v))
        });
        let layout = match missing {
            Some((layout, variant)) if variant.is_empty() => layout,
            Some((layout, variant)) => format!("{layout} ({variant})"),
            None => kb.layout.clone(),
        };
        let body = tr!("misc-config-layout-refused", layout = layout);
        crate::configwatch::announce(self, Some(crate::config::Notice { body, edit: true }));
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
        let keyboard = self.keyboard();
        keyboard.with_xkb_state(self, |ctx| ctx.xkb().lock().unwrap().layouts().count())
    }

    pub fn active_layout(&mut self) -> u32 {
        let keyboard = self.keyboard();
        keyboard.with_xkb_state(self, |ctx| ctx.xkb().lock().unwrap().active_layout().0)
    }

    /// Runs after every change of the keyboard's state, whoever made it.
    pub fn follow_layout(&mut self) {
        let group = self.active_layout();
        if self.config.keyboard.layout_per_window
            && !self.ime.vk.foreign()
            && !self.desktop_locked()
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

    /// None while nothing switches, as for the taskbar's cell.
    pub fn layout_badge(&self) -> Option<String> {
        let layouts = &self.key_input.layouts;
        (layouts.switchable()).then(|| layouts.active().map(|d| d.short.clone())).flatten()
    }

    /// The layout a key locks; a key that switches only while held, or for the next key, leaves it.
    pub fn locked_layout(&mut self) -> u32 {
        self.xkb_mask().0.layout_locked
    }

    pub fn keymap_layout(&mut self) -> String {
        let keyboard = self.keyboard();
        keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            xkb.layout_name(xkb.active_layout()).to_string()
        })
    }

    /// After a switch the person made. The login screen has its own badge.
    pub fn show_layout_osd(&mut self) {
        if !self.config.osd.layout || self.greeter.login.is_some() || self.ime.vk.foreign() {
            return;
        }
        let name = (self.key_input.layouts.active().map(|d| d.description.clone()))
            .unwrap_or_else(|| self.keymap_layout());
        if !name.is_empty() {
            self.show_osd(&crate::media::Report::Layout(name));
        }
    }

    /// The layout in use stays while the list is the same; one that takes another's place shows its
    /// name.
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

    pub fn pick_layout(&mut self, idx: u32) {
        let was = self.active_layout();
        self.set_layout(idx);
        if self.active_layout() != was {
            self.show_layout_osd();
        }
    }

    pub fn set_layout(&mut self, idx: u32) {
        let keyboard = self.keyboard();
        keyboard
            .with_xkb_state(self, |mut ctx| ctx.set_layout(smithay::input::keyboard::Layout(idx)));
        self.ime_grab_modifiers();
        self.follow_layout();
    }

    /// Under `layout_per_window`; a window that never had one starts on its owner's, or on the
    /// first. A lock screen's password is typed in the layout in use: the unlock restores.
    pub fn restore_layout(&mut self, w: WindowId) {
        if !self.config.keyboard.layout_per_window
            || !self.key_input.layouts.switchable()
            || self.desktop_locked()
        {
            return;
        }
        let kept = |w| self.win(w).and_then(|x| x.layout);
        let group = kept(w).or_else(|| self.owner(w).and_then(kept)).unwrap_or(0);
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

    /// `cell` is the indicator's, in layout coordinates.
    pub fn open_layout_menu(&mut self, output: &Output, cell: Rect) {
        let layouts = &self.key_input.layouts;
        if !layouts.switchable() {
            return;
        }
        let (mut items, mut rows): (Vec<_>, Vec<_>) = (0..)
            .zip(&layouts.labels)
            .map(|(i, d)| {
                let item =
                    MenuItem::entry(&d.description).radio(true).checked(i == layouts.current);
                (item, Some(Row::Layout(i)))
            })
            .unzip();
        items.extend([MenuItem::Separator, MenuItem::item(&tr!("layout-menu-settings"))]);
        rows.extend([None, Some(Row::Settings)]);
        self.push_cell_menu(output, cell, items, MenuKind::Layouts(rows));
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
    use crate::harness::keys::*;

    #[test]
    fn one_layout_or_the_default_offers_no_switch() {
        let mut kb = crate::config::KeyboardConfig::default();
        assert!(labels(&kb).is_empty());
        kb.layout = "us".into();
        assert!(labels(&kb).is_empty());
        let layouts = Layouts { labels: labels(&kb), current: 0 };
        assert!(!layouts.switchable());
    }

    #[test]
    fn layouts_that_do_not_compile_as_the_session_starts_show_no_badge() {
        let mut h = crate::harness::Harness::with_toml("[keyboard]\nlayout = \"de,nosuch\"\n");
        h.output("TEST-1", 1024, 768);
        h.state.layouts_configured();
        assert_eq!(h.state.keymap_layout(), "English (US)");
        assert_eq!(h.state.layout_badge(), None);
        assert!(!h.state.key_input.layouts.switchable());
        h.until("the notice", |s| s.config_notice.is_some());
    }

    #[test]
    fn a_layout_that_does_not_compile_is_named_and_the_keyboard_keeps_its_own() {
        let mut h = desk("layout = \"us,hu\"\n");
        for (keys, named) in [
            ("layout = \"us,hungarian\"\n", "layout hungarian,"),
            ("layout = \"us,hu\"\nvariant = \",nosuch\"\n", "layout hu (nosuch),"),
        ] {
            let config = format!("[keyboard]\n{keys}");
            let config = crate::config::Config::parse(&config).unwrap();
            crate::configwatch::reload(&mut h.state, config);
            let notice = h.state.config_notice.take().expect(keys);
            assert!(notice.body.contains(named), "{}", notice.body);
            assert_eq!(h.state.layout_badge().as_deref(), Some("EN"));
            h.state.next_layout();
            assert_eq!(h.state.layout_badge().as_deref(), Some("HU"));
            h.state.next_layout();
        }
    }

    /// The second is focused, the first on hu.
    fn two_windows(
        per_window: bool,
    ) -> (crate::harness::Harness, crate::harness::TestClient, WindowId, WindowId) {
        let text = format!("[keyboard]\nlayout = \"us,hu\"\nlayout_per_window = {per_window}\n");
        let mut h = crate::harness::Harness::with_toml(&text);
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
        assert_eq!(h.state.key_input.layouts.current, 0, "a new window starts on us");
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
    fn a_password_keeps_the_layout_in_use_and_leaves_the_window_its_own() {
        for under_lock in [false, true] {
            let text = "[keyboard]\nlayout = \"us,hu\"\nlayout_per_window = true\n";
            let mut h = crate::harness::Harness::with_toml(text);
            h.state.apply_keyboard();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let before = (!under_lock).then(|| h.map_toplevel(&mut c, "test.a", 300, 200));
            crate::lockview::lock(&mut h.state);
            h.state.set_layout(1);
            let w = before.unwrap_or_else(|| h.map_toplevel(&mut c, "test.a", 300, 200));
            h.tap_key(KEY_A);
            assert_eq!(h.state.active_layout(), 1, "opened under the lock: {under_lock}");
            crate::lockview::unlock(&mut h.state);
            assert_eq!(h.state.focused, Some(w.id));
            assert_eq!(h.layout_heard(&mut c), (0, 0, 0), "opened under the lock: {under_lock}");
        }
    }

    #[test]
    fn a_window_picked_through_an_input_method_gets_back_its_layout() {
        let (mut h, mut c, a, _) = two_windows(true);
        c.side.shells[0].toplevel.set_title("aha".into());
        h.roundtrip(&mut c);
        let mut m = h.grabbing_input_method();
        let vk = m.virtual_keyboard();
        m.side.ims[0].echo = Some(vk);
        h.state.toggle_launcher();
        h.roundtrip(&mut m);
        for code in [KEY_A, KEY_H, KEY_A, KEY_ENTER] {
            h.tap_key(code);
            h.roundtrip(&mut m);
        }
        assert_eq!(h.state.focused, Some(a));
        assert_eq!(h.state.active_layout(), 1, "hu");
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

    fn desk(keys: &str) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::with_toml(&format!("[keyboard]\n{keys}\n"));
        h.state.apply_keyboard();
        h.output("TEST-1", 1024, 768);
        assert_eq!(h.state.osd.layout(), None, "nothing as the session starts");
        h
    }

    const RIGHT_ALT: u32 = 100;

    fn alt_shift(h: &mut crate::harness::Harness) {
        for (code, down) in [
            (KEY_LEFTALT, true),
            (KEY_LEFTSHIFT, true),
            (KEY_LEFTSHIFT, false),
            (KEY_LEFTALT, false),
        ] {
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
        assert_eq!(repriseconf::pages::Page::Keyboard.name(), SETTINGS[2]);
        for button in [BTN_LEFT, BTN_RIGHT] {
            let mut h = desk("layout = \"us,de\"");
            let output = h.state.scene.outputs()[0].clone();
            let cell = Rect::new(900, 740, 24, 24);
            builtin::click(&mut h.state, &output, Builtin::Layout, cell, button);
            assert!(builtin::menu_open(&h.state, Builtin::Layout), "{button:#x}");
            let kind = &h.state.menus[0].kind;
            let picks = [0, 1, 2, 3].map(|i| kind.pick(i));
            let [us, de, settings] =
                [Row::Layout(0), Row::Layout(1), Row::Settings].map(|r| Some(MenuPick::Layout(r)));
            assert_eq!(picks, [us, de, None, settings]);
            crate::spawn::record();
            h.state.pick_layout_row(Row::Settings);
            assert_eq!(crate::spawn::recorded(), ["reprise-settings"]);
        }
    }

    #[test]
    fn shift_goes_up_before_the_alt_that_switches_and_is_pressed_again_for_the_next_input() {
        use crate::harness::Harness;
        type Then = fn(&mut Harness);
        type Keys<'a> = &'a [(u32, bool)];
        let [shift, no_shift] = [(KEY_LEFTSHIFT, true), (KEY_LEFTSHIFT, false)];
        let [alt, no_alt] = [(KEY_LEFTALT, true), (KEY_LEFTALT, false)];
        let press = |h: &mut Harness, keys: &[(u32, bool)]| {
            for &(code, down) in keys {
                h.key(code, down);
            }
        };
        let click: Then = |h| {
            let (x, y) = h.centre(h.state.focused.unwrap());
            h.click(x, y)
        };
        let switched = [shift, alt, no_shift, no_alt];
        let capital = [shift, (KEY_A, true), (KEY_A, false), no_shift];
        let ways: [(&str, Then, Keys); 4] = [
            ("nothing", |_| {}, &[]),
            ("a capital", |h| h.tap_key(KEY_A), &capital),
            ("a second switch", |h| h.tap_key(KEY_LEFTALT), &switched),
            ("a click", click, &[shift, no_shift]),
        ];
        for options in ["", "grp:alt_shift_toggle"] {
            for (what, then, heard) in ways {
                let mut h = desk(&format!("layout = \"us,de\"\noptions = \"{options}\""));
                let (mut c, _) = h.client("test.a", 300, 200);
                press(&mut h, &[shift, alt, no_alt]);
                h.roundtrip(&mut c);
                assert_eq!(h.state.active_layout(), 1, "{options}");
                assert_eq!(c.keys_heard(), switched, "{options}, {what}: the switch");
                c.side.key_log.clear();
                then(&mut h);
                h.key(KEY_LEFTSHIFT, false);
                h.roundtrip(&mut c);
                assert_eq!(c.keys_heard(), heard, "{options}, {what}");
            }
        }
        let typed = [shift, alt, no_alt, no_shift];
        let shortcut = [shift, alt, (KEY_A, true), (KEY_A, false), no_alt, no_shift];
        let ctrl = [shift, (KEY_LEFTCTRL, true), (KEY_LEFTCTRL, false), no_shift];
        let as_typed: [(&str, &str, Keys); 3] = [
            ("one layout", "layout = \"us\"", &typed),
            ("no switch", "layout = \"us,de\"", &shortcut),
            ("Ctrl", "layout = \"us,de\"\noptions = \"grp:ctrl_shift_toggle\"", &ctrl),
        ];
        for (what, layouts, keys) in as_typed {
            let mut h = desk(layouts);
            let (mut c, _) = h.client("test.a", 300, 200);
            press(&mut h, keys);
            h.roundtrip(&mut c);
            assert_eq!(c.keys_heard(), keys, "{what}");
        }
        let mut h = desk("layout = \"us,de\"");
        h.client("test.a", 300, 200);
        let mut m = h.grabbing_input_method();
        press(&mut h, &typed);
        h.roundtrip(&mut m);
        assert_eq!(m.side.ims[0].grab_keys, typed, "an input method that passes the keys on");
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
        assert_eq!(set(|k| k.layout = "de,us".into()).as_deref(), Some("German"));
        assert_eq!(set(|k| k.layout = "us".into()).as_deref(), Some("English (US)"));
    }

    #[test]
    fn num_lock_starts_as_set_and_stays_as_the_person_left_it_on_a_new_keymap() {
        use smithay::input::keyboard::Keycode;
        const KEYPAD_7: u32 = 71;
        for (set, pressed, types) in
            [(false, false, ""), (true, false, "7"), (false, true, "7"), (true, true, "")]
        {
            let toml = format!("[keyboard]\nlayout = \"us\"\nnum_lock = {set}\n");
            let mut h = crate::harness::Harness::with_toml(&toml);
            if pressed {
                h.tap_key(KEY_NUMLOCK);
            }
            let mut typed = |layout: &str| {
                let old = h.state.config.keyboard.clone();
                h.state.config.keyboard.layout = layout.into();
                h.state.keyboard_reconfigured(&old);
                h.state.with_xkb(|s, _| s.key_get_utf8(Keycode::new(KEYPAD_7 + 8)))
            };
            assert_eq!((typed("us"), typed("de")), (types.into(), types.into()), "{set} {pressed}");
        }
    }

    #[test]
    fn an_edit_that_leaves_the_layout_list_alone_keeps_the_second_layout() {
        let mut h = desk("layout = \"us,de\"");
        h.state.set_layout(1);
        let edits: [fn(&mut crate::config::KeyboardConfig); 2] =
            [|k| k.repeat_rate = 30, |k| k.options = "compose:ralt".into()];
        for edit in edits {
            let old = h.state.config.keyboard.clone();
            edit(&mut h.state.config.keyboard);
            h.state.keyboard_reconfigured(&old);
            assert_eq!(h.state.active_layout(), 1, "de stays");
            assert_eq!(h.state.key_input.layouts.current, 1, "and its tray cell");
            assert_eq!(h.state.osd.layout(), None);
        }
    }
}
