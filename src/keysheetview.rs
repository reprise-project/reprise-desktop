//! Holding Super alone for `[shortcut_overlay] delay_ms` shows the binds in force and the
//! programs' global shortcuts as a `keysheet`, centred on the output under the pointer, in
//! `layers.overlay`, never under the lock. Another key or a button takes it down and goes on to
//! act; releasing Super takes it down without opening Start, which only a tap opens.

use std::time::Duration;

use repriseconf::keybind::{
    self, ACCESSIBILITY, DESKTOPS, LAUNCH, MEDIA, PROGRAMS, SCREENSHOTS, SYSTEM, WINDOWS,
};
use reprisekit::controls::hotkey;
use reprisekit::controls::keysheet::{self, Binding, Group, KeySheet};
use reprisekit::look::panel;
use reprisekit::tr;
use reprisescene::{Input, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::compositor::{SceneOwner, State};
use crate::config::{Action, GlobalShortcut, Keybind};
use crate::glass::{Backdrop, Pane, PaneShape};
use crate::keys::{MOD_ALT, MOD_CTRL, MOD_LOGO, MOD_SHIFT};
use crate::output::upload_scaled;
use crate::raster::Rect;

/// Where a bare Super press stands: waiting out the delay, or the sheet up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hold {
    #[default]
    Idle,
    Waiting,
    Shown,
}

impl Hold {
    /// A bare Super press: wait for the delay when the sheet is wanted. True when it waits.
    pub fn pressed(&mut self, wanted: bool) -> bool {
        *self = if wanted { Hold::Waiting } else { Hold::Idle };
        wanted
    }

    /// The delay ran out with Super still held alone. True when the sheet goes up.
    pub fn elapsed(&mut self) -> bool {
        let show = *self == Hold::Waiting;
        if show {
            *self = Hold::Shown;
        }
        show
    }

    /// Another key or a button went down. True when the sheet was up.
    pub fn cancelled(&mut self) -> bool {
        std::mem::take(self) == Hold::Shown
    }

    /// Super came up alone. True when it was a tap, which opens Start; false
    /// when it ends a hold that showed the sheet.
    pub fn released(&mut self) -> bool {
        std::mem::take(self) != Hold::Shown
    }
}

#[derive(Default)]
pub struct KeySheetView {
    pub hold: Hold,
    timer: Option<RegistrationToken>,
    panel: Option<Panel>,
}

struct Panel {
    tree: TreeId,
    /// Where it shows; a redraw keeps it there.
    output: Output,
    glass_tree: TreeId,
    backdrop: Backdrop,
    /// What it shows and where, for the reader.
    sheet: KeySheet,
    layout: keysheet::Layout,
    rect: Rect,
}

/// The sheet as a reader sees it while it shows: its groups and their rows.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let p = state.key_sheet.panel.as_ref()?;
    let mut tree = crate::access::root(Role::Window, &keysheet::title(), p.rect);
    let (w, h) = (p.rect.width, p.rect.height);
    keysheet::access(&p.sheet, &p.layout, Rect::new(0, 0, w, h), &mut tree, ROOT);
    Some(tree)
}

pub fn is_shown(state: &State) -> bool {
    state.key_sheet.panel.is_some()
}

const GROUPS: [&str; 8] = [
    WINDOWS,
    DESKTOPS,
    LAUNCH,
    SCREENSHOTS,
    MEDIA,
    ACCESSIBILITY,
    SYSTEM,
    PROGRAMS,
];

/// The group `a` is listed under and what its row says.
fn describe(a: &Action) -> (&'static str, String) {
    match a {
        Action::Spawn(cmd) => (PROGRAMS, tr!("dlg-keys-run", command = cmd.as_str())),
        Action::Exec { app, .. } => (PROGRAMS, tr!("dlg-keys-start", app = app.as_str())),
        Action::LaunchFile(app) => (PROGRAMS, tr!("dlg-keys-start", app = app.id.as_str())),
        a => named(a.name().unwrap_or_default()),
    }
}

/// The group and row text of action id `name`; an id `ACTION_NAMES` lacks shows as itself under
/// System.
fn named(name: &str) -> (&'static str, String) {
    keybind::describe(name).unwrap_or((SYSTEM, name.to_string()))
}

/// A chord as the sheet lists it ([`hotkey::chord_text`]).
pub fn chord_text(mods: u32, sym: u32) -> String {
    hotkey::chord_text(held(mods), sym)
}

