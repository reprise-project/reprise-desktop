//! The colour picker: `reprisekit`'s `colorpick` loupe over the desktop's screens, sampling stills
//! taken before the loupe exists. While open it takes the pointer and every key press. The bind
//! copies a pick as `#rrggbb` and shows a notice; a portal's PickColor hears it on its
//! `reprise_color_pick_v1`.

use reprisekit::controls::askingapp::AskingApp;
use reprisekit::controls::colorpick::{self, ColorPick, Event, Still};
use reprisekit::controls::form::CONSENT_ARM;
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::backend::input::InputTime;
use smithay::output::Output;
use smithay::reexports::wayland_server::Resource;
use std::time::Instant;

use crate::compositor::State;
use crate::inputproto::PickData;
use crate::inputproto::proto::reprise_color_pick_v1::RepriseColorPickV1;
use crate::output::upload_scaled;
use crate::raster::{Canvas, Rect};
use crate::theme::Color;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

pub enum Asker {
    Bind,
    Portal(RepriseColorPickV1),
}

impl Asker {
    fn cancel(self) {
        if let Asker::Portal(r) = self {
            r.cancelled();
        }
    }
}

pub struct ColorPickView {
    pick: Pick,
    tree: TreeId,
    loupe: BufferId,
    /// Names the app that a portal's picker is for.
    tip: Option<Tip>,
    asker: Asker,
    /// Since it opened: only their releases act.
    pressed: Vec<u32>,
    /// When a portal's picker opened: the app picks the moment, so a press or key picks only
    /// [`CONSENT_ARM`] later.
    opened: Option<Instant>,
}

impl ColorPickView {
    fn armed(&self, now: Instant) -> bool {
        self.opened.is_none_or(|t| now.saturating_duration_since(t) >= CONSENT_ARM)
    }

    /// The app id, where the portal gave one.
    pub(crate) fn asker_app(&self) -> Option<&str> {
        match &self.asker {
            Asker::Portal(r) => PickData::asker_of(r),
            Asker::Bind => None,
        }
    }

    /// Whether a portal opened it for an app.
    pub(crate) fn asked(&self) -> bool {
        self.opened.is_some()
    }
}

struct Tip {
    app: AskingApp,
    buffer: BufferId,
    /// On the screen of the point.
    at: Rect,
}

struct Pick {
    /// Its points are places in the layout.
    model: ColorPick,
    /// The layout box of the desktop's screens.
    area: Rect,
    /// Each screen's, with its place in the layout.
    stills: Vec<(Rect, Still)>,
}

/// The screen `p` is on and `p`'s place on it.
fn still_at(stills: &[(Rect, Still)], p: (f64, f64)) -> Option<(Rect, &Still, (f64, f64))> {
    let (x, y) = (p.0.floor() as i32, p.1.floor() as i32);
    let (r, s) = stills.iter().find(|(r, _)| r.contains(x, y))?;
    Some((*r, s, (p.0 - f64::from(r.x), p.1 - f64::from(r.y))))
}

/// Opaque ARGB.
fn sample(stills: &[(Rect, Still)], p: (f64, f64)) -> Option<u32> {
    still_at(stills, p).map(|(_, s, p)| s.sample(p))
}

fn copied(argb: u32) -> String {
    colorpick::hex(argb).to_lowercase()
}

/// The notice's picture of the pick, in a grey frame, so white shows.
fn swatch(argb: u32) -> Canvas {
    const SIZE: i32 = 32;
    let [_, r, g, b] = argb.to_be_bytes();
    let mut c = Canvas::new(SIZE as u32, SIZE as u32);
    c.fill_rect(Rect::new(0, 0, SIZE, SIZE), Color::rgb(0x80, 0x80, 0x80));
    c.fill_rect(Rect::new(1, 1, SIZE - 2, SIZE - 2), Color::rgb(r, g, b));
    c
}

impl Pick {
    fn key(&mut self, sym: u32) -> Event {
        let a = self.area;
        let middle = (f64::from(a.x + a.width / 2), f64::from(a.y + a.height / 2));
        self.model.key(sym, middle, |p, by| {
            let (r, still, p) = still_at(&self.stills, p)?;
            let (x, y) = still.beside(p, by);
            let next = (x + f64::from(r.x), y + f64::from(r.y));
            still_at(&self.stills, next).map(|_| next)
        })
    }
}

