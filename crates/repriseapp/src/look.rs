//! The theme, fonts and icons a program draws with, followed through the portal.

use crate::{App, Event, Host, WinId};
use reprisekit::icontheme::{IconCache, IconTheme};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use smithay_client_toolkit::reexports::calloop::LoopHandle;
use smithay_client_toolkit::reexports::calloop::ping::{Ping, make_ping};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

thread_local! {
    /// The host's theme and the main window's output width, for [`caption_fit`].
    pub(crate) static CAPTION_FIT: RefCell<(Option<Theme>, Option<i32>)> =
        const { RefCell::new((None, None)) };
}

/// The narrowest client width at which a child window's caption shows `title` whole under the
/// host's theme (an owned child wears the dialog caption), no wider than the main window's
/// output allows. 0 before the host has a theme.
pub fn caption_fit(title: &str) -> i32 {
    CAPTION_FIT.with_borrow(|(theme, _)| {
        let Some(theme) = theme else {
            return 0;
        };
        let fit = reprisekit::look::caption_fit(theme, title, reprisekit::frame::Chrome::DIALOG);
        match dialog_max_w() {
            0 => fit,
            max => fit.min(max),
        }
    })
}

/// The widest client width a child dialog's frame leaves on the main window's output, and every
/// fixed child window up inside its own work area, for `msgbox::Fields::max_w`. 0 before the host
/// knows either: a program with no main window has only the second.
pub fn dialog_max_w() -> i32 {
    use reprisekit::frame::{Chrome, FrameGeometry};
    let output = CAPTION_FIT.with_borrow(|(theme, output_w)| {
        let (metrics, w) = (&theme.as_ref()?.metrics, (*output_w)?);
        Some(FrameGeometry::client_size_for_total(metrics, w, 1, false, Chrome::DIALOG).0)
    });
    let room = BOX_ROOM.get().map(|(w, _)| w).filter(|w| *w > 0);
    output.into_iter().chain(room).min().unwrap_or(0)
}

thread_local! {
    static BOX_ROOM: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
}

/// The tallest client height every fixed child window up leaves inside its own work area, for
/// `msgbox::Fields::max_h`. 0 before the compositor told one its bounds, which it does before
/// the window shows.
pub fn dialog_max_h() -> i32 {
    BOX_ROOM.get().map_or(0, |(_, h)| h)
}

/// Sets the client size [`dialog_max_w`] and [`dialog_max_h`] keep boxes in, None or a side of 0
/// for no limit; true when that changed. The host sets it from the bounds its windows hear, a
/// program's tests for a screen.
pub fn set_dialog_room(room: Option<(i32, i32)>) -> bool {
    BOX_ROOM.replace(room) != room
}

/// `theme` at `text_size` for an [`Extended::text_sized`] program, else as it is.
pub(crate) fn sized(theme: Theme, app: &dyn App, text_size: u32) -> Theme {
    if app.text_sized() {
        theme.with_text_size(text_size)
    } else {
        theme
    }
}

/// The theme the host last published, None before it has one.
pub(crate) fn published_theme() -> Option<Theme> {
    CAPTION_FIT.with_borrow(|(theme, _)| theme.clone())
}

pub(crate) fn publish_theme(theme: &Theme) {
    CAPTION_FIT.with_borrow_mut(|(t, _)| *t = Some(theme.clone()));
}