/// [`chord_text`] for a bind, a mouse bind's trigger in words.
pub fn bind_text(b: &crate::config::Keybind) -> String {
    match b.trigger {
        crate::config::Trigger::Key(sym) => chord_text(b.mods, sym),
        crate::config::Trigger::Mouse(m) => hotkey::mouse_chord_text(held(b.mods), m),
    }
}

/// The chord in English ([`hotkey::chord_spelling`]), for a menu row's accelerator: the menu
/// shows it in the user's language.
pub fn chord_spelling(mods: u32, sym: u32) -> String {
    hotkey::chord_spelling(held(mods), sym)
}

fn held(mods: u32) -> hotkey::Mods {
    hotkey::Mods {
        logo: mods & MOD_LOGO != 0,
        ctrl: mods & MOD_CTRL != 0,
        alt: mods & MOD_ALT != 0,
        shift: mods & MOD_SHIFT != 0,
    }
}

/// The sheet for `binds` and the programs' `globals` (each with its program's name): every bound
/// action once, its chords joined, under its group, groups in [`GROUPS`] order; the Super tap
/// heads Launch and search.
pub fn sheet(binds: &[Keybind], globals: &[(&GlobalShortcut, String)]) -> KeySheet {
    let mut rows: Vec<(&'static str, String, Vec<String>)> = vec![(
        LAUNCH,
        tr!("dlg-keys-start-menu"),
        vec![reprisekit::keycap::shown_chord("Super")],
    )];
    let mut add = |group: &'static str, what: String, keys: String| match rows
        .iter_mut()
        .find(|r| r.0 == group && r.1 == what)
    {
        Some(r) if !r.2.contains(&keys) => r.2.push(keys),
        Some(_) => {}
        None => rows.push((group, what, vec![keys])),
    };
    for b in binds {
        let (group, what) = describe(&b.action);
        add(group, what, bind_text(b));
    }
    for (g, name) in globals {
        let Some((mods, sym)) = g.chord else {
            continue;
        };
        let what = if g.description.is_empty() {
            &g.id
        } else {
            &g.description
        };
        add(
            PROGRAMS,
            tr!(
                "dlg-keys-global",
                program = name.as_str(),
                what = what.as_str()
            ),
            chord_text(mods, sym),
        );
    }
    let groups = GROUPS
        .iter()
        .filter_map(|&title| {
            let rows: Vec<Binding> = (rows.iter())
                .filter(|r| r.0 == title)
                .map(|r| Binding {
                    keys: r.2.join(&tr!("dlg-keys-separator")),
                    what: r.1.clone(),
                })
                .collect();
            (!rows.is_empty()).then(|| Group {
                title: title.to_string(),
                rows,
            })
        })
        .collect();
    KeySheet { groups }
}

/// Where a sheet of `size` goes in `usable`: centred, top-left kept inside.
fn sheet_origin(usable: Rect, size: (i32, i32)) -> (i32, i32) {
    let x = usable.x + (usable.width - size.0) / 2;
    let y = usable.y + (usable.height - size.1) / 2;
    (x.max(usable.x), y.max(usable.y))
}

impl State {
    /// A bare Super press: start waiting out the delay, if the sheet is on and the screen unlocked.
    pub fn super_hold_pressed(&mut self) {
        self.stop_key_sheet_timer();
        let cfg = &self.config.shortcut_overlay;
        let wanted = cfg.enabled && !self.desktop_locked();
        let delay = Duration::from_millis(cfg.delay_ms as u64);
        if !self.key_sheet.hold.pressed(wanted) {
            return;
        }
        let token = self
            .handle
            .insert_source(Timer::from_duration(delay), |_, _, st| {
                st.key_sheet.timer = None;
                if st.key_input.super_tap_armed
                    && !st.desktop_locked()
                    && st.key_sheet.hold.elapsed()
                {
                    st.show_key_sheet();
                }
                TimeoutAction::Drop
            });
        match token {
            Ok(t) => self.key_sheet.timer = Some(t),
            Err(e) => log::warn!("key sheet: no timer: {}", e.error),
        }
    }

    /// Super is no longer held alone: another key or a button went down.
    pub fn super_hold_cancelled(&mut self) {
        self.stop_key_sheet_timer();
        if self.key_sheet.hold.cancelled() {
            self.hide_key_sheet();
        }
    }

    /// Super came up alone; true when it was a tap, which toggles Start.
    pub fn super_hold_released(&mut self) -> bool {
        self.stop_key_sheet_timer();
        let tap = self.key_sheet.hold.released();
        if !tap {
            self.hide_key_sheet();
        }
        tap
    }

