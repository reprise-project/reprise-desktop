//! The clipboard history popup: one `reprisekit::controls::cliphistory` panel on the menu layer, at
//! the text caret when the focused client reports one ([`State::open_at_caret`]). A pick puts the
//! entry back on the clipboard and sends the focused window its paste key: Ctrl+V, or Ctrl+Shift+V
//! for an app id in `[clipboard] terminal_apps`.

use std::time::Duration;

use reprisekit::access::ROOT;
use reprisekit::controls::cliphistory::{self, ClipHistory, Event, Hit, Row};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::keys::Key;
use reprisekit::text::TextRenderer;
use reprisekit::textedit::Preedit;
use reprisekit::theme::Theme;
use reprisekit::tr;
use smithay::backend::input::KeyState;
use smithay::input::keyboard::{Keycode, xkb};

use crate::caret::Editor;
use crate::compositor::{SceneOwner, State};
use crate::dialogview::DialogKey;
use crate::eis::evdev_key;
use crate::keyboard::XkbMask;
use crate::keyfilter::xkb_mask;
use crate::keys;
use crate::panels::{Flyout, Panels, Picker, PickerModel};
use crate::raster::{Canvas, Rect};
use crate::textedit::EditKey;
use crate::window::WindowId;

impl PickerModel for ClipHistory {
    const PICKER: Picker = Picker::Clip;
    const EDITOR: Editor = Editor::ClipView;
    const OWNER: SceneOwner = SceneOwner::ClipView;

    fn flyout(panels: &mut Panels) -> &mut Option<Flyout<Self>> {
        &mut panels.clipview
    }

    fn size(&self, cm: &ControlMetrics) -> (i32, i32) {
        (cliphistory::width(cm), cliphistory::layout(self, cm).height)
    }

    fn draw(&self, s: &State, theme: &Theme, text: &TextRenderer, p: Option<&Preedit>) -> Canvas {
        cliphistory::draw(theme, text, self, s.caret.on, p)
    }
}

/// Shrunk to fit an image row's picture; the row centres it.
fn row_picture(thumb: &Canvas, theme: &Theme, scale: i32) -> Canvas {
    let (w, h) = cliphistory::picture_px(&theme.controls());
    let size = ((w * scale) as u32, (h * scale) as u32);
    let (w, h) = reprisekit::raster::fit_size(thumb.width, thumb.height, size);
    thumb.resample_box(w, h)
}

/// A press the filter caught; None for a key the popup does not use.
fn key_of(k: &DialogKey) -> Option<Key> {
    use Key::{Down, Enter, Escape, PageDown, PageUp, Up};
    // Shift+Delete, which cuts in a text field.
    if k.edit == Some(EditKey::Cut)
        && (k.syms.iter()).any(|s| matches!(*s, keys::KEY_Delete | keys::KEY_KP_Delete))
    {
        return Some(Key::Edit(EditKey::Delete { word: false }));
    }
    k.panel_key(|k| matches!(k, Up | Down | PageUp | PageDown | Enter | Escape))
}

/// Wine takes a new clipboard over on a thread of its own, and nothing in X tells when.
const X11_PASTE_WAIT: Duration = Duration::from_millis(100);

/// evdev's code for the V key, for a layout without a v.
const EVDEV_V: u32 = 47;

impl State {
    /// Does nothing with the history off or under the lock.
    pub fn toggle_clipview(&mut self) {
        if self.panels.clipview.is_some() || self.panels.waits_for(Picker::Clip) {
            self.close_picker::<ClipHistory>();
            return;
        }
        if !self.desktop_locked() && self.config.clipboard.history {
            self.open_at_caret(Picker::Clip);
        }
    }