/// A colour well on the output under the point, valued by the pixel there.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    let v = state.panels.colorpick.as_ref()?;
    let cell = colorpick::cell(&state.text, state.config.theme.fonts.size_px);
    let mut tree = pick_access(&v.pick, cell)?;
    if let Some(tip) = &v.tip {
        colorpick::access_tip(&tip.app, tip.at, &mut tree, reprisekit::access::ROOT);
    }
    Some(tree)
}

fn pick_access(pick: &Pick, cell: i32) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let (r, still, p) = still_at(&pick.stills, pick.model.point()?)?;
    let mut local = ColorPick::default();
    local.motion(p);
    let mut tree = crate::access::root(Role::Window, &tr!("dlg-colour-title"), r);
    colorpick::access(&local, still, (r.width, r.height), cell, &mut tree, ROOT)?;
    Some(tree)
}

impl State {
    /// An open picker, the region overlay or the desktop's lock turn the asker away.
    pub fn open_color_pick(&mut self, asker: Asker) {
        self.open_color_pick_over(asker, State::own_stills);
    }

    fn open_color_pick_over(
        &mut self,
        asker: Asker,
        take: impl FnOnce(&mut State, &[Output]) -> Vec<Option<Canvas>>,
    ) {
        let open = self.panels.colorpick.is_some() || self.panels.region.is_some();
        if open || self.desktop_locked() {
            return asker.cancel();
        }
        let outputs: Vec<Output> = crate::console::desk_outputs(self).cloned().collect();
        let mut stills = Vec::new();
        for (o, c) in outputs.iter().zip(take(self, &outputs)) {
            let Some(c) = c else {
                log::warn!("colour picker: could not take a still of {}", o.name());
                return asker.cancel();
            };
            let r = self.layout_box(Some(o));
            let (width, height) = c.device_size();
            let still = Still { logical: (r.width, r.height), width, height, pixels: c.pixels };
            stills.push((r, still));
        }
        if stills.is_empty() {
            return asker.cancel();
        }
        self.show_color_pick(stills, asker);
    }

    fn show_color_pick(&mut self, stills: Vec<(Rect, Still)>, asker: Asker) {
        // The picker takes the pointer, so the client hears each held button's release here, before
        // `panels.colorpick` is set, which would take them.
        self.release_all_buttons(InputTime::now());
        let tree = self.scene.tree_create(self.layers.overlay);
        crate::glass::leave_out(&mut self.scene, tree);
        self.scene.raise_to_top(tree);
        // Under the loupe.
        let tip = matches!(asker, Asker::Portal(_)).then(|| Tip {
            app: AskingApp::default(),
            buffer: self.scene.buffer_create(tree),
            at: Rect::default(),
        });
        let loupe = self.scene.buffer_create(tree);
        let mut pick =
            Pick { model: ColorPick::default(), area: crate::console::desk_box(self), stills };
        let p = self.pointer_location();
        pick.model.motion((p.x, p.y));
        let v = ColorPickView {
            pick,
            tree,
            loupe,
            tip,
            opened: matches!(asker, Asker::Portal(_)).then(Instant::now),
            asker,
            pressed: Vec::new(),
        };
        self.panels.colorpick = Some(v);
        self.clear_pointer_focus();
        self.set_cursor("crosshair");
        self.redraw_color_pick();
    }

    pub fn cancel_color_pick(&mut self) {
        self.apply_color_pick(Event::Cancel);
    }

    fn close_color_pick(&mut self) -> Option<ColorPickView> {
        let v = self.panels.colorpick.take()?;
        crate::access::touch(self);
        self.scene.destroy(v.tree);
        self.set_cursor("default");
        self.redraw_all();
        self.repoint_here();
        Some(v)
    }

    /// The portal told which app `r` is for.
    pub fn color_pick_asker(&mut self, r: &RepriseColorPickV1) {
        let asked =
            |v: &&mut ColorPickView| matches!(&v.asker, Asker::Portal(a) if a.id() == r.id());
        if let Some(v) = self.panels.colorpick.as_mut().filter(asked)
            && let Some(tip) = &mut v.tip
            && let Some(id) = PickData::asker_of(r)
        {
            let name = crate::privacy::app_name(&self.app_index, id);
            tip.app = AskingApp { name, id: id.into() };
            self.redraw_color_pick();
        }
    }

