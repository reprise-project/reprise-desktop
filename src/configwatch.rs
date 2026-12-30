//! Re-reads `config.toml` when it changes: inotify watches on the file's directory (and a symlink's target's),
//! since editors and `reprise-settings` write a temp file and rename.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::SystemTime;

use inotify::WatchMask;
use reprisekit::controls::{cliphistory::ClipHistory, emojipicker::EmojiPicker};
use reprisekit::interface::Interface;
use reprisekit::theme::FontConfig;
use reprisekit::tr;
use smithay::output::Output;

use crate::compositor::{LookText, State};
use crate::config::{Config, Notice, keeps_settings, primary_output};
use crate::dirwatch::{DirWatch, Want, coming};
use crate::fsjobs::on_ping;
use crate::outputlayouts::entry_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Redraw {
    Nothing,
    /// Output keys alone: the layout, when it moved.
    Layout,
    All,
}

fn redraw(old: &Config, new: &Config) -> Redraw {
    let mut kept = old.clone();
    kept.outputs = new.outputs.clone();
    if old == new {
        Redraw::Nothing
    } else if kept == *new {
        Redraw::Layout
    } else {
        Redraw::All
    }
}

/// Whether an outputs-only reload moves anything. The primary output holds the desktop icons,
/// balloons and media panel.
fn lays_out(
    old: &Config,
    new: &Config,
    connected: &[repriseconf::displays::Plug],
    geometry_changed: bool,
) -> bool {
    let primary = |c| primary_output(c, connected);
    geometry_changed || primary(&old.outputs) != primary(&new.outputs)
}

/// What a reload changed of one output. Only that is committed, so a mode set through output
/// management and not yet written survives a reload that changes another key.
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

pub fn output_change(old: &Config, new: &Config, output: &Output) -> OutputChange {
    let entry = |c: &Config| entry_of(&c.outputs, output).cloned().unwrap_or_default();
    let (old, new) = (entry(old), entry(new));
    OutputChange {
        mode: old.mode != new.mode,
        transform: old.transform != new.transform,
        // A scale counts with its mode.
        scale: old.set_scale() != new.set_scale() || new.scale.is_some() && old.mode != new.mode,
        adaptive_sync: old.adaptive_sync.unwrap_or_default()
            != new.adaptive_sync.unwrap_or_default(),
        position: old.position != new.position,
    }
}

/// MOVED_TO catches the rename of a save through `repriseconf::write_atomic` or an editor,
/// CLOSE_WRITE a write in place. Not CREATE, which fires on an empty new file.
fn wants(path: &Path) -> Vec<Want> {
    let mask = WatchMask::CLOSE_WRITE | WatchMask::MOVED_TO;
    let targets = repriseconf::watch_targets(path);
    let missing: Vec<Want> = (targets.iter()).filter_map(|(dir, _)| coming(dir)).collect();
    (targets.into_iter()).map(|(dir, only)| Want { dir, mask, only }).chain(missing).collect()
}