    pub(crate) fn open_clipview(&mut self, anchor: Option<Rect>) {
        if self.desktop_locked() || !self.config.clipboard.history {
            return;
        }
        let out = self.picker_output(anchor);
        let target = self.target_at(out.as_ref());
        let theme = &self.config.theme;
        let (room, px) = (cliphistory::label_w(&theme.controls()), theme.fonts.size_px);
        let fits = |label: &str| self.text.measure(label, false, px) <= room;
        let rows = (self.panels.history.history.labelled(fits).into_iter())
            .map(|(e, label)| Row {
                id: e.id,
                label,
                searched: e.kind.searched(),
                icon: e.thumb.as_ref().map(|t| row_picture(t, theme, target.scale())),
                image: matches!(e.kind, crate::cliphistory::Kind::Image { .. }),
            })
            .collect();
        self.show_picker(ClipHistory::new(rows), anchor, out);
        self.refresh_thumbs();
    }

    pub fn clipview_key(&mut self, k: &DialogKey) {
        let Some(key) = key_of(k) else {
            return;
        };
        // Paste asks for the clipboard's text, which lands back here through `clipview_paste`.
        if let Key::Edit(e) = &key {
            self.clip_edit_key(e);
        }
        let Some(v) = self.panels.clipview.as_mut() else {
            return;
        };
        let event = v.model.key(key);
        self.restart_caret();
        self.apply_clipview(event);
    }

    pub fn clipview_paste(&mut self, text: &str) {
        if let Some(v) = self.panels.clipview.as_mut() {
            v.model.paste(text);
            self.redraw_picker::<ClipHistory>();
        }
    }

    pub fn clipview_hit(&self, lx: f64, ly: f64) -> Hit {
        self.panels.clipview.as_ref().map_or(Hit::Panel, |v| {
            let (x, y) = v.local(lx, ly);
            cliphistory::hit(&v.model, x, y, &self.config.theme.controls())
        })
    }

    pub fn clipview_clicked(&mut self, hit: Hit) {
        let Some(v) = self.panels.clipview.as_mut() else {
            return;
        };
        let event = v.model.click(hit);
        self.hold_picker_bar::<ClipHistory>();
        self.restart_caret();
        self.apply_clipview(event);
    }

    /// `discrete` is in 120ths of a notch, down positive; `continuous` from a source without
    /// notches.
    pub fn clipview_wheel(&mut self, discrete: i32, continuous: f64) {
        let rows = self.panels.wheel.lines(discrete, continuous);
        let Some(v) = self.panels.clipview.as_mut() else {
            return;
        };
        if rows != 0 && v.model.wheel(rows) {
            self.redraw_picker::<ClipHistory>();
        }
    }

    fn apply_clipview(&mut self, event: Event) {
        match event {
            Event::None => self.redraw_picker::<ClipHistory>(),
            Event::Remove(id) => {
                self.panels.history.history.remove(id);
                self.redraw_picker::<ClipHistory>();
            }
            Event::Pick(id) => {
                self.close_picker::<ClipHistory>();
                self.pick_clip(id);
            }
            Event::Close => self.close_picker::<ClipHistory>(),
        }
    }

    pub fn clip_thumb_ready(&mut self, id: u64, thumb: &Canvas) {
        if let Some(v) = self.panels.clipview.as_mut() {
            let icon = row_picture(thumb, &self.config.theme, v.target.scale());
            v.model.set_icon(id, icon);
            self.redraw_picker::<ClipHistory>();
        }
    }

    /// The selection change records the entry again, which moves it to the top.
    fn pick_clip(&mut self, id: u64) {
        if self.clip_offer_entry(id) && !self.pick_into_own_field(EditKey::Paste) {
            self.send_paste();
        }
    }

    fn focused_is_terminal(&self) -> bool {
        if self.layers_shell.focused.is_some() {
            return false;
        }
        self.focused
            .and_then(|w| self.win(w))
            .is_some_and(|w| self.config.clipboard.terminal_apps.contains(&w.app_id()))
    }

