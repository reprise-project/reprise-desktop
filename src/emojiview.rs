//! The emoji picker as a panel on the menu layer. A pick goes to a client's field as an input
//! method's text, elsewhere as a key made for each code point; the clipboard is left alone.

use reprisekit::access::ROOT;
use reprisekit::controls::emojipicker::{self, EmojiPicker, Event, Hit, RECENT};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::emoji::{self, EmojiFont};
use reprisekit::keys::Key;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{EditKey, Preedit};
use reprisekit::theme::Theme;
use reprisekit::tr;
use smithay::input::keyboard::xkb;
use std::rc::Rc;

use crate::caret::Editor;
use crate::compositor::{SceneOwner, State};
use crate::dialogview::DialogKey;
use crate::keyboard::XkbMask;
use crate::keyroute::KeyRoute;
use crate::panels::{Flyout, Panels, Picker, PickerModel};
use crate::raster::{Canvas, Rect};

#[derive(Default)]
pub struct Emoji {
    font: Option<Option<Rc<EmojiFont>>>,
    catalog: Vec<&'static emoji::Emoji>,
    recent: Vec<&'static str>,
}

impl Emoji {
    fn font(&self) -> Option<&EmojiFont> {
        self.font.as_ref().and_then(Option::as_deref)
    }

    fn load(&mut self) {
        if self.font.is_none() {
            let font = EmojiFont::shared();
            if font.is_none() {
                log::warn!("no colour emoji font found; the picker draws emoji as text");
            }
            self.catalog = emoji::catalog(font.as_deref());
            self.font = Some(font);
        }
    }

    fn used(&mut self, emoji: &'static str) {
        self.recent.retain(|&e| e != emoji);
        self.recent.insert(0, emoji);
        self.recent.truncate(RECENT);
    }
}

impl PickerModel for EmojiPicker {
    const PICKER: Picker = Picker::Emoji;
    const EDITOR: Editor = Editor::EmojiView;
    const OWNER: SceneOwner = SceneOwner::EmojiView;

    fn flyout(panels: &mut Panels) -> &mut Option<Flyout<Self>> {
        &mut panels.emojiview
    }

    fn size(&self, cm: &ControlMetrics) -> (i32, i32) {
        (emojipicker::width(cm), emojipicker::layout(cm).height)
    }

    fn draw(&self, s: &State, theme: &Theme, text: &TextRenderer, p: Option<&Preedit>) -> Canvas {
        emojipicker::draw(theme, text, s.panels.emoji.font(), self, s.caret.on, p)
    }
}

/// None for a key the picker does not use.
fn key_of(k: &DialogKey) -> Option<Key> {
    k.panel_key(|k| !matches!(k, Key::Home | Key::End | Key::Space | Key::Menu))
}

/// The xkb codes from Q to the bracket keys. Chromium tells a page which key gave a character, and
/// code 9 is Escape.
const ROW: std::ops::Range<u32> = 24..36;

/// A key of [`ROW`] types each of `chars`.
fn keymap_source(chars: &[char]) -> String {
    use std::fmt::Write;
    let mut s = String::from("xkb_keymap {\nxkb_keycodes \"reprise-emoji\" {\n");
    let _ = writeln!(s, "minimum = 8;\nmaximum = {};", ROW.end);
    for (code, _) in ROW.zip(chars) {
        let _ = writeln!(s, "<K{code}> = {code};");
    }
    s.push_str("};\nxkb_types \"reprise-emoji\" { include \"complete\" };\n");
    s.push_str("xkb_compatibility \"reprise-emoji\" { include \"complete\" };\n");
    s.push_str("xkb_symbols \"reprise-emoji\" {\n");
    for (code, c) in ROW.zip(chars) {
        let _ = writeln!(s, "key <K{code}> {{ [ U{:04X} ] }};", u32::from(*c));
    }
    s.push_str("};\n};\n");
    s
}

/// The xkb codes past the main keys that every layout leaves empty.
pub const X11_CODES: [u8; 9] = [120, 149, 154, 168, 178, 183, 184, 222, 230];

impl State {
    pub fn toggle_emoji(&mut self) {
        if self.panels.emojiview.is_some() || self.panels.waits_for(Picker::Emoji) {
            self.close_picker::<EmojiPicker>();
            return;
        }
        if !self.desktop_locked() {
            self.open_at_caret(Picker::Emoji);
        }
    }

    pub(crate) fn open_emoji(&mut self, anchor: Option<Rect>) {
        if self.desktop_locked() {
            return;
        }
        self.panels.emoji.load();
        let emoji = &self.panels.emoji;
        let recent = emoji.recent.iter().filter_map(|e| emoji::get(e)).collect();
        let model = EmojiPicker::new(recent, emoji.catalog.clone());
        self.show_picker(model, anchor, self.picker_output(anchor));
    }

