//! The clipboard history popup on the scene: one
//! `reprisekit::controls::cliphistory` panel on the menu layer, at the
//! text caret when the focused client reports one, else at the pointer or
//! centred on the keys' screen ([`State::open_at_caret`]). While open it takes the keyboard from `keyroute`. A pick puts the entry
//! back on the clipboard and sends the focused window its paste key:
//! Ctrl+V, or Ctrl+Shift+V for an app id in `[clipboard] terminal_apps`.

use reprisekit::controls::cliphistory::{self, ClipHistory, Event, Hit, Key, Row};
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::input::keyboard::{Keycode, xkb};
use smithay::output::Output;

use crate::compositor::{SceneOwner, State};
use crate::dialogview::DialogKey;
use crate::glass::{self, Backdrop};
use crate::input::Interaction;
use crate::keys;
use crate::output::upload_scaled;
use crate::panels::Picker;
use crate::raster::{Canvas, Rect, Target};

pub struct ClipView {
    pub model: ClipHistory,
    pub origin: (i32, i32),
    /// What it last drew for, at the scale it opened at; rows' thumbnails are sized for it.
    pub target: Target,
    /// The output it opened on; None with no output.
    output: Option<Output>,
    pub(crate) tree: TreeId,
    glass_tree: TreeId,
    glass: Backdrop,
    buffer: BufferId,
}

pub fn open_on(state: &State) -> Option<Output> {
    state.panels.clipview.as_ref()?.output.clone()
}

fn panel_size(model: &ClipHistory, theme: &reprisekit::theme::Theme) -> (i32, i32) {
    let cm = theme.controls();
    (
        cliphistory::width(&cm),
        cliphistory::layout(model, &cm).height,
    )
}

/// A thumbnail shrunk to fit an image row's picture at `scale`; the row centres it.
fn row_picture(thumb: &Canvas, theme: &reprisekit::theme::Theme, scale: i32) -> Canvas {
    let (w, h) = cliphistory::picture_px(&theme.controls());
    let size = ((w * scale) as u32, (h * scale) as u32);
    let (w, h) = crate::cliphistory::fit(thumb.width, thumb.height, size);
    thumb.resample_box(w, h)
}

/// The popup's key for a press the filter caught: Enter, Escape, the
/// arrows and pages, or an edit key for the filter; None for a key it
/// does not use.
fn key_of(k: &DialogKey) -> Option<Key> {
    let special = k.syms.iter().find_map(|&sym| match sym {
        keys::KEY_Return | keys::KEY_KP_Enter => Some(Key::Enter),
        keys::KEY_Escape => Some(Key::Escape),
        keys::KEY_Up | keys::KEY_KP_Up => Some(Key::Up),
        keys::KEY_Down | keys::KEY_KP_Down => Some(Key::Down),
        keys::KEY_Page_Up | keys::KEY_KP_Page_Up => Some(Key::PageUp),
        keys::KEY_Page_Down | keys::KEY_KP_Page_Down => Some(Key::PageDown),
        _ => None,
    });
    special.or_else(|| k.edit.clone().map(Key::Char))
}

/// evdev's code for the V key, the paste key's place without a v on the
/// layout.
const EVDEV_V: u32 = 47;

fn mod_bit(i: u32) -> u32 {
    if i < 32 { 1 << i } else { 0 }
}