/// `startup` was taken before the startup read.
pub fn setup(state: &mut State, startup: Stamp) {
    let watch = DirWatch::on_loop(&state.handle, |state| {
        if state.config_watch.drain() {
            crate::stall::reload_hook();
            sync(state);
        }
    });
    let watch = match watch {
        Ok(w) => w,
        Err(e) => return log::warn!("config watch: {e}"),
    };
    log::info!("config watch: watching {}", state.config_path.display());
    state.config_watch.watch = Some(watch);
    let path = state.config_path.clone();
    sync_with(
        state,
        move || {
            let want = wants(&path);
            // A first run with no `~/.config/reprise` still has to notice the file appearing, and
            // inotify watches a directory.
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

/// None when the file is missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stamp(Option<(u64, u64, u64, Option<SystemTime>)>);

/// Taken before the startup read, so a write before the first watch differs from it.
pub fn stamp(path: &Path) -> Stamp {
    Stamp((std::fs::metadata(path).ok()).map(|m| (m.dev(), m.ino(), m.len(), m.modified().ok())))
}

fn sync(state: &mut State) {
    let path = state.config_path.clone();
    sync_with(state, move || wants(&path), None);
}

/// Syncs the watch to what `find` returns and reads the config after an event or when the file no
/// longer matches `since`. Runs on a file job: a config directory on a mount that stopped answering
/// holds the job, never the loop.
fn sync_with<F>(state: &mut State, find: F, since: Option<Stamp>)
where
    F: Fn() -> Vec<Want> + Send + 'static,
{
    let Some(job) = state.config_watch.start() else {
        return;
    };
    let path = state.config_path.clone();
    let base = state.config_file.clone();
    let worn = font_keys(&state.config);
    state.spawn_fs_job(move || {
        // Before the read, so a write between the two is not missed.
        let (want, added) = job.adder.run_tree(find);
        let cfg =
            (job.hit || since.is_some_and(|s| stamp(&path) != s)).then(|| self::read(&path, &base));
        if let Some(Read::Parsed(cfg, ..)) = &cfg
            && font_keys(cfg) != worn
        {
            // `load_fonts` then finds the files in memory.
            LookText::load(cfg).page_in();
        }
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
                    // How `repriseconf::wallpaper` tells of a background that is set again.
                    let same = table == state.config_file;
                    state.config_file = table;
                    reprisefs::binage::poke();
                    reload(state, cfg);
                    if same {
                        state.apply_wallpaper_config();
                        state.keep_wallpaper_files(false);
                    }
                }
                Some(Read::Kept(Some(notice))) => announce(state, Some(notice)),
                Some(Read::Kept(None)) | None => {}
            }
        })
    });
}

#[derive(Debug)]
pub(crate) enum Read {
    /// The notice names the keys that failed.
    Parsed(Box<Config>, Option<Notice>, toml::Table),
    /// The running config stays. No notice for a file gone or replaced during the read: the save in
    /// progress reads it again.
    Kept(Option<Notice>),
}

/// Keys that fail keep their values in `base` ([`Config::parse_over`]).
pub(crate) fn read(path: &Path, base: &toml::Table) -> Read {
    let before = stamp(path);
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            log::error!("config {}: {e}; keeping the old one", path.display());
            let settled = e.kind() != std::io::ErrorKind::NotFound && stamp(path) == before;
            return Read::Kept(
                settled.then(|| crate::config::unreadable_notice(path, &e, keeps_settings())),
            );
        }
    };
    match Config::parse_over(&text, base) {
        Ok((cfg, dropped, table)) => {
            log::info!("config {} changed; reloading", path.display());
            crate::config::warn_stray_rows(&table);
            let notice = crate::config::read_notice(path, &cfg, &dropped);
            Read::Parsed(Box::new(cfg), notice, table)
        }
        Err(e) => {
            log::error!("config {}: {e}; keeping the old one", path.display());
            Read::Kept(Some(crate::config::broken_notice(path, &e, &keeps_settings())))
        }
    }
}

pub fn announce(state: &mut State, notice: Option<Notice>) {
    if let Some(n) = fresh(&mut state.config_notice, notice) {
        show(state, n);
    }
}

pub fn show(state: &mut State, n: Notice) {
    use crate::notifyview::Own;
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
        crate::notifyview::notice(state, Own::Config, &tr!("misc-config-notice-title"), &n.body);
    }
}

/// Saving the same error again stays quiet, and a read with nothing to say (None) lets the next
/// error through.
fn fresh(shown: &mut Option<Notice>, notice: Option<Notice>) -> Option<Notice> {
    if *shown == notice {
        return None;
    }
    shown.clone_from(&notice);
    notice
}

/// Rows' height follows the text size and the look.
fn closes_menus(old: &Config, new: &Config) -> bool {
    let (a, b) = (&old.theme, &new.theme);
    a.fonts.size_px != b.fonts.size_px || a.text != b.text || old.interface != new.interface
}

