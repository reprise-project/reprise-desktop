use reprisekit::classic::widgets::BUTTON_W;
use reprisekit::controls::combo::{Combo, ListItem};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::hotkey::{Chord, HotKey};
use reprisekit::controls::rowsdlg::{COMBO_H, EDIT_H, MARGIN, Rows};
use reprisekit::raster::Rect;

use repriseconf::keybind::NONE;

use crate::model::{ACTIONS, Shortcut, action_text, check_keys, check_program_keys, default_chord};
use reprisekit::tr;

pub const CLIENT: (i32, i32) = (330, 160);

const ROWS: Rows = Rows {
    client: CLIENT,
    label_w: 64,
};
const ROW_Y: [i32; 3] = [MARGIN, MARGIN + 28, MARGIN + 56];
const NOTE_Y: i32 = ROW_Y[2] + 28;
const CLEAR_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const KEYS_W: i32 = CLEAR_X - 6 - ROWS.field_x();

pub const KEYS: &str = "keys";
pub const CLEAR: &str = "clear";
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

fn hint() -> [String; 2] {
    [
        tr!(
            "shortcutdlg-press-the-keys-in-the-field",
            keys = reprisekit::keycap::shown_chord("Super+Shift+B")
        ),
        tr!(
            "shortcutdlg-backspace-or-clear-empties-it",
            backspace = reprisekit::keycap::shown_chord("Backspace")
        ),
    ]
}

/// The action list's ids: the compositor's actions, then "none", which
/// unbinds a default's chord. The combo shows each by [`action_text`].
fn choices() -> Vec<&'static str> {
    ACTIONS.iter().copied().chain([NONE]).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Accept(Shortcut),
    Cancel,
}

pub struct ShortcutDialog {
    pub form: Form,
    pub title: String,
    others: Vec<Shortcut>,
    program: bool,
}

impl ShortcutDialog {
    pub fn new(sc: Option<&Shortcut>, others: Vec<Shortcut>) -> ShortcutDialog {
        let (title, sc) = match sc {
            Some(sc) => (tr!("shortcutdlg-edit-shortcut"), sc.clone()),
            None => (
                tr!("shortcutdlg-add-shortcut"),
                Shortcut::new("", "terminal", ""),
            ),
        };
        let selected = (choices().iter())
            .position(|a| *a == sc.action)
            .unwrap_or(1);
        let mut items = vec![
            ROWS.label("keys_l", ROW_Y[0], &tr!("shortcutdlg-keys")),
            Item::new(
                KEYS,
                Rect::new(ROWS.field_x(), ROW_Y[0], KEYS_W, EDIT_H),
                Control::HotKey(HotKey::from_keys(&sc.keys)),
            ),
            Rows::button(
                CLEAR,
                CLEAR_X,
                ROW_Y[0] - 2,
                &tr!("shortcutdlg-clear"),
                false,
            ),
            ROWS.label("action_l", ROW_Y[1], &tr!("shortcutdlg-action")),
            Item::new(
                "action",
                ROWS.field(ROW_Y[1], COMBO_H),
                Control::Combo(Combo::with_items(
                    (choices().iter())
                        .map(|a| ListItem::new(action_text(a, None)))
                        .collect(),
                    selected,
                    8,
                )),
            ),
            ROWS.label("command_l", ROW_Y[2], &tr!("shortcutdlg-command")),
            ROWS.edit("command", ROW_Y[2], &sc.command, sc.action == "spawn"),
            Item::new(
                "note",
                Rect::new(MARGIN, NOTE_Y, ROWS.inner_w(), 2 * 13),
                Control::Lines(hint().to_vec()),
            ),
        ];
        items.extend(ROWS.ok_cancel(OK, CANCEL));
        let mut d = ShortcutDialog {
            form: Form::new(items),
            title,
            others,
            program: false,
        };
        d.sync();
        d
    }