impl State {
    /// The bind: open, or close if open. Does nothing with the history off
    /// or under the lock.
    pub fn toggle_clipview(&mut self) {
        if self.panels.clipview.is_some() || self.panels.waits_for(Picker::Clip) {
            self.close_clipview();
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
                icon: e
                    .thumb
                    .as_ref()
                    .map(|t| row_picture(t, theme, target.scale())),
                image: matches!(e.kind, crate::cliphistory::Kind::Image { .. }),
            })
            .collect();
        let model = ClipHistory::new(rows);
        let size = panel_size(&model, &self.config.theme);
        let origin = self.picker_origin(anchor, size, out.as_ref());
        let tree = self.scene.tree_create(self.layers.menu);
        crate::glass::leave_out(&mut self.scene, tree);
        if let Some(o) = &out {
            crate::output::keep_on(&mut self.scene, tree, o);
        }
        self.scene.set_data(tree, Some(SceneOwner::ClipView));
        self.scene.set_position(tree, origin.0, origin.1);
        let glass_tree = self.scene.tree_create(tree);
        let buffer = self.scene.buffer_create(tree);
        self.panels.clipview = Some(ClipView {
            model,
            origin,
            target,
            output: out,
            tree,
            glass_tree,
            glass: Backdrop::new(&self.glass),
            buffer,
        });
        self.panels.wheel = Default::default();
        self.restart_caret();
        self.redraw_clipview();
        self.refresh_thumbs();
    }

    pub fn close_clipview(&mut self) {
        if self.end_caret_wait(Picker::Clip) {
            return;
        }
        let Some(v) = self.panels.clipview.take() else {
            return;
        };
        self.destroy_redrawn(v.tree);
        self.end_panel_caret();
        crate::access::touch(self);
    }

    pub fn clipview_key(&mut self, k: &DialogKey) {
        let Some(key) = key_of(k) else {
            return;
        };
        // Copy and Cut offer the filter's selection, Paste asks for the
        // clipboard's text; it lands back here through `clipview_paste`.
        if let Key::Char(e) = &key {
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
            self.redraw_clipview();
        }
    }

    pub fn clipview_hit(&self, lx: f64, ly: f64) -> Hit {
        self.panels.clipview.as_ref().map_or(Hit::Panel, |v| {
            cliphistory::hit(
                &v.model,
                lx.floor() as i32 - v.origin.0,
                ly.floor() as i32 - v.origin.1,
                &self.config.theme.controls(),
            )
        })
    }

    pub fn clipview_clicked(&mut self, hit: Hit) {
        let Some(v) = self.panels.clipview.as_mut() else {
            return;
        };
        let event = v.model.click(hit);
        if v.model.holding() {
            self.interaction = Interaction::PanelBar;
            self.repeat_panel_bar(|state, now| {
                let Some(v) = state.panels.clipview.as_mut() else {
                    return false;
                };
                if v.model.tick(now) {
                    state.redraw_clipview();
                }
                state
                    .panels
                    .clipview
                    .as_ref()
                    .is_some_and(|v| v.model.holding())
            });
        }
        self.restart_caret();
        self.apply_clipview(event);
    }

    /// The pointer at layout (`lx`, `ly`) with the panel's scrollbar held.
    pub fn clipview_drag(&mut self, lx: f64, ly: f64) {
        let cm = self.config.theme.controls();
        let Some(v) = self.panels.clipview.as_mut() else {
            return;
        };
        let (x, y) = (
            lx.floor() as i32 - v.origin.0,
            ly.floor() as i32 - v.origin.1,
        );
        if v.model.drag(x, y, &cm) {
            self.redraw_clipview();
        }
    }

    pub fn clipview_release(&mut self) {
        if let Some(v) = self.panels.clipview.as_mut() {
            v.model.release();
        }
    }

    /// The wheel over the panel: `discrete` in 120ths of a notch, down
    /// positive, or a `continuous` amount from a source without notches.
    pub fn clipview_wheel(&mut self, discrete: i32, continuous: f64) {
        let rows = self.panels.wheel.lines(discrete, continuous);
        let Some(v) = self.panels.clipview.as_mut() else {
            return;
        };
        if rows != 0 && v.model.wheel(rows) {
            self.redraw_clipview();
        }
    }

    fn apply_clipview(&mut self, event: Event) {
        match event {
            Event::None => self.redraw_clipview(),
            Event::Remove(id) => {
                self.panels.history.history.remove(id);
                self.redraw_clipview();
            }
            Event::Pick(id) => {
                self.close_clipview();
                self.pick_clip(id);
            }
            Event::Close => self.close_clipview(),
        }
    }

    pub fn clip_thumb_ready(&mut self, id: u64, thumb: &Canvas) {
        if let Some(v) = self.panels.clipview.as_mut() {
            let icon = row_picture(thumb, &self.config.theme, v.target.scale());
            v.model.set_icon(id, icon);
            self.redraw_clipview();
        }
    }

    /// Put entry `id` back on the clipboard and paste it into the focused
    /// window. The selection change records it again, which moves it to
    /// the top.
    fn pick_clip(&mut self, id: u64) {
        if self.clip_offer_entry(id) {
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

    /// Send the focused client Ctrl+V (Ctrl+Shift+V for a terminal), past any
    /// input method, then give it back the keyboard's real modifiers. Nothing
    /// is sent when no client has the keyboard, or the keyring prompt's arm
    /// holds off text.
    pub(crate) fn send_paste(&mut self) {
        // Before the keyring check and the mask: the enter may rearm the keyring prompt.
        self.follow_client_keyboard();
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if self.client_hearing_keys().is_none() || self.keyring_refuses_text() {
            return;
        }
        let Some((real, index)) = self.xkb_mask() else {
            return;
        };
        let (shift, ctrl) = (mod_bit(index[0]), mod_bit(index[2]));
        let mut held = real;
        held.depressed = ctrl;
        if self.focused_is_terminal() {
            held.depressed |= shift;
        }
        held.latched = 0;
        let code = keyboard
            .with_xkb_state(self, |ctx| {
                let x = ctx.xkb().lock().unwrap();
                // SAFETY: the state and keymap are only read; no reference
                // outlives the lock.
                let (s, km) = unsafe { (x.state(), x.keymap()) };
                let layout = s.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE);
                (km.min_keycode().raw().max(8)..=km.max_keycode().raw()).find(|&kc| {
                    km.key_get_syms_by_level(Keycode::new(kc), layout, 0)
                        .iter()
                        .any(|s| s.raw() == keys::KEY_v)
                })
            })
            .unwrap_or(EVDEV_V + 8);
        self.set_xkb_mask(held);
        self.tap_past_ime([code]);
        self.set_xkb_mask(real);
    }

    /// Redraws the open panel when its output's text target moved under it, as after a turn.
    pub fn retarget_clipview(&mut self) {
        if (self.panels.clipview.as_ref())
            .is_some_and(|v| self.target_keeping(v.output.as_ref(), v.target) != v.target)
        {
            self.redraw_clipview();
        }
    }

    pub fn redraw_clipview(&mut self) {
        let was = (self.panels.clipview.as_ref())
            .map(|v| self.scene.outputs_of(v.tree))
            .unwrap_or_default();
        let Some(target) = (self.panels.clipview.as_ref())
            .map(|v| self.target_keeping(v.output.as_ref(), v.target))
        else {
            return;
        };
        let preedit = self.ime_field_preedit(crate::caret::Editor::ClipView);
        let State {
            panels,
            config,
            scene,
            text,
            caret,
            glass: glass_ctx,
            ..
        } = self;
        let Some(v) = panels.clipview.as_mut() else {
            return;
        };
        v.target = target;
        let theme = config.theme.scaled(v.target.scale());
        let mut canvas = cliphistory::draw(
            &theme,
            text.for_target(v.target),
            &v.model,
            caret.on,
            preedit.as_ref(),
        );
        let size = panel_size(&v.model, &config.theme);
        let pane = glass::flyout_glass(config, size);
        let Some(v) = panels.clipview.as_mut() else {
            return;
        };
        upload_scaled(scene, v.buffer, &canvas, v.target.scale());
        glass::place_flyout(scene, v.buffer, &config.theme, size);
        v.glass.set(scene, glass_ctx, v.glass_tree, pane);
        let m = reprisekit::flyout::margin(&config.theme);
        let (origin, scale) = ((v.origin.0 - m.left, v.origin.1 - m.top), v.target.scale());
        let spot = canvas.take_spot();
        self.ime_field_drawn(crate::caret::Editor::ClipView, spot, origin, scale);
        if let Some(tree) = self.panels.clipview.as_ref().map(|v| v.tree) {
            self.redraw_nodes(was, &[tree.into()]);
        }
        crate::access::touch(self);
    }

    pub fn clipview_access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{ROOT, accesskit::Role};
        let v = self.panels.clipview.as_ref()?;
        let (x, y) = v.origin;
        let (w, h) = panel_size(&v.model, &self.config.theme);
        let rect = crate::raster::Rect::new(x, y, w, h);
        let mut tree = crate::access::root(Role::Window, &tr!("dlg-clip-title"), rect);
        let px = self.config.theme.fonts.size_px;
        let cm = self.config.theme.controls();
        let focus = cliphistory::access(&v.model, &self.text, px, &mut tree, ROOT, &cm);
        tree.set_focus(focus);
        Some(tree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_entry_gets_a_tall_row_with_its_picture_fitted_to_it() {
        use crate::cliphistory::Kind;
        use reprisefs::dropdata::Mark;
        use std::sync::Arc;
        let mut h = crate::harness::Harness::new();
        h.state.config.clipboard.history = true;
        let history = &mut h.state.panels.history.history;
        let image = Kind::Image {
            width: 1600,
            height: 900,
        };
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
        assert_eq!(
            (pic.width, pic.height),
            (166, 93),
            "16:9 fills the width at scale 2"
        );
        let pic = row_picture(&Canvas::new(1024, 768), &theme, 2);
        assert_eq!((pic.width, pic.height), (125, 94), "4:3 fills the height");
        let pic = row_picture(&Canvas::new(20, 10), &theme, 2);
        assert_eq!(
            (pic.width, pic.height),
            (20, 10),
            "a small picture is not grown"
        );
    }

    #[test]
    fn a_paste_leaves_the_client_on_its_layout() {
        let (mut h, mut c) = crate::harness::Harness::on_second_layout();
        h.state.send_paste();
        h.roundtrip(&mut c);
        assert_eq!(c.side.keys, [(EVDEV_V, true), (EVDEV_V, false)]);
        assert_eq!(
            h.layout_heard(&mut c),
            (1, 1, 1),
            "de, and the client hears it"
        );
    }

    #[test]
    fn a_paste_holds_ctrl_for_its_v_alone_and_an_input_methods_grab_hears_none_of_it() {
        use crate::harness::KeyHeard::{Key, Mods};
        for ime in [false, true] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            h.map_toplevel(&mut c, "test.app", 300, 200);
            let mut m = ime.then(|| h.grabbing_input_method());
            if let Some(m) = m.as_mut() {
                h.roundtrip(m);
                m.side.ims[0].grab_mods.clear();
            }
            h.roundtrip(&mut c);
            c.side.key_log.clear();
            h.state.send_paste();
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.key_log,
                [
                    Mods(0b100),
                    Key(EVDEV_V, true),
                    Key(EVDEV_V, false),
                    Mods(0)
                ],
                "Control held for V alone (input method: {ime})"
            );
            if let Some(m) = m.as_mut() {
                h.roundtrip(m);
                let im = &m.side.ims[0];
                assert!(im.grab_keys.is_empty(), "the grab heard {:?}", im.grab_keys);
                assert!(im.grab_mods.is_empty(), "the grab heard {:?}", im.grab_mods);
            }
        }
    }

    #[test]
    fn a_modifier_the_keymap_lacks_sets_no_bit() {
        assert_eq!(mod_bit(2), 0b100);
        assert_eq!(mod_bit(u32::MAX), 0);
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
        assert_ne!(drawn(&h), fringed, "drawn again in grey");
        h.state.toggle_magnifier();
        assert_eq!(drawn(&h), fringed, "per subpixel again");
    }
}
