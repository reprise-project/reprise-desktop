//! Where pointer and keyboard input goes right now, as plain text: one line per item, logged at
//! info and answered to `org.reprise.Tray.DumpInput`
//! (`busctl --user call org.reprise.Tray /org/reprise/Tray org.reprise.Tray DumpInput`).
//! A line names a surface by its window's id and app id, else by what holds it (a layer surface,
//! a popup) and its client's pid and program name; as elsewhere in the log, no window title.

use std::fmt::Write as _;

use smithay::desktop::find_popup_root_surface;
use smithay::input::pointer::{ClickGrab, GrabStartData};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint};

use crate::compositor::State;
use crate::input::Hit;
use crate::popups::Popup;
use crate::xdnd::PointerFocus;

/// [`lines`], each written to the log; answered as one text, a line each.
pub fn log(state: &State) -> String {
    let lines = lines(state);
    for l in &lines {
        log::info!("input: {l}");
    }
    lines.join("\n")
}

/// The input routing, one line per item.
pub fn lines(state: &State) -> Vec<String> {
    let mut out = Vec::new();
    let pos = state.pointer_location();
    let hit = state.scene_hit(pos);
    out.push(format!(
        "pointer at {:.0},{:.0} over {}",
        pos.x,
        pos.y,
        describe_hit(state, &hit)
    ));
    let pointer = state.seat.get_pointer();
    let focus = (pointer.as_ref()).and_then(|p| p.current_focus());
    out.push(format!(
        "pointer focus: {}",
        describe_focus(state, focus.as_ref())
    ));
    out.push(format!("pointer grab: {}", grab(state)));
    out.push(format!(
        "buttons: down {} seat {:?} commit {:?} bind {:?} consent {:?} wake {}",
        state.buttons_down,
        state.seat_buttons,
        state.commit_buttons,
        state.mouse_binds.held,
        state.inputproto.consent_held,
        state.wake.held.len(),
    ));
    out.push(format!("interaction: {:?}", state.interaction));
    out.push(format!(
        "routing: locked {} drag {} desktop_pressed {} capture {} region {} colorpick {}",
        state.desktop_locked(),
        state.drag_running(),
        state.desktop_pressed,
        state.inputproto.captured(),
        state.panels.region.is_some(),
        state.panels.colorpick.is_some(),
    ));
    for bar in &state.bars {
        out.push(format!(
            "taskbar {}: {}",
            bar.output.name(),
            bar.input_parts()
        ));
    }
    if let Some(k) = &state.bar_shared.keys {
        let on = state
            .bar(k.bar)
            .map(|b| b.output.name())
            .unwrap_or_default();
        out.push(format!("taskbar keys: {on} at {:?}", k.at));
    }
    let open: Vec<_> = Popup::open(state).map(|p| format!("{p:?}")).collect();
    out.push(format!("popups: {}", list(&open)));
    for (depth, m) in state.menus.iter().enumerate() {
        out.push(format!(
            "menu {depth}: {} from {:?}, {} rows, hovered {:?}",
            m.kind.name(),
            m.from,
            m.items.len(),
            m.hovered
        ));
    }
    if crate::popupgrab::open(state) {
        out.push("client popups: open".into());
    }
    let keyboard = state.seat.get_keyboard();
    let kfocus = (keyboard.as_ref()).and_then(|k| k.current_focus());
    out.push(format!(
        "keyboard focus: {}{}",
        kfocus
            .as_ref()
            .map_or("none".into(), |s| describe_surface(state, s)),
        match keyboard.is_some_and(|k| k.is_grabbed()) {
            true => ", grabbed",
            false => "",
        }
    ));
    out.push(format!(
        "focused window: {}",
        state
            .focused
            .map_or("none".into(), |w| describe_window(state, w))
    ));
    out.push(format!("constraint: {}", constraint(state)));
    out
}

fn list(items: &[String]) -> String {
    match items.is_empty() {
        true => "none".into(),
        false => items.join(", "),
    }
}

/// A press at the point would go to this; a client surface by its owner.
pub(crate) fn describe_hit(state: &State, hit: &Hit) -> String {
    match hit {
        Hit::Surface { surface, .. } => describe_surface(state, surface),
        Hit::Taskbar { bar, hit } => {
            let on = state.bar(*bar).map(|b| b.output.name()).unwrap_or_default();
            format!("taskbar {on} {hit:?}")
        }
        Hit::Frame { window, hit } => format!("{hit:?} of {}", describe_window(state, *window)),
        other => format!("{other:?}"),
    }
}

fn describe_focus(state: &State, focus: Option<&PointerFocus>) -> String {
    match focus {
        None => "none".into(),
        Some(PointerFocus::Reprise) => "Reprise (an X11 drag's target)".into(),
        Some(PointerFocus::Surface(s)) => describe_surface(state, s),
    }
}

fn describe_window(state: &State, w: crate::window::WindowId) -> String {
    match state.win(w) {
        Some(win) => {
            let x11 = if win.x11().is_some() { " X11" } else { "" };
            format!("window{x11} {w:?} ({})", win.app_id())
        }
        None => format!("gone window {w:?}"),
    }
}