    /// The portal's object went: the picker closes unheard.
    pub fn color_pick_gone(&mut self, r: &RepriseColorPickV1) {
        let asked = self.panels.colorpick.as_ref().map(|v| &v.asker);
        if matches!(asked, Some(Asker::Portal(a)) if a.id() == r.id()) {
            self.close_color_pick();
        }
    }

    pub fn color_pick_motion(&mut self, x: f64, y: f64) {
        if let Some(v) = self.panels.colorpick.as_mut() {
            let e = v.pick.model.motion((x, y));
            self.apply_color_pick(e);
        }
    }

    /// Only the release of a button pressed since the picker opened, and was armed, acts.
    pub fn color_pick_button(&mut self, button: u32, pressed: bool) {
        let p = self.pointer_location();
        let Some(v) = self.panels.colorpick.as_mut() else {
            return;
        };
        if pressed {
            if v.armed(Instant::now()) {
                v.pressed.push(button);
            }
            return;
        }
        let Some(i) = v.pressed.iter().position(|&b| b == button) else {
            return;
        };
        v.pressed.remove(i);
        if !matches!(button, BTN_LEFT | BTN_RIGHT) {
            return;
        }
        let e = match button {
            BTN_LEFT => Event::Pick((p.x, p.y)),
            _ => Event::Cancel,
        };
        self.apply_color_pick(e);
    }

    pub fn color_pick_key(&mut self, sym: u32) {
        if let Some(v) = self.panels.colorpick.as_mut() {
            let e = match v.pick.key(sym) {
                Event::Pick(_) if !v.armed(Instant::now()) => Event::None,
                e => e,
            };
            self.apply_color_pick(e);
        }
    }