thread_local! {
    static SESSION_DARK: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the session's look is dark now: the mode in force, which the compositor resolves from
/// a "night" or "hours" schedule, followed live. Read the first time from
/// [`reprisekit::interface::MODE_ENV`].
pub fn session_dark() -> bool {
    SESSION_DARK.get().unwrap_or_else(|| {
        let dark = std::env::var(reprisekit::interface::MODE_ENV)
            .ok()
            .is_some_and(|m| mode_dark(&m));
        SESSION_DARK.set(Some(dark));
        dark
    })
}

/// Set what [`session_dark`] says: the host on each mode change, a program's tests for a session.
pub fn set_session_dark(dark: bool) {
    SESSION_DARK.set(Some(dark));
}

fn mode_dark(mode: &str) -> bool {
    reprisekit::glass::Mode::parse(mode) == Some(reprisekit::glass::Mode::Dark)
}

/// The theme a program builds from the compositor's environment: the
/// interface named by [`reprisekit::interface::ENV`], light or dark per
/// [`reprisekit::interface::MODE_ENV`] (Blue variant from [`reprisekit::blue::ENV`], Glass
/// material, style and opaque maximized frames from [`reprisekit::glass::MATERIAL_ENV`],
/// [`reprisekit::glass::STYLE_ENV`] and [`reprisekit::glass::OPAQUE_MAX_ENV`], colour,
/// intensity and High Contrast scheme from `glass`), else [`Theme::default`]; then a
/// [`reprisekit::theme::COLORS_ENV`] scheme is laid over it.
pub(crate) fn theme_from_env(
    interface: Option<&str>,
    variant: Option<&str>,
    mode: Option<&str>,
    glass: GlassKeys,
    colors: Option<&str>,
) -> Theme {
    let plain = reprisekit::glass::Settings::default();
    let mode = mode
        .and_then(reprisekit::glass::Mode::parse)
        .unwrap_or_default();
    let mut theme = reprisekit::interfaces::theme_with(
        reprisekit::interface::Interface::from_env_value(interface),
        reprisekit::blue::Variant::from_env_value(variant),
        mode == reprisekit::glass::Mode::Dark,
        &reprisekit::glass::Settings {
            mode,
            material: glass
                .material
                .and_then(reprisekit::glass::Material::parse)
                .unwrap_or_default(),
            style: glass
                .style
                .and_then(reprisekit::glass::Style::parse)
                .unwrap_or_default(),
            opaque_when_maximized: glass.opaque_max == Some("true"),
            color: glass
                .color
                .and_then(reprisekit::theme::Color::parse)
                .unwrap_or(plain.color),
            intensity: glass
                .intensity
                .and_then(|v| v.parse::<i64>().ok())
                .map_or(plain.intensity, |i| i.clamp(0, 100) as u8),
            contrast: glass
                .contrast
                .and_then(reprisekit::glass::contrast::Contrast::named),
            ..plain
        },
    );
    if let Some(s) = colors
        && let Some(cs) = reprisekit::theme::ColorScheme::from_env_over(theme.colors.clone(), s)
    {
        theme.colors = cs;
    }
    theme
}

/// `[glass]`'s keys as a program receives them, unparsed; `None` or an unreadable value is the
/// default's, and an intensity past 0 or 100 clamps to that end.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GlassKeys<'a> {
    pub material: Option<&'a str>,
    pub style: Option<&'a str>,
    pub opaque_max: Option<&'a str>,
    pub color: Option<&'a str>,
    pub intensity: Option<&'a str>,
    /// A High Contrast scheme's name, else none.
    pub contrast: Option<&'a str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Look {
    interface: Option<String>,
    blue_variant: Option<String>,
    mode: Option<String>,
    glass_material: Option<String>,
    glass_style: Option<String>,
    glass_opaque_max: Option<String>,
    /// `[glass] color` and `intensity`, read from `config.toml` at the start and followed
    /// through the portal after.
    glass_color: Option<String>,
    glass_intensity: Option<String>,
    /// The High Contrast scheme Glass wears, read and followed as `glass_color` is.
    glass_contrast: Option<String>,
    colors: Option<String>,
    icon_theme: String,
    /// `[fonts] shell_dlg`, read from `config.toml` at the start and
    /// followed through the portal after: the second dialog font every
    /// renderer loads beside the UI font.
    shell_dlg: Option<String>,
    /// `[fonts] family`, read and followed as `shell_dlg` is; `None` keeps the interface's own.
    font_family: Option<Vec<String>>,
    /// `[fonts] antialias`, read and followed as `shell_dlg` is; `None` keeps the interface's own.
    antialias: Option<bool>,
    /// `[accessibility] text_size` in percent, read and followed as
    /// `shell_dlg` is, for [`Ctx::text_size`](crate::Ctx::text_size).
    pub(crate) text_size: u32,
    /// `[metrics] double_click_ms`, read and followed as `shell_dlg` is; `None` keeps the
    /// interface's own.
    double_click_ms: Option<i32>,
    /// `[effects] reduce_motion`, read and followed as `shell_dlg` is.
    pub(crate) reduce_motion: bool,
    /// `[fonts] subpixel`, read and followed as `shell_dlg` is.
    pub(crate) subpixel: reprisekit::raster::Subpixel,
    /// `[fonts] contrast`, read and followed as `shell_dlg` is.
    pub(crate) text_contrast: reprisekit::text::Contrast,
}