    fn stop_key_sheet_timer(&mut self) {
        if let Some(t) = self.key_sheet.timer.take() {
            self.handle.remove(t);
        }
    }

    #[cfg(test)]
    pub fn key_sheet_shown(&self) -> bool {
        self.key_sheet.panel.is_some()
    }

    fn show_key_sheet(&mut self) {
        self.drop_key_sheet();
        let pos = self.pointer_location();
        let Some(out) = self
            .output_at(pos.x, pos.y)
            .or_else(|| self.scene.outputs().first().cloned())
        else {
            return;
        };
        self.show_key_sheet_on(out);
    }

    fn show_key_sheet_on(&mut self, out: Output) {
        self.drop_key_sheet();
        let usable = self.usable_area(Some(&out));
        let target = self.target_at(Some(&out));
        let scale = target.scale();
        let theme = self.config.theme.scaled(scale);
        let globals: Vec<(&GlobalShortcut, String)> = (self.config.global_shortcuts.iter())
            .map(|g| {
                let name = reprisefs::apps::AppId::new(&g.app)
                    .and_then(|a| reprisefs::apps::entry_for_app_id(&self.app_index, &a, |_| true))
                    .map_or_else(|| g.app.clone(), |e| e.name.clone());
                (g, name)
            })
            .collect();
        let k = sheet(&self.config.keybinds, &globals);
        let text = self.text.for_target(target);
        let m = panel::margin(&self.config.theme);
        let room = (
            usable.width - m.left - m.right,
            usable.height - m.top - m.bottom,
        );
        let lay = keysheet::layout(&k, &theme, text, room);
        let canvas = keysheet::draw(&theme, text, &k, &lay);
        let size = (lay.width, lay.height);
        let at = sheet_origin(usable, size);
        let pane = match self.config.theme.glass() {
            Some(g) if crate::glass::wanted(&self.config) => Some(Pane {
                shapes: vec![PaneShape {
                    rect: Rect::new(0, 0, size.0, size.1),
                    corner: g.panel.corner,
                    square_bottom: false,
                    square_top: false,
                    square_left: false,
                    square_right: false,
                }],
                holes: Vec::new(),
            }),
            _ => None,
        };
        let scene = &mut self.scene;
        let tree = scene.tree_create(self.layers.overlay);
        scene.set_data(tree, Some(SceneOwner::KeySheet));
        crate::glass::leave_out(scene, tree);
        scene.set_position(tree, at.0, at.1);
        let glass_tree = scene.tree_create(tree);
        let mut backdrop = Backdrop::new(&self.glass);
        backdrop.set(scene, &self.glass, glass_tree, pane);
        let buffer = scene.buffer_create(tree);
        scene.set_position(buffer, -m.left, -m.top);
        scene.set_input(buffer, Input::Passthrough);
        upload_scaled(scene, buffer, &canvas, scale);
        self.key_sheet.panel = Some(Panel {
            tree,
            output: out,
            glass_tree,
            backdrop,
            sheet: k,
            layout: lay,
            rect: Rect::new(at.0, at.1, size.0, size.1),
        });
        self.redraw_nodes(Vec::new(), &[tree.into()]);
        crate::access::touch(self);
    }

    /// Draw the shown sheet again on its output, as the look or fonts changed.
    pub(crate) fn redraw_key_sheet(&mut self) {
        let Some(out) = self.key_sheet.panel.as_ref().map(|p| p.output.clone()) else {
            return;
        };
        match self.scene.outputs().contains(&out) {
            true => self.show_key_sheet_on(out),
            false => self.show_key_sheet(),
        }
    }

    /// Take the sheet down and stop waiting for it, as the lock does.
    pub fn hide_key_sheet(&mut self) {
        self.stop_key_sheet_timer();
        self.key_sheet.hold = Hold::Idle;
        self.drop_key_sheet();
    }