    pub fn emoji_key(&mut self, k: &DialogKey) {
        let Some(key) = key_of(k) else {
            return;
        };
        if let Key::Edit(e) = &key {
            self.clip_edit_key(e);
        }
        let Some(v) = self.panels.emojiview.as_mut() else {
            return;
        };
        let event = v.model.key(key);
        self.restart_caret();
        self.apply_emoji(event);
    }

    pub fn emoji_paste(&mut self, text: &str) {
        if let Some(v) = self.panels.emojiview.as_mut() {
            v.model.paste(text);
            self.redraw_picker::<EmojiPicker>();
        }
    }

    pub fn emoji_hit(&self, lx: f64, ly: f64) -> Hit {
        self.panels.emojiview.as_ref().map_or(Hit::Panel, |v| {
            let (x, y) = v.local(lx, ly);
            emojipicker::hit(&v.model, x, y, &self.config.theme.controls())
        })
    }

    pub fn emoji_clicked(&mut self, hit: Hit) {
        let Some(v) = self.panels.emojiview.as_mut() else {
            return;
        };
        let event = v.model.click(hit);
        self.hold_picker_bar::<EmojiPicker>();
        self.restart_caret();
        self.apply_emoji(event);
    }

    /// `discrete` in 120ths of a notch, down positive; `continuous` from a source without notches.
    pub fn emoji_wheel(&mut self, discrete: i32, continuous: f64) {
        let notches = self.panels.wheel.notches(discrete, continuous);
        if notches == 0 {
            return;
        }
        if let Some(v) = self.panels.emojiview.as_mut() {
            v.model.scroll(i64::from(notches));
            self.redraw_picker::<EmojiPicker>();
        }
    }

    fn apply_emoji(&mut self, event: Event) {
        match event {
            Event::None => self.redraw_picker::<EmojiPicker>(),
            Event::Pick(emoji) => {
                self.close_picker::<EmojiPicker>();
                self.panels.emoji.used(emoji);
                if !self.pick_into_own_field(EditKey::Insert(emoji.into())) {
                    self.type_text(emoji);
                }
            }
            Event::Close => self.close_picker::<EmojiPicker>(),
        }
    }

    /// False when no field of ours has the keyboard. One that [`State::dialog_takes_picks`] refuses
    /// swallows the pick.
    pub(crate) fn pick_into_own_field(&mut self, pick: EditKey) -> bool {
        let KeyRoute::Field(editor) = self.field_letter_route() else {
            return false;
        };
        if editor != Editor::Dialog || self.dialog_takes_picks() {
            self.field_edits(editor, vec![pick]);
        }
        true
    }

    /// Whether the emoji picker and the clipboard history open over the dialog with the keyboard:
    /// for a field of a plain dialog that shows its text, never over a consent form.
    pub(crate) fn dialog_takes_picks(&self) -> bool {
        let edit = self.dialogs.views.last().and_then(|v| v.dialog.focused_edit());
        let shows = edit.is_some_and(|e| e.copy_text().is_some());
        shows && !self.dialog_is_modal() && !self.consent_form_has_keyboard()
    }

    /// To the client with the keyboard, unless that is a keyring prompt whose arm is shut. `text`
    /// waits while a client that only now got the keyboard back turns its field on again.
    pub(crate) fn type_text(&mut self, text: &str) {
        let back = self.keyboard().is_withheld();
        // Before the keyring check and the keymap: the enter may rearm the keyring prompt.
        self.follow_client_keyboard();
        if back
            && self.client_hearing_keys().is_some()
            && !self.keyring_refuses_text()
            && let Some((_, owed)) = &mut self.ime.owed
        {
            owed.push_str(text);
            return;
        }
        self.send_owed();
        self.send_text(text);
    }

    /// What waits for the program goes out: its field is on, or a key or a press comes next.
    pub(crate) fn send_owed(&mut self) {
        if self.ime.paste.take().is_some() {
            self.press_paste();
        }
        if let Some((_, text)) = self.ime.owed.take_if(|(_, text)| !text.is_empty()) {
            self.send_text(&text);
        }
    }

    fn send_text(&mut self, text: &str) {
        let keyboard = self.keyboard();
        let Some(client) = self.client_hearing_keys().filter(|_| !self.keyring_refuses_text())
        else {
            return;
        };
        let chars: Vec<char> = text.chars().collect();
        if self.is_x11(&client) {
            return self.type_to_x11(&chars);
        }
        // `commit_string` holds 4000 bytes and no NUL.
        let keys = text.len() > 4000 || text.contains(char::is_control);
        if !(keys || self.client_is_terminal() || self.keys_go_to_a_constrained_pointer())
            && self.commit_to_client(text)
        {
            return;
        }
        let (mask, _) = self.xkb_mask();
        let own = self.keymap_text();
        for part in chars.chunks(ROW.len()) {
            if let Err(e) = keyboard.set_keymap_from_string(self, keymap_source(part)) {
                log::warn!("could not compile a keymap for {} characters: {e:?}", part.len());
                break;
            }
            self.tap_past_ime(ROW.take(part.len()));
        }
        if let Err(e) = keyboard.set_keymap_from_string(self, own) {
            log::warn!("emoji picker: could not restore the keymap: {e:?}");
        }
        self.set_xkb_mask(mask);
    }