    fn apply_color_pick(&mut self, e: Event) {
        match e {
            Event::None => {}
            Event::Redraw => self.redraw_color_pick(),
            Event::Cancel => {
                if let Some(v) = self.close_color_pick() {
                    v.asker.cancel();
                }
            }
            Event::Pick(p) => {
                let Some(v) = self.close_color_pick() else {
                    return;
                };
                let Some(argb) = sample(&v.pick.stills, p) else {
                    return v.asker.cancel();
                };
                match v.asker {
                    Asker::Portal(r) => r.picked(argb & 0x00ff_ffff),
                    Asker::Bind => {
                        let hex = copied(argb);
                        self.clip_copy(&hex);
                        crate::notifyview::notice_with_picture(
                            self,
                            crate::notifyview::Own::Colour,
                            &tr!("dlg-colour-copied-title"),
                            &tr!("dlg-colour-copied-text", hex = hex.as_str()),
                            Vec::new(),
                            vec![swatch(argb).into()].into(),
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn redraw_color_pick(&mut self) {
        crate::access::touch(self);
        let Some(v) = self.panels.colorpick.as_ref() else {
            return;
        };
        let Some(p) = v.pick.model.point() else {
            self.scene.buffer_clear(v.loupe);
            return self.redraw_all();
        };
        let Some((r, still, local)) = still_at(&v.pick.stills, p) else {
            return;
        };
        let (size, px) = ((r.width, r.height), self.config.theme.fonts.size_px);
        let place = colorpick::layout(local, size, colorpick::cell(&self.text, px)).loupe;
        let out = self.output_at(p.0, p.1);
        let target = self.target_at(out.as_ref());
        let scale = target.scale();
        let mut c = Canvas::with_scale(place.width as u32, place.height as u32, scale);
        colorpick::draw(&mut c, &self.text, px, still, local);
        let (dw, dh) = c.device_size();
        let mut flat = Canvas::new(dw, dh);
        flat.pixels = c.pixels;
        upload_scaled(&mut self.scene, v.loupe, &flat, scale);
        self.scene.set_position(v.loupe, r.x + place.x, r.y + place.y);
        let State { panels, config, scene, text, .. } = self;
        if let Some(tip) = panels.colorpick.as_mut().and_then(|v| v.tip.as_mut()) {
            let shown = colorpick::tip(&tip.app, text, &config.theme, r.width, scale);
            tip.at = colorpick::tip_rect(&shown, local, place, size);
            let (theme, text) = (config.theme.scaled(scale), text.for_target(target));
            upload_scaled(scene, tip.buffer, &colorpick::draw_tip(&shown, &theme, text), scale);
            scene.set_position(tip.buffer, r.x + tip.at.x, r.y + tip.at.y);
        }
        self.redraw_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consent::answering::Portal;
    use crate::harness::Harness;
    use crate::harness::keys::*;
    use crate::inputproto::InputSource;
    use reprisekit::textedit::keysym;
    use smithay::backend::input::ButtonState;

    fn flat(logical: (i32, i32), argb: u32) -> Still {
        Still {
            logical,
            width: logical.0 as u32,
            height: logical.1 as u32,
            pixels: vec![argb; (logical.0 * logical.1) as usize],
        }
    }

    /// Two outputs side by side, the right one higher up.
    fn view(p: (f64, f64)) -> Pick {
        let stills = vec![
            (Rect::new(0, 100, 100, 50), flat((100, 50), 0xff11_2233)),
            (Rect::new(100, 80, 80, 60), flat((80, 60), 0xffaa_bbcc)),
        ];
        let mut v = Pick { model: ColorPick::default(), area: Rect::new(0, 0, 180, 150), stills };
        v.model.motion(p);
        v
    }

    /// The harness takes no stills, so the picker opens over one made here.
    fn portals_picker(h: &mut Harness, portal: &mut Portal, asker: &str) {
        let pick = portal.input.pick_color(&portal.c.qh(), ());
        h.roundtrip(&mut portal.c);
        let object = h.server_object(&portal.c, &pick);
        let r = h.state.layout_box(None);
        let still = flat((r.width, r.height), 0xff11_2233);
        h.state.show_color_pick(vec![(r, still)], Asker::Portal(object));
        pick.asker(asker.into());
        h.roundtrip(&mut portal.c);
    }

    fn arm(h: &mut Harness) {
        let opened = &mut h.state.panels.colorpick.as_mut().expect("open").opened;
        *opened = Some(opened.expect("a portal's picker waits") - CONSENT_ARM);
    }

    #[test]
    fn a_portal_s_picker_takes_no_click_or_enter_until_armed() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = Portal::new(&mut h);
        portals_picker(&mut h, &mut portal, "org.example.Chat");
        h.state.color_pick_button(BTN_LEFT, true);
        h.state.color_pick_button(BTN_LEFT, false);
        h.state.color_pick_key(keysym::RETURN);
        assert!(
            h.state.panels.colorpick.is_some(),
            "a click and Enter right after it opens pick nothing"
        );
        arm(&mut h);
        h.state.color_pick_button(BTN_LEFT, true);
        h.state.color_pick_button(BTN_LEFT, false);
        assert!(h.state.panels.colorpick.is_none());
    }

    #[test]
    fn a_portal_s_picker_says_which_app_asks_and_one_s_own_asks_nothing() {
        let chat = "Color for Chat: click a point on the screen.\n\
                    The system knows this program by the app ID org.example.Chat.\n";
        let nobody = "Color for an app: click a point on the screen.\nOr press";
        let question = |h: &Harness| {
            let tree = access(&h.state).expect("a tree");
            tree.get(reprisekit::access::ROOT).unwrap().description().map(str::to_owned)
        };
        for (asker, says) in [("org.example.Chat", chat), ("", nobody)] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            h.state.app_index = vec![crate::harness::app("org.example.Chat.desktop", "Chat", "c")];
            let mut portal = Portal::new(&mut h);
            portals_picker(&mut h, &mut portal, asker);
            let said = question(&h).expect("it asks");
            assert!(said.starts_with(says), "{said}");
            let tip = h.state.panels.colorpick.as_ref().unwrap().tip.as_ref().unwrap();
            assert!(h.state.scene.buffer_canvas(tip.buffer).is_some());
            h.state.cancel_color_pick();
            open_over_flat(&mut h);
            assert_eq!(question(&h), None);
        }
    }

    #[test]
    fn app_input_does_not_answer_a_portal_colour_pick() {
        let app = |h: &mut Harness, f: &dyn Fn(&mut State)| h.from(InputSource::App, f);
        let now = InputTime::now;
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = Portal::new(&mut h);
        portals_picker(&mut h, &mut portal, "org.example.Chat");
        arm(&mut h);
        app(&mut h, &|s| s.pointer_to((50.0, 50.0).into(), now()));
        app(&mut h, &|s| s.handle_button(BTN_LEFT, ButtonState::Pressed, now()));
        app(&mut h, &|s| s.handle_button(BTN_LEFT, ButtonState::Released, now()));
        for down in [true, false] {
            app(&mut h, &|s| s.handle_key((28u32 + 8).into(), down, now()));
        }
        assert!(h.state.panels.colorpick.is_some(), "an app's click and Enter pick nothing");
        app(&mut h, &|s| s.handle_button(BTN_RIGHT, ButtonState::Pressed, now()));
        app(&mut h, &|s| s.handle_button(BTN_RIGHT, ButtonState::Released, now()));
        assert!(h.state.panels.colorpick.is_none(), "an app's right click cancels");
    }

    #[test]
    fn a_held_arrow_walks_the_loupe_for_the_user_and_not_for_an_app() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut portal = Portal::new(&mut h);
        let pick = portal.input.pick_color(&portal.c.qh(), ());
        h.roundtrip(&mut portal.c);
        let object = h.server_object(&portal.c, &pick);
        h.state.config.keyboard.repeat_delay = 40;
        h.state.config.keyboard.repeat_rate = 50;
        let r = h.state.layout_box(None);
        let still = flat((r.width, r.height), 0xff11_2233);
        (h.state).show_color_pick(vec![(r, still)], Asker::Portal(object));
        h.pointer_to(50.0, 50.0);
        let at = |s: &State| s.panels.colorpick.as_ref().and_then(|v| v.pick.model.point());
        let hold = |h: &mut crate::harness::Harness, source, down| {
            h.from(source, |s| s.handle_key((KEY_RIGHT + 8).into(), down, InputTime::now()));
        };
        hold(&mut h, InputSource::App, true);
        h.run_for(300);
        assert_eq!(at(&h.state), Some((50.0, 50.0)), "an app's key moves nothing");
        hold(&mut h, InputSource::App, false);
        hold(&mut h, InputSource::Physical, true);
        h.until("the loupe walks", |s| at(s) == Some((54.5, 50.5)));
        hold(&mut h, InputSource::Physical, false);
    }

    #[test]
    fn a_session_let_to_answer_prompts_picks_a_colour_for_another_app() {
        const DESK: &str = "org.example.Desk";
        for (asker, may) in [("org.example.Chat", true), (DESK, false), ("", false)] {
            let mut h = Harness::new();
            h.output("o", 800, 600);
            let mut portal = Portal::new(&mut h);
            let keys = portal.session(&mut h, DESK, true);
            portals_picker(&mut h, &mut portal, asker);
            arm(&mut h);
            portal.click(&mut h, &keys, (50, 50));
            assert_eq!(h.state.panels.colorpick.is_none(), may, "{asker:?}");
            assert_eq!(crate::promptnotice::is_up(&h.state), !may, "{asker:?}");
        }
    }

    #[test]
    fn a_button_held_as_an_overlay_opens_is_let_go_and_its_release_does_nothing() {
        use crate::harness::LEFT;
        use crate::input::Interaction;
        for (what, picker) in [("the region overlay", false), ("the colour picker", true)] {
            let (mut h, mut c, t) = Harness::new().screen_and_window("test.app", 300, 200);
            let w = h.state.win(t.id).expect("the window");
            let (client, cap, x, y) = (w.geom.client, w.geom.caption, w.x, w.y);
            let mid =
                |r: Rect| (f64::from(x + r.x + r.width / 2), f64::from(y + r.y + r.height / 2));
            let (px, py) = mid(client);
            h.pointer_to(px, py);
            h.button(LEFT, true);
            if picker {
                let r = h.state.layout_box(None);
                let still = flat((r.width, r.height), 0xff11_2233);
                h.state.show_color_pick(vec![(r, still)], Asker::Bind);
            } else {
                h.state.open_region(false);
            }
            h.button(LEFT, false);
            h.roundtrip(&mut c);
            assert_eq!(
                c.side.buttons,
                [(LEFT, true), (LEFT, false)],
                "{what}: the window hears the release once"
            );
            assert_eq!(h.state.buttons_down, 0, "{what}: no button counts as down");
            let pointer = h.state.pointer();
            assert!(!pointer.is_grabbed(), "{what}: no click grab is left");
            assert!(h.state.panels.takes_pointer(), "{what} is still open");
            h.state.close_region();
            h.state.cancel_color_pick();
            let (cx, cy) = mid(cap);
            h.pointer_to(cx, cy);
            h.button(LEFT, true);
            assert!(
                matches!(h.state.interaction, Interaction::Move { .. }),
                "{what}: a caption press moves the window"
            );
            h.pointer_to(cx + 40.0, cy + 30.0);
            h.button(LEFT, false);
            assert_eq!(
                h.state.interaction,
                Interaction::Idle,
                "{what}: the move ends on its release"
            );
        }
    }

    #[test]
    fn the_loupe_reads_as_a_colour_well_valued_by_the_pixel_on_the_output_under_the_point() {
        use reprisekit::access::accesskit::Role;
        let t = pick_access(&view((120.0, 100.0)), 12).expect("a tree");
        let (_, well) = (t.nodes()).find(|(_, n)| n.role() == Role::ColorWell).expect("the loupe");
        assert_eq!(well.value(), Some("#aabbcc"));
        assert!(pick_access(&view((5.0, 5.0)), 12).is_none(), "no output under the point");
    }

    #[test]
    fn a_point_samples_the_output_it_is_on() {
        let v = view((0.0, 0.0));
        assert_eq!(sample(&v.stills, (5.0, 120.0)), Some(0xff11_2233));
        assert_eq!(sample(&v.stills, (100.0, 80.0)), Some(0xffaa_bbcc));
        assert_eq!(sample(&v.stills, (5.0, 5.0)), None, "no output there");
    }

    #[test]
    fn arrows_nudge_a_device_pixel_across_outputs_but_not_off_them() {
        let mut v = view((99.0, 100.0));
        assert_eq!(v.key(keysym::RIGHT), Event::Redraw);
        assert_eq!(v.model.point(), Some((100.5, 100.5)), "onto the right output");
        let mut v = view((99.0, 100.0));
        assert_eq!(v.key(keysym::UP), Event::None, "no output above");
        assert_eq!(v.key(keysym::RETURN), Event::Pick((99.0, 100.0)));
        assert_eq!(v.key(keysym::ESCAPE), Event::Cancel);

        let mut v = view((109.5, 80.0));
        let row: Vec<u32> = (0..160).collect();
        v.stills[1].1 =
            Still { width: 160, height: 120, pixels: row.repeat(120), ..flat((80, 60), 0) };
        for column in [19, 20, 21] {
            let p = v.model.point().expect("a point");
            assert_eq!(sample(&v.stills, p), Some(column));
            v.key(keysym::RIGHT);
        }
    }

    #[test]
    fn in_lock_mode_a_click_with_the_color_picker_open_goes_to_the_lock() {
        use crate::console::tests::{click_lock_cancel, in_lock_mode, lock_input};
        let (mut h, _portal, _lock) = in_lock_mode();
        let s = &mut h.state;
        let tree = s.scene.tree_create(s.layers.overlay);
        let loupe = s.scene.buffer_create(tree);
        s.panels.colorpick = Some(ColorPickView {
            pick: view((0.0, 0.0)),
            tree,
            loupe,
            tip: None,
            asker: Asker::Bind,
            pressed: Vec::new(),
            opened: None,
        });
        click_lock_cancel(&mut h);
        assert_eq!(lock_input(&h), "", "Cancel cleared the field");
    }

    #[test]
    fn in_lock_mode_a_remote_right_click_cancels_the_color_picker() {
        use crate::console::tests::{in_lock_mode, lock_input};
        let (mut h, _portal, _lock) = in_lock_mode();
        let s = &mut h.state;
        let tree = s.scene.tree_create(s.layers.overlay);
        let loupe = s.scene.buffer_create(tree);
        s.panels.colorpick = Some(ColorPickView {
            pick: view((0.0, 0.0)),
            tree,
            loupe,
            tip: None,
            asker: Asker::Bind,
            pressed: Vec::new(),
            opened: None,
        });
        s.lock.console.as_mut().unwrap().set_input("secret");
        h.remote_pointer_to(2200.0, 300.0);
        for b in [ButtonState::Pressed, ButtonState::Released] {
            h.from(crate::inputproto::InputSource::Remote, |s| {
                s.handle_button(BTN_RIGHT, b, InputTime::now())
            });
        }
        assert!(h.state.panels.colorpick.is_none());
        assert_eq!(lock_input(&h), "secret", "the lock heard nothing");
    }

    #[test]
    fn a_picker_of_ones_own_takes_a_click_at_once() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        open_over_flat(&mut h);
        let v = h.state.panels.colorpick.as_ref().expect("open");
        assert!(v.armed(Instant::now()) && !v.asked());
    }

    /// Over stills of one colour; the outputs they were taken of.
    fn open_over_flat(h: &mut crate::harness::Harness) -> Vec<String> {
        let mut taken = Vec::new();
        h.state.open_color_pick_over(Asker::Bind, |s, outputs| {
            taken = outputs.iter().map(|o| o.name()).collect();
            let still = |o| {
                let r = s.layout_box(Some(o));
                let mut c = Canvas::new(r.width as u32, r.height as u32);
                c.pixels.fill(0xff11_2233);
                Some(c)
            };
            outputs.iter().map(still).collect()
        });
        taken
    }

    #[test]
    fn in_lock_mode_the_color_picker_reads_and_reaches_the_remote_screen_only() {
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        h.remote_pointer_to(1920.0, 300.0);
        let remote = crate::virtualout::remote_outputs(&h.state)[0].name();
        assert_eq!(open_over_flat(&mut h), [remote]);
        let pick = |h: &crate::harness::Harness| {
            let v = h.state.panels.colorpick.as_ref().expect("open");
            (v.pick.area, v.pick.model.point())
        };
        let screen = Rect::new(1920, 0, 1280, 720);
        assert_eq!(pick(&h), (screen, Some((1920.0, 300.0))));
        h.state.color_pick_key(keysym::LEFT);
        assert_eq!(pick(&h).1, Some((1920.0, 300.0)), "eDP-1 is left of it");
        h.state.color_pick_key(keysym::RIGHT);
        assert_eq!(pick(&h).1, Some((1921.5, 300.5)));
        h.pointer_to(500.0, 500.0);
        assert_eq!(pick(&h).1, Some((1921.5, 300.5)), "the computer's own pointer leaves it alone");
        let v = h.state.panels.colorpick.as_ref().expect("open");
        assert_eq!(sample(&v.pick.stills, (500.0, 500.0)), None);
    }

    #[test]
    fn no_color_picker_opens_under_the_lock() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        assert_eq!(open_over_flat(&mut h), ["TEST-1"]);
        h.state.cancel_color_pick();
        crate::lockview::lock(&mut h.state);
        assert!(open_over_flat(&mut h).is_empty(), "no still is taken");
        assert!(h.state.panels.colorpick.is_none());
    }

    #[test]
    fn the_color_picker_closes_as_lock_mode_begins_and_as_it_ends() {
        let mut h = Harness::new();
        h.output("eDP-1", 1920, 1080);
        assert_eq!(open_over_flat(&mut h), ["eDP-1"]);
        assert!(h.state.panels.colorpick.is_some());
        let (mut portal, lock) = h.begin_lock_mode(&[(0, 0, 1280, 720, 100)]);
        assert!(h.state.panels.colorpick.is_none(), "closed as it begins");
        open_over_flat(&mut h);
        assert!(h.state.panels.colorpick.is_some());
        lock.object.destroy();
        h.roundtrip(&mut portal);
        assert!(!crate::console::remote_side(&h.state));
        assert!(h.state.panels.colorpick.is_none(), "closed as it ends");
    }

    #[test]
    fn a_pick_is_copied_as_lowercase_hex() {
        assert_eq!(copied(0xff3a_6ea5), "#3a6ea5");
        let s = swatch(0xffff_ffff);
        assert_eq!(s.get(0, 0), 0xff80_8080, "a grey frame");
        assert_eq!(s.get(16, 16), 0xffff_ffff);
    }
}
