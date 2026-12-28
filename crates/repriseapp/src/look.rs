//! The theme, fonts and icons a program draws with, followed through the portal.

use crate::{App, Event, Host, WinId};
use repriseconf::look::Look;
use reprisekit::icontheme::{IconCache, IconTheme};
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::{FontConfig, Theme};
use smithay_client_toolkit::reexports::calloop::LoopHandle;
use smithay_client_toolkit::reexports::calloop::ping::{Ping, make_ping};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    /// The host's theme and the main window's output width.
    pub(crate) static CAPTION_FIT: RefCell<(Option<Theme>, Option<i32>)> =
        const { RefCell::new((None, None)) };
}

thread_local! {
    /// The twin of the host's [`Ctx::icons`](crate::Ctx::icons).
    static BOX_ICONS: RefCell<IconCache> = RefCell::new(IconCache::new(IconTheme::load("", &[])));
}

/// For a box raised while the program builds itself. The look waits for the first icon: the worker
/// thread that reads config.toml would keep a renderer from confining itself.
pub fn start_icons() {
    publish_icons(&IconCache::deferred(start_icon_theme));
}

/// The icon theme the host starts in.
pub fn start_icon_theme() -> IconTheme {
    IconTheme::load(&Look::at_start().cfg.icons.theme, &IconTheme::default_roots())
}

pub(crate) fn icons_of(look: &Look) -> IconCache {
    let name = look.cfg.icons.theme.clone();
    IconCache::deferred(move || IconTheme::load(&name, &IconTheme::default_roots()))
}

/// Whenever the host's icons take another theme or scale.
pub(crate) fn publish_icons(icons: &IconCache) {
    BOX_ICONS.set(icons.twin());
}

/// The icon theme's 32 px picture of the first of `names` it carries, else Reprise's own.
pub fn box_icon(names: &[&str]) -> Canvas {
    names.iter().find_map(|n| program_icon(n)).unwrap_or_else(|| {
        let scale = BOX_ICONS.with_borrow(IconCache::scale);
        reprisekit::art::standin::draw(names, BOX_ICON_PX, scale)
    })
}

/// The icon theme's 32 px picture of `name`, for an About box.
pub fn program_icon(name: &str) -> Option<Canvas> {
    BOX_ICONS.with_borrow_mut(|c| c.get(name, BOX_ICON_PX))
}

const BOX_ICON_PX: i32 = 32;

/// The narrowest client width at which a child window's caption shows `title` whole, no wider than
/// the main window's output allows. 0 before the host has a theme.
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

/// For `msgbox::Fields::max_h`: what every fixed child window up leaves inside its work area. 0
/// before the compositor told one its bounds, which it does before the window shows.
pub fn dialog_max_h() -> i32 {
    BOX_ROOM.get().map_or(0, |(_, h)| h)
}

/// What [`dialog_max_w`] and [`dialog_max_h`] keep boxes in, None or a side of 0 for no limit; true
/// when that changed. The host sets it from its windows' bounds, a program's tests for a screen.
pub fn set_dialog_room(room: Option<(i32, i32)>) -> bool {
    BOX_ROOM.replace(room) != room
}

/// Grown only for an [`Extended::text_sized`] program.
pub(crate) fn sized(theme: Theme, app: &dyn App, text_size: u32) -> Theme {
    if app.text_sized() { theme.with_text_size(text_size) } else { theme }
}

/// None before the host has one.
pub(crate) fn published_theme() -> Option<Theme> {
    CAPTION_FIT.with_borrow(|(theme, _)| theme.clone())
}

pub(crate) fn publish_theme(theme: &Theme) {
    CAPTION_FIT.with_borrow_mut(|(t, _)| *t = Some(theme.clone()));
}

