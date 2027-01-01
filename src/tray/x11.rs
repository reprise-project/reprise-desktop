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

/// The X server went.
pub(crate) fn drop_all_x11(state: &mut State) {
    let icons = state.tray.iter().flat_map(|t| t.all()).filter_map(|i| i.x11);
    for window in icons.collect::<Vec<_>>() {
        handle_event(state, TrayEvent::Removed(id(window)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