impl Look {
    pub(crate) fn from_env() -> Look {
        let cfg = repriseconf::current();
        let (fonts, metrics) = (&cfg.theme.fonts, &cfg.theme.metrics);
        Look {
            interface: std::env::var(reprisekit::interface::ENV).ok(),
            blue_variant: std::env::var(reprisekit::blue::ENV).ok(),
            mode: std::env::var(reprisekit::interface::MODE_ENV).ok(),
            glass_material: std::env::var(reprisekit::glass::MATERIAL_ENV).ok(),
            glass_style: std::env::var(reprisekit::glass::STYLE_ENV).ok(),
            glass_opaque_max: std::env::var(reprisekit::glass::OPAQUE_MAX_ENV).ok(),
            glass_color: Some(cfg.glass.color.hex()),
            glass_intensity: Some(cfg.glass.intensity.to_string()),
            glass_contrast: cfg.glass.contrast.map(|c| c.name().into()),
            colors: std::env::var(reprisekit::theme::COLORS_ENV).ok(),
            icon_theme: std::env::var(reprisekit::icontheme::ENV)
                .unwrap_or_else(|_| "hicolor".into()),
            shell_dlg: fonts.shell_dlg.clone(),
            font_family: Some(fonts.family.clone()),
            antialias: Some(fonts.antialias),
            text_size: cfg.accessibility.text_size,
            double_click_ms: Some(metrics.double_click_ms),
            reduce_motion: cfg.effects.reduce_motion,
            subpixel: cfg.subpixel,
            text_contrast: cfg.text_contrast,
        }
    }

    pub(crate) fn theme(&self) -> Theme {
        let mut theme = theme_from_env(
            self.interface.as_deref(),
            self.blue_variant.as_deref(),
            self.mode.as_deref(),
            GlassKeys {
                material: self.glass_material.as_deref(),
                style: self.glass_style.as_deref(),
                opaque_max: self.glass_opaque_max.as_deref(),
                color: self.glass_color.as_deref(),
                intensity: self.glass_intensity.as_deref(),
                contrast: self.glass_contrast.as_deref(),
            },
            self.colors.as_deref(),
        );
        theme.fonts.shell_dlg = self.shell_dlg.clone();
        if let Some(family) = &self.font_family {
            theme.fonts.family = family.clone();
        }
        if let Some(antialias) = self.antialias {
            theme.fonts.antialias = antialias;
        }
        if let Some(ms) = self.double_click_ms {
            theme.metrics.double_click_ms = ms;
        }
        theme
    }

    /// What every form's layout follows: the text size and the interface. A change to it resizes
    /// each window.
    pub(crate) fn form_layout(&self) -> (u32, reprisekit::interface::Interface) {
        (
            self.text_size,
            reprisekit::interfaces::interface_of(&self.theme()),
        )
    }

    pub(crate) fn icons(&self) -> IconCache {
        let name = self.icon_theme.clone();
        IconCache::deferred(move || IconTheme::load(&name, &IconTheme::default_roots()))
    }