thread_local! {
    static SESSION_DARK: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The mode in force, which the compositor resolves from a "night" or "hours" schedule, followed
/// live.
pub fn session_dark() -> bool {
    SESSION_DARK.get().unwrap_or_else(|| {
        let dark = Look::at_start().cfg.looks_dark();
        SESSION_DARK.set(Some(dark));
        dark
    })
}

/// The host calls it on each mode change, a program's tests for a session.
pub fn set_session_dark(dark: bool) {
    SESSION_DARK.set(Some(dark));
}

/// The host's look and whether the program's theme grows with the text, then [`dark_theme`] and
/// [`light_theme`] once built.
type Twins = (Option<(Look, bool)>, Option<Theme>, Option<Theme>);

thread_local! {
    static TWINS: RefCell<Twins> = const { RefCell::new((None, None, None)) };
}

/// Called at the start and on each change, for [`dark_theme`], [`light_theme`] and [`start_theme`].
pub(crate) fn publish_look(look: &Look, text_sized: bool) {
    TWINS.set((Some((look.clone(), text_sized)), None, None));
}

/// For a part that sits on a dark ground of its own, such as a console's scrollbar. `None` before
/// the host has a look.
pub fn dark_theme() -> Option<Theme> {
    TWINS.with_borrow_mut(|(look, built, _)| Some(twin(look.as_ref()?, built, true)))
}

/// For a part that sits on a pale ground of its own, such as a sticky note's scrollbar, while the
/// host is Blue or Glass in its dark mode. `None` otherwise, Classic included, so its scheme (a
/// High Contrast one too) stays the program's own.
pub fn light_theme() -> Option<Theme> {
    TWINS.with_borrow_mut(|(look, _, built)| {
        let host = look.as_ref()?;
        let cfg = &host.0.cfg;
        (cfg.interface != Interface::Classic && cfg.looks_dark()).then(|| twin(host, built, false))
    })
}

fn twin((look, text_sized): &(Look, bool), built: &mut Option<Theme>, dark: bool) -> Theme {
    let theme = built.get_or_insert_with(|| {
        let theme = look.in_mode(dark).cfg.theme;
        if *text_sized { theme.with_text_size(look.text_size) } else { theme }
    });
    theme.clone()
}

/// What every form's layout follows. A change to it resizes each window.
fn form_layout(look: &Look) -> (u32, Interface, &FontConfig) {
    (look.text_size, look.cfg.interface, &look.cfg.theme.fonts)
}

/// The host's look, or before it has one the look `run` starts in.
fn look_now() -> Look {
    (TWINS.with_borrow(|(look, ..)| look.as_ref().map(|(look, _)| look.clone())))
        .unwrap_or_else(Look::at_start)
}

/// The host's theme at 100% text, or before `run` the one it starts in: what a window is sized
/// for where there is no [`Ctx`](crate::Ctx), as in [`App::children`].
pub fn start_theme() -> Theme {
    look_now().cfg.theme
}

thread_local! {
    /// The renderer loaded last, with its fonts and the [`reprisekit::text::fonts_landed`] count
    /// it was loaded at.
    pub(crate) static TEXT: RefCell<Option<(FontConfig, u64, Rc<TextRenderer>)>> =
        const { RefCell::new(None) };
}

/// The renderer loaded last while the fonts are the same and none read under home landed since.
pub(crate) fn text_for(fonts: &FontConfig) -> Rc<TextRenderer> {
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

/// Zero rather than the count at `run`: a font read that landed while `main` built the program
/// reaches [`Extended::fonts_landed`](crate::Extended::fonts_landed) on the first turn.
pub(crate) const LANDED_AT_START: u64 = 0;

/// `now` differs from `seen`, which moves to it.
fn take_landing(seen: &mut u64, now: u64) -> bool {
    std::mem::replace(seen, now) != now
}

/// A ping that runs `reload` on `handle`'s loop, for the font landing wake.
pub(crate) fn landing_ping<D: 'static>(
    handle: &LoopHandle<'static, D>,
    reload: fn(&mut D),
) -> Option<Ping> {
    let (ping, source) =
        make_ping().map_err(|e| log::warn!("fonts: no wake for late reads: {e}")).ok()?;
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

/// [`Ctx::base_px`](crate::Ctx::base_px) for [`start_theme`].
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
    look.cfg.theme.with_form_text(look.text_size)
}

impl Host {
    pub(crate) fn set_icon_scale(&mut self, scale: i32) {
        if self.ctx.icons.scale() != scale {
            self.ctx.icons.set_scale(scale);
            publish_icons(&self.ctx.icons);
        }
    }

    /// Warms the icon theme off the loop, then takes it read afresh each time a directory it reads
    /// changes, and once home answers for a theme read without it.
    pub(crate) fn watch_icons(&mut self) {
        self.icons_deferred = false;
        self.icon_watch = None;
        let tx = self.portal_done.clone();
        let changed = move |watched: std::sync::Weak<_>, fresh: Arc<_>| {
            _ = tx.send(Box::new(move |host: &mut Host| host.icons_changed(&watched, fresh)));
        };
        self.icon_watch = reprisefs::dirchange::watch_icons(self.ctx.icons.theme(), changed);
    }

    fn icons_changed(&mut self, watched: &std::sync::Weak<IconTheme>, fresh: Arc<IconTheme>) {
        let current = self.ctx.icons.theme();
        if !watched.upgrade().is_some_and(|t| Arc::ptr_eq(&t, &current)) {
            return;
        }
        self.ctx.icons.set_theme(fresh);
        publish_icons(&self.ctx.icons);
        for s in self.slots.iter_mut() {
            s.dirty = true;
        }
    }

    /// Loads the UI font again, and has the program load its own, once a font read under home
    /// landed past its wait, and redraws every window and open menu.
    pub(crate) fn fonts_landed(&mut self) {
        let landed = reprisekit::text::fonts_landed();
        if !take_landing(&mut self.fonts_landed, landed) {
            return;
        }
        self.ctx.text = text_for(&self.look.cfg.theme.fonts);
        self.app.fonts_landed(&mut self.ctx);
        for s in self.slots.iter_mut() {
            s.relooked();
        }
        self.menu_relooked();
    }

    /// Takes the look that the bus told as `text`.
    pub(crate) fn relook(&mut self, text: &str) {
        let look = match Look::read(text) {
            Ok(look) => look,
            Err(e) => return log::warn!("the look stays as it was: {e}"),
        };
        if look == self.look {
            return;
        }
        let old = std::mem::replace(&mut self.look, look);
        let cfg = &self.look.cfg;
        set_session_dark(cfg.looks_dark());
        reprisekit::text::set_contrast(cfg.text_contrast, cfg.theme.fonts.antialias);
        self.ctx.text = text_for(&cfg.theme.fonts);
        publish_theme(&cfg.theme);
        publish_look(&self.look, self.app.text_sized());
        self.ctx.theme = sized(cfg.theme.clone(), &*self.app, self.look.text_size);
        self.ctx.text_size = self.look.text_size;
        if old.cfg.icons != cfg.icons {
            let scale = self.ctx.icons.scale();
            self.ctx.icons = icons_of(&self.look);
            self.ctx.icons.set_scale(scale);
            publish_icons(&self.ctx.icons);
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
        let forms = theme.paint();
        let ids: Vec<WinId> = self.slots.iter().map(|s| s.id).collect();
        for id in ids {
            let relaid = (self.app.drop_file_dialog(id)).is_some_and(|f| f.dlg.follow_look(&forms));
            if relaid && !self.refit(id) {
                self.send(id, Event::Resized);
            }
        }
        // Forms grow with the text size, are measured in the fonts and change layout with the
        // interface: each window hears it as a resize, then takes the size its program asks now.
        if form_layout(&self.look) != form_layout(&old) {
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

#[cfg(test)]
mod tests;
