//! The balloon that tells the person why a consent prompt ignored a press or key: it came from an
//! app's RemoteDesktop session ([`crate::consent`]). One shows at a time, in `layers.overlay`
//! beside the prompt and never over it or another, and the pointer passes through it. Each refused press
//! keeps it up for [`HOLD`] more; it goes with the prompt ([`sync`]). Over the area overlay and
//! the colour picker, which fill the screens, it is a plain box at the edge of the screen away
//! from the pointer. A screen reader hears it as it appears.

use std::time::Duration;

use reprisekit::access::{ROOT, Tree, accesskit::Role};
use reprisekit::controls::tooltip::{
    Stem, balloon_size, draw_balloon_tip_at, draw_info_tip, info_size, place_at_box,
};
use reprisekit::raster::Target;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use reprisescene::{Input, TreeId};
use smithay::output::Output;
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::compositor::State;
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::window::WindowId;

const HOLD: Duration = Duration::from_secs(6);
/// The room for the program's name, at 100% text.
const NAME_W: i32 = 200;
/// From the screen's edge to the box over an overlay.
const GAP: i32 = 24;

/// The prompt a press or key was refused at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    Window(WindowId),
    /// A dialog of Reprise's own, by its id.
    Dialog(u64),
    /// The area overlay or colour picker a program asked for.
    Pick,
}

#[derive(Default)]
pub struct PromptNotice {
    up: Option<Up>,
    timer: Option<RegistrationToken>,
}

struct Up {
    at: At,
    /// The app id of the program that was refused.
    app: String,
    spot: Spot,
    /// None where nothing around the prompt had room.
    panel: Option<(TreeId, Rect)>,
}

/// What the notice was placed by; another one places it again.
#[derive(Clone, PartialEq)]
struct Spot {
    prompt: Rect,
    /// The other prompts up, which the balloon stays off too.
    others: Vec<Rect>,
    output: Output,
    target: Target,
}

/// The notice's two lines, `name` cut to one of them.
fn says(name: &str, theme: &Theme, text: &TextRenderer) -> (String, String) {
    let name: String = (name.chars())
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let room = theme.text.len(NAME_W) * theme.scale.max(1);
    let name = text.ellipsize(name.trim(), room, true, theme.fonts.size_px);
    let title = tr!("prompt-notice-refused", name = name.text.as_ref());
    (title, tr!("prompt-notice-own-input"))
}

/// Where a balloon of `size` goes around `prompt` on `screen`: under it, over it, else beside it;
/// None when it would cover the prompt or one of the `others` everywhere.
fn place(prompt: Rect, others: &[Rect], size: (i32, i32), screen: Rect) -> Option<(Rect, Stem)> {
    let local = Rect::new(
        prompt.x - screen.x,
        prompt.y - screen.y,
        prompt.width,
        prompt.height,
    );
    let (r, stem) = place_at_box(local, size, (screen.width, screen.height));
    let (w, h) = size;
    let y = prompt
        .y
        .clamp(screen.y, (screen.bottom() - h).max(screen.y));
    [
        (Rect::new(r.x + screen.x, r.y + screen.y, w, h), stem),
        (Rect::new(prompt.right(), y, w, h), Stem::Up),
        (Rect::new(prompt.x - w, y, w, h), Stem::Up),
    ]
    .into_iter()
    .find(|(r, _)| {
        let covers = |p: &Rect| !r.intersect(p).is_empty();
        r.intersect(&screen) == *r && !covers(&prompt) && !others.iter().any(covers)
    })
}

/// The prompts up besides the one at `at`: the portal's windows and Reprise's consent forms.
fn others(state: &State, at: At) -> Vec<Rect> {
    let windows = (state.windows.iter())
        .filter(|w| w.consent && w.mapped && At::Window(w.id) != at)
        .filter(|w| state.scene.enabled(w.tree) && state.on_current_desktop(w.id))
        .map(|w| w.frame_rect());
    let forms = (state.dialogs.views.iter())
        .filter(|v| v.dialog.form().is_some_and(|f| f.open_page().is_consent()))
        .filter(|v| At::Dialog(v.id) != at)
        .map(|v| v.rect());
    windows.chain(forms).collect()
}