    pub(crate) fn set(&mut self, key: &str, value: String) -> bool {
        use reprisebus::appearance as a;
        if key == a::SHELL_DLG {
            let font = Some(value).filter(|s| !s.trim().is_empty());
            let changed = self.shell_dlg != font;
            self.shell_dlg = font;
            return changed;
        }
        if key == a::FONT_FAMILY {
            let family = Some(a::families(&value)).filter(|f| !f.is_empty());
            let changed = self.font_family != family;
            self.font_family = family;
            return changed;
        }
        if key == a::FONT_ANTIALIAS {
            let Ok(antialias) = value.parse() else {
                return false;
            };
            let changed = self.antialias != Some(antialias);
            self.antialias = Some(antialias);
            return changed;
        }
        if key == a::DOUBLE_CLICK_MS {
            let Ok(ms) = value.parse() else {
                return false;
            };
            let changed = self.double_click_ms != Some(ms);
            self.double_click_ms = Some(ms);
            return changed;
        }
        if key == a::FONT_SUBPIXEL {
            let Some(s) = repriseconf::config::parse_subpixel(&value) else {
                return false;
            };
            let changed = self.subpixel != s;
            self.subpixel = s;
            return changed;
        }
        if key == a::FONT_CONTRAST {
            let Some(c) = repriseconf::config::parse_contrast(&value) else {
                return false;
            };
            let changed = self.text_contrast != c;
            self.text_contrast = c;
            return changed;
        }
        if key == a::REDUCE_MOTION {
            let Ok(on) = value.parse() else {
                return false;
            };
            let changed = self.reduce_motion != on;
            self.reduce_motion = on;
            return changed;
        }
        if key == a::TEXT_SIZE {
            let Ok(size) = value.parse() else {
                return false;
            };
            let changed = self.text_size != size;
            self.text_size = size;
            return changed;
        }
        let field = match key {
            a::INTERFACE => self.interface.get_or_insert_default(),
            a::BLUE_VARIANT => self.blue_variant.get_or_insert_default(),
            a::MODE => self.mode.get_or_insert_default(),
            a::GLASS_MATERIAL => self.glass_material.get_or_insert_default(),
            a::GLASS_STYLE => self.glass_style.get_or_insert_default(),
            a::GLASS_OPAQUE_MAXIMIZED => self.glass_opaque_max.get_or_insert_default(),
            a::GLASS_COLOR => self.glass_color.get_or_insert_default(),
            a::GLASS_INTENSITY => self.glass_intensity.get_or_insert_default(),
            a::GLASS_CONTRAST => self.glass_contrast.get_or_insert_default(),
            a::COLORS => self.colors.get_or_insert_default(),
            a::ICON_THEME => &mut self.icon_theme,
            _ => return false,
        };
        let changed = *field != value;
        *field = value;
        changed
    }
}

/// The host's look and whether the program's theme grows with the text, for [`dark_theme`],
/// [`light_theme`] and [`start_theme`], and the first two themes once built.
type Twins = (Option<(Look, bool)>, Option<Theme>, Option<Theme>);

thread_local! {
    static TWINS: RefCell<Twins> = const { RefCell::new((None, None, None)) };
}

/// Hand [`dark_theme`], [`light_theme`] and [`start_theme`] the host's look: at the start and on
/// each change.
pub(crate) fn publish_look(look: &Look, text_sized: bool) {
    TWINS.set((Some((look.clone(), text_sized)), None, None));
}

/// The host's look in its dark mode, at the program's text size: what a program draws a part
/// with that sits on a dark ground of its own, such as a console's scrollbar. Classic has no
/// dark mode and gives its own theme; `None` before the host has a look.
pub fn dark_theme() -> Option<Theme> {
    TWINS.with_borrow_mut(|(look, built, _)| {
        twin(look.as_ref()?, built, |look| Look {
            mode: Some(reprisekit::glass::Mode::Dark.as_str().into()),
            ..look.clone()
        })
    })
}

/// The host's look in its light mode and own colours, at the program's text size, when the host
/// is Blue or Glass in its dark mode: what a program draws a part with that sits on a pale ground
/// of its own, such as a sticky note's scrollbar. `None` otherwise, Classic included, so its
/// scheme (a High Contrast one too) stays the program's own.
pub fn light_theme() -> Option<Theme> {
    TWINS.with_borrow_mut(|(look, _, built)| {
        let host = look.as_ref()?;
        let interface =
            reprisekit::interface::Interface::from_env_value(host.0.interface.as_deref());
        let dark = host.0.mode.as_deref().is_some_and(mode_dark);
        if interface == reprisekit::interface::Interface::Classic || !dark {
            return None;
        }
        twin(host, built, |look| Look {
            mode: Some(reprisekit::glass::Mode::Light.as_str().into()),
            colors: None,
            ..look.clone()
        })
    })
}

fn twin(
    (look, text_sized): &(Look, bool),
    built: &mut Option<Theme>,
    in_mode: impl FnOnce(&Look) -> Look,
) -> Option<Theme> {
    let theme = built.get_or_insert_with(|| {
        let look = in_mode(look);
        match text_sized {
            true => look.theme().with_text_size(look.text_size),
            false => look.theme(),
        }
    });
    Some(theme.clone())
}

