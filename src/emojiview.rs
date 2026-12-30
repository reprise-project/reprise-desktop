//! The emoji picker as a panel on the menu layer. A pick is typed through a keymap with one key per
//! code point, then the seat's own keymap and modifiers come back; the clipboard is left alone.

use reprisekit::access::ROOT;
use reprisekit::controls::emojipicker::{self, EmojiPicker, Event, Hit, RECENT};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::emoji::{self, EmojiFont};
use reprisekit::keys::Key;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::{EditKey, Preedit};
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::rc::Rc;

use crate::caret::Editor;
use crate::compositor::{SceneOwner, State};
use crate::dialogview::DialogKey;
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

/// Key `i` (xkb keycode `i + 9`, evdev `i + 1`) types `chars[i]`.
pub fn keymap_source(chars: &[char]) -> String {
    use std::fmt::Write;
    let mut s = String::from("xkb_keymap {\nxkb_keycodes \"reprise-emoji\" {\n");
    let _ = writeln!(s, "minimum = 8;\nmaximum = {};", chars.len() + 9);
    for i in 0..chars.len() {
        let _ = writeln!(s, "<K{i}> = {};", i + 9);
    }
    s.push_str("};\nxkb_types \"reprise-emoji\" { include \"complete\" };\n");
    s.push_str("xkb_compatibility \"reprise-emoji\" { include \"complete\" };\n");
    s.push_str("xkb_symbols \"reprise-emoji\" {\n");
    for (i, c) in chars.iter().enumerate() {
        let _ = writeln!(s, "key <K{i}> {{ [ U{:04X} ] }};", u32::from(*c));
    }
    s.push_str("};\n};\n");
    s
}

/// `text`'s distinct chars, and the evdev code of each char of `text` on their [`keymap_source`].
pub fn keys_for(text: &str) -> (Vec<char>, Vec<u32>) {
    let mut chars: Vec<char> = Vec::new();
    let codes = text
        .chars()
        .map(|c| {
            let i = chars.iter().position(|&k| k == c).unwrap_or_else(|| {
                chars.push(c);
                chars.len() - 1
            });
            i as u32 + 1
        })
        .collect();
    (chars, codes)
}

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

    /// Through a keymap made for `text`; nothing is sent to a keyring prompt whose arm is shut.
    pub(crate) fn type_text(&mut self, text: &str) {
        // Before the keyring check and the keymap: the enter may rearm the keyring prompt.
        self.follow_client_keyboard();
        let keyboard = self.keyboard();
        if self.client_hearing_keys().is_none() || self.keyring_refuses_text() {
            return;
        }
        let (mask, _) = self.xkb_mask();
        let own = self.keymap_text();
        let (chars, codes) = keys_for(text);
        if let Err(e) = keyboard.set_keymap_from_string(self, keymap_source(&chars)) {
            log::warn!(
                "emoji picker: could not compile a keymap for {} characters: {e:?}",
                chars.len()
            );
            return;
        }
        self.tap_past_ime(codes.into_iter().map(|c| c + 8));
        if let Err(e) = keyboard.set_keymap_from_string(self, own) {
            log::warn!("emoji picker: could not restore the keymap: {e:?}");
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
    use crate::keys;
    use reprisekit::textedit::EditKey;
    use smithay::input::keyboard::{Keycode, xkb};

    #[test]
    fn each_char_gets_one_key_and_repeats_reuse_it() {
        let (chars, codes) = keys_for("👨\u{200d}👩\u{200d}👧");
        assert_eq!(chars, ['👨', '\u{200d}', '👩', '👧']);
        assert_eq!(codes, [1, 2, 3, 2, 4]);
    }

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
        for (code, c) in [(9, '😀'), (10, '\u{fe0f}')] {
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
        assert_eq!(c.side.keys, [(1, true), (1, false)]);
        let im = &m.side.ims[0];
        assert!(im.grab_keys.is_empty(), "the grab heard {:?}", im.grab_keys);
    }

    #[test]
    fn typing_an_emoji_gives_the_client_back_its_keymap_and_layout() {
        let (mut h, mut c) = crate::harness::Harness::on_second_layout();
        let seat = h.state.keymap_text();
        h.state.type_text("😀");
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(1, true), (1, false)]);
        assert_eq!(c.side.keymap_text(), seat);
        assert_eq!(h.layout_heard(&mut c), (1, 1, 1), "de, and the client hears it");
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