    /// The paste key for the focused client, once a Wayland one has answered a ping: Qt drops a key
    /// that comes before its window has the focus back.
    pub(crate) fn send_paste(&mut self) {
        // Before the keyring check and the mask: the enter may rearm the keyring prompt.
        self.follow_client_keyboard();
        let Some(client) = self.client_hearing_keys().filter(|_| !self.keyring_refuses_text())
        else {
            return;
        };
        let Some(w) = self.window_for_surface(&client) else {
            return self.press_paste();
        };
        self.ime.paste = Some(w);
        if self.is_x11(&client) {
            crate::timers::once(&self.handle, X11_PASTE_WAIT, move |s| s.paste_into(&[w]));
        } else {
            self.ping(w);
        }
    }

    /// The paste that waits for one of `windows` goes out.
    pub(crate) fn paste_into(&mut self, windows: &[WindowId]) {
        if self.ime.paste.take_if(|w| windows.contains(w)).is_some() {
            self.press_paste();
        }
    }

    /// Past any input method; the client has the keyboard's real modifiers back after it.
    pub(crate) fn press_paste(&mut self) {
        if self.client_hearing_keys().is_none() || self.keyring_refuses_text() {
            return;
        }
        let mods = match self.focused_is_terminal() {
            true => keys::MOD_CTRL | keys::MOD_SHIFT,
            false => keys::MOD_CTRL,
        };
        let (real, index) = self.xkb_mask();
        let held = XkbMask { depressed: xkb_mask(&index, mods), latched: 0, ..real };
        let code = self
            .with_xkb(|s, km| {
                let layout = s.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
                (km.min_keycode().raw().max(8)..=km.max_keycode().raw()).find(|&kc| {
                    km.key_get_syms_by_level(Keycode::new(kc), layout, 0)
                        .iter()
                        .any(|s| s.raw() == keys::KEY_v)
                })
            })
            .unwrap_or(EVDEV_V + 8);
        // Wine reads the modifiers from their keys alone.
        let mods = self.modifier_keys(mods).into_iter();
        let mut mods: Vec<u32> = mods.map(|m| evdev_key(m).raw()).collect();
        self.set_xkb_mask(held);
        self.tell_client_keys(&mods, KeyState::Pressed);
        self.tap_past_ime([code]);
        // A key that the person holds for the client goes up with the person's.
        let down = self.keyboard().pressed_keys();
        mods.retain(|&m| !down.contains(&Keycode::new(m)) || self.key_input.held.is_taken(m));
        self.tell_client_keys(&mods, KeyState::Released);
        self.set_xkb_mask(real);
    }