/// The host's look, or before it has one the look `run` starts in.
fn look_now() -> Look {
    (TWINS.with_borrow(|(look, ..)| look.as_ref().map(|(look, _)| look.clone())))
        .unwrap_or_else(Look::from_env)
}

/// The host's theme at 100% text, or before `run` the one it starts in: what a window is sized
/// for where there is no [`Ctx`](crate::Ctx), as in [`App::children`].
pub fn start_theme() -> Theme {
    look_now().theme()
}

thread_local! {
    /// The renderer loaded last, with its fonts and the [`reprisekit::text::fonts_landed`] count
    /// it was loaded at.
    pub(crate) static TEXT: RefCell<Option<(reprisekit::theme::FontConfig, u64, Rc<TextRenderer>)>> =
        const { RefCell::new(None) };
}

/// A renderer for `fonts`, the one loaded last when the fonts are the same and no font read under
/// home landed since.
pub(crate) fn text_for(fonts: &reprisekit::theme::FontConfig) -> Rc<TextRenderer> {
    let landed = reprisekit::text::fonts_landed();
    TEXT.with_borrow_mut(|held| match held {
        Some((f, at, text)) if f == fonts && *at == landed => text.clone(),
        _ => {
            let text = Rc::new(TextRenderer::deferred(fonts));
            *held = Some((fonts.clone(), landed, text.clone()));
            text
        }
    })
}

/// The landing count `run` starts the host at. Zero rather than the count at `run`: a font read
/// that landed while `main` built the program and its own renderers reaches
/// [`Extended::fonts_landed`](crate::Extended::fonts_landed) on the first turn.
pub(crate) const LANDED_AT_START: u64 = 0;

/// Whether fonts landed since `seen` (`now` differs), moving `seen` to `now`.
fn take_landing(seen: &mut u64, now: u64) -> bool {
    std::mem::replace(seen, now) != now
}

/// A ping that runs `reload` on `handle`'s loop, for the font landing wake.
pub(crate) fn landing_ping<D: 'static>(
    handle: &LoopHandle<'static, D>,
    reload: fn(&mut D),
) -> Option<Ping> {
    let (ping, source) = make_ping()
        .map_err(|e| log::warn!("fonts: no wake for late reads: {e}"))
        .ok()?;
    match handle.insert_source(source, move |(), &mut (), data| reload(data)) {
        Ok(_) => Some(ping),
        Err(e) => {
            log::warn!("fonts: no wake for late reads: {}", e.error);
            None
        }
    }
}

/// [`Ctx::text`](crate::Ctx::text) for [`start_theme`].
pub fn start_text() -> Rc<TextRenderer> {
    text_for(&start_theme().fonts)
}

/// [`Ctx::base_px`](crate::Ctx::base_px) for [`start_theme`]: the interface's text px at 100%,
/// which a program's dialogs are laid out for.
pub fn start_px() -> u32 {
    let t = start_theme();
    t.text.base_px(t.fonts.size_px)
}

/// [`Ctx::text_size`](crate::Ctx::text_size) for [`start_theme`].
pub fn start_text_size() -> u32 {
    look_now().text_size
}

/// [`Ctx::forms`](crate::Ctx::forms) for [`start_theme`].
pub fn start_forms() -> Theme {
    let look = look_now();
    look.theme().with_form_text(look.text_size)
}