/// Where the prompt at `at` stands now; None once it is gone or out of sight.
fn spot(state: &State, at: At) -> Option<Spot> {
    if state.desktop_locked() {
        return None;
    }
    let pointer = state.pointer_location();
    let (prompt, (x, y)) = match at {
        At::Window(w) => {
            let win = state.win(w).filter(|x| x.mapped)?;
            let shown = state.scene.enabled(win.tree) && state.on_current_desktop(w);
            let r = win.frame_rect();
            shown.then_some((r, (r.x + r.width / 2, r.y + r.height / 2)))?
        }
        At::Dialog(id) => {
            let r = state.dialogs.views.iter().find(|v| v.id == id)?.rect();
            (r, (r.x + r.width / 2, r.y + r.height / 2))
        }
        At::Pick => {
            let asked = state.panels.region.as_ref().is_some_and(|v| v.asked())
                || state.panels.colorpick.as_ref().is_some_and(|v| v.asked());
            asked.then_some((Rect::default(), (pointer.x as i32, pointer.y as i32)))?
        }
    };
    let output = (state.output_at(f64::from(x), f64::from(y))).or_else(|| state.first_output())?;
    let target = state.target_at(Some(&output));
    Some(Spot {
        prompt,
        others: others(state, at),
        output,
        target,
    })
}

/// An app's session was refused at `at`: say so there, or keep what says it already up longer.
pub fn show(state: &mut State, at: At) {
    let app = state.inputproto.controlling_app().to_string();
    let same = |u: &Up| u.at == at && u.app == app;
    if !state.prompt_notice.up.as_ref().is_some_and(same) {
        put(state, at, app);
    }
    if state.prompt_notice.up.is_some() {
        hold(state);
    }
}

fn hold(state: &mut State) {
    if let Some(t) = state.prompt_notice.timer.take() {
        state.handle.remove(t);
    }
    let gone = (state.handle).insert_source(Timer::from_duration(HOLD), |_, _, state| {
        expire(state);
        TimeoutAction::Drop
    });
    match gone {
        Ok(t) => state.prompt_notice.timer = Some(t),
        Err(e) => log::warn!("prompt notice: no hide timer: {}", e.error),
    }
}

fn expire(state: &mut State) {
    state.prompt_notice.timer = None;
    hide(state);
}

fn put(state: &mut State, at: At, app: String) {
    take_down(state);
    let Some(spot) = spot(state, at) else {
        return hide(state);
    };
    let name = crate::privacy::app_name(state, &app);
    log::info!("{name:?} may not answer the prompt it was refused at");
    let scale = spot.target.scale();
    let theme = state.config.theme.scaled(scale);
    let text = state.text.for_target(spot.target);
    let (title, body) = says(&name, &theme, text);
    let screen = state.layout_box(Some(&spot.output));
    let layout = |(w, h): (i32, i32)| ((w + scale - 1) / scale, (h + scale - 1) / scale);
    let drawn = match at {
        At::Pick => {
            let body = format!("{title}\n{body}");
            let (w, h) = layout(info_size(text, &theme, &body));
            let upper = state.pointer_location().y < f64::from(screen.y + screen.height / 2);
            let y = match upper {
                true => screen.bottom() - GAP - h,
                false => screen.y + GAP,
            };
            let r = Rect::new(screen.x + (screen.width - w) / 2, y, w, h);
            Some((draw_info_tip(&theme, text, &body), r))
        }
        _ => {
            let size = layout(balloon_size(text, &theme, &title, &body));
            place(spot.prompt, &spot.others, size, screen)
                .map(|(r, stem)| (draw_balloon_tip_at(&theme, text, &title, &body, 1, stem), r))
        }
    };
    let panel = drawn.map(|(canvas, r)| {
        let scene = &mut state.scene;
        let tree = scene.tree_create(state.layers.overlay);
        crate::glass::leave_out(scene, tree);
        crate::output::keep_on(scene, tree, &spot.output);
        scene.set_position(tree, r.x, r.y);
        let buffer = scene.buffer_create(tree);
        scene.set_input(buffer, Input::Passthrough);
        upload_scaled(scene, buffer, &canvas, scale);
        state.redraw_nodes(Vec::new(), &[tree.into()]);
        (tree, r)
    });
    state.prompt_notice.up = Some(Up {
        at,
        app,
        spot,
        panel,
    });
    crate::access::touch(state);
}