/// The rows count for a flat bar, the side width for a side one. A Start menu docked on a hidden
/// bar's reveal line would cover the whole bar.
fn closes_bar_popups(old: &Config, new: &Config) -> bool {
    let (old, new) = (&old.taskbar, &new.taskbar);
    old.position != new.position
        || old.all_displays != new.all_displays
        || old.auto_hide != new.auto_hide
        || match new.position.is_side() {
            true => old.side_width != new.side_width,
            false => old.rows != new.rows,
        }
}

/// Any other change of `[wallpaper]` lays the pictures shown out again.
fn loads_wallpaper(old: &Config, new: &Config) -> bool {
    let (old, new) = (&old.wallpaper, &new.wallpaper);
    old.image != new.image
        || old.slideshow != new.slideshow
        || old.interval != new.interval
        || old.desktops != new.desktops
        || !old.own_pictures().eq(new.own_pictures())
}

/// `layout_per_window` needs no new keymap, which would reset the layout, nor does `num_lock`.
fn keyboard_changed(old: &Config, new: &Config) -> bool {
    let crate::config::KeyboardConfig { layout_per_window, num_lock, .. } = new.keyboard;
    crate::config::KeyboardConfig { layout_per_window, num_lock, ..old.keyboard.clone() }
        != new.keyboard
}

/// What [`LookText`] follows: an interface and a Start menu bring fonts of their own.
fn font_keys(c: &Config) -> (FontConfig, Interface, Interface) {
    (c.theme.fonts.clone(), c.interface, c.startmenu_style)
}

fn load_fonts(state: &mut State) {
    state.fonts_landed = reprisekit::text::fonts_landed();
    let LookText { text, caption_text, start_text, start_panel_text, .. } =
        LookText::load(&state.config);
    (state.text, state.caption_text) = (text, caption_text);
    (state.start_text, state.start_panel_text) = (start_text, start_panel_text);
    state.invalidate_desktop();
    state.widgets.redraw_all();
    for bar in &mut state.bars {
        bar.drop_picture();
    }
}

/// Runs [`fonts_landed`] as soon as a font read under home lands.
pub fn wake_on_landing(state: &mut State) {
    on_ping(&state.handle, "fonts", |ping| {
        reprisekit::text::wake_on_font_landing(move || ping.ping());
        fonts_landed
    });
}

/// A font read under home ended past its wait: loads the fonts again, so a face that opens now
/// replaces the one taken without it, and redraws everything.
pub fn fonts_landed(state: &mut State) {
    if state.fonts_landed == reprisekit::text::fonts_landed() {
        return;
    }
    log::info!("fonts: a read under home landed; the fonts are loaded again");
    load_fonts(state);
    crate::tray::invalidate_icons(state);
    let windows: Vec<_> = (state.windows.iter()).filter(|w| w.mapped).map(|w| w.id).collect();
    for w in windows {
        state.redraw_frame(w);
    }
    redraw_text(state);
}

