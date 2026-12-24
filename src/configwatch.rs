//! Re-reads `config.toml` when it changes: inotify watches on the file's directory (and a symlink's target's),
//! since editors and `reprise-settings` write a temp file and rename; a pure diff says what to redo.

use std::os::fd::BorrowedFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::SystemTime;

use inotify::WatchMask;
use reprisekit::tr;
use smithay::reexports::calloop::ping::{Ping, make_ping};
use smithay::reexports::calloop::{Interest, Mode, PostAction, generic::Generic};

use crate::compositor::State;
use crate::config::{Config, Notice, StartMenuStyle, keeps_settings};
use crate::dirwatch::{DirWatch, Want};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    pub fonts: bool,
    pub icons: bool,
    pub desktop: bool,
    pub keyboard: bool,
    pub cursor: bool,
    pub pointers: bool,
    /// `adaptive_sync` (top-level or per output), or an `[[outputs]]`
    /// entry: commit each output's changed keys ([`output_change`]).
    pub outputs: bool,
    pub wallpaper: WallpaperChange,
    /// `[taskbar] position`, `all_displays`, `side_width` on a side bar or `rows` on a top or
    /// bottom one: every popup closes, a balloon moves to the new corner,
    /// and a window whose caption a top bar covers moves down. Layer surfaces
    /// and maximized windows follow in `update_layout`.
    pub bar_moved: bool,
    /// `[taskbar] auto_hide`: auto-hide starts or stops
    /// (`autohideview::config_changed`) and the reserved strip changes;
    /// follow-ups are as for `bar_moved`, so a Start menu docked on a hidden
    /// bar's reveal line does not cover the whole bar.
    pub bar_hide: bool,
    pub workspaces: bool,
    pub retired: bool,
}

impl Changes {
    pub fn closes_bar_popups(&self) -> bool {
        self.bar_moved || self.bar_hide
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum WallpaperChange {
    #[default]
    None,
    Image,
    Position,
}

/// Compare two configs. Everything the compositor reads from
/// `State::config` at use needs nothing but the swap, so it is absent
/// here; `quicklaunch` is folder-backed and never re-read.
pub fn diff(old: &Config, new: &Config) -> Changes {
    Changes {
        // A new interface brings its own caption and Start fonts.
        fonts: old.theme.fonts != new.theme.fonts || old.interface != new.interface,
        icons: old.icons.theme != new.icons.theme,
        desktop: old.system_icons != new.system_icons
            || old.desktop_icons != new.desktop_icons
            || old.folders.hide_extensions != new.folders.hide_extensions
            || old.folders.show_hidden != new.folders.show_hidden,
        keyboard: crate::config::KeyboardConfig {
            layout_per_window: new.keyboard.layout_per_window,
            ..old.keyboard.clone()
        } != new.keyboard,
        cursor: old.cursor != new.cursor,
        pointers: old.mouse != new.mouse
            || old.touchpad != new.touchpad
            || old.touchscreen != new.touchscreen,
        outputs: old.adaptive_sync != new.adaptive_sync || old.outputs != new.outputs,
        wallpaper: if old.wallpaper.image != new.wallpaper.image
            || old.wallpaper.slideshow != new.wallpaper.slideshow
            || old.wallpaper.interval != new.wallpaper.interval
            || old.wallpaper.desktops != new.wallpaper.desktops
            || !(old.wallpaper.own_pictures()).eq(new.wallpaper.own_pictures())
        {
            WallpaperChange::Image
        } else if old.wallpaper != new.wallpaper {
            WallpaperChange::Position
        } else {
            WallpaperChange::None
        },
        bar_moved: old.taskbar.position != new.taskbar.position
            || old.taskbar.all_displays != new.taskbar.all_displays
            || match new.taskbar.position.is_side() {
                true => old.taskbar.side_width != new.taskbar.side_width,
                false => old.taskbar.rows != new.taskbar.rows,
            },
        bar_hide: old.taskbar.auto_hide != new.taskbar.auto_hide,
        workspaces: old.workspaces != new.workspaces,
        retired: old.retired != new.retired,
    }
}

/// What a reload redraws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Redraw {
    /// An identical config: nothing.
    Nothing,
    /// Output keys alone (`[[outputs]]`, `adaptive_sync`): the layout, when it moved.
    Layout,
    /// The look and the layout.
    All,
}

fn redraw(old: &Config, new: &Config) -> Redraw {
    let mut kept = old.clone();
    kept.outputs = new.outputs.clone();
    kept.adaptive_sync = new.adaptive_sync;
    if old == new {
        Redraw::Nothing
    } else if kept == *new {
        Redraw::Layout
    } else {
        Redraw::All
    }
}

/// Whether an outputs-only reload moves anything: an output's geometry, or the primary output
/// that holds the desktop icons, balloons and media panel.
fn lays_out(old: &Config, new: &Config, geometry_changed: bool) -> bool {
    geometry_changed || old.primary_output_name() != new.primary_output_name()
}

/// Which of one output's settings a reload changed, so it commits those
/// and nothing else: a mode set through output management and not yet
/// written survives a reload that changes another key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutputChange {
    pub mode: bool,
    pub transform: bool,
    pub scale: bool,
    pub adaptive_sync: bool,
    pub position: bool,
}

impl OutputChange {
    pub fn any(self) -> bool {
        self.mode || self.transform || self.scale || self.adaptive_sync || self.position
    }
}

pub fn output_change(old: &Config, new: &Config, name: &str) -> OutputChange {
    OutputChange {
        mode: old.mode_for_output_name(name) != new.mode_for_output_name(name),
        transform: old.transform_for_output_name(name) != new.transform_for_output_name(name),
        scale: old.scale_for_output_name(name) != new.scale_for_output_name(name),
        adaptive_sync: old.adaptive_sync_for_output_name(name)
            != new.adaptive_sync_for_output_name(name),
        position: old.position_for_output_name(name) != new.position_for_output_name(name),
    }
}

/// What the config watch covers ([`repriseconf::watch_targets`]). MOVED_TO catches the rename a
/// save through `repriseconf::write_atomic` or an editor does, CLOSE_WRITE a write in place. Not
/// CREATE: that fires on an empty new file, before whatever wrote it has put anything in it.
fn wants(path: &Path) -> Vec<Want> {
    let mask = WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO;
    repriseconf::watch_targets(path)
        .into_iter()
        .map(|(dir, only)| Want { dir, mask, only })
        .collect()
}