    /// Through the X server's own mapping, where the keys stay: an X11 program looks a key up as it
    /// reads the press, when a keymap for `chars` would be gone again.
    fn type_to_x11(&mut self, chars: &[char]) {
        self.vk_restore();
        let (mask, _) = self.xkb_mask();
        // Without Caps Lock or a held Shift or Ctrl.
        self.set_xkb_mask(XkbMask { depressed: 0, latched: 0, locked: 0, ..mask });
        for part in chars.chunks(X11_CODES.len()) {
            let made = &mut self.key_input.x11_keys;
            let keys = part.iter().map(|&c| {
                let at = made.iter().position(|k| k.1 == c).unwrap_or(0);
                made[at..].rotate_left(1);
                let key = &mut made[X11_CODES.len() - 1];
                key.1 = c;
                (key.0, xkb::utf32_to_keysym(c.into()).raw())
            });
            let keys: Vec<(u8, u32)> = keys.collect();
            // A keymap that Xwayland has not read yet would take the keys away again.
            let _ = self.dh.flush_clients();
            let Some(wm) = &self.xwayland.wm else {
                break;
            };
            if let Err(e) = wm.map_keys(&keys) {
                log::warn!("could not give the X server {} characters: {e}", keys.len());
                break;
            }
            self.tap_past_ime(keys.iter().map(|k| k.0.into()));
        }
        self.set_xkb_mask(mask);
    }