fn take_down(state: &mut State) {
    if let Some((tree, _)) = state.prompt_notice.up.take().and_then(|u| u.panel) {
        state.destroy_redrawn(tree);
    }
}

pub fn hide(state: &mut State) {
    if let Some(t) = state.prompt_notice.timer.take() {
        state.handle.remove(t);
    }
    if state.prompt_notice.up.is_some() {
        take_down(state);
        crate::access::touch(state);
    }
}

/// Follow the prompt the notice is about: gone with it, and placed again when it or its screen
/// changed. Runs at each turn's end.
pub fn sync(state: &mut State) {
    let Some(up) = &state.prompt_notice.up else {
        return;
    };
    match spot(state, up.at) {
        None => hide(state),
        Some(now) if now != up.spot && up.at != At::Pick => redraw(state),
        Some(_) => {}
    }
}

/// Draw it again, for a new look, text size or place.
pub fn redraw(state: &mut State) {
    if let Some((at, app)) = (state.prompt_notice.up.as_ref()).map(|u| (u.at, u.app.clone())) {
        put(state, at, app);
    }
}

pub fn is_up(state: &State) -> bool {
    state.prompt_notice.up.is_some()
}

/// The notice for a reader, a polite alert; its first tree is staged (`access::staged`).
pub fn access(state: &State) -> Option<Tree> {
    let up = state.prompt_notice.up.as_ref()?;
    let r = up.panel.map_or(up.spot.prompt, |(_, r)| r);
    let mut tree = crate::access::root(Role::Window, &tr!("osd-access-name"), r);
    let theme = state.config.theme.scaled(up.spot.target.scale());
    let name = crate::privacy::app_name(state, &up.app);
    let (title, body) = says(&name, &theme, state.text.for_target(up.spot.target));
    let inner = Rect::new(0, 0, r.width, r.height);
    reprisekit::controls::osd::access(&format!("{title} {body}"), inner, &mut tree, ROOT);
    Some(tree)
}

#[cfg(test)]
mod tests {
    use smithay::backend::input::{ButtonState, InputTime};

    use super::*;
    use crate::consent::tests::{open_location_prompt, prompt_and_window};
    use crate::harness::Harness;
    use crate::remotekeys::{KeysId, Pointer};

    const KEY_A: u32 = 30;
    const LEFT: u32 = 0x110;

    fn click(h: &mut Harness, keys: KeysId, at: (i32, i32)) {
        let (x, y) = (f64::from(at.0), f64::from(at.1));
        let to = Pointer::MotionAbsolute("o".into(), x, y);
        h.state.keys_pointer(keys, to);
        h.state.settle_pointer();
        for down in [true, false] {
            h.state.keys_pointer(keys, Pointer::Button(LEFT, down));
        }
    }

    fn middle(r: Rect) -> (i32, i32) {
        (r.x + r.width / 2, r.y + r.height / 2)
    }

    fn says_now(h: &Harness) -> Option<String> {
        let tree = access(&h.state)?;
        let alert = (tree.nodes()).find(|(_, n)| n.role() == Role::Alert)?;
        alert.1.label().map(String::from)
    }