/// `startup` is the file's [`stamp`] before the startup read.
pub fn setup(state: &mut State, startup: Stamp) {
    let watch = match DirWatch::new() {
        Ok(w) => w,
        Err(e) => {
            log::warn!("config watch: inotify unavailable: {e}");
            return;
        }
    };
    // SAFETY: the fd is the watch's inotify fd, open for this call.
    let fd = match unsafe { BorrowedFd::borrow_raw(watch.fd()) }.try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => return log::warn!("config watch: no watch fd: {e}"),
    };
    let source = Generic::new(fd, Interest::READ, Mode::Level);
    let added = state.handle.insert_source(source, |_, _, state| {
        if state.config_watch.drain() {
            crate::stall::reload_hook();
            sync(state);
        }
        Ok(PostAction::Continue)
    });
    if let Err(e) = added {
        return log::warn!("config watch: {}", e.error);
    }
    log::info!("config watch: watching {}", state.config_path.display());
    state.config_watch.watch = Some(watch);
    let path = state.config_path.clone();
    sync_with(
        state,
        move || {
            let want = wants(&path);
            // The directory need not exist yet: a first run with no
            // `~/.config/reprise` still has to notice the file appearing, and
            // inotify watches a directory, not a path that might turn up.
            if let Some(first) = want.first()
                && let Err(e) = std::fs::create_dir_all(&first.dir)
            {
                log::warn!("config watch: cannot create {}: {e}", first.dir.display());
            }
            want
        },
        Some(startup),
    );
}

/// The config file's inode, size and mtime, or None when it is missing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp(Option<(u64, u64, u64, Option<SystemTime>)>);

/// Taken before the startup read, so a write the first watch was not up for differs from it.
pub fn stamp(path: &Path) -> Stamp {
    Stamp((std::fs::metadata(path).ok()).map(|m| (m.dev(), m.ino(), m.len(), m.modified().ok())))
}

fn sync(state: &mut State) {
    let path = state.config_path.clone();
    sync_with(state, move || wants(&path), None);
}

/// Syncs the watch to what `find` returns and, after an event named the file or when the file
/// no longer matches `since`, reads the config after it, all on a file job: a config directory
/// on a mount that stopped answering holds the job, never the loop.
fn sync_with<F>(state: &mut State, find: F, since: Option<Stamp>)
where
    F: FnOnce() -> Vec<Want> + Send + 'static,
{
    let Some(job) = state.config_watch.start() else {
        return;
    };
    let path = state.config_path.clone();
    let base = state.config_file.clone();
    state.spawn_fs_job(move || {
        let want = find();
        // Before the read, so a write between the two is not missed.
        let added = job.adder.run(&want);
        let cfg =
            (job.hit || since.is_some_and(|s| stamp(&path) != s)).then(|| self::read(&path, &base));
        Box::new(move |state: &mut State| {
            if state.config_watch.landed(&want, added) {
                // A later read follows; this one may be older than the file.
                let newer = state.config_watch.hit_pending();
                sync(state);
                if newer {
                    return;
                }
            }
            match cfg {
                Some(Read::Parsed(cfg, notice, table)) => {
                    announce(state, notice);
                    let cfg = crate::darkmode::apply(&mut state.dark_mode, *cfg, &table);
                    state.config_file = table;
                    reprisefs::binage::poke();
                    reload(state, cfg);
                }
                Some(Read::Kept(Some(notice))) => announce(state, Some(notice)),
                Some(Read::Kept(None)) | None => {}
            }
        })
    });
}

/// What a read of the config file found.
#[derive(Debug)]
pub(crate) enum Read {
    /// The config, the notice naming the keys that failed and the table read.
    Parsed(Box<Config>, Option<Notice>, toml::Table),
    /// The file did not parse or could not be read, so the running config stays. No notice
    /// for a file gone or replaced during the read: the save in progress reads it again.
    Kept(Option<Notice>),
}

/// The config at `path` with the keys that fail kept at their values in `base` (see
/// [`Config::parse_over`]).
pub(crate) fn read(path: &Path, base: &toml::Table) -> Read {
    let before = stamp(path);
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            log::error!("config {}: {e}; keeping the old one", path.display());
            let settled = e.kind() != std::io::ErrorKind::NotFound && stamp(path) == before;
            return Read::Kept(settled.then(|| crate::config::unreadable_notice(path, &e)));
        }
    };
    match Config::parse_over(&text, base) {
        Ok((cfg, dropped, table)) => {
            log::info!("config {} changed; reloading", path.display());
            crate::config::warn_stray_rows(&table);
            for d in &dropped {
                let kept = if d.kept {
                    "keeping its previous value"
                } else {
                    "using its default"
                };
                log::warn!("config {}: {}: {}; {kept}", path.display(), d.key, d.error);
            }
            let notice = crate::config::read_notice(&cfg, &dropped);
            Read::Parsed(Box::new(cfg), notice, table)
        }
        Err(e) => {
            log::error!("config {}: {e}; keeping the old one", path.display());
            let e = crate::config::parse_error(&text, &e);
            Read::Kept(Some(crate::config::broken_notice(
                path,
                &e,
                &keeps_settings(),
            )))
        }
    }
}

/// Shows `notice` unless it is the one up last.
pub fn announce(state: &mut State, notice: Option<Notice>) {
    use crate::notifyview::Own;
    let Some(n) = fresh(&mut state.config_notice, notice) else {
        return;
    };
    if n.edit {
        let editor = state.default_program("text/plain");
        let path = std::path::absolute(&state.config_path).unwrap_or(state.config_path.clone());
        let open = editor.map(|e| {
            let open = reprisefs::props::open_file(&path, &e, &state.config.terminal);
            reprisefs::props::open_command(&path, open.map(Some))
        });
        match open {
            Some(open) => crate::notifyview::notice_opening(
                state,
                Own::Config,
                &tr!("misc-config-notice-title"),
                &n.body,
                open.argv,
            ),
            None => crate::notifyview::notice(
                state,
                Own::Config,
                &tr!("misc-config-notice-title"),
                &n.body,
            ),
        }
    } else {
        crate::notifyview::notice(
            state,
            Own::Config,
            &tr!("misc-config-notice-title"),
            &n.body,
        );
    }
}

/// `notice` when it differs from `shown`, which it replaces: saving the same error again stays
/// quiet, and a read with nothing to say (None) lets the next error through.
fn fresh(shown: &mut Option<Notice>, notice: Option<Notice>) -> Option<Notice> {
    if *shown == notice {
        return None;
    }
    shown.clone_from(&notice);
    notice
}

pub(crate) fn closes_start(old: StartMenuStyle, new: StartMenuStyle) -> bool {
    old != new
}

/// Whether open menus close for `new`: their rows' height follows the text size and the look.
fn closes_menus(old: &Config, new: &Config) -> bool {
    let (a, b) = (&old.theme, &new.theme);
    a.fonts.size_px != b.fonts.size_px || a.text != b.text || old.interface != new.interface
}