pub fn reload(state: &mut State, cfg: Config) {
    let redraw = redraw(&state.config, &cfg);
    if redraw == Redraw::Nothing {
        // Programs started since still get the look.
        crate::toolkits::follow(state);
        return;
    }
    // An open Start menu shows the old rows; it opens again on the new ones at the end.
    let start =
        (state.config.startmenu != cfg.startmenu).then(|| state.open_start_folders()).flatten();
    state.inputproto.shortcuts.configured(&state.config.global_shortcuts, &cfg.global_shortcuts);
    // The open Start menu is the old style's.
    if state.config.startmenu_style != cfg.startmenu_style {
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
    // A turn between a row and a column drops the first band's width, a length along the old axis.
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
    if old.workspaces != state.config.workspaces {
        state.set_desktop_count(state.config.workspaces);
    }
    if old.hidden_frame_rate != state.config.hidden_frame_rate {
        crate::surfaceproto::hidden_rate_changed(state);
    }
    if old.window_tabs && !state.config.window_tabs {
        state.ungroup_all();
    }
    crate::tabsproto::follow_config(state);
    crate::nightlight::recheck_profiles(state);
    crate::nightlight::update(state);
    if (old.interface, old.keyboard.num_lock)
        != (state.config.interface, state.config.keyboard.num_lock)
    {
        crate::loginlink::say_hello(state);
    }
    if old.interface != state.config.interface {
        // Reprise's own items draw in the interface's style.
        crate::tray::invalidate_icons(state);
        crate::trayflyout::redraw(state);
    }
    // Peek or its only trigger, the Show desktop strip, went: a peek left running would leave
    // windows as outlines with nothing to bring them back.
    if !crate::peek::peek_enabled(&state.config) || !state.config.taskbar.show_desktop_button {
        crate::peek::leave(state);
    }
    let flip = state.switcher.stack.is_some() || state.switcher.leaving.is_some();
    if flip && !state.flip_wanted() {
        state.switcher_cancel();
    }
    if !state.config.clipboard.history {
        state.close_picker::<ClipHistory>();
        state.clear_history();
    }
    let new_fonts = font_keys(&old) != font_keys(&state.config);
    if new_fonts {
        load_fonts(state);
    }
    if old.icons.theme != state.config.icons.theme {
        crate::iconwatch::load(state);
    }
    if new_fonts {
        crate::tray::invalidate_icons(state);
    }
    // A rescan relayouts too; `retheme` below finds the cells drawn.
    if old.system_icons != state.config.system_icons
        || old.desktop_icons != state.config.desktop_icons
        || old.desktop_thumbnails != state.config.desktop_thumbnails
        || old.folders.hide_extensions != state.config.folders.hide_extensions
        || old.folders.show_hidden != state.config.folders.show_hidden
    {
        state.rescan_desktop();
    }
    if old.cursor != state.config.cursor {
        crate::cursor::load(state);
    }
    state.cursors.still = state.config.effects.reduce_motion;
    if old.mouse != state.config.mouse
        || old.touchpad != state.config.touchpad
        || old.touchscreen != state.config.touchscreen
    {
        state.pointers.apply_all(&state.config);
    }
    if loads_wallpaper(&old, &state.config) {
        state.apply_wallpaper_config();
        state.keep_wallpaper_files(true);
    } else if old.wallpaper != state.config.wallpaper {
        state.refit_wallpaper();
        crate::lockview::refit(state);
    }
    state.water_configured();
    let geometry_changed = old.outputs != state.config.outputs && state.apply_output_config(&old);
    if keyboard_changed(&old, &state.config) {
        state.keyboard_reconfigured(&old.keyboard);
    }
    state.aids_configured();
    state.sync_focus_reports();
    state.mousekeys_configured();
    crate::nightlight::update(state);
    crate::notifyview::config_changed(state);
    if closes_bar_popups(&old, &state.config) {
        close_bar_popups(state);
        if matches!(
            state.interaction,
            crate::input::Interaction::BarMove { .. } | crate::input::Interaction::BarSize { .. }
        ) {
            state.cancel_interaction();
        }
    }
    if old.taskbar.auto_hide != state.config.taskbar.auto_hide {
        crate::autohideview::config_changed(state);
    }
    if redraw == Redraw::Layout {
        // Only the outputs changed, which a scale warm's end lays out.
        if lays_out(&old, &state.config, state.connected_monitors(), geometry_changed) {
            state.update_layout();
            redraw_for_scale(state);
        }
    } else {
        // `reveal_on_*` and `taskbar_hide_ms` reach the bars through the poke
        // in `retheme`'s `redraw_taskbars`.
        retheme(state);
        // The taskbar's height follows the interface, and the outputs may run another mode, scale
        // or transform: the usable areas move.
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
    if old.retired != state.config.retired {
        state.config.warn_retired();
    }
    if old.interface != state.config.interface {
        // `retheme` redrew the balloons; these keep pictures drawn for the old interface.
        crate::tray::customize_refresh(state);
        crate::notifycenter::refresh(state);
        reprisekit::interfaces::forget(old.interface);
    }
    drop(old);
    // The look, the text size and `[switcher]` each move the size Alt+Tab shows the desktop at.
    state.warm_switcher_still();
    state.rehover_bars();
    if let Some(open) = start.filter(|_| !state.menus.is_empty()) {
        state.reopen_start_menu(open);
    }
}

/// Every popup sits in the usable area the bar just changed.
fn close_bar_popups(state: &mut State) {
    for p in crate::popups::Popup::ALL {
        p.close(state);
    }
    crate::trayreveal::collapse_all(state);
    crate::tooltip::hide(state);
}

pub fn retheme(state: &mut State) {
    crate::toolkits::follow(state);
    // Where windows are, before their frames take the new metrics.
    state.note_ways();
    let windows: Vec<_> = state.windows.iter().filter(|w| w.mapped).map(|w| w.id).collect();
    for w in windows {
        state.relayout(w);
    }
    // The layer surfaces take the new work area first: the placing pass fits windows to it.
    crate::layer::outputs_changed(state);
    state.refit_wallpaper();
    redraw_text(state);
}

/// Everything drawn in the fonts but the window frames. A look or fonts change and a font landing
/// all come here.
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

/// Those that keep their place on a fonts change.
pub(crate) fn redraw_panels(state: &mut State) {
    crate::calendarview::redraw(state);
    crate::notifycenter::redraw(state);
    crate::displaysview::refresh(state);
    crate::projectorview::redraw(state);
    crate::taskpreview::refont(state);
    state.redraw_picker::<ClipHistory>();
    state.redraw_picker::<EmojiPicker>();
    state.redraw_overview();
    state.redraw_osd();
    crate::promptnotice::redraw(state);
    state.redraw_key_sheet();
    state.redraw_region();
    state.redraw_color_pick();
}

/// What `retheme` draws that `update_layout` leaves at the old draw scale.
pub fn redraw_for_scale(state: &mut State) {
    crate::tray::sync_icon_sizes(state);
    state.retheme_start_panel();
    state.redraw_launcher();
    for i in 0..state.dialogs.views.len() {
        // Layouts depend on the font and the frame.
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
    use reprisebus::testsession::{StoppedMount, TestDir as _};
    use std::time::{Duration, Instant};

    #[test]
    fn a_font_under_a_home_that_answers_late_is_loaded_once_it_does() {
        use crate::harness::Harness;
        if !reprisebus::testsession::alone_with_mounts() {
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
        assert!(missed.is_none(), "the font is passed over while home does not answer");
        assert!(started.elapsed() < reprisebus::testbus::CEILING / 2, "within the wait");
        let loaded = h.state.text.face_stamp();
        drop(stopped);
        h.until("the fonts are loaded again", |s| s.text.face_stamp() != loaded);
        let opens = |_: &State| reprisekit::text::TextRenderer::from_file(&font, 0).is_some();
        h.until("the font opens", opens);
    }

    #[test]
    fn a_look_whose_font_does_not_answer_is_put_on_once_it_does() {
        if !reprisebus::testsession::alone_with_mounts() {
            return;
        }
        let fonts = crate::harness::scratch().join("system-fonts");
        let tahoma = std::fs::read(reprisekit::pins::fonts().join("tahoma.ttf")).expect("read");
        let font = fonts.file("dialog.ttf", tahoma);
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let path = crate::harness::scratch().join("configwatch-font/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        h.state.config_path = path.clone();
        h.state.config_watch.watch = Some(DirWatch::new().unwrap());
        let stopped = StoppedMount::over(&fonts);
        let text = format!("[fonts]\nshell_dlg = \"{}\"\n", font.display());
        std::fs::write(&path, text).unwrap();
        sync_with(&mut h.state, move || wants(&path), Some(Stamp(None)));
        h.run_for(200);
        assert_eq!(h.state.config.theme.fonts.shell_dlg, None, "the old look stays");
        drop(stopped);
        h.until("the new look", |s| s.config.theme.fonts.shell_dlg.is_some());
    }

    #[test]
    fn a_font_landing_s_ping_loads_the_fonts_again_on_the_loop() {
        // No turn's end catches the count here.
        let mut h = crate::harness::Harness::new();
        let mut ping = None;
        on_ping(&h.state.handle, "fonts", |p| {
            ping = Some(p);
            fonts_landed
        });
        let ping = ping.expect("a ping");
        h.state.fonts_landed = h.state.fonts_landed.wrapping_sub(1);
        let turn = |h: &mut crate::harness::Harness| {
            (h.event_loop).dispatch(Some(Duration::ZERO), &mut h.state).expect("dispatch")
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
                let _ = stalled.recv_timeout(reprisebus::testbus::CEILING);
                wants(&looked_up)
            },
            None,
        );
        h.run_for(50);
        assert!(
            started.elapsed() < reprisebus::testbus::CEILING / 2,
            "the loop turned while the lookups hung"
        );
        assert_ne!(h.state.config.window_snapping.distance, 15, "not reloaded yet");

        answer.send(()).unwrap();
        h.until("the folders are watched", |s| !s.config_watch.syncing());
        assert_eq!(h.state.config.window_snapping.distance, 15, "reloaded");
    }

    #[test]
    fn a_config_folder_deleted_or_replaced_is_followed_once_it_is_back() {
        let mut h = crate::harness::Harness::new();
        crate::fsjobs::setup(&mut h.state);
        let folder = crate::harness::scratch().join("configwatch-back/reprise");
        let _ = std::fs::remove_dir_all(folder.parent().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("config.toml");
        h.state.config_path = path.clone();
        setup(&mut h.state, stamp(&path));
        let snap = |n: i32| format!("[window_snapping]\ndistance = {n}\n");
        let idle = |s: &State| !s.config_watch.syncing();
        h.until("the first sync", idle);

        std::fs::remove_dir_all(&folder).unwrap();
        h.until("the folder is waited for", |s| {
            idle(s) && s.config_watch.watches(folder.parent().unwrap())
        });
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&path, snap(15)).unwrap();
        h.until("the new folder's config", |s| s.config.window_snapping.distance == 15);

        let other = folder.with_file_name("backup");
        other.file("config.toml", snap(16));
        h.until("the last sync", idle);
        std::fs::rename(&folder, folder.with_file_name("old")).unwrap();
        std::fs::rename(&other, &folder).unwrap();
        h.until("the config of the folder put in its place", |s| {
            s.config.window_snapping.distance == 16
        });
        std::fs::write(&path, snap(17)).unwrap();
        h.until("a later write there", |s| s.config.window_snapping.distance == 17);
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
            h.until("the folders are watched", |s| !s.config_watch.syncing());
            h.state.config.window_snapping.distance
        };
        assert_eq!(first(true), 15, "written before the watch: reloaded");
        assert_ne!(first(false), 15, "unchanged since the startup read: not reread");
    }

    /// Goes through the watch, as an event naming the file does.
    fn save(h: &mut crate::harness::Harness, text: &str) {
        std::fs::write(&h.state.config_path, text).unwrap();
        let path = h.state.config_path.clone();
        sync_with(&mut h.state, move || wants(&path), Some(Stamp(None)));
        h.until("the folders are watched", |s| !s.config_watch.syncing());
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
        save(&mut h, "[window_snapping]\ndistance = 20\nterminal = \"foot\n");
        assert_eq!(
            h.state.config.window_snapping.distance, 15,
            "a file that does not parse keeps the running config"
        );
        let notice = h.state.config_notice.clone().expect("the broken file is up");
        assert_eq!(
            notice.body,
            "config.toml line 3, column 17: invalid basic string, expected `\"`.\n\
             Reprise keeps the settings from before. Click here to open the file."
        );
        save(&mut h, "[window_snapping]\ndistance = 20\n");
        assert_eq!(h.state.config.window_snapping.distance, 20, "the fix applies");
        assert_eq!(h.state.config_notice, None);
    }

    #[test]
    fn a_notice_goes_up_once_per_error_and_again_after_a_good_read() {
        let broken = Notice::plain("config.toml line 3, column 2: duplicate key.".into());
        let other = Notice::plain("config.toml line 4, column 1: duplicate key.".into());
        let mut shown = None;
        assert_eq!(fresh(&mut shown, Some(broken.clone())), Some(broken.clone()));
        assert_eq!(fresh(&mut shown, Some(broken.clone())), None, "the same error");
        assert_eq!(fresh(&mut shown, Some(other.clone())), Some(other), "a new error");
        assert_eq!(fresh(&mut shown, None), None);
        assert_eq!(shown, None);
        assert_eq!(
            fresh(&mut shown, Some(broken.clone())),
            Some(broken),
            "the first error again, after the good read"
        );
    }

    #[test]
    fn only_a_file_that_stays_unreadable_gets_a_notice() {
        // A save by rename leaves the path missing for a moment, so a read then is silent.
        let dir = crate::harness::scratch_dir("configwatch-unreadable");
        let path = dir.file("config.toml", "terminal = \"foot\"\n");
        std::fs::rename(&path, dir.join("config.toml~")).unwrap();
        let mid_save = read(&path, &toml::Table::new());
        assert!(
            matches!(mid_save, Read::Kept(None)),
            "a file gone mid-save is not told, got {mid_save:?}"
        );
        let tmp = dir.file(".config.toml.swp", "terminal = \"foot\"\n");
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
            ..Default::default()
        });
        assert_eq!(redraw(&old, &scaled), Redraw::Layout, "a scale change");
        let mut primary = scaled.clone();
        primary.outputs[0].primary = true;
        assert_eq!(redraw(&scaled, &primary), Redraw::Layout, "a new primary");
        assert!(
            lays_out(&scaled, &primary, &[], false),
            "a new primary moves the desktop with no geometry change"
        );
        assert!(!lays_out(&old, &scaled, &[], false), "nothing moved");
        let mut both = scaled.clone();
        both.taskbar.auto_hide = !old.taskbar.auto_hide;
        assert_eq!(redraw(&old, &both), Redraw::All, "a scale change with a taskbar key");
    }

    #[test]
    fn only_a_bar_that_moves_resizes_or_hides_closes_its_popups() {
        let left = "position = \"left\"\n";
        for (old, new, closes) in [
            ("", "rows = 2", true),
            ("", "side_width = 120", false),
            (left, &format!("{left}rows = 2"), false),
            (left, &format!("{left}side_width = 120"), true),
            ("", left, true),
            ("", "all_displays = false", true),
            ("", "auto_hide = true", true),
            ("auto_hide = true", "", true),
            ("", "reveal_on_keys = false", false),
        ] {
            let bar = |keys: &str| Config::parse(&format!("[taskbar]\n{keys}")).unwrap();
            assert_eq!(closes_bar_popups(&bar(old), &bar(new)), closes, "{old:?} to {new:?}");
        }
    }

    #[test]
    fn a_new_start_menu_style_closes_the_open_start_menu() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.toggle_start(h.state.bars[0].tree);
        assert!(!h.state.menus.is_empty(), "the Classic one opened");
        let mut cfg = h.state.config.clone();
        cfg.startmenu_style = Interface::Glass;
        reload(&mut h.state, cfg);
        assert!(h.state.menus.is_empty());
        assert!(h.state.start_panel_text.has_read_fonts());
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
    fn a_save_through_a_symlinked_config_is_seen() {
        let root = crate::harness::scratch_dir("configwatch");
        for d in ["conf", "dotfiles", "other"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let link = root.join("conf/config.toml");
        root.file("dotfiles/config.toml", "");
        std::os::unix::fs::symlink("../dotfiles/config.toml", &link).unwrap();
        let mut w = DirWatch::new().unwrap();
        w.sync(&wants(&link));

        repriseconf::write_atomic(&link, "terminal = \"foot\"\n").unwrap();
        assert!(w.drain(), "a save through the link: reload");
        root.file("dotfiles/notes.txt", "x");
        assert!(!w.drain(), "another file beside the target: no reload");

        root.file("other/config.toml", "");
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("../other/config.toml", &link).unwrap();
        w.sync(&wants(&link));
        repriseconf::write_atomic(&link, "").unwrap();
        assert!(w.drain(), "a save through the moved link: reload");
        root.file("dotfiles/config.toml", "");
        assert!(!w.drain(), "the old target: no reload");

        root.file("conf/real.toml", "");
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("real.toml", &link).unwrap();
        w.sync(&wants(&link));
        repriseconf::write_atomic(&link, "").unwrap();
        assert!(w.drain(), "a save through a link to a file beside it: reload");
    }

    #[test]
    fn a_new_picture_of_any_output_is_loaded_and_a_new_position_is_not() {
        let output = "[[outputs]]\nname = \"DP-1\"\n";
        let shared = format!("[wallpaper]\nimage = \"/a.jpg\"\n{output}");
        for (new, loads) in [
            (format!("[wallpaper]\nimage = \"/b.jpg\"\n{output}"), true),
            (format!("{shared}wallpaper = \"none\""), true),
            (format!("[wallpaper]\nimage = \"/a.jpg\"\nposition = \"tile\"\n{output}"), false),
        ] {
            let (old, cfg) = (Config::parse(&shared).unwrap(), Config::parse(&new).unwrap());
            assert_eq!(loads_wallpaper(&old, &cfg), loads, "{new}");
        }
    }

    #[test]
    fn every_keyboard_key_but_these_needs_a_new_keymap() {
        for (key, needs) in [
            ("layout = \"de\"", true),
            ("repeat_rate = 26", true),
            ("layout_per_window = true", false),
            ("num_lock = true", false),
        ] {
            let new = Config::parse(&format!("[keyboard]\n{key}")).unwrap();
            assert_eq!(keyboard_changed(&Config::default(), &new), needs, "{key}");
        }
    }

    #[test]
    fn a_reload_commits_only_the_output_keys_that_changed() {
        let parse = |s: &str| Config::parse(s).unwrap();
        let mut h = crate::harness::Harness::new();
        let [dp_1, dp_2] = ["DP-1", "DP-2"].map(|name| h.output(name, 1920, 1080));
        let old = parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\n");
        let vrr =
            parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\nadaptive_sync = true\n");
        assert_eq!(
            output_change(&old, &vrr, &dp_1),
            OutputChange { adaptive_sync: true, ..OutputChange::default() }
        );
        let other = parse(
            "[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\n\
             [[outputs]]\nname = \"DP-2\"\nscale = 2\n",
        );
        assert_eq!(
            output_change(&old, &other, &dp_1),
            OutputChange::default(),
            "another output's entry leaves DP-1 alone"
        );
        assert!(output_change(&old, &other, &dp_2).scale);
        let mode = parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1280x720@60\"\n");
        let change = output_change(&old, &mode, &dp_1);
        assert_eq!(change, OutputChange { mode: true, ..OutputChange::default() });
        assert!(change.any() && !OutputChange::default().any());
        let placed =
            parse("[[outputs]]\nname = \"DP-1\"\nmode = \"1920x1080@60\"\nposition = [0, 1080]\n");
        assert_eq!(
            output_change(&old, &placed, &dp_1),
            OutputChange { position: true, ..OutputChange::default() }
        );
        let mut named = old.clone();
        named.outputs[0].monitor = Some("Reprise|Test|0".into());
        assert!(!output_change(&old, &named, &dp_1).any());
        named.outputs[0].monitor = Some("Reprise|Test|1".into());
        assert!(output_change(&old, &named, &dp_1).mode);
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
        assert!(export.contains(&"WAYLAND_DISPLAY=wayland-test".to_string()), "{export:?}");
    }
}