    pub fn emoji_access(&self) -> Option<reprisekit::access::Tree> {
        let v = self.panels.emojiview.as_ref()?;
        let (px, cm) = (self.config.theme.fonts.size_px, self.config.theme.controls());
        let mut tree = v.access_root(&tr!("dlg-emoji-title"), &cm);
        let focus = emojipicker::access(&v.model, &self.text, px, &mut tree, ROOT, &cm);
        tree.set_focus(focus);
        Some(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use crate::harness::keys::{KEY_LEFTSHIFT, KEY_Q};
    use crate::harness::x11::{await_x, x_once};
    use crate::keys;
    use reprisekit::textedit::EditKey;
    use smithay::input::keyboard::Keycode;

    #[test]
    fn the_keymap_maps_each_key_to_its_unicode_keysym_and_compiles() {
        let src = keymap_source(&['😀', '\u{fe0f}']);
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let km = xkb::Keymap::new_from_string(
            &ctx,
            src,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("the keymap compiles");
        for (code, c) in [(24, '😀'), (25, '\u{fe0f}')] {
            let syms = km.key_get_syms_by_level(Keycode::new(code), 0, 0);
            let typed: Vec<u32> = syms.iter().map(|&s| xkb::keysym_to_utf32(s)).collect();
            assert_eq!(typed, [c as u32], "key {code}");
        }
    }

    #[test]
    fn an_emoji_typed_under_an_input_methods_grab_reaches_the_client_alone() {
        let (mut h, mut c, _) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let mut m = h.grabbing_input_method();
        h.roundtrip(&mut c);
        c.side.keys.clear();
        h.state.type_text("😀");
        h.roundtrip(&mut c);
        h.roundtrip(&mut m);
        assert_eq!(c.side.keys, [(KEY_Q, true), (KEY_Q, false)]);
        let im = &m.side.ims[0];
        assert!(im.grab_keys.is_empty(), "the grab heard {:?}", im.grab_keys);
    }

    #[test]
    fn typing_an_emoji_gives_the_client_back_its_keymap_and_layout() {
        let (mut h, mut c) = crate::harness::Harness::on_second_layout();
        let seat = h.state.keymap_text();
        h.state.type_text("😀");
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(KEY_Q, true), (KEY_Q, false)]);
        assert_eq!(c.side.keymap_text(), seat);
        assert_eq!(h.layout_heard(&mut c), (1, 1, 1), "de, and the client hears it");
    }

    #[test]
    fn an_x11_program_reads_what_was_typed_long_after_it() {
        use x11rb::protocol::{
            Event,
            xproto::{ConnectionExt as _, EventMask},
        };
        type Way = fn(&mut Harness);
        // As squeekboard and wtype make theirs: only the keys used, from the first code on.
        const NO_MODIFIERS: &str = "xkb_keymap {
            xkb_keycodes { <A> = 9; <B> = 10; };
            xkb_types { include \"complete\" };
            xkb_compat { include \"complete\" };
            xkb_symbols { key <A> { [ BackSpace ] }; key <B> { [ a ] }; };
        };";
        fn on_screen(h: &mut Harness) {
            let mut v = h.connect();
            let vk = v.virtual_keyboard_with(NO_MODIFIERS);
            for code in [1, 2] {
                v.vk_key(vk, code, true);
                v.vk_key(vk, code, false);
            }
            h.roundtrip(&mut v);
        }
        fn picks(h: &mut Harness) {
            h.key(KEY_LEFTSHIFT, true);
            h.state.type_text("☀\u{fe0f}");
            (0..X11_CODES.len()).for_each(|_| h.state.type_text("é"));
        }
        fn both(h: &mut Harness) {
            on_screen(h);
            h.state.type_text("☀");
        }
        fn paste(h: &mut Harness) {
            h.state.send_paste();
            // Its answer to a ping that a moving pointer sent.
            let xid = h.x11_id(h.state.focused.unwrap());
            h.state.x11_pong(xid);
            assert!(h.state.ime.paste.is_some(), "the paste waits");
        }
        fn hastened(h: &mut Harness) {
            paste(h);
            h.tap_key(crate::harness::keys::KEY_A);
        }
        let mut picked = vec![keys::KEY_Shift_L, 0x0100_2600, 0x0100_fe0f];
        picked.resize(3 + X11_CODES.len(), 0xe9);
        // After the pick the layout's keymap is back, and the first codes are Escape and 1 in it.
        let after = vec![keys::KEY_Escape, keys::KEY_1, 0x0100_2600];
        let pasted = vec![keys::KEY_Control_L, keys::KEY_v];
        let ways: [(&str, Vec<u32>, Way); 5] = [
            ("an on-screen keyboard", vec![keys::KEY_BackSpace, keys::KEY_a], on_screen),
            ("a pick right after it", after, both),
            ("picks with Shift held", picked, picks),
            ("a paste", pasted.clone(), paste),
            ("a key right after a paste", [pasted, vec![keys::KEY_a]].concat(), hastened),
        ];
        for (what, typed, enter) in ways {
            let (mut h, mut c, _) = Harness::new().screen_and_window("test.app", 300, 200);
            let own = c.side.keymap_text();
            let x = h.connect_x11();
            h.focus_x11(&x, EventMask::KEY_PRESS);
            enter(&mut h);
            let n = typed.len();
            let read = x_once(&mut h, &x, move |c| {
                let press = |e: &Event| match e {
                    Event::KeyPress(k) => Some((k.detail, u16::from(k.state))),
                    _ => None,
                };
                let presses: Vec<_> = (0..n).map(|_| await_x(c, press)).collect();
                let sym =
                    |code| c.get_keyboard_mapping(code, 1).unwrap().reply().unwrap().keysyms[0];
                presses.into_iter().map(|(code, mods)| (sym(code), mods)).collect::<Vec<_>>()
            });
            let mods = |k| if [keys::KEY_Control_L, keys::KEY_v].contains(&k) { 4 } else { 0 };
            let typed: Vec<_> = typed.into_iter().map(|k| (k, mods(k))).collect();
            assert_eq!(read, typed, "{what}");
            h.roundtrip(&mut c);
            assert_eq!(c.side.keymap_text(), own, "{what}: a Wayland client");
        }
    }

    #[test]
    fn a_pick_moves_to_the_front_of_the_recent_ones() {
        let mut e = Emoji::default();
        e.used("😀");
        e.used("👍");
        e.used("😀");
        assert_eq!(e.recent, ["😀", "👍"]);
        let many: Vec<&'static str> =
            emoji::catalog(None).iter().take(RECENT + 5).map(|e| e.as_str()).collect();
        for m in &many {
            e.used(m);
        }
        assert_eq!(e.recent.len(), RECENT);
        assert_eq!(e.recent[0], many[RECENT + 4]);
    }

    #[test]
    fn the_arrows_pages_and_tab_win_over_the_filters_edit_key() {
        let press = |sym: u32| DialogKey {
            syms: vec![sym],
            mods: 0,
            edit: Some(EditKey::Insert("x".into())),
        };
        assert_eq!(key_of(&press(keys::KEY_KP_Page_Down)), Some(Key::PageDown));
        assert_eq!(key_of(&press(keys::KEY_Tab)), Some(Key::Tab { back: false }));
        for field in [keys::KEY_x, keys::KEY_space, keys::KEY_Home, keys::KEY_Menu] {
            assert_eq!(key_of(&press(field)), Some(Key::Edit(EditKey::Insert("x".into()))));
        }
    }
}