fn load_fonts(state: &mut State) {
    state.fonts_landed = reprisekit::text::fonts_landed();
    state.unclaimed_fonts.reloaded(state.fonts_landed);
    state.text = crate::text::TextRenderer::load(&state.config.theme.fonts);
    state.caption_text = crate::compositor::caption_text(&state.config.theme);
    state.start_text = crate::compositor::start_text(&state.config.theme);
    state.start_panel_text = reprisekit::interfaces::start_panel_text(&state.config.theme);
    state.invalidate_desktop();
    state.widgets.redraw_all();
    for bar in &mut state.bars {
        bar.drop_picture();
    }
}

/// Loads the fonts again from the loop as soon as a font read under home lands.
pub fn wake_on_landing(state: &mut State) {
    if let Some(ping) = landing_ping(state) {
        reprisekit::text::wake_on_font_landing(move || ping.ping());
    }
}

/// A ping that runs [`fonts_landed`] on the loop.
fn landing_ping(state: &mut State) -> Option<Ping> {
    let (ping, source) = make_ping()
        .map_err(|e| log::warn!("fonts: no wake for late reads: {e}"))
        .ok()?;
    match (state.handle).insert_source(source, |_, _, state| fonts_landed(state)) {
        Ok(_) => Some(ping),
        Err(e) => {
            log::warn!("fonts: no wake for late reads: {}", e.error);
            None
        }
    }
}

/// Loads the fonts again after a font read under home ended past its wait
/// (`reprisekit::text::fonts_landed`), so a face that opens now replaces the one taken without it,
/// and draws everything in them again.
pub fn fonts_landed(state: &mut State) {
    if state.fonts_landed == reprisekit::text::fonts_landed() {
        return;
    }
    log::info!("fonts: a read under home landed; the fonts are loaded again");
    load_fonts(state);
    crate::tray::invalidate_icons(state);
    let windows: Vec<_> = (state.windows.iter())
        .filter(|w| w.mapped)
        .map(|w| w.id)
        .collect();
    for w in windows {
        state.redraw_frame(w);
    }
    redraw_text(state);
}

pub fn reload(state: &mut State, cfg: Config) {
    let redraw = redraw(&state.config, &cfg);
    if redraw == Redraw::Nothing {
        // Programs started since still get the look.
        publish_look(state);
        return;
    }
    let changes = diff(&state.config, &cfg);
    // An open Start menu shows the old rows; it opens again on the new ones at the end.
    let start = (state.config.startmenu != cfg.startmenu)
        .then(|| state.open_start_folders())
        .flatten();
    state
        .inputproto
        .shortcuts
        .configured(&state.config.global_shortcuts, &cfg.global_shortcuts);
    // The open Start menu is the old style's: close it before the swap.
    if closes_start(state.config.startmenu_style, cfg.startmenu_style) {
        state.close_start();
    }
    // An open menu's rows keep their height through `refit_menus`.
    if closes_menus(&state.config, &cfg) {
        state.close_menu();
    }
    // The old config says which output keys changed.
    let old = std::mem::replace(&mut state.config, cfg);
    state.toplevels.dirty = true;
    crate::popupfade::end_all(state);
    if old.subpixel != state.config.subpixel {
        crate::output::republish_subpixel(state);
    }
    let fonts = &state.config.theme.fonts;
    reprisekit::text::set_contrast(state.config.text_contrast, fonts.antialias);
    // Desktop cells and widgets key their pixels on the theme, which holds no contrast.
    if old.text_contrast != state.config.text_contrast {
        state.invalidate_desktop();
        state.widgets.redraw_all();
    }
    // A bar's kept picture may be of the old theme or fonts.
    for bar in &mut state.bars {
        bar.drop_picture();
    }
    // A turn between a row and a column drops the first band's width,
    // a length along the old axis.
    let bands =
        (state.bar_shared.bands).turned(old.taskbar.position, state.config.taskbar.position);
    if bands != state.bar_shared.bands {
        state.bar_shared.bands = bands;
        state.save_taskbar_state();
    }
    if old.taskbar.tray_overflow != state.config.taskbar.tray_overflow
        || old.taskbar.icons_off != state.config.taskbar.icons_off
    {
        crate::tray::replace_all(state);
    }
    crate::netspeed::sync(state);
    if old.session.restore != state.config.session.restore {
        crate::session::restore_changed(state);
    }
    if old.session.exclude != state.config.session.exclude {
        state.session.owe();
    }
    crate::sandbox::set_trusted(&state.config.clipboard.trusted_apps);
    crate::idle::config_changed(state);
    crate::autostart::needed::check(state);
    crate::awaylock::config_changed(state);
    if old.location != state.config.location {
        crate::location::config_changed(state);
    }
    if crate::autozone::wanted(&old) != crate::autozone::wanted(&state.config) {
        crate::autozone::config_changed(state);
    }
    if old.shm_gpu_copy != state.config.shm_gpu_copy {
        crate::backend::shm_gpu_copy_changed(state);
    }
    if old.xwayland_native_scale != state.config.xwayland_native_scale {
        state.sync_x11_scale();
    }
    if old.auto_rotate != state.config.auto_rotate {
        crate::autorotate::config_changed(state);
    }
    if old.capture_border != state.config.capture_border
        || old.remote_desktop.capture_border != state.config.remote_desktop.capture_border
    {
        crate::captureborder::refresh(state);
    }
    if changes.workspaces {
        state.set_desktop_count(state.config.workspaces);
    }
    if old.hidden_frame_rate != state.config.hidden_frame_rate {
        crate::surfaceproto::hidden_rate_changed(state);
    }
    if old.window_tabs && !state.config.window_tabs {
        state.ungroup_all();
    }
    let global = state.tabs_global.take();
    state.tabs_global = crate::tabsproto::advertise(&state.dh, state.config.window_tabs, global);
    crate::nightlight::recheck_profiles(state);
    crate::nightlight::update(state);
    if old.interface != state.config.interface {
        crate::loginlink::interface_changed(state);
        // Reprise's own items draw in the interface's style.
        crate::tray::invalidate_icons(state);
        crate::trayflyout::redraw(state);
    }
    // Peek turned off, or its only trigger (the Show desktop strip) gone:
    // end a peek in progress and disarm a pending timer, so reload never
    // leaves windows as outlines with nothing to bring them back.
    if !crate::peek::peek_enabled(&state.config) || !state.config.taskbar.show_desktop_button {
        crate::peek::leave(state);
    }
    let flip = state.switcher.stack.is_some() || state.switcher.leaving.is_some();
    if flip && !state.flip_wanted() {
        state.switcher_cancel();
    }
    if !state.config.clipboard.history {
        state.close_clipview();
        state.clear_history();
    }
    if changes.fonts {
        load_fonts(state);
    }
    if changes.icons {
        let roots = reprisekit::icontheme::IconTheme::default_roots();
        let loaded = reprisekit::icontheme::IconTheme::load(&state.config.icons.theme, &roots);
        crate::iconwatch::apply(state, loaded);
    }
    if changes.fonts {
        crate::tray::invalidate_icons(state);
    }
    // A rescan relayouts too; `retheme` below finds the cells drawn.
    if changes.desktop {
        state.rescan_desktop();
    }
    if changes.cursor {
        state.cursors = crate::cursor::Cursors::new(state.config.cursor.effective());
    }
    if changes.pointers {
        state.pointers.apply_all(&state.config);
    }
    match changes.wallpaper {
        WallpaperChange::Image => {
            state.apply_wallpaper_config();
            state.keep_wallpaper_files(true);
        }
        WallpaperChange::Position => {
            state.refit_wallpaper();
            crate::lockview::refit(state);
        }
        WallpaperChange::None => {}
    }
    state.water_configured();
    let geometry_changed = changes.outputs && state.apply_output_config(&old);
    if changes.keyboard {
        state.keyboard_reconfigured(&old.keyboard);
    }
    state.aids_configured();
    let (was, now) = (&old.accessibility, &state.config.accessibility);
    if (was.color_filter, was.color_filter_intensity)
        != (now.color_filter, now.color_filter_intensity)
    {
        log::info!(
            "color filter: {} at {}%",
            now.color_filter.name(),
            now.color_filter_intensity
        );
    }
    state.sync_focus_reports();
    state.mousekeys_configured();
    crate::nightlight::update(state);
    crate::notifyview::config_changed(state);
    if changes.closes_bar_popups() {
        close_bar_popups(state);
        if matches!(
            state.interaction,
            crate::input::Interaction::BarMove { .. } | crate::input::Interaction::BarSize { .. }
        ) {
            state.cancel_interaction();
        }
    }
    if changes.bar_hide {
        crate::autohideview::config_changed(state);
    }
    if redraw == Redraw::Layout {
        // Nothing drawn changed but the outputs, which a scale warm's end lays out.
        if lays_out(&old, &state.config, geometry_changed) {
            state.update_layout();
            redraw_for_scale(state);
        }
    } else {
        // `reveal_on_*` and `taskbar_hide_ms` reach the bars through the poke
        // in `retheme`'s `redraw_taskbars`.
        retheme(state);
        // The taskbar's height follows the interface and its edge `[taskbar]
        // position`, and the outputs may run another mode, scale or
        // transform: the usable areas move.
        state.update_layout();
        // `retheme` placed the shown tip in the old usable area.
        crate::tooltip::refont(state);
    }
    crate::miniview::restyle(state);
    if crate::glass::wanted(&old) != crate::glass::wanted(&state.config) {
        use smithay::wayland::background_effect::ExtBackgroundEffectHandler;
        let caps = state.capabilities();
        state.surface_protos.background_effect_changed(caps);
    }
    crate::layer::place_all_glass(state);
    // The panels follow `[debug]` and are redrawn for the new look.
    crate::debugview::config_changed(state);
    crate::darkmode::config_changed(state);
    crate::shaders::config_changed(state);
    if changes.retired {
        state.config.warn_retired();
    }
    if old.interface != state.config.interface {
        // `retheme` redrew the balloons; these keep pictures drawn for the old interface.
        crate::tray::customize_interface_changed(state);
        crate::notifycenter::refresh(state);
        reprisekit::interfaces::forget(old.interface);
    }
    drop(old);
    if redraw != Redraw::Layout {
        reprisekit::interfaces::forget_unused_styles(&state.config.glass);
    }
    state.rehover_bars();
    if let Some(open) = start.filter(|_| !state.menus.is_empty()) {
        state.reopen_start_menu(open);
    }
}