    #[test]
    fn a_refused_press_or_key_says_why_beside_the_prompt_and_keeps_the_focus() {
        let mut h = Harness::new();
        let ((_p, prompt), _app) = prompt_and_window(&mut h);
        let keys = (h.state).keys_create(Some("org.example.Desk".into()));
        let frame = h.state.win(prompt.id).unwrap().frame_rect();
        let says = "org.example.Desk can't answer this. Use this computer's own mouse or keyboard.";

        assert!(frame.x > 5, "room beside the prompt: {frame:?}");
        click(&mut h, keys, (frame.x - 5, frame.y + 5));
        assert!(!is_up(&h.state), "a click beside the prompt");
        h.state.focus_window(prompt.id);
        let at = middle(frame);
        let to = Pointer::MotionAbsolute("o".into(), f64::from(at.0), f64::from(at.1));
        h.state.keys_pointer(keys, to);
        h.state.keys_key(keys, KEY_A, false);
        assert!(!is_up(&h.state), "motion and a release say nothing");

        click(&mut h, keys, at);
        h.dispatch();
        assert_eq!(says_now(&h).as_deref(), Some(says));
        let (_, r) = h.state.prompt_notice.up.as_ref().unwrap().panel.unwrap();
        assert!(r.intersect(&frame).is_empty(), "{r:?} covers {frame:?}");
        assert_eq!(h.state.focused, Some(prompt.id), "the focus stays");

        hide(&mut h.state);
        h.state.keys_key(keys, KEY_A, true);
        assert_eq!(says_now(&h).as_deref(), Some(says), "a key too");
        let first = h.state.prompt_notice.up.as_ref().unwrap().panel;
        h.state.keys_key(keys, KEY_A, false);
        h.state.keys_key(keys, KEY_A, true);
        let again = h.state.prompt_notice.up.as_ref().unwrap().panel;
        assert_eq!(first, again, "the next one keeps it up");
    }

    #[test]
    fn the_notice_goes_with_the_prompt_and_follows_it() {
        let mut h = Harness::new();
        let ((mut p, prompt), _app) = prompt_and_window(&mut h);
        let keys = h.state.keys_create(Some(String::new()));
        h.state.keys_key(keys, KEY_A, true);
        let text = says_now(&h).unwrap();
        assert!(text.starts_with("An application can't"), "{text}");
        let before = h.state.prompt_notice.up.as_ref().unwrap().panel.unwrap().1;
        h.state.move_to(prompt.id, 20, 40);
        h.dispatch();
        let after = h.state.prompt_notice.up.as_ref().unwrap().panel.unwrap().1;
        assert_ne!(before, after, "it moves with the prompt");
        let surface = p.side.shells[prompt.shell].surface.clone();
        surface.attach(None, 0, 0);
        surface.commit();
        h.roundtrip(&mut p);
        h.dispatch();
        assert!(!is_up(&h.state), "the prompt closed");
        assert!(h.state.prompt_notice.timer.is_none());
    }

    #[test]
    fn a_dialog_of_reprise_and_an_area_pick_say_it_too() {
        let mut h = Harness::new();
        h.output("o", 800, 600);
        open_location_prompt(&mut h);
        let keys = (h.state).keys_create(Some("org.example.Desk".into()));
        let r = h.state.dialogs.views[0].rect();
        click(&mut h, keys, middle(r));
        let up = h.state.prompt_notice.up.as_ref().expect("a refused click");
        assert_eq!(up.at, At::Dialog(h.state.dialogs.views[0].id));
        assert!(up.panel.unwrap().1.intersect(&r).is_empty());
        h.state.close_dialog_at(0);
        h.dispatch();
        assert!(!is_up(&h.state), "the prompt closed");

        let mut portal = h.connect_portal();
        let (_pick, _log) = portal.pick_area("Paint");
        h.roundtrip(&mut portal);
        h.state
            .keys_pointer(keys, Pointer::MotionAbsolute("o".into(), 400.0, 500.0));
        h.state.keys_pointer(keys, Pointer::Button(LEFT, true));
        let up = h.state.prompt_notice.up.as_ref().expect("a refused pick");
        let (at, r) = (up.at, up.panel.unwrap().1);
        assert_eq!(at, At::Pick);
        assert!(r.bottom() < 300, "away from the pointer: {r:?}");
        h.from(crate::inputproto::InputSource::Physical, |s| {
            s.handle_button(0x111, ButtonState::Pressed, InputTime::now());
        });
        h.dispatch();
        assert!(!is_up(&h.state), "the overlay closed");
    }

    #[test]
    fn it_goes_on_its_own_a_while_after_the_last_refused_key() {
        let mut h = Harness::new();
        let ((_p, _prompt), _app) = prompt_and_window(&mut h);
        let keys = (h.state).keys_create(Some("org.example.Desk".into()));
        h.state.keys_key(keys, KEY_A, true);
        let timer = h.state.prompt_notice.timer.take().unwrap();
        h.state.handle.remove(timer);
        expire(&mut h.state);
        assert!(!is_up(&h.state));
        h.state.keys_key(keys, KEY_A, false);
        h.state.keys_key(keys, KEY_A, true);
        assert!(is_up(&h.state), "the next one brings it back");
    }