impl Host {
    /// Warms the icon theme off the loop, then reloads it once a directory it reads changes, so
    /// an icon installed or removed while the program runs shows, or once home answers for a
    /// theme read without it.
    pub(crate) fn watch_icons(&mut self) {
        self.icons_deferred = false;
        self.icon_watch = None;
        let (stop, stopped) = match reprisefs::dirchange::stop() {
            Ok(pair) => pair,
            Err(e) => {
                log::warn!("icon theme watch: {e}");
                return;
            }
        };
        self.icon_watch = Some(stop);
        let theme = self.ctx.icons.theme();
        let tx = self.portal_done.clone();
        let spawned = std::thread::Builder::new()
            .name("icon-watch".into())
            .spawn(move || {
                theme.warm();
                let dirs = theme.watch_dirs();
                // A theme read without home's takes the whole theme once that read found one.
                let read = theme.home_read().and_then(|read| {
                    let (stop, ended) = reprisefs::dirchange::stop().ok()?;
                    read.on_end(stop);
                    Some((ended, move || read.found()))
                });
                let watched = Arc::downgrade(&theme);
                drop(theme);
                let woke = reprisefs::dirchange::wait_or_read(&dirs, ICONS_SETTLE, &stopped, read);
                if let Ok(reprisefs::dirchange::Woke::Changed) = woke {
                    let _ = tx.send(Box::new(move |host: &mut Host| {
                        host.icons_changed(&watched)
                    }));
                }
            });
        if let Err(e) = spawned {
            log::warn!("icon theme watch: {e}");
        }
    }

    fn icons_changed(&mut self, watched: &std::sync::Weak<IconTheme>) {
        let current = self.ctx.icons.theme();
        if !watched.upgrade().is_some_and(|t| Arc::ptr_eq(&t, &current)) {
            return;
        }
        self.ctx.icons.reload();
        for s in self.slots.iter_mut() {
            s.dirty = true;
        }
        self.watch_icons();
    }

    /// Loads the UI font again, and has the program load its own, once a font read under home
    /// landed past its wait, and redraws every window and open menu.
    pub(crate) fn fonts_landed(&mut self) {
        let landed = reprisekit::text::fonts_landed();
        if !take_landing(&mut self.fonts_landed, landed) {
            return;
        }
        self.unclaimed_fonts.reloaded(landed);
        self.ctx.text = text_for(&self.look.theme().fonts);
        self.app.fonts_landed(&mut self.ctx);
        for s in self.slots.iter_mut() {
            s.relooked();
        }
        self.menu_relooked();
    }

    pub(crate) fn relook(&mut self, key: &str, value: String) {
        let layout = self.look.form_layout();
        if !self.look.set(key, value) {
            return;
        }
        if key == reprisebus::appearance::MODE {
            set_session_dark(self.look.mode.as_deref().is_some_and(mode_dark));
        }
        let theme = self.look.theme();
        reprisekit::text::set_contrast(self.look.text_contrast, theme.fonts.antialias);
        self.ctx.text = text_for(&theme.fonts);
        publish_theme(&theme);
        publish_look(&self.look, self.app.text_sized());
        self.ctx.theme = sized(theme, &*self.app, self.look.text_size);
        self.ctx.text_size = self.look.text_size;
        if key == reprisebus::appearance::ICON_THEME {
            let scale = self.ctx.icons.scale();
            self.ctx.icons = self.look.icons();
            self.ctx.icons.set_scale(scale);
            if !self.icons_deferred {
                self.watch_icons();
            }
        }
        for s in self.slots.iter_mut() {
            s.relooked();
        }
        self.menu_relooked();
        // A file dialog lays out anew when the look takes the shell's chrome or leaves it, or draws
        // another dialog font, and its window refits. A window that keeps its size still sends it:
        // the dialog picked a size of its own.
        let theme = self.ctx.forms();
        let forms = reprisekit::look::Paint {
            s: 1,
            ..theme.paint()
        };
        let ids: Vec<WinId> = self.slots.iter().map(|s| s.id).collect();
        for id in ids {
            let relaid =
                (self.app.drop_file_dialog(id)).is_some_and(|f| f.host.follow_look(f.dlg, &forms));
            if relaid && !self.refit(id) {
                self.send(id, Event::Resized);
            }
        }
        // Forms and the windows that hold them grow with the text size and change layout with the
        // interface: each window hears it as a resize and answers with its new size, then grows
        // to what its program asks now.
        if self.look.form_layout() != layout {
            let ids: Vec<WinId> = self.slots.iter().map(|s| s.id).collect();
            for &id in &ids {
                self.send(id, Event::Resized);
            }
            for id in ids {
                self.refit(id);
            }
        }
        self.sync_bare_captions();
    }
}

/// How long the icon directories stay quiet before a change reloads the theme: one package
/// install is one reload.
const ICONS_SETTLE: Duration = Duration::from_millis(500);

#[cfg(test)]
mod tests;