/// Every popup sits in the usable area the bar just changed, so all of them close.
fn close_bar_popups(state: &mut State) {
    for p in crate::popups::Popup::ALL {
        p.close(state);
    }
    crate::trayreveal::collapse_all(state);
    crate::tooltip::hide(state);
}

pub fn retheme(state: &mut State) {
    publish_look(state);
    // Where windows are, before their frames take the new metrics.
    state.note_ways();
    let windows: Vec<_> = state
        .windows
        .iter()
        .filter(|w| w.mapped)
        .map(|w| w.id)
        .collect();
    for w in windows {
        state.relayout(w);
    }
    // A look switch can change the taskbar's height and the frame's metrics. The layer
    // surfaces take the new work area first: the placing pass fits windows to it.
    crate::layer::outputs_changed(state);
    state.refit_wallpaper();
    redraw_text(state);
}

/// Draws again everything drawn in the fonts but the window frames: the bars, open menus (laid
/// out again), the desktop, the switcher, balloons, a shown tip, `redraw_panels`' and
/// `redraw_for_scale`'s surfaces. A look or fonts change and a font landing all come here.
fn redraw_text(state: &mut State) {
    state.redraw_taskbars();
    state.refit_menus();
    for depth in 0..state.menus.len() {
        state.redraw_menu(depth);
    }
    state.relayout_desktop();
    if state.switcher.panel.is_some() {
        state.redraw_switcher();
    }
    crate::notifyview::redraw_balloons(state);
    crate::tooltip::refont(state);
    redraw_panels(state);
    redraw_for_scale(state);
}

/// The open popups and panels drawn in the fonts that keep their place on a fonts change.
pub(crate) fn redraw_panels(state: &mut State) {
    crate::calendarview::redraw(state);
    crate::notifycenter::redraw(state);
    crate::displaysview::refresh(state);
    crate::projectorview::redraw(state);
    crate::taskpreview::refont(state);
    state.redraw_clipview();
    state.redraw_emoji();
    state.redraw_overview();
    state.redraw_osd();
    crate::promptnotice::redraw(state);
    state.redraw_key_sheet();
    state.redraw_region();
    state.redraw_color_pick();
}

/// Hands the look to programs: the session environment, the generated toolkit themes, the GTK
/// portal, X11 programs' XSETTINGS and the tray.
fn publish_look(state: &mut State) {
    let c = &state.config;
    let look = state.env.set_look(
        c.theme.colors.to_env(),
        c.interface,
        c.blue_variant,
        (
            c.look_mode(),
            c.glass.material,
            c.glass.style,
            c.glass.opaque_when_maximized,
        ),
        &c.icons.theme,
        c.cursor.effective(),
    );
    // The generated GTK theme lands in its slot before the portal names it.
    let qt = crate::toolkits::refresh(state);
    if look || qt {
        crate::spawn::export_session_env(&state.env);
    }
    let appearance = crate::tray::settings::Appearance::live(state);
    crate::spawn::theme_portal_gtk(&state.env, appearance.gtk_theme());
    state.sync_x11_look(&appearance);
    crate::tray::send(
        state,
        crate::tray::TrayCommand::Appearance(Box::new(appearance)),
    );
}