    #[test]
    fn the_balloon_never_covers_the_prompt() {
        let screen = Rect::new(100, 0, 800, 600);
        let size = (300, 80);
        for (prompt, want) in [
            (Rect::new(300, 200, 400, 160), Some(((300, 360), Stem::Up))),
            (
                Rect::new(300, 440, 400, 160),
                Some(((300, 360), Stem::Down)),
            ),
            (Rect::new(100, 20, 400, 560), Some(((500, 20), Stem::Up))),
            (Rect::new(500, 20, 400, 560), Some(((200, 20), Stem::Up))),
            (Rect::new(150, 20, 700, 560), None),
        ] {
            let got = place(prompt, &[], size, screen);
            assert_eq!(got.map(|(r, s)| ((r.x, r.y), s)), want, "{prompt:?}");
        }
    }

    #[test]
    fn the_balloon_stays_off_a_second_prompt_too() {
        let mut h = Harness::new();
        let ((mut p, prompt), _app) = prompt_and_window(&mut h);
        let second = h.map_toplevel(&mut p, crate::mapfocus::CONSENT_APP_ID, 300, 300);
        h.state.move_to(prompt.id, 20, 40);
        h.state.move_to(second.id, 480, 40);
        h.state.focus_window(prompt.id);
        let keys = (h.state).keys_create(Some("org.example.Desk".into()));
        h.state.keys_key(keys, KEY_A, true);
        let panel = |h: &Harness| h.state.prompt_notice.up.as_ref().unwrap().panel;
        let frame = |h: &Harness, id| h.state.win(id).unwrap().frame_rect();
        let (_, under) = panel(&h).expect("room under the prompt");
        assert!(under.y >= frame(&h, prompt.id).bottom());

        h.state.move_to(second.id, under.right() - 10, under.y);
        h.dispatch();
        let (_, beside) = panel(&h).expect("room beside the prompt");
        for id in [prompt.id, second.id] {
            let f = frame(&h, id);
            assert!(beside.intersect(&f).is_empty(), "{beside:?} covers {f:?}");
        }

        h.state.move_to(second.id, under.right() - 10, 40);
        h.dispatch();
        assert!(panel(&h).is_none(), "a prompt on every side");
        assert!(says_now(&h).is_some(), "a screen reader still hears it");
    }

    #[test]
    fn a_key_slow_keys_holds_names_its_program() {
        let mut h = Harness::new();
        let ((_p, _prompt), _app) = prompt_and_window(&mut h);
        let a = &mut h.state.config.accessibility;
        a.slow_keys = true;
        a.slow_keys_delay = 1;
        h.state.aids_configured();
        let keys = (h.state).keys_create(Some("org.example.Desk".into()));
        h.state.keys_key(keys, KEY_A, true);
        assert!(!is_up(&h.state), "held back");
        std::thread::sleep(Duration::from_millis(20));
        h.dispatch();
        let says = says_now(&h).expect("accepted, then refused");
        assert!(says.starts_with("org.example.Desk can't"), "{says}");
    }

    #[test]
    fn a_long_name_is_cut_and_the_balloon_fits_a_small_screen_at_every_size() {
        let name = "A program\nwith a name that goes on and on and on well past any line";
        use reprisekit::interface::Interface;
        let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
        for (look, pct) in looks.into_iter().flat_map(|l| [(l, 100), (l, 200)]) {
            for scale in [1, 2] {
                let theme = reprisekit::interfaces::theme_for(look);
                let theme = theme.with_form_text(pct).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let (title, body) = says(name, &theme, &text);
                assert!(title.ends_with("... can't answer this."), "{title}");
                assert!(!title.contains('\n'));
                let (w, h) = balloon_size(&text, &theme, &title, &body);
                assert!(
                    w <= 800 * scale && h <= 220 * scale,
                    "{look:?} {pct}% x{scale}: {w}x{h}"
                );
            }
        }
    }
}