    pub fn clipview_access(&self) -> Option<reprisekit::access::Tree> {
        let v = self.panels.clipview.as_ref()?;
        let (px, cm) = (self.config.theme.fonts.size_px, self.config.theme.controls());
        let mut tree = v.access_root(&tr!("dlg-clip-title"), &cm);
        let focus = cliphistory::access(&v.model, &self.text, px, &mut tree, ROOT, &cm);
        tree.set_focus(focus);
        Some(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_delete_removes_a_copy_and_ctrl_x_cuts() {
        let of = |sym| {
            let key = DialogKey { syms: vec![sym], mods: 0, edit: Some(EditKey::Cut) };
            key_of(&key)
        };
        let delete = Some(Key::Edit(EditKey::Delete { word: false }));
        assert_eq!(of(keys::KEY_Delete), delete);
        assert_eq!(of(keys::KEY_x), Some(Key::Edit(EditKey::Cut)));
    }

    #[test]
    fn an_image_entry_gets_a_tall_row_with_its_picture_fitted_to_it() {
        use crate::cliphistory::Kind;
        use reprisefs::dropdata::Mark;
        use std::sync::Arc;
        let mut h = crate::harness::Harness::new();
        h.state.config.clipboard.history = true;
        let history = &mut h.state.panels.history.history;
        let image = Kind::Image { width: 1600, height: 900 };
        let id = history.push(image, Arc::from(&b"png"[..]), Vec::new(), Mark::Host);
        let text = Kind::Text("hello".into());
        history.push(text, Arc::from(&b"hello"[..]), Vec::new(), Mark::Host);
        let mut wide = Canvas::new(1600, 900);
        wide.fill_rect(wide.bounds(), reprisekit::theme::Color::rgb(9, 9, 9));
        history.get_mut(id.unwrap()).unwrap().thumb = Some(wide.clone());
        h.state.open_clipview(Some(Rect::new(500, 400, 1, 1)));
        let v = h.state.panels.clipview.as_ref().expect("the panel is open");
        assert_eq!(v.model.list.spans, [1, cliphistory::IMAGE_SPAN]);
        let theme = reprisekit::theme::Theme::default();
        assert_eq!(cliphistory::picture_px(&theme.controls()), (83, 47));
        let pic = row_picture(&wide, &theme, 2);
        assert_eq!((pic.width, pic.height), (166, 93), "16:9 fills the width at scale 2");
        let pic = row_picture(&Canvas::new(1024, 768), &theme, 2);
        assert_eq!((pic.width, pic.height), (125, 94), "4:3 fills the height");
        let pic = row_picture(&Canvas::new(20, 10), &theme, 2);
        assert_eq!((pic.width, pic.height), (20, 10), "a small picture is not grown");
    }

    #[test]
    fn a_paste_leaves_the_client_on_its_layout() {
        let (mut h, mut c) = crate::harness::Harness::on_second_layout();
        h.state.send_paste();
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys[1..3], [(EVDEV_V, true), (EVDEV_V, false)]);
        assert_eq!(h.layout_heard(&mut c), (1, 1, 1), "de, and the client hears it");
    }

    #[test]
    fn a_paste_holds_ctrl_for_its_v_alone_and_an_input_methods_grab_hears_none_of_it() {
        use crate::harness::KeyHeard::{Key, Mods};
        use crate::harness::keys::{KEY_LEFTCTRL, KEY_LEFTSHIFT};
        for (app, ime) in [("test.app", false), ("test.app", true), ("foot", false)] {
            let (mut h, mut c, _) = crate::harness::Harness::new().screen_and_window(app, 300, 200);
            let mut m = ime.then(|| h.grabbing_input_method());
            if let Some(m) = m.as_mut() {
                h.roundtrip(m);
                m.side.ims[0].grab_mods.clear();
            }
            h.roundtrip(&mut c);
            c.side.key_log.clear();
            h.state.send_paste();
            h.roundtrip(&mut c);
            let terminal = app == "foot";
            let mut want = vec![
                Mods(0b100 | u32::from(terminal)),
                Key(KEY_LEFTCTRL, true),
                Key(KEY_LEFTSHIFT, true),
                Key(EVDEV_V, true),
                Key(EVDEV_V, false),
                Key(KEY_LEFTCTRL, false),
                Key(KEY_LEFTSHIFT, false),
                Mods(0),
            ];
            want.retain(|k| terminal || !matches!(k, Key(KEY_LEFTSHIFT, _)));
            assert_eq!(c.side.key_log, want, "{app}, input method: {ime}");
            if let Some(m) = m.as_mut() {
                h.roundtrip(m);
                let im = &m.side.ims[0];
                assert!(im.grab_keys.is_empty(), "the grab heard {:?}", im.grab_keys);
                assert!(im.grab_mods.is_empty(), "the grab heard {:?}", im.grab_mods);
            }
        }
    }

    #[test]
    fn the_open_panel_draws_grey_while_its_output_is_magnified() {
        use crate::magnifier::ZoomStep;
        let (mut h, out) = crate::harness::Harness::subpixel_rgb();
        h.state.open_clipview(Some(Rect::new(500, 400, 1, 1)));
        let drawn = |h: &crate::harness::Harness| {
            let v = h.state.panels.clipview.as_ref().expect("the panel is open");
            h.state.scene.buffer_canvas(v.buffer).expect("drawn")
        };
        let fringed = drawn(&h);
        h.state.zoom(ZoomStep::In);
        assert_eq!(h.state.target_at(Some(&out)).lcd(), None);
        assert_ne!(drawn(&h), fringed);
        h.state.toggle_magnifier();
        assert_eq!(drawn(&h), fringed, "per subpixel again");
    }
}
