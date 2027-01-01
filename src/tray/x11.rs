//! The icons of the old X11 kind ([`crate::xwayland::tray`]) as items of the tray.

use reprisebus::peer::AppIdentity;
use reprisefs::apps::AppEntry;
use reprisekit::tr;

use super::{ItemIcon, TrayEvent, TrayItem, dbus, handle_event};
use crate::compositor::State;
use crate::xwayland::tray::Icon;

/// The class of every icon of a program in Wine, which draws them all in this process of its own.
const WINE_CLASS: &str = "explorer.exe";

fn id(window: u32) -> String {
    format!("x11:{window:#x}")
}

fn item(icon: Icon, apps: &[AppEntry]) -> TrayItem {
    let id = id(icon.window);
    let class = icon.class.as_deref();
    let (key, title) = dbus::names(&icon.app, class, None, icon.title, &id, apps);
    let (mut title, _) = dbus::item_texts(title, None);
    let host = matches!(icon.app, AppIdentity::Host { .. });
    if host && title.is_empty() && class == Some(WINE_CLASS) {
        title = tr!("misc-tray-wine");
    }
    TrayItem {
        id,
        key,
        tooltip: title.clone(),
        title,
        icon: ItemIcon { pixmaps: icon.picture.into_iter().collect(), ..Default::default() },
        pid: i32::try_from(icon.pid).ok(),
        app_id: dbus::app_id_of(&icon.app, apps),
        sandboxed: matches!(icon.app, AppIdentity::Sandboxed { .. }),
        x11: Some(icon.window),
        ..Default::default()
    }
}

pub(crate) fn show_x11(state: &mut State, icon: Icon) {
    let event = match icon.picture {
        Some(_) => TrayEvent::Updated(item(icon, &state.app_index)),
        None => TrayEvent::Removed(id(icon.window)),
    };
    handle_event(state, event);
}

/// Whether process `pid` draws one of them.
pub(crate) fn draws_x11(state: &State, pid: i32) -> bool {
    (state.tray.iter().flat_map(|t| t.all())).any(|i| i.x11.is_some() && i.pid == Some(pid))
}

/// The X server went.
pub(crate) fn drop_all_x11(state: &mut State) {
    let icons = state.tray.iter().flat_map(|t| t.all()).filter_map(|i| i.x11);
    for window in icons.collect::<Vec<_>>() {
        handle_event(state, TrayEvent::Removed(id(window)));
    }
}

#[cfg(test)]
mod tests {
    use reprisekit::icon::IconSource;

    use super::*;
    use crate::harness::Harness;
    use crate::tray::{ClickKind, TrayCommand};

    fn icon(class: &str, title: &str) -> Icon {
        Icon {
            window: 7,
            pid: 1,
            app: AppIdentity::Host { desktop_id: None },
            class: Some(class.into()),
            title: Some(title.into()),
            picture: None,
        }
    }

    #[test]
    fn a_sandboxed_icon_goes_under_its_app_and_wines_under_wine() {
        let host = AppIdentity::Host { desktop_id: None };
        let app = AppIdentity::Sandboxed { app_id: "org.example.App".into() };
        for (app, class, title, want) in [
            (&host, "explorer.exe", "", ("explorer.exe", "Wine program")),
            (&host, "explorer.exe", "Mail", ("explorer.exe", "Mail")),
            (&host, "keepass", "", ("keepass", "")),
            (&app, "explorer.exe", "Firefox", ("org.example.App", "org.example.App")),
            (&AppIdentity::Unknown, "explorer.exe", "Firefox", ("x11:0x7", "")),
        ] {
            let item = item(Icon { app: app.clone(), ..icon(class, title) }, &[]);
            assert_eq!((&*item.key, &*item.title), want, "{class} {title} {app:?}");
            assert_eq!(item.sandboxed, matches!(app, AppIdentity::Sandboxed { .. }));
        }
    }

    #[test]
    fn a_click_on_wines_icon_lets_a_program_in_wine_come_up_once() {
        use crate::mapfocus::tests::{reap, sleep_as};
        let dir = crate::harness::scratch_dir("wine-icon");
        let (wine, java) = (sleep_as(&dir, "wine-preloader"), sleep_as(&dir, "java"));
        for (what, draws, asks, comes) in [
            ("a program in Wine", wine(), Some(wine()), true),
            ("one outside Wine", wine(), Some(java()), false),
            ("an icon of another program", java(), Some(wine()), false),
            ("a tip of Wine's own process", wine(), None, false),
        ] {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let _tray = super::super::headless(&mut h.state);
            let x = h.connect_x11();
            let window = h.map_x11(&x, "asks", 300, 200);
            h.state.win_mut(window).unwrap().x11_pid =
                Some(asks.as_ref().unwrap_or(&draws).id() as i32);
            let front = h.map_x11(&x, "front", 300, 200);
            h.state.focus_window(front);
            let drawn = IconSource { width: 1, height: 1, pixels: vec![u32::MAX] };
            let icon = Icon { pid: draws.id(), picture: Some(drawn), ..icon("explorer.exe", "") };
            show_x11(&mut h.state, icon);
            let (id, kind) = (id(7), ClickKind::Activate);
            let click = TrayCommand::Click { id, x: 9, y: 9, kind, token: None, by_key: false };
            super::super::send(&mut h.state, click);
            let xid = h.x11_id(window);
            for comes in [comes, false] {
                crate::focus::tests::ask_active(&mut h, &x, xid);
                assert_eq!(h.state.focused == Some(window), comes, "{what}");
                h.state.focus_window(front);
            }
            asks.into_iter().chain([draws]).for_each(reap);
        }
    }
}