    fn drop_key_sheet(&mut self) {
        let Some(mut p) = self.key_sheet.panel.take() else {
            return;
        };
        p.backdrop
            .set(&mut self.scene, &self.glass, p.glass_tree, None);
        self.destroy_redrawn(p.tree);
        crate::access::touch(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys;
    use repriseconf::keybind::key_text;

    const KEY_A: u32 = 30;
    const KEY_LEFTMETA: u32 = 125;

    #[test]
    fn an_action_the_names_lack_shows_its_id_under_system() {
        assert_eq!(named("bogus"), (SYSTEM, "bogus".to_string()));
        assert_eq!(
            named("toggleframe"),
            (WINDOWS, "Hide or show the frame".to_string())
        );
    }

    #[test]
    fn every_named_action_parses_and_names_itself() {
        for (id, _) in repriseconf::keybind::ACTION_NAMES {
            let a = Action::from_parts(id, None).unwrap();
            assert_eq!(a.name(), Some(*id));
        }
    }

    #[test]
    fn a_hold_waits_shows_and_ends_without_a_tap() {
        let mut h = Hold::default();
        assert!(h.pressed(true));
        assert_eq!(h, Hold::Waiting);
        assert!(h.elapsed(), "the delay ran out");
        assert!(!h.elapsed(), "once");
        assert!(!h.released(), "the release after the sheet is no tap");
        assert_eq!(h, Hold::Idle);
    }

    #[test]
    fn a_release_before_the_delay_is_a_tap_and_another_key_cancels() {
        let mut h = Hold::default();
        h.pressed(true);
        assert!(h.released(), "Start opens as before");
        assert!(!h.elapsed(), "a late timer shows nothing");
        h.pressed(true);
        assert!(!h.cancelled(), "nothing was up");
        assert!(!h.elapsed());
        h.pressed(true);
        h.elapsed();
        assert!(h.cancelled(), "the sheet goes");
        assert!(!h.pressed(false), "turned off: no wait");
        assert!(!h.elapsed());
        assert!(h.released());
    }

    #[test]
    fn keys_read_as_their_caps() {
        assert_eq!(
            chord_text(MOD_LOGO | MOD_SHIFT, keys::KEY_b),
            "Super+Shift+B"
        );
        assert_eq!(chord_text(MOD_ALT, keys::KEY_F4), "Alt+F4");
        assert_eq!(chord_text(MOD_LOGO, keys::KEY_Return), "Super+Enter");
        assert_eq!(chord_text(MOD_ALT, keys::KEY_space), "Alt+Space");
        assert_eq!(chord_text(MOD_LOGO, 0x60), "Super+`", "grave");
        assert_eq!(chord_text(MOD_LOGO, 0x2e), "Super+.", "period");
        assert_eq!(key_text(0xff56), "Page Down");
        assert_eq!(key_text(0xff61), "Print");
        assert_eq!(key_text(0xff15), "SysRq");
        assert_eq!(key_text(0xffe9), "Left Alt");
        assert_eq!(key_text(0x1008ff13), "Audio Raise Volume");
        assert_eq!(
            chord_text(MOD_CTRL | MOD_LOGO | MOD_ALT, keys::KEY_Left),
            "Super+Ctrl+Alt+Left"
        );
    }

    #[test]
    fn the_sheet_groups_the_binds_and_joins_an_actions_chords() {
        let binds = crate::config::Config::default().keybinds;
        let shortcut = GlobalShortcut {
            app: "org.example.Player".into(),
            id: "toggle".into(),
            description: "Play or pause".into(),
            keys: "Super+F9".into(),
            chord: Some((MOD_LOGO, 0xffc6)),
        };
        let unbound = GlobalShortcut {
            chord: None,
            id: "other".into(),
            ..shortcut.clone()
        };
        let k = sheet(
            &binds,
            &[(&shortcut, "Player".into()), (&unbound, "Player".into())],
        );
        let titles: Vec<&str> = k.groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                WINDOWS,
                DESKTOPS,
                LAUNCH,
                SCREENSHOTS,
                ACCESSIBILITY,
                SYSTEM,
                PROGRAMS
            ]
        );
        let row = |group: &str, what: &str| {
            let g = k.groups.iter().find(|g| g.title == group).unwrap();
            g.rows
                .iter()
                .find(|r| r.what == what)
                .map(|r| r.keys.clone())
        };
        assert_eq!(
            row(WINDOWS, "Close the window").as_deref(),
            Some("Super+Q, Alt+F4")
        );
        assert_eq!(
            row(LAUNCH, "Start menu").as_deref(),
            Some("Super, Ctrl+Esc")
        );
        assert_eq!(row(LAUNCH, "Launcher").as_deref(), Some("Super+Space"));
        assert_eq!(
            row(WINDOWS, "Switch the app's windows").as_deref(),
            Some("Alt+`")
        );
        assert_eq!(
            row(SYSTEM, "Next keyboard layout").as_deref(),
            Some("Shift+Left Alt")
        );
        assert_eq!(
            row(PROGRAMS, "Player: Play or pause").as_deref(),
            Some("Super+F9")
        );
        let programs = k.groups.iter().find(|g| g.title == PROGRAMS).unwrap();
        assert_eq!(programs.rows.len(), 1, "an unassigned shortcut is left out");
    }

