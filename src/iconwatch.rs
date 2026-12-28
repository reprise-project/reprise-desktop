//! Keeps `State::icons` current: a thread warms the icon theme off the loop, then waits for a
//! directory it reads to change, or for the read of the roots under home that the theme was read
//! without, and reads the theme again; the loop then takes it, and the thread waits on.
use crate::compositor::State;
use crate::fsjobs::on_loop;
use reprisefs::dirchange::Stop;
use reprisekit::icontheme::IconTheme;
use smithay::reexports::calloop::channel::Sender;
use std::sync::{Arc, Weak};

/// The loop's end of the watch, and the [`Stop`] of the thread watching the current theme.
#[derive(Default)]
pub struct IconWatch {
    tx: Option<Sender<(Weak<IconTheme>, Arc<IconTheme>)>>,
    stop: Option<Stop>,
}

/// Runs once, after `State::new`.
pub fn setup(state: &mut State) {
    let tx = on_loop(&state.handle, "icon theme watch", |state, (watched, fresh)| {
        changed(state, &watched, fresh)
    });
    state.icon_watch.tx = Some(tx);
    watch(state);
}

/// Reads the theme the config names off the loop.
pub fn load(state: &mut State) {
    let name = state.config.icons.theme.clone();
    state.spawn_fs_job(move || {
        let theme = IconTheme::load(&name, &IconTheme::default_roots());
        theme.warm();
        Box::new(move |state| {
            // Another may have been picked meanwhile.
            if state.config.icons.theme == name {
                apply(state, theme);
                watch(state);
            }
        })
    });
}

/// A theme that the watch did not hand over needs a [`watch`] of its own.
pub fn apply(state: &mut State, theme: impl Into<Arc<IconTheme>>) {
    state.icons.set_theme(theme);
    // Which icon name a desktop file wears depends on what the theme has.
    state.rescan_desktop();
    state.invalidate_desktop();
    state.invalidate_dialogs();
    crate::tray::invalidate_icons(state);
    crate::tray::send(state, crate::tray::TrayCommand::IconTheme(state.icons.theme()));
    // An install can bring a Qt tool, or change which theme GTK and Qt are told to draw with.
    crate::toolkits::follow(state);
    relook(state);
    crate::configwatch::redraw_for_scale(state);
}

/// A cold icon shows its stand-in until it lands.
fn relook(state: &mut State) {
    state.redraw_taskbars();
    state.relook_menu_icons();
    for depth in 0..state.menus.len() {
        state.redraw_menu(depth);
    }
    state.start_panel_icons_landed();
    state.launcher_icons_landed();
    crate::trayflyout::redraw(state);
    crate::notifycenter::refresh(state);
    crate::notifyview::icons_landed(state);
    let windows: Vec<_> = state.windows.iter().map(|w| w.id).collect();
    for w in windows {
        state.retitled(w, crate::retitle::Changes::ICON);
    }
}

pub fn watch(state: &mut State) {
    // Ends the thread watching the theme before this one.
    state.icon_watch.stop = None;
    let Some(tx) = state.icon_watch.tx.clone() else {
        return;
    };
    let changed = move |watched, fresh| _ = tx.send((watched, fresh));
    state.icon_watch.stop = reprisefs::dirchange::watch_icons(state.icons.theme(), changed);
}

/// Takes the `watched` theme read afresh unless another replaced it since.
fn changed(state: &mut State, watched: &Weak<IconTheme>, fresh: Arc<IconTheme>) {
    let current = state.icons.theme();
    if !watched.upgrade().is_some_and(|t| Arc::ptr_eq(&t, &current)) {
        return;
    }
    log::info!("icon theme changed on disk, reloaded");
    apply(state, fresh);
}

#[cfg(test)]
mod tests {
    use crate::compositor::Host;
    use crate::harness::Harness;
    use reprisebus::testsession::StoppedMount;