/// A client surface by what holds it: a window (through a subsurface or popup), a layer
/// surface, or neither.
fn describe_surface(state: &State, surface: &WlSurface) -> String {
    let root = crate::constraint::root_of(surface);
    let sub = if &root != surface {
        "subsurface of "
    } else {
        ""
    };
    if let Some(w) = state.window_for_surface(&root) {
        return format!("{sub}{}", describe_window(state, w));
    }
    let popup_root =
        (state.popups.find_popup(&root)).and_then(|k| find_popup_root_surface(&k).ok());
    let (popup, root) = match popup_root {
        Some(r) => ("popup of ", r),
        None => ("", root),
    };
    if let Some(w) = state.window_for_surface(&root) {
        return format!("{sub}{popup}{}", describe_window(state, w));
    }
    let pid = state.surface_pid(&root);
    let comm = pid.and_then(|p| std::fs::read_to_string(format!("/proc/{p}/comm")).ok());
    let mut by = String::new();
    if let Some(pid) = pid {
        let _ = write!(by, ", pid {pid}");
    }
    if let Some(c) = comm {
        let _ = write!(by, " {}", c.trim());
    }
    match state.layer_of(&root) {
        Some(l) => format!(
            "{sub}{popup}layer surface on {}{}{by}",
            l.output.name(),
            if l.mapped { "" } else { " (unmapped)" }
        ),
        None => format!("{sub}{popup}surface with no window{by}"),
    }
}

fn grab(state: &State) -> String {
    let Some(pointer) = state.seat.get_pointer() else {
        return "no pointer".into();
    };
    let drag = state.drag_running();
    let kind = pointer.with_grab(|_, g| {
        if g.downcast_ref::<crate::popupgrab::PopupPointer>().is_some() {
            "client popup"
        } else if g.downcast_ref::<ClickGrab<State>>().is_some() {
            "click"
        } else if drag {
            "drag"
        } else {
            "other"
        }
    });
    let Some(kind) = kind else {
        return "none".into();
    };
    match pointer.grab_start_data() {
        Some(GrabStartData { focus, button, .. }) => {
            let on = describe_focus(state, focus.as_ref().map(|(f, _)| f));
            format!("{kind}, button {button} on {on}")
        }
        None => kind.into(),
    }
}

fn constraint(state: &State) -> String {
    let (Some(surface), Some(pointer)) = (&state.pointers.constrained, state.seat.get_pointer())
    else {
        return "none".into();
    };
    let kind = with_pointer_constraint(surface, &pointer, |c| {
        let c = c?;
        let kind = match &*c {
            PointerConstraint::Locked(_) => "locked",
            PointerConstraint::Confined(_) => "confined",
        };
        Some((kind, c.is_active()))
    });
    match kind {
        Some((kind, active)) => {
            let active = if active { "active" } else { "inactive" };
            format!("{kind} ({active}) on {}", describe_surface(state, surface))
        }
        None => format!("gone from {}", describe_surface(state, surface)),
    }
}

#[cfg(test)]
mod tests {
    use super::lines;
    use crate::harness::Harness;

    fn has(lines: &[String], want: &str) -> bool {
        lines.iter().any(|l| l.contains(want))
    }

    #[test]
    fn the_dump_names_the_open_start_menu_or_start_panel() {
        for (style, popup, menu) in [
            ("classic", "popups: Menu", Some("menu 0: Entries from Bar")),
            ("glass", "popups: StartPanel", None),
        ] {
            let toml = format!("startmenu_style = \"{style}\"\n");
            let config = crate::config::Config::parse(&toml).unwrap();
            let mut h = Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            h.dispatch();
            let before = lines(&h.state);
            assert!(has(&before, "popups: none"), "{style}: {before:#?}");
            assert!(
                has(&before, "taskbar TEST-1: held start=false"),
                "{style}: {before:#?}"
            );
            let bar = h.state.bars[0].tree;
            h.state.toggle_start(bar);
            let open = lines(&h.state);
            assert!(has(&open, popup), "{style}: {open:#?}");
            if let Some(menu) = menu {
                assert!(has(&open, menu), "{style}: {open:#?}");
            }
        }
    }

    #[test]
    fn the_dump_names_a_client_popups_grab_and_its_window() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_titled(&mut c, "test.app", "Notes", (300, 200));
        let w = h.state.focused.expect("the window has the keyboard");
        let idle = lines(&h.state);
        assert!(has(&idle, "pointer grab: none"), "{idle:#?}");
        assert!(
            has(&idle, &format!("keyboard focus: window {w:?} (test.app)")),
            "{idle:#?}"
        );
        h.map_popup(&mut c, t, 100, 80);
        let held = lines(&h.state);
        assert!(has(&held, "pointer grab: client popup"), "{held:#?}");
        assert!(has(&held, "client popups: open"), "{held:#?}");
        assert!(!has(&held, "Notes"), "no window title: {held:#?}");
        assert!(
            has(
                &held,
                &format!("keyboard focus: popup of window {w:?} (test.app), grabbed")
            ),
            "{held:#?}"
        );
    }
}