    fn harness(enabled: bool) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::with_config(crate::config::Config {
            base: repriseconf::config::Config {
                shortcut_overlay: repriseconf::config::ShortcutOverlay {
                    enabled,
                    delay_ms: 30,
                },
                ..Default::default()
            },
            ..Default::default()
        });
        h.output("TEST-1", 1024, 768);
        h
    }

    #[test]
    fn holding_super_shows_the_sheet_and_the_release_opens_no_start_menu() {
        let mut h = harness(true);
        h.key(KEY_LEFTMETA, true);
        assert!(!h.state.key_sheet_shown(), "not before the delay");
        h.run_for(80);
        assert!(h.state.key_sheet_shown());
        h.key(KEY_LEFTMETA, false);
        assert!(!h.state.key_sheet_shown(), "the release takes it down");
        assert!(h.state.menus.is_empty(), "and opens no Start menu");
    }

    #[test]
    fn a_reader_finds_the_shown_sheets_groups_where_it_stands() {
        use reprisekit::access::accesskit::Role;
        let mut h = harness(true);
        assert!(access(&h.state).is_none());
        h.key(KEY_LEFTMETA, true);
        h.run_for(80);
        let t = access(&h.state).expect("the sheet's tree");
        assert!(t.find(Role::Group, &keysheet::title()).is_some());
        assert!(t.find(Role::Group, WINDOWS).is_some());
        let rect = h.state.key_sheet.panel.as_ref().unwrap().rect;
        let b = t.focus_bounds();
        assert!(
            b.is_some_and(|b| b.x0 == f64::from(rect.x) && b.y0 == f64::from(rect.y)),
            "placed at {rect:?}: {b:?}"
        );
        h.key(KEY_LEFTMETA, false);
        assert!(access(&h.state).is_none(), "gone with the sheet");
    }

    #[test]
    fn a_redraw_keeps_the_sheet_on_its_output_when_the_pointer_left_it() {
        let mut h = harness(true);
        h.add_output("TEST-2", 1024, 768, Some((1024, 0)));
        h.dispatch();
        let outputs = h.state.scene.outputs().to_vec();
        let [one, two] = [0, 1].map(|i| reprisescene::output_rect(&outputs[i]).unwrap());
        let centre = |r: smithay::utils::Rectangle<i32, _>| {
            let c = r.loc + r.size.downscale(2);
            (f64::from(c.x), f64::from(c.y))
        };
        let (x, y) = centre(one);
        h.pointer_to(x, y);
        h.state.show_key_sheet();
        let rect = |h: &crate::harness::Harness| h.state.key_sheet.panel.as_ref().unwrap().rect;
        let shown = rect(&h);
        assert!(one.contains((shown.x, shown.y)), "{shown:?} on {one:?}");
        let (x, y) = centre(two);
        h.pointer_to(x, y);
        h.state.redraw_key_sheet();
        assert_eq!(rect(&h), shown, "it stays on its output");
    }

    #[test]
    fn another_key_takes_the_sheet_down_and_its_bind_runs() {
        let mut h = harness(true);
        h.key(KEY_LEFTMETA, true);
        h.run_for(80);
        assert!(h.state.key_sheet_shown());
        h.key(KEY_A, true);
        assert!(!h.state.key_sheet_shown());
        h.key(KEY_A, false);
        h.key(KEY_LEFTMETA, false);
        assert!(h.state.menus.is_empty(), "Super+A is no tap");
    }

    #[test]
    fn a_super_tap_still_opens_start_and_shows_no_sheet() {
        let mut h = harness(true);
        h.key(KEY_LEFTMETA, true);
        h.key(KEY_LEFTMETA, false);
        assert_eq!(h.state.menus.len(), 1, "the Start menu");
        h.run_for(80);
        assert!(!h.state.key_sheet_shown(), "the timer is gone");
    }

    #[test]
    fn turned_off_or_locked_holding_super_shows_nothing() {
        let mut h = harness(false);
        h.key(KEY_LEFTMETA, true);
        h.run_for(80);
        assert!(!h.state.key_sheet_shown(), "turned off");
        h.key(KEY_LEFTMETA, false);

        let mut h = harness(true);
        crate::lockview::lock(&mut h.state);
        h.key(KEY_LEFTMETA, true);
        h.run_for(80);
        assert!(!h.state.key_sheet_shown(), "locked");
    }
}