    #[test]
    fn icon_theme_loads_never_wait_on_a_stopped_icon_folder() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let icons = reprisexdg::data_home().expect("a data home").join("icons");
        std::fs::create_dir_all(&icons).expect("mkdir");
        let stopped = StoppedMount::over(&icons);
        let mut h = Harness::with_host(crate::config::Config::default(), Host::Session);
        h.output("TEST-1", 1024, 768);
        let current = h.state.icons.theme();
        assert!(current.home_read().is_some(), "home's roots are left out");
        super::changed(&mut h.state, &std::sync::Arc::downgrade(&current), current.reload().into());
        let roots = reprisekit::icontheme::IconTheme::default_roots();
        let other = reprisekit::icontheme::IconTheme::load("Adwaita", &roots);
        super::apply(&mut h.state, other);
        h.dispatch();
        drop(stopped);
    }

    #[test]
    fn a_qt_tool_installed_under_the_same_icon_theme_gets_its_file() {
        use std::os::unix::fs::PermissionsExt;
        let bin = reprisebus::testsession::dir().join("qt-bin");
        if !reprisebus::testsession::alone(|c| _ = c.env("PATH", bin)) {
            return;
        }
        let qt = "[toolkits]\nqt_platform_theme = \"reprise\"\n";
        let mut h = Harness::with_toml(qt);
        crate::fsjobs::setup(&mut h.state);
        crate::toolkits::write_at_start(&mut h.state);
        assert_eq!(h.state.env.qt_generated, None);
        let bin = std::path::PathBuf::from(std::env::var_os("PATH").expect("a PATH"));
        std::fs::create_dir_all(&bin).expect("mkdir");
        std::fs::write(bin.join("qt6ct"), "").expect("write");
        let runs = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(bin.join("qt6ct"), runs).expect("chmod");
        let current = h.state.icons.theme();
        super::changed(&mut h.state, &std::sync::Arc::downgrade(&current), current.reload().into());
        h.until("Qt programs are told the tool", |s| s.env.qt_generated == Some("qt6ct"));
        let conf = reprisexdg::config_home().expect("a config home").join("qt6ct/qt6ct.conf");
        assert!(conf.exists());
    }

    #[test]
    fn a_picked_icon_theme_is_read_off_the_loop_and_the_last_pick_stays() {
        use crate::fsjobs::Queue;
        let mut h = Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let start = h.state.config.clone();
        let mut picked = start.clone();
        picked.icons.theme = "picked".into();
        crate::configwatch::reload(&mut h.state, picked.clone());
        assert_eq!(h.state.icons.theme_name(), start.icons.theme, "read on a job");
        reprisebus::testbus::until("the read ends", || h.state.fsjobs.idle(Queue::Files));
        h.state.fsjobs.hold(Queue::Files, true);
        crate::configwatch::reload(&mut h.state, start.clone());
        h.dispatch();
        assert_eq!(h.state.icons.theme_name(), start.icons.theme, "an older pick never lands");
        h.state.fsjobs.hold(Queue::Files, false);
        crate::configwatch::reload(&mut h.state, picked);
        h.until("the pick lands", |s| s.icons.theme_name() == "picked");
    }

    #[test]
    fn an_icon_under_a_home_that_stopped_holds_only_itself() {
        use reprisekit::icontheme::IconTheme;
        if !reprisebus::testsession::alone_with_mounts() {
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
        let loaded = IconTheme::load("test", &[icons.clone(), system]);
        loaded.warm();
        let mut h = Harness::new();
        crate::fsjobs::setup(&mut h.state);
        h.state.icons.set_theme(loaded);
        let stopped = StoppedMount::over(&icons);
        assert_eq!(h.state.icons.get_unread("web-app", 16), None);
        assert_eq!(h.state.icons.get_unread("tool", 16), None);
        h.state.decode_wanted_icons();
        assert_eq!(h.state.icon_jobs.decoding.len(), 2);
        h.until("the icon beside the silent one", |s| s.icon_jobs.decoding.keys().eq(["web-app"]));
        drop(stopped);
    }
}