/// What `retheme` draws that `update_layout` leaves at the old draw scale: the open Start
/// panel and launcher, the dialogs, the lock screen and the security page.
pub fn redraw_for_scale(state: &mut State) {
    crate::tray::sync_icon_sizes(state);
    state.retheme_start_panel();
    state.redraw_launcher();
    for i in 0..state.dialogs.views.len() {
        // Layouts depend on the font and the frame: recompute before
        // redrawing.
        state.refit_dialog(i);
        state.redraw_dialog(i);
    }
    crate::lockview::redraw(state);
    crate::securityview::redraw(state);
    state.redraw_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A font folder under home on a mount that stopped at the start: its font is passed over, and
    /// once the mount answers the session loads its fonts again and the font opens.
    #[test]
    fn a_font_under_a_home_that_answers_late_is_loaded_once_it_does() {
        use crate::harness::{Harness, StoppedMount, in_child_with_mounts};
        if !in_child_with_mounts(
            "configwatch::tests::a_font_under_a_home_that_answers_late_is_loaded_once_it_does",
        ) {
            return;
        }
        let fonts = reprisexdg::data_home().expect("a data home").join("fonts");
        std::fs::create_dir_all(&fonts).expect("mkdir");
        let font = fonts.join("late.ttf");
        std::fs::copy(reprisekit::pins::fonts().join("tahoma.ttf"), &font).expect("copy");
        let stopped = StoppedMount::over(&fonts);
        let mut h = Harness::new();
        let started = Instant::now();
        let missed = reprisekit::text::TextRenderer::from_file(&font, 0);
        assert!(
            missed.is_none(),
            "the font is passed over while home does not answer"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "within the wait"
        );
        let loaded = h.state.text.face_stamp();
        drop(stopped);
        h.until("the fonts are loaded again", |s| {
            s.text.face_stamp() != loaded
        });
        let opens = |_: &State| reprisekit::text::TextRenderer::from_file(&font, 0).is_some();
        h.until("the font opens", opens);
    }

    /// The landing's wake reloads from the loop itself, with no turn's end to catch the count.
    #[test]
    fn a_font_landing_s_ping_loads_the_fonts_again_on_the_loop() {
        let mut h = crate::harness::Harness::new();
        let ping = landing_ping(&mut h.state).expect("a ping");
        h.state.fonts_landed = h.state.fonts_landed.wrapping_sub(1);
        let turn = |h: &mut crate::harness::Harness| {
            (h.event_loop)
                .dispatch(Some(Duration::ZERO), &mut h.state)
                .expect("dispatch")
        };
        turn(&mut h);
        assert_ne!(
            h.state.fonts_landed,
            reprisekit::text::fonts_landed(),
            "nothing loads before the wake"
        );
        ping.ping();
        turn(&mut h);
        assert_eq!(
            h.state.fonts_landed,
            reprisekit::text::fonts_landed(),
            "the wake loaded the fonts"
        );
    }

    /// The config directory's lookups stand in for a stat on a mount that stopped answering:
    /// the loop turns while they hang, and the read after them reloads once they answer.
    #[test]
    fn a_sync_whose_lookups_hang_leaves_the_loop_turning_and_reloads_after() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let path = crate::harness::scratch().join("configwatch-stall/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        h.state.config_path = path.clone();
        let mut watch = DirWatch::new().unwrap();
        watch.sync(&wants(&path));
        h.state.config_watch.watch = Some(watch);
        std::fs::write(&path, "[window_snapping]\ndistance = 15\n").unwrap();
        assert!(h.state.config_watch.drain(), "the write counts");

        let (answer, stalled) = std::sync::mpsc::channel::<()>();
        let started = Instant::now();
        let looked_up = path.clone();
        sync_with(
            &mut h.state,
            move || {
                let _ = stalled.recv_timeout(Duration::from_secs(5));
                wants(&looked_up)
            },
            None,
        );
        h.run_for(50);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the loop turned while the lookups hung"
        );
        assert_ne!(
            h.state.config.window_snapping.distance, 15,
            "not reloaded yet"
        );

        answer.send(()).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while h.state.config_watch.syncing() && Instant::now() < end {
            h.run_for(10);
        }
        assert_eq!(h.state.config.window_snapping.distance, 15, "reloaded");
    }

    #[test]
    fn the_first_sync_reads_a_config_written_since_the_startup_read_and_not_an_unchanged_one() {
        let first = |write: bool| {
            let mut h = crate::harness::Harness::new();
            crate::fsjobs::setup(&mut h.state);
            let path =
                crate::harness::scratch().join(format!("configwatch-first-{write}/config.toml"));
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if !write {
                std::fs::write(&path, "[window_snapping]\ndistance = 15\n").unwrap();
            }
            let startup = stamp(&path);
            h.state.config_path = path.clone();
            h.state.config_watch.watch = Some(DirWatch::new().unwrap());
            let written = path.clone();
            sync_with(
                &mut h.state,
                move || {
                    if write {
                        std::fs::write(&written, "[window_snapping]\ndistance = 15\n").unwrap();
                    }
                    wants(&written)
                },
                Some(startup),
            );
            let end = Instant::now() + Duration::from_secs(5);
            while h.state.config_watch.syncing() && Instant::now() < end {
                h.run_for(10);
            }
            h.state.config.window_snapping.distance
        };
        assert_eq!(first(true), 15, "written before the watch: reloaded");
        assert_ne!(
            first(false),
            15,
            "unchanged since the startup read: not reread"
        );
    }

    /// Reads `text` as the config through the watch, as an event naming the file does.
    fn save(h: &mut crate::harness::Harness, text: &str) {
        std::fs::write(&h.state.config_path, text).unwrap();
        let path = h.state.config_path.clone();
        sync_with(&mut h.state, move || wants(&path), Some(Stamp(None)));
        let end = Instant::now() + Duration::from_secs(5);
        while h.state.config_watch.syncing() && Instant::now() < end {
            h.run_for(10);
        }
    }

    #[test]
    fn a_broken_save_keeps_the_config_and_a_good_save_clears_its_notice() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let path = crate::harness::scratch().join("configwatch-broken/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        h.state.config_path = path;
        h.state.config_watch.watch = Some(DirWatch::new().unwrap());

        save(&mut h, "[window_snapping]\ndistance = 15\n");
        assert_eq!(h.state.config.window_snapping.distance, 15);
        save(
            &mut h,
            "[window_snapping]\ndistance = 20\nterminal = \"foot\n",
        );
        assert_eq!(
            h.state.config.window_snapping.distance, 15,
            "a file that does not parse keeps the running config"
        );
        let notice = h
            .state
            .config_notice
            .clone()
            .expect("the broken file is up");
        assert_eq!(
            notice.body,
            "config.toml line 3, column 17: invalid basic string, expected `\"`.\n\
             Reprise keeps the settings from before. Click here to open the file."
        );
        save(&mut h, "[window_snapping]\ndistance = 20\n");
        assert_eq!(
            h.state.config.window_snapping.distance, 20,
            "the fix applies"
        );
        assert_eq!(h.state.config_notice, None, "a good save clears the notice");
    }

    #[test]
    fn a_notice_goes_up_once_per_error_and_again_after_a_good_read() {
        let broken = Notice::plain("config.toml line 3, column 2: duplicate key.".into());
        let other = Notice::plain("config.toml line 4, column 1: duplicate key.".into());
        let mut shown = None;
        assert_eq!(
            fresh(&mut shown, Some(broken.clone())),
            Some(broken.clone())
        );
        assert_eq!(
            fresh(&mut shown, Some(broken.clone())),
            None,
            "the same error"
        );
        assert_eq!(
            fresh(&mut shown, Some(other.clone())),
            Some(other),
            "a new error"
        );
        assert_eq!(fresh(&mut shown, None), None, "a good read");
        assert_eq!(shown, None);
        assert_eq!(
            fresh(&mut shown, Some(broken.clone())),
            Some(broken),
            "the first error again, after the good read"
        );
    }

    /// A save by rename leaves the path missing for a moment (the old file moved to a backup
    /// before the new one goes in); a read then is silent, and only an error that stays is told.
    #[test]
    fn only_a_file_that_stays_unreadable_gets_a_notice() {
        let dir = crate::harness::scratch().join("configwatch-unreadable");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "terminal = \"foot\"\n").unwrap();
        std::fs::rename(&path, dir.join("config.toml~")).unwrap();
        let mid_save = read(&path, &toml::Table::new());
        assert!(
            matches!(mid_save, Read::Kept(None)),
            "a file gone mid-save is not told, got {mid_save:?}"
        );
        let tmp = dir.join(".config.toml.swp");
        std::fs::write(&tmp, "terminal = \"foot\"\n").unwrap();
        std::fs::rename(&tmp, &path).unwrap();
        assert!(
            matches!(read(&path, &toml::Table::new()), Read::Parsed(_, None, _)),
            "the saved file reads with nothing to tell"
        );

        std::fs::write(&path, b"terminal = \"\xff\"\n").unwrap();
        let Read::Kept(Some(notice)) = read(&path, &toml::Table::new()) else {
            panic!("a file that stays unreadable is told");
        };
        assert_eq!(
            notice.body,
            "Reprise could not read config.toml: invalid data.\n\
             Reprise keeps the settings from before."
        );
    }

    #[test]
    fn a_reload_redraws_the_layout_for_output_keys_alone_and_nothing_for_an_identical_config() {
        let old = Config::default();
        assert_eq!(redraw(&old, &old.clone()), Redraw::Nothing);
        let mut scaled = old.clone();
        scaled.outputs.push(crate::config::OutputConfig {
            name: "HDMI-A-1".into(),
            scale: Some(1.25),
            mode: None,
            adaptive_sync: None,
            transform: Default::default(),
            position: None,
            primary: false,
            icc_profile: None,
        });
        assert_eq!(redraw(&old, &scaled), Redraw::Layout, "a scale change");
        let mut primary = scaled.clone();
        primary.outputs[0].primary = true;
        assert_eq!(redraw(&scaled, &primary), Redraw::Layout, "a new primary");
        assert!(
            lays_out(&scaled, &primary, false),
            "a new primary moves the desktop with no geometry change"
        );
        assert!(!lays_out(&old, &scaled, false), "nothing moved");
        let mut vrr = old.clone();
        vrr.adaptive_sync = crate::config::VrrPolicy::On;
        assert_eq!(redraw(&old, &vrr), Redraw::Layout, "adaptive sync");
        let mut both = scaled.clone();
        both.taskbar.auto_hide = !old.taskbar.auto_hide;
        assert_eq!(
            redraw(&old, &both),
            Redraw::All,
            "a scale change with a taskbar key"
        );
    }

    #[test]
    fn new_rows_move_a_bottom_bar_and_not_a_side_one() {
        let bottom = Config::default();
        let mut taller = bottom.clone();
        taller.taskbar.rows = 2;
        let moved = Changes {
            bar_moved: true,
            ..Changes::default()
        };
        assert_eq!(diff(&bottom, &taller), moved);
        let mut left = bottom.clone();
        left.taskbar.position = reprisekit::taskbar::Edge::Left;
        let mut left_rows = left.clone();
        left_rows.taskbar.rows = 2;
        assert_eq!(diff(&left, &left_rows), Changes::default());
    }

    #[test]
    fn a_new_side_width_moves_a_side_bar_and_not_a_bottom_one() {
        let bottom = Config::default();
        let mut wider = bottom.clone();
        wider.taskbar.side_width = 120;
        assert_eq!(diff(&bottom, &wider), Changes::default());
        let mut left = bottom.clone();
        left.taskbar.position = reprisekit::taskbar::Edge::Left;
        let mut left_wider = left.clone();
        left_wider.taskbar.side_width = 120;
        assert_eq!(
            diff(&left, &left_wider),
            Changes {
                bar_moved: true,
                ..Changes::default()
            }
        );
    }

    #[test]
    fn turning_the_other_displays_bars_off_closes_the_bars_popups() {
        let old = Config::default();
        let mut one = old.clone();
        one.taskbar.all_displays = false;
        assert!(diff(&old, &one).closes_bar_popups());
        assert!(diff(&one, &old).closes_bar_popups());
    }

    #[test]
    fn a_new_taskbar_edge_closes_the_bars_popups() {
        let old = Config::default();
        let mut new = old.clone();
        new.taskbar.position = reprisekit::taskbar::Edge::Top;
        assert_eq!(
            diff(&old, &new),
            Changes {
                bar_moved: true,
                ..Changes::default()
            }
        );
        assert!(!diff(&new, &new.clone()).bar_moved);
        assert!(diff(&old, &new).closes_bar_popups());
        assert!(!diff(&new, &new.clone()).closes_bar_popups());
    }

    #[test]
    fn turning_auto_hide_on_or_off_moves_the_reserved_strip_and_closes_the_bars_popups() {
        let old = Config::default();
        let mut new = old.clone();
        new.taskbar.auto_hide = true;
        assert_eq!(
            diff(&old, &new),
            Changes {
                bar_hide: true,
                ..Changes::default()
            }
        );
        assert!(diff(&new, &old).bar_hide, "and off again");
        assert!(
            diff(&new, &old).closes_bar_popups(),
            "turning auto-hide off closes the bars' popups"
        );
        assert!(
            diff(&old, &new).closes_bar_popups(),
            "and so does turning it on"
        );
        let mut quick = new.clone();
        quick.effects.taskbar_hide_ms = 0;
        quick.taskbar.reveal_on_keys = false;
        assert_eq!(diff(&new, &quick), Changes::default());
    }

    #[test]
    fn reload_closes_an_open_start_menu_when_the_style_changes() {
        assert!(closes_start(StartMenuStyle::Glass, StartMenuStyle::Classic));
        assert!(!closes_start(StartMenuStyle::Glass, StartMenuStyle::Glass));
    }

    #[test]
    fn switching_interface_reloads_fonts() {
        let a = Config::parse("").unwrap();
        let b = Config::parse("[appearance]\ninterface = \"blue\"\n").unwrap();
        assert!(diff(&a, &b).fonts);
    }

    #[test]
    fn a_switch_drops_the_style_only_the_old_interface_drew_with() {
        // Schemes no other test wears: the styles are kept per process.
        let looks = [
            "interface = \"blue\"\ncolor_scheme = \"Carbon\"\nmode = \"dark\"\n",
            "interface = \"glass\"\n[glass]\ncolor = \"#13579B\"\n",
        ];
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1280, 768);
        for look in looks {
            let cfg = Config::parse(&format!("[appearance]\n{look}")).unwrap();
            reload(&mut h.state, cfg);
            h.dispatch();
            let style = match &h.state.config.theme.look {
                reprisekit::look::Look::Styled(s) => std::sync::Arc::downgrade(s),
                reprisekit::look::Look::Classic => panic!("{look} is Classic"),
            };
            reload(&mut h.state, Config::parse("").unwrap());
            h.dispatch();
            assert!(style.upgrade().is_none(), "{look}");
        }
    }

    #[test]
    fn a_new_glass_colour_drops_the_style_of_the_old_one() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1280, 768);
        let mut wear = |color: &str| {
            let look =
                format!("[appearance]\ninterface = \"glass\"\n[glass]\ncolor = \"{color}\"\n");
            reload(&mut h.state, Config::parse(&look).unwrap());
            h.dispatch();
            let reprisekit::look::Look::Styled(style) = &h.state.config.theme.look else {
                panic!("Glass has a style");
            };
            std::sync::Arc::downgrade(style)
        };
        // Colours no other test wears: the styles are kept per process.
        let old = wear("#13579D");
        let new = wear("#13579F");
        assert!(old.upgrade().is_none(), "the old colour's style");
        assert!(new.upgrade().is_some(), "the style worn");
    }

    #[test]
    fn a_reload_reads_the_keybinds_layered_over_the_defaults() {
        let path =
            std::env::temp_dir().join(format!("reprise-keybinds-{}.toml", std::process::id()));
        std::fs::write(
            &path,
            "[[keybinds]]\nkeys = \"Super+Return\"\naction = \"terminal\"\n\n\
             [[keybinds]]\nkeys = \"Super+q\"\naction = \"none\"\n",
        )
        .unwrap();
        let Read::Parsed(cfg, _, _) = read(&path, &toml::Table::new()) else {
            panic!("the file parses");
        };
        std::fs::remove_file(&path).unwrap();
        let on = |keys: &str| {
            let (mods, keysym) = crate::config::parse_keybind(keys).unwrap();
            (cfg.keybinds.iter())
                .find(|b| b.on_key(mods, keysym))
                .map(|b| b.action.clone())
        };
        assert_eq!(on("Super+Tab"), Some(crate::config::Action::Flip));
        assert_eq!(on("Super+q"), None);
        assert_eq!(on("Alt+F4"), Some(crate::config::Action::Close));
    }

    #[test]
    fn a_save_through_a_symlinked_config_is_seen() {
        let root = std::env::temp_dir().join(format!("reprise-configwatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["conf", "dotfiles", "other"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let link = root.join("conf/config.toml");
        std::fs::write(root.join("dotfiles/config.toml"), "").unwrap();
        std::os::unix::fs::symlink("../dotfiles/config.toml", &link).unwrap();
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&link));

        repriseconf::write_atomic(&link, "terminal = \"foot\"\n").unwrap();
        assert!(w.drain(), "a save through the link: reload");
        std::fs::write(root.join("dotfiles/notes.txt"), "x").unwrap();
        assert!(!w.drain(), "another file beside the target: no reload");

        std::fs::write(root.join("other/config.toml"), "").unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../other/config.toml", &link).unwrap();
        w.sync(&wants(&link));
        repriseconf::write_atomic(&link, "").unwrap();
        assert!(w.drain(), "a save through the moved link: reload");
        std::fs::write(root.join("dotfiles/config.toml"), "").unwrap();
        assert!(!w.drain(), "the old target: no reload");

        std::fs::write(root.join("conf/real.toml"), "").unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("real.toml", &link).unwrap();
        w.sync(&wants(&link));
        repriseconf::write_atomic(&link, "").unwrap();
        assert!(
            w.drain(),
            "a save through a link to a file beside it: reload"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_image_loads_and_a_new_position_refits() {
        let old = Config::parse("[wallpaper]\nimage = \"/a.jpg\"\n").unwrap();
        let image = Config::parse("[wallpaper]\nimage = \"/b.jpg\"\n").unwrap();
        let position =
            Config::parse("[wallpaper]\nimage = \"/a.jpg\"\nposition = \"tile\"\n").unwrap();
        assert_eq!(diff(&old, &image).wallpaper, WallpaperChange::Image);
        assert_eq!(diff(&old, &position).wallpaper, WallpaperChange::Position);
        assert_eq!(diff(&old, &old).wallpaper, WallpaperChange::None);
        let on_one = |own: &str| {
            let text =
                format!("[wallpaper]\nimage = \"/a.jpg\"\n[[outputs]]\nname = \"DP-1\"\n{own}\n");
            Config::parse(&text).unwrap()
        };
        assert_eq!(
            diff(&on_one(""), &on_one("wallpaper = \"none\"")).wallpaper,
            WallpaperChange::Image,
            "one output gives its picture up"
        );
    }

    #[test]
    fn identical_configs_change_nothing() {
        let c = Config::default();
        assert_eq!(diff(&c, &c), Changes::default());
    }

    #[test]
    fn fonts_only() {
        let old = Config::default();
        let mut new = old.clone();
        new.theme.fonts.family.push("Some Font".into());
        let d = diff(&old, &new);
        assert!(d.fonts);
        assert!(!d.icons && !d.desktop && !d.keyboard);
        assert!(!d.workspaces);
    }

    #[test]
    fn icon_theme_only() {
        let old = Config::default();
        let mut new = old.clone();
        new.icons.theme = "other-theme".into();
        let d = diff(&old, &new);
        assert!(d.icons);
        assert!(!d.fonts && !d.desktop && !d.keyboard);
    }

    #[test]
    fn system_icons_desktop_icons_extensions_and_hidden_files_rescan() {
        let old = Config::default();
        let mut new = old.clone();
        new.system_icons = vec!["recycle-bin".into()];
        assert!(diff(&old, &new).desktop);
        let mut new = old.clone();
        new.desktop_icons = !old.desktop_icons;
        let d = diff(&old, &new);
        assert!(d.desktop);
        assert!(!d.workspaces);
        assert!(diff(&new, &old).desktop);
        let mut new = old.clone();
        new.folders.hide_extensions = true;
        assert!(diff(&old, &new).desktop);
        let mut new = old.clone();
        new.folders.show_hidden = true;
        assert!(diff(&old, &new).desktop);
    }

    #[test]
    fn cursor_theme_and_size_reload_the_cursor() {
        let old = Config::default();
        let mut new = old.clone();
        new.cursor.theme = "Adwaita".into();
        let d = diff(&old, &new);
        assert!(d.cursor);
        assert!(!d.pointers && !d.icons && !d.workspaces);
        let mut new = old.clone();
        new.cursor.size = 48;
        assert!(diff(&old, &new).cursor);
    }

    #[test]
    fn keyboard_layout_and_repeat() {
        let old = Config::default();
        let mut new = old.clone();
        new.keyboard.layout = "de".into();
        assert!(diff(&old, &new).keyboard);
        let mut new = old.clone();
        new.keyboard.repeat_rate = old.keyboard.repeat_rate + 1;
        assert!(diff(&old, &new).keyboard);
        let mut new = old.clone();
        new.keyboard.layout_per_window = true;
        assert!(
            !diff(&old, &new).keyboard,
            "layout_per_window compiles no keymap, which would reset the layout"
        );
    }

    #[test]
    fn mouse_touchpad_and_touchscreen_reconfigure_the_devices() {
        let old = Config::default();
        let mut new = old.clone();
        new.mouse.acceleration = false;
        assert!(diff(&old, &new).pointers);
        let mut new = old.clone();
        new.touchpad.tap_to_click = false;
        assert!(diff(&old, &new).pointers);
        let mut new = old.clone();
        new.mouse.natural_scroll = true;
        assert!(diff(&old, &new).pointers);
        let mut new = old.clone();
        new.touchscreen.output = Some("DP-1".into());
        assert!(diff(&old, &new).pointers);
    }

    #[test]
    fn the_desktop_count_is_applied_at_once() {
        let new = Config {
            base: repriseconf::config::Config {
                workspaces: 1,
                ..Default::default()
            },
            ..Config::default()
        };
        assert!(diff(&Config::default(), &new).workspaces);
        assert!(!diff(&new, &new.clone()).workspaces);
    }

    #[test]
    fn a_retired_key_only_warns() {
        let new = Config::parse("renderer = \"gles2\"\n").unwrap();
        assert_eq!(
            diff(&Config::default(), &new),
            Changes {
                retired: true,
                ..Changes::default()
            }
        );
        assert!(!diff(&new, &new.clone()).retired, "no second warning");
    }

    #[test]
    fn mode_transform_scale_and_adaptive_sync_are_applied_at_once() {
        let old = Config::default();
        let mut new = old.clone();
        new.adaptive_sync = crate::config::VrrPolicy::Fullscreen;
        let c = diff(&old, &new);
        assert!(c.outputs);
        assert!(!c.workspaces);
        let mut new = old.clone();
        new.outputs.push(crate::config::OutputConfig {
            name: "DP-1".into(),
            scale: Some(1.0),
            mode: None,
            adaptive_sync: Some(crate::config::VrrPolicy::On),
            transform: Default::default(),
            position: None,
            primary: false,
            icc_profile: None,
        });
        let c = diff(&old, &new);
        assert!(c.outputs);
        assert!(!c.workspaces, "a new entry at scale 1 changes no scale");
        let old = new.clone();
        let mut new = old.clone();
        new.outputs[0].transform = crate::config::Transform::Rotate90;
        new.outputs[0].mode = Some(crate::config::OutputMode::parse("1280x800").unwrap());
        let c = diff(&old, &new);
        assert!(c.outputs);
        assert!(!c.workspaces);
        let mut new = old.clone();
        new.outputs[0].scale = Some(1.5);
        let c = diff(&old, &new);
        assert!(c.outputs);
        assert!(!c.workspaces, "a scale is applied at once");
    }

    #[test]
    fn a_reload_commits_only_the_output_keys_that_changed() {
        let parse = |s: &str| Config::parse(s).unwrap();
        let old = parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\n");
        let vrr =
            parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\nadaptive_sync = true\n");
        assert_eq!(
            output_change(&old, &vrr, "DP-1"),
            OutputChange {
                adaptive_sync: true,
                ..OutputChange::default()
            }
        );
        let top =
            parse("adaptive_sync = true\n[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\n");
        assert!(
            output_change(&old, &top, "HDMI-A-1").adaptive_sync,
            "the top-level key reaches an output without an entry"
        );
        let other = parse(
            "[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\n\
             [[outputs]]\nname = \"DP-2\"\nscale = 2\n",
        );
        assert_eq!(
            output_change(&old, &other, "DP-1"),
            OutputChange::default(),
            "another output's entry leaves DP-1 alone"
        );
        assert!(output_change(&old, &other, "DP-2").scale);
        let mode = parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1280x720@60\"\n");
        let change = output_change(&old, &mode, "DP-1");
        assert_eq!(
            change,
            OutputChange {
                mode: true,
                ..OutputChange::default()
            }
        );
        assert!(change.any() && !OutputChange::default().any());
        let placed =
            parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\nposition = [0, 1080]\n");
        assert_eq!(
            output_change(&old, &placed, "DP-1"),
            OutputChange {
                position: true,
                ..OutputChange::default()
            }
        );
    }

    #[test]
    fn theme_colour_needs_no_side_work() {
        let old = Config::default();
        let mut new = old.clone();
        new.theme.colors.background = crate::theme::Color::rgb(0, 64, 64);
        new.terminal = "xterm".into();
        assert_eq!(diff(&old, &new), Changes::default());
    }

    #[test]
    fn a_harness_look_change_holds_its_publish_in_place_of_running_it() {
        let mut h = crate::harness::Harness::new();
        crate::spawn::user_manager_calls();
        let mut cfg = h.state.config.clone();
        cfg.theme.colors.background = crate::theme::Color::rgb(0, 64, 64);
        reload(&mut h.state, cfg);
        let held = crate::spawn::user_manager_calls();
        let export = held
            .iter()
            .find(|a| a[0] == "dbus-update-activation-environment")
            .unwrap_or_else(|| panic!("the look is published: {held:?}"));
        assert!(
            export.contains(&"WAYLAND_DISPLAY=wayland-test".to_string()),
            "{export:?}"
        );
    }
}