    pub fn for_program(keys: &str, others: Vec<Shortcut>) -> ShortcutDialog {
        let mut d = ShortcutDialog::new(Some(&Shortcut::new(keys, "", "")), others);
        d.program = true;
        d.title = tr!("shortcutdlg-change-shortcut");
        if let Some(i) = d.form.item_mut("action") {
            i.control = Control::Combo(Combo::new(&[""], 0, 1));
        }
        for id in ["action_l", "action", "command_l"] {
            d.form.set_enabled(id, false);
        }
        d.sync();
        d
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(_) => {
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed(CLEAR) => {
                if let Some(h) = self.hotkey_mut() {
                    h.clear();
                }
                self.form.focus_id(KEYS);
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed(OK) | form::Event::Default => {
                if self.valid() {
                    Outcome::Accept(self.value())
                } else {
                    Outcome::None
                }
            }
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// While true, the compositor's own shortcuts reach the field as keys.
    pub fn capturing(&self) -> bool {
        self.form.focus().is_some() && self.form.focus() == self.form.index_of(KEYS)
    }

    pub fn value(&self) -> Shortcut {
        let action = self.action();
        Shortcut {
            keys: self.hotkey().map(HotKey::keys).unwrap_or_default(),
            command: if action == "spawn" {
                self.field("command").trim().to_string()
            } else {
                String::new()
            },
            action,
            stands_for: None,
        }
    }

    pub fn conflict(&self) -> Option<&Shortcut> {
        let chord = self.hotkey()?.value.as_ref()?;
        // A "none" row leaves its chord free.
        (self.others.iter())
            .filter(|o| o.action != NONE)
            .find(|o| Chord::parse(&o.keys).is_some_and(|c| c.same(chord)))
    }

    pub fn valid(&self) -> bool {
        let v = self.value();
        if self.program {
            return check_program_keys(&v.keys, "").is_ok() && self.conflict().is_none();
        }
        check_keys(&v.keys).is_ok()
            && self.conflict().is_none()
            && (v.action != "spawn" || !v.command.is_empty())
            && (v.action != NONE || default_chord(&v.keys))
    }

    /// The note's two lines: why the field refused a mouse trigger, the taken keys' owner, keys
    /// the compositor would refuse (or, for a program, never give it), or the hint.
    fn note(&self) -> [String; 2] {
        if let Some(r) = self.hotkey().and_then(|h| h.refused) {
            return [repriseconf::keybind::refusal(r), String::new()];
        }
        let shown = self
            .hotkey()
            .and_then(|h| h.value.as_ref())
            .map(Chord::shown)
            .unwrap_or_default();
        if let Some(o) = self.conflict() {
            // The name gets the second line: the longest default chord and name do not fit on one.
            let what = action_text(&o.action, Some(&o.command));
            return [
                tr!("shortcutdlg-already-used", shown = shown.to_string()),
                tr!("shortcutdlg-already-used-press", what = what.to_string()),
            ];
        }
        let keys = self.value().keys;
        let checked = if self.program {
            check_program_keys(&keys, &shown)
        } else {
            check_keys(&keys)
        };
        match checked {
            Err(why) if !keys.is_empty() => [why, String::new()],
            Ok(()) if !self.program && self.action() == NONE && !default_chord(&keys) => [
                tr!(
                    "shortcutdlg-only-default",
                    what = action_text(NONE, None).to_string()
                ),
                tr!("shortcutdlg-remove-a-shortcut-you-added-instead"),
            ],
            _ => hint(),
        }
    }

    fn sync(&mut self) {
        let spawn = self.action() == "spawn" && !self.program;
        let valid = self.valid();
        let has_keys = self.hotkey().is_some_and(|h| h.value.is_some());
        let note = self.note();
        self.form.set_enabled("command", spawn);
        self.form.set_lines("note", &note);
        let focus = self.form.focus();
        self.form.set_enabled(OK, valid);
        self.form.set_enabled(CLEAR, has_keys);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focus.is_some_and(|i| self.form.items[i].id == OK && !valid) {
            self.form.focus_edge(false);
        }
    }

    fn hotkey(&self) -> Option<&HotKey> {
        match self.form.item(KEYS).map(|i| &i.control) {
            Some(Control::HotKey(h)) => Some(h),
            _ => None,
        }
    }

    fn hotkey_mut(&mut self) -> Option<&mut HotKey> {
        match self.form.item_mut(KEYS).map(|i| &mut i.control) {
            Some(Control::HotKey(h)) => Some(h),
            _ => None,
        }
    }

    /// The picked action's id; empty for a program, whose combo lists no actions.
    fn action(&self) -> String {
        match self.form.item("action").map(|i| &i.control) {
            Some(Control::Combo(c)) if !self.program => choices()
                .get(c.selected)
                .map(|a| a.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn field(&self, id: &str) -> &str {
        self.form.edit_text(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::hotkey::{Mods, MouseInput};
    use reprisekit::textedit::EditKey;

    const SUPER_L: u32 = 0xffeb;
    const SHIFT_L: u32 = 0xffe1;

    fn typed(d: &mut ShortcutDialog, id: &str, text: &str) -> Outcome {
        d.form.focus_id(id);
        let ev = d.form.key(form::Key::Edit(EditKey::Insert(text.into())));
        d.event(ev)
    }

    /// Keys pressed in the keys field, in order, then let go in reverse:
    /// `(keysym, name)`, the modifiers first.
    fn chord(d: &mut ShortcutDialog, keys: &[(u32, &str)]) -> Outcome {
        d.form.focus_id(KEYS);
        let mut out = Outcome::None;
        for &(sym, name) in keys {
            if let Some(ev) = d.form.hotkey_key(sym, name, Mods::default(), true) {
                out = d.event(ev);
            }
        }
        for &(sym, name) in keys.iter().rev() {
            if let Some(ev) = d.form.hotkey_key(sym, name, Mods::default(), false) {
                d.event(ev);
            }
        }
        out
    }

    fn pick(d: &mut ShortcutDialog, action: &str) -> Outcome {
        if let Some(Control::Combo(c)) = d.form.item_mut("action").map(|i| &mut i.control) {
            c.selected = choices().iter().position(|a| *a == action).unwrap();
        }
        d.event(form::Event::Changed("action"))
    }

    fn enabled(d: &ShortcutDialog, id: &str) -> bool {
        match d.form.item(id).map(|i| &i.control) {
            Some(
                Control::Button { enabled, .. }
                | Control::Edit { enabled, .. }
                | Control::Label { enabled, .. },
            ) => *enabled,
            Some(Control::Combo(c)) => c.enabled,
            _ => false,
        }
    }

    fn note(d: &ShortcutDialog) -> Vec<String> {
        match d.form.item("note").map(|i| &i.control) {
            Some(Control::Lines(l)) => l.clone(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn add_starts_empty_with_ok_greyed_and_the_keys_field_focused() {
        let mut d = ShortcutDialog::new(None, Vec::new());
        assert_eq!(d.title, "Add Shortcut");
        assert_eq!(d.form.focus(), d.form.index_of(KEYS));
        assert!(d.capturing());
        assert!(!enabled(&d, OK));
        assert!(!enabled(&d, CLEAR), "nothing to clear");
        assert!(!enabled(&d, "command"), "terminal is no spawn");
        assert_eq!(d.event(form::Event::Default), Outcome::None);
    }

    #[test]
    fn the_action_list_shows_plain_names_and_keeps_ids() {
        let mut d = ShortcutDialog::new(None, Vec::new());
        let Some(Control::Combo(c)) = d.form.item("action").map(|i| &i.control) else {
            panic!("the action combo");
        };
        let rows: Vec<&str> = c.items.iter().map(|i| i.text.as_str()).collect();
        let plain: Vec<String> = choices().iter().map(|a| action_text(a, None)).collect();
        assert_eq!(rows, plain);
        let frame = rows
            .iter()
            .position(|r| *r == "Hide or show the frame")
            .unwrap();
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x6a, "j")]);
        if let Some(Control::Combo(c)) = d.form.item_mut("action").map(|i| &mut i.control) {
            c.selected = frame;
        }
        d.event(form::Event::Changed("action"));
        assert_eq!(
            d.event(form::Event::Pressed(OK)),
            Outcome::Accept(Shortcut::new("Super+j", "toggleframe", ""))
        );
    }

    #[test]
    fn a_pressed_chord_lights_ok_and_clear() {
        let mut d = ShortcutDialog::new(None, Vec::new());
        assert_eq!(
            chord(
                &mut d,
                &[(SUPER_L, "Super_L"), (SHIFT_L, "Shift_L"), (0x42, "b")]
            ),
            Outcome::Redraw
        );
        assert!(enabled(&d, OK));
        assert!(enabled(&d, CLEAR));
        assert_eq!(
            d.event(form::Event::Pressed(OK)),
            Outcome::Accept(Shortcut::new("Super+Shift+b", "terminal", ""))
        );
        d.form.focus_id(CLEAR);
        assert!(!d.capturing());
        d.event(form::Event::Pressed(CLEAR));
        assert_eq!(d.value().keys, "");
        assert!(d.capturing());
        assert!(!enabled(&d, OK));
        assert!(!enabled(&d, CLEAR));
    }

    #[test]
    fn keys_another_shortcut_has_grey_ok_and_say_whose_they_are() {
        let others = vec![
            Shortcut::new("Super+q", "close", ""),
            Shortcut::new("Alt+F4", "close", ""),
        ];
        let mut d = ShortcutDialog::new(None, others);
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x71, "q")]);
        assert_eq!(d.conflict().map(|o| o.keys.as_str()), Some("Super+q"));
        assert!(!enabled(&d, OK));
        assert_eq!(
            note(&d),
            [
                "Super+Q is already used for",
                "\"Close the window\". Press other keys."
            ]
        );
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x77, "w")]);
        assert!(d.conflict().is_none());
        assert!(enabled(&d, OK));
        assert_eq!(note(&d), hint());
    }

    #[test]
    fn a_taken_spawn_is_named_by_its_command() {
        let others = vec![Shortcut::new("Super+t", "spawn", "foot")];
        let mut d = ShortcutDialog::new(None, others);
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x74, "t")]);
        assert_eq!(
            note(&d),
            [
                "Super+T is already used for",
                "\"Run foot\". Press other keys."
            ]
        );
    }

    #[test]
    fn editing_a_row_is_no_conflict_with_itself() {
        let sc = Shortcut::new("Super+q", "close", "");
        let mut d = ShortcutDialog::new(Some(&sc), Vec::new());
        assert_eq!(d.title, "Edit Shortcut");
        assert_eq!(d.value(), sc);
        assert!(enabled(&d, OK));
        assert_eq!(d.event(form::Event::Cancel), Outcome::Cancel);
    }

    #[test]
    fn a_key_the_layout_does_not_name_says_so() {
        let sc = Shortcut::new("Super+NoSuchKey", "close", "");
        let d = ShortcutDialog::new(Some(&sc), Vec::new());
        assert!(!enabled(&d, OK));
        assert_eq!(
            note(&d)[0],
            "The key is not one the keyboard layout names, as in b, F5 or Return."
        );
    }

    #[test]
    fn spawn_enables_the_command_field_and_waits_for_it() {
        let mut d = ShortcutDialog::new(None, Vec::new());
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x74, "t")]);
        pick(&mut d, "spawn");
        assert!(enabled(&d, "command"));
        assert!(!enabled(&d, OK), "a spawn without a command");
        typed(&mut d, "command", "foot");
        assert!(enabled(&d, OK));
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::Accept(Shortcut::new("Super+t", "spawn", "foot"))
        );
        pick(&mut d, "close");
        assert!(!enabled(&d, "command"));
        assert_eq!(d.value(), Shortcut::new("Super+t", "close", ""));
    }

    #[test]
    fn none_unbinds_a_default_chord_and_only_a_default_chord() {
        let sc = Shortcut::new("Super+q", "close", "");
        let mut d = ShortcutDialog::new(Some(&sc), Vec::new());
        pick(&mut d, "none");
        assert!(!enabled(&d, "command"));
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::Accept(Shortcut::new("Super+q", "none", ""))
        );
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x78, "x")]);
        assert!(!enabled(&d, OK), "Super+x is no default");
        assert_eq!(
            note(&d)[0],
            "Only a default shortcut can be set to \"Nothing\"."
        );
        pick(&mut d, "lock");
        assert!(enabled(&d, OK));
        assert_eq!(note(&d), hint());
    }

    #[test]
    fn a_none_rows_keys_are_free_and_it_opens_on_none() {
        let none = Shortcut::new("Super+q", "none", "");
        let d = ShortcutDialog::new(Some(&none), Vec::new());
        assert_eq!(d.value(), none);
        let mut d = ShortcutDialog::new(None, vec![none]);
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x71, "q")]);
        assert!(d.conflict().is_none());
        assert!(enabled(&d, OK));
    }

    #[test]
    fn a_program_shortcut_edits_only_its_keys_and_may_have_none() {
        let mut d = ShortcutDialog::for_program("Pause", vec![Shortcut::new("Super+r", "run", "")]);
        assert_eq!(d.title, "Change Shortcut");
        assert!(!enabled(&d, "action"), "the action is the program's");
        for id in ["action_l", "command_l", "command"] {
            assert!(!enabled(&d, id), "{id} is greyed");
        }
        assert!(d.valid());
        assert!(enabled(&d, CLEAR));
        d.event(form::Event::Pressed(CLEAR));
        assert_eq!(d.value().keys, "");
        assert!(d.valid());
        assert!(enabled(&d, OK));
        assert!(!enabled(&d, CLEAR), "nothing left to clear");
        chord(&mut d, &[(SUPER_L, "Super_L"), (0x72, "r")]);
        assert!(!d.valid());
    }

    /// A program never gets a chord of modifiers alone or keys the desktop
    /// keeps: the compositor would leave either unassigned.
    #[test]
    fn a_program_shortcut_refuses_modifiers_alone_and_kept_keys() {
        const CTRL_L: u32 = 0xffe3;
        const ALT_L: u32 = 0xffe9;
        let mut d = ShortcutDialog::for_program("", Vec::new());
        chord(&mut d, &[(CTRL_L, "Control_L"), (SHIFT_L, "Shift_L")]);
        assert_eq!(d.value().keys, "Ctrl+Shift_L");
        assert!(!d.valid());
        assert!(!enabled(&d, OK));
        assert_eq!(
            note(&d)[0],
            "A program shortcut ends in a key that is not a modifier."
        );
        chord(
            &mut d,
            &[(CTRL_L, "Control_L"), (ALT_L, "Alt_L"), (0xffbe, "F1")],
        );
        assert_eq!(d.value().keys, "Ctrl+Alt+F1");
        assert!(!d.valid());
        assert_eq!(note(&d)[0], "Ctrl+Alt+F1 is kept by the desktop.");
        let mut d = ShortcutDialog::new(None, Vec::new());
        chord(&mut d, &[(CTRL_L, "Control_L"), (SHIFT_L, "Shift_L")]);
        assert!(d.valid(), "a bind of modifiers alone fires on release");
    }

    #[test]
    #[ignore = "writes a preview PNG"]
    fn preview() {
        use reprisekit::raster::{Canvas, write_preview};
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let others = vec![Shortcut::new("Super+q", "close", "")];
        let mut out = Canvas::new((CLIENT.0 * 2 + 8) as u32, CLIENT.1 as u32);
        out.fill_rect(out.bounds(), theme.colors.background);
        for (k, x) in [0, CLIENT.0 + 8].into_iter().enumerate() {
            let mut d = ShortcutDialog::new(None, others.clone());
            if k == 0 {
                d.form
                    .hotkey_key(0xffe3, "Control_L", Mods::default(), true);
            } else {
                chord(&mut d, &[(SUPER_L, "Super_L"), (0x71, "q")]);
            }
            d.form.caret = true;
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            form::draw(&mut c, &text, &theme.paint(), &d.form, true, 11);
            out.blit_canvas(x, 0, &c);
        }
        write_preview(&out, "shortcut-dialog.png");
    }

    fn mouse(d: &mut ShortcutDialog, input: MouseInput, held: Mods) -> Option<Outcome> {
        d.form.focus_id(KEYS);
        let r = d.form.rect(KEYS).expect("the keys field");
        let ev = d.form.hotkey_mouse(input, held, (r.x + 1, r.y + 1))?;
        Some(d.event(ev))
    }

    const SUPER_CTRL: Mods = Mods {
        logo: true,
        ctrl: true,
        alt: false,
        shift: false,
    };

    #[test]
    fn a_wheel_notch_with_modifiers_binds_and_shows_by_name() {
        let mut d = ShortcutDialog::new(None, Vec::new());
        assert_eq!(
            mouse(&mut d, MouseInput::Wheel(0, -120), SUPER_CTRL),
            Some(Outcome::Redraw)
        );
        assert_eq!(d.value().keys, "Super+Ctrl+WheelUp");
        assert!(enabled(&d, OK));
        let Some(Control::HotKey(h)) = d.form.item(KEYS).map(|i| &i.control) else {
            panic!("the keys field");
        };
        assert_eq!(h.shown(false), "Super+Ctrl+Wheel Up");
        assert_eq!(
            d.event(form::Event::Pressed(OK)),
            Outcome::Accept(Shortcut::new("Super+Ctrl+WheelUp", "terminal", ""))
        );
    }

    #[test]
    fn a_default_mouse_chord_is_taken_under_any_spelling() {
        let others = vec![Shortcut::new("Super+Ctrl+WheelDown", "desktop-next", "")];
        let mut d = ShortcutDialog::new(None, others);
        mouse(&mut d, MouseInput::Wheel(0, 120), SUPER_CTRL);
        assert!(d.conflict().is_some());
        assert_eq!(
            note(&d),
            [
                "Super+Ctrl+Wheel Down is already used for",
                "\"Next desktop\". Press other keys."
            ]
        );
    }

    #[test]
    fn a_plain_wheel_or_a_left_or_right_click_says_why_it_does_not_bind() {
        let mut d = ShortcutDialog::new(None, Vec::new());
        mouse(&mut d, MouseInput::Wheel(0, 120), Mods::default());
        assert_eq!(
            note(&d),
            ["Hold a modifier with the wheel or a mouse button.", ""]
        );
        assert_eq!(d.value().keys, "");
        assert_eq!(
            mouse(&mut d, MouseInput::Press(0x110), Mods::default()),
            None,
            "a plain left click is a click on the dialog"
        );
        mouse(&mut d, MouseInput::Press(0x111), SUPER_CTRL);
        assert_eq!(
            note(&d),
            ["The left and right buttons never start a shortcut.", ""]
        );
        mouse(&mut d, MouseInput::Press(0x113), SUPER_CTRL);
        assert_eq!(d.value().keys, "Super+Ctrl+Back");
        assert_eq!(note(&d), hint(), "a bound chord drops the refusal");
    }

    #[test]
    fn a_program_shortcut_takes_no_mouse_chord() {
        let mut d = ShortcutDialog::for_program("", Vec::new());
        mouse(&mut d, MouseInput::Press(0x113), SUPER_CTRL);
        assert_eq!(d.value().keys, "Super+Ctrl+Back");
        assert!(!d.valid());
        assert_eq!(
            note(&d),
            ["A program shortcut ends in a key, not the mouse.", ""]
        );
    }

    #[test]
    fn everything_sits_inside_the_client() {
        let d = ShortcutDialog::new(None, Vec::new());
        let c = Rect::new(0, 0, CLIENT.0, CLIENT.1);
        for i in &d.form.items {
            let r = i.rect;
            assert!(
                r.x >= 0 && r.y >= 0 && r.right() <= c.right() && r.bottom() <= c.bottom(),
                "{} at {r:?}",
                i.id
            );
        }
        assert_eq!(d.form.item(KEYS).unwrap().rect, Rect::new(80, 12, 157, 20));
        assert_eq!(d.form.item(CLEAR).unwrap().rect, Rect::new(243, 10, 75, 23));
        assert_eq!(d.form.item(OK).unwrap().rect, Rect::new(162, 125, 75, 23));
        assert_eq!(
            d.form.item(CANCEL).unwrap().rect,
            Rect::new(243, 125, 75, 23)
        );
    }
}
