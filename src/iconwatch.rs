//! Keeps `State::icons` current: a thread warms the icon theme off the loop, then waits for a
//! directory it reads to change, or for the read of the roots under home that the theme was read
//! without; the loop then reloads the theme.
use crate::compositor::State;
use reprisefs::dirchange::{Stop, Woke};
use reprisekit::icontheme::IconTheme;
use smithay::reexports::calloop::channel::{self, Event, Sender};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// One package install is one reload.
const SETTLE: Duration = Duration::from_millis(500);

/// The loop's end of the watch, and the [`Stop`] of the thread watching the current theme.
#[derive(Default)]
pub struct IconWatch {
    tx: Option<Sender<Weak<IconTheme>>>,
    stop: Option<Stop>,
}

/// Runs once, after `State::new`.
pub fn setup(state: &mut State) {
    let (tx, rx) = channel::channel::<Weak<IconTheme>>();
    let joined = state.handle.insert_source(rx, |ev, _, state| {
        if let Event::Msg(watched) = ev {
            changed(state, &watched);
        }
    });
    match joined {
        Ok(_) => state.icon_watch.tx = Some(tx),
        Err(e) => log::warn!("icon theme watch: {}", e.error),
    }
    watch(state);
}

pub fn apply(state: &mut State, theme: IconTheme) {
    state.icons.set_theme(theme);
    // Which icon name a desktop file wears depends on what the theme has.
    state.rescan_desktop();
    state.invalidate_desktop();
    state.invalidate_dialogs();
    crate::tray::invalidate_icons(state);
    crate::tray::send(
        state,
        crate::tray::TrayCommand::IconTheme(state.icons.theme()),
    );
    // An install can change which theme GTK and the Qt conf are told to draw with.
    if crate::toolkits::refresh(state) {
        crate::spawn::export_session_env(&state.env);
    }
    let appearance = crate::tray::settings::Appearance::live(state);
    state.sync_x11_look(&appearance);
    crate::tray::send(
        state,
        crate::tray::TrayCommand::Appearance(Box::new(appearance)),
    );
    relook(state);
    watch(state);
}

/// A cold icon shows its stand-in until it lands.
fn relook(state: &mut State) {
    state.redraw_taskbars();
    state.relook_menu_icons();
    for depth in 0..state.menus.len() {
        state.redraw_menu(depth);
    }
    state.start_panel_icons_landed(&[], true);
    state.launcher_icons_landed();
    crate::trayflyout::icons_landed(state);
    crate::notifycenter::refresh(state);
    crate::notifyview::icons_landed(state);
    let windows: Vec<_> = state.windows.iter().map(|w| w.id).collect();
    for w in windows {
        state.retitled(w, crate::retitle::Changes::ICON);
    }
}

fn watch(state: &mut State) {
    // Ends the thread watching the theme before this one.
    state.icon_watch.stop = None;
    let Some(tx) = state.icon_watch.tx.clone() else {
        return;
    };
    let (stop, stopped) = match reprisefs::dirchange::stop() {
        Ok(pair) => pair,
        Err(e) => {
            log::warn!("icon theme watch: {e}");
            return;
        }
    };
    state.icon_watch.stop = Some(stop);
    let theme = state.icons.theme();
    let spawned = std::thread::Builder::new()
        .name("icon-watch".into())
        .spawn(move || {
            theme.warm();
            let (dirs, read) = (theme.watch_dirs(), home_read(&theme));
            let watched = Arc::downgrade(&theme);
            drop(theme);
            if let Ok(Woke::Changed) =
                reprisefs::dirchange::wait_or_read(&dirs, SETTLE, &stopped, read)
            {
                let _ = tx.send(watched);
            }
        });
    if let Err(e) = spawned {
        log::warn!("icon theme watch: {e}");
    }
}

/// For a theme read without home's roots: the end of that read, with the whole theme once it found
/// one.
fn home_read(
    theme: &IconTheme,
) -> Option<(reprisefs::dirchange::Stopped, impl FnOnce() -> bool + use<>)> {
    let read = theme.home_read()?;
    let (stop, ended) = reprisefs::dirchange::stop().ok()?;
    read.on_end(stop);
    Some((ended, move || read.found()))
}

/// Reads the theme again unless another replaced it since.
fn changed(state: &mut State, watched: &Weak<IconTheme>) {
    let current = state.icons.theme();
    if !watched.upgrade().is_some_and(|t| Arc::ptr_eq(&t, &current)) {
        return;
    }
    log::info!("icon theme changed on disk, reloading");
    apply(state, current.reload());
    crate::configwatch::redraw_for_scale(state);
}

#[cfg(test)]
mod tests {
    use crate::compositor::Host;
    use crate::harness::{Harness, StoppedMount, in_child_with_mounts};

    /// At the session's start, after a change on disk and after a theme change in the settings.
    #[test]
    fn icon_theme_loads_never_wait_on_a_stopped_icon_folder() {
        if !in_child_with_mounts(
            "iconwatch::tests::icon_theme_loads_never_wait_on_a_stopped_icon_folder",
        ) {
            return;
        }
        let icons = reprisexdg::data_home().expect("a data home").join("icons");
        std::fs::create_dir_all(&icons).expect("mkdir");
        let stopped = StoppedMount::over(&icons);
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        h.output("TEST-1", 1024, 768);
        let current = h.state.icons.theme();
        assert!(current.home_read().is_some(), "home's roots are left out");
        super::changed(&mut h.state, &std::sync::Arc::downgrade(&current));
        let roots = reprisekit::icontheme::IconTheme::default_roots();
        let other = reprisekit::icontheme::IconTheme::load("Adwaita", &roots);
        super::apply(&mut h.state, other);
        h.dispatch();
        drop(stopped);
    }

    #[test]
    fn a_small_icon_under_a_home_that_stopped_is_left_to_a_job() {
        use reprisekit::icontheme::IconTheme;
        if !in_child_with_mounts(
            "iconwatch::tests::a_small_icon_under_a_home_that_stopped_is_left_to_a_job",
        ) {
            return;
        }
        let icons = reprisexdg::data_home().expect("a data home").join("icons");
        let index = "[Icon Theme]\nName=Test\nDirectories=16x16/apps\n\n[16x16/apps]\nSize=16\n";
        let theme = |root: &std::path::Path, name: &str| {
            let apps = root.join("test/16x16/apps");
            std::fs::create_dir_all(&apps).expect("mkdir");
            std::fs::write(root.join("test/index.theme"), index).expect("write");
            let art = image::RgbaImage::from_pixel(16, 16, image::Rgba([0xff, 0, 0, 0xff]));
            art.save(apps.join(format!("{name}.png"))).expect("write");
        };
        let system = crate::harness::scratch().join("system-icons");
        theme(&icons, "web-app");
        theme(&system, "tool");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"/>"##;
        std::fs::write(system.join("test/16x16/apps/drawing.svg"), svg).expect("write");
        let loaded = IconTheme::load("test", &[icons.clone(), system]);
        loaded.warm();
        let mut h = Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.icons.set_theme(loaded);
        let stopped = StoppedMount::over(&icons);
        assert!(h.state.icons.get_unread("tool", 16).flatten().is_some());
        assert_eq!(h.state.icons.get_unread("web-app", 16), None);
        assert_eq!(h.state.icons.get_unread("drawing", 16), None);
        h.state.decode_wanted_icons();
        assert_eq!(h.state.icon_jobs.decoding.len(), 2);
        h.until("the drawing beside the silent icon", |s| {
            s.icon_jobs.decoding.keys().eq(["web-app"])
        });
        drop(stopped);
    }
}
