//! The interfaces put together: each one's starting theme and its previews, switcher, overview,
//! snap panel and the Glass Start panel. This module picks Blue's or Glass's style by name, so it
//! sits above every interface.

use crate::interface::Interface;
use crate::look::{self, Look};
use crate::overview;
use crate::paint::{Backdrop, Paint};
use crate::projector;
use crate::raster::{Canvas, Rect};
use crate::snaplayouts;
use crate::startpanel::{self, StartPanel};
use crate::style::Style;
use crate::switcher::{self, SwitcherLayout, ThumbCell};
use crate::taskpreview::{Cell, Grid, TaskPreviewLayout};
use crate::text::TextRenderer;
use crate::theme::{Color, FontConfig, Theme};
use crate::trayart::TrayArt;
use crate::wallpapers::{self, Builtin, Design};
use crate::{blue, classic, controls, glass};
use std::sync::Arc;

pub mod logon;
mod powerpanel;
pub mod security;
pub use powerpanel::{draw_power_panel, draw_updates_box, power_panel_variant};

/// Drops the dials the clock faces keep between repaints; a host calls it as its clock popup
/// closes.
pub fn forget_clock_faces() {
    glass::clock::forget();
}

/// Drops the art and fonts this process and thread keep from drawing in `old`; a host calls it once
/// a switch has drawn the new interface. Asked for again, they are made again.
pub fn forget(old: Interface) {
    match old {
        Interface::Classic => classic::trayart::SET.forget(),
        Interface::Blue => blue::forget(),
        Interface::Glass => glass::forget(),
    }
    crate::style::taskbar::forget_backgrounds();
    look::forget_text();
    startpanel::search::forget_text();
}

/// Drops the Glass styles nothing draws with once `glass` is worn; a host calls it once a change
/// of look has drawn and the old theme is gone.
pub fn forget_unused_styles(glass: &glass::Settings) {
    glass::forget_unused(glass);
}

/// `art` as interface `i` draws it in the notification area, `px` square.
pub fn tray_art(i: Interface, art: TrayArt, px: i32) -> Canvas {
    match i {
        Interface::Classic => classic::trayart::draw(art, px),
        Interface::Blue => blue::trayart::draw(art, px),
        Interface::Glass => glass::trayart::draw(art, px),
    }
}

/// The interface `theme` draws in. A program's theme follows a switch made while it runs.
pub fn interface_of(theme: &Theme) -> Interface {
    match theme.look.style() {
        None => Interface::Classic,
        Some(s) if s.glass.is_some() => Interface::Glass,
        Some(_) => Interface::Blue,
    }
}

pub fn default_wallpaper(i: Interface) -> Option<Builtin> {
    match i {
        Interface::Classic => None,
        Interface::Blue => Builtin::named(Design::Tarn, "blue"),
        Interface::Glass => Some(Builtin {
            design: Design::Flow,
            variant: wallpapers::Variant::Glass,
        }),
    }
}

pub fn resolve_wallpaper(b: Builtin, glass: &glass::Settings) -> Builtin {
    let c = glass.color;
    let hue = wallpapers::glass_hue((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32);
    b.resolve(hue, glass.mode == glass::Mode::Dark)
}

pub fn theme_for(i: Interface) -> Theme {
    theme_with(i, blue::Variant::Blue, false, &glass::Settings::default())
}

/// Classic, Blue in each scheme and Glass light and dark, each named ("Blue Olive"), for pins and
/// the gallery to draw a control in every look.
pub fn every_look() -> Vec<(String, Theme)> {
    let mut out = vec![("Classic".to_string(), Theme::default())];
    for v in blue::Variant::ALL {
        out.push((format!("Blue {v:?}"), blue_theme(v)));
    }
    for mode in [glass::Mode::Light, glass::Mode::Dark] {
        let g = glass::Settings {
            mode,
            ..Default::default()
        };
        out.push((
            format!("Glass {mode:?}"),
            theme_with(Interface::Glass, Default::default(), false, &g),
        ));
    }
    out
}

/// The theme an interface starts from, before the config's overrides;
/// Blue paints in `variant`'s colour scheme (its dark twin when `dark`),
/// Glass in `glass`'s colour, dark when `dark` or `glass.mode` is. Each
/// interface ignores the others' arguments.
pub fn theme_with(
    i: Interface,
    variant: blue::Variant,
    dark: bool,
    glass: &glass::Settings,
) -> Theme {
    match i {
        Interface::Classic => Theme::default(),
        Interface::Blue => blue_theme_in(variant, dark),
        Interface::Glass if dark => glass_theme(glass::style(&glass::Settings {
            mode: glass::Mode::Dark,
            ..*glass
        })),
        Interface::Glass => glass_theme(glass::style(glass)),
    }
}

fn glass_theme(s: Arc<Style>) -> Theme {
    Theme {
        fonts: glass::text_font(),
        ..styled(s)
    }
}

pub fn blue_theme(v: blue::Variant) -> Theme {
    blue_theme_in(v, false)
}

/// Blue in `v`'s scheme, or its dark twin when `dark`.
pub fn blue_theme_in(v: blue::Variant, dark: bool) -> Theme {
    styled(blue::style_in(v, dark))
}

/// A sample of interface `i` in `scheme` (a Classic scheme's or a Blue variant's name), dark or
/// light, over `background`.
pub fn sample_theme(
    i: Interface,
    scheme: &str,
    dark: bool,
    glass: &glass::Settings,
    background: Option<Color>,
) -> Theme {
    let variant = blue::Variant::from_name(scheme).unwrap_or_default();
    let mut t = theme_with(i, variant, dark, glass);
    if i == Interface::Classic
        && let Some(colors) = crate::schemes::scheme(scheme)
    {
        t.colors = colors;
    }
    if let Some(c) = background {
        t.colors.background = c;
    }
    t
}

/// What runs over in the forms `build` makes for each interface, its theme at every text size
/// and the text they are measured with, in each installed face of the interface's font
/// ([`faces`]): one line per item ([`controls::form::Form::overflows`]), empty when all the
/// text fits. For a program's audit test.
pub fn form_overflows(
    mut build: impl FnMut(Interface, &Theme, &TextRenderer) -> Vec<(String, controls::form::Form)>,
) -> Vec<String> {
    overflows(|i, theme, text| {
        let mut over = Vec::new();
        for (name, form) in build(i, theme, text) {
            form.drawn_with(&theme.paint());
            for (id, by) in form.overflows(text, theme.fonts.size_px) {
                over.push((name.clone(), id, by));
            }
        }
        over
    })
}

/// The labels in `pairs` (a label's id, the id of the control after it on its row) whose ink,
/// as `build`'s form draws in a `size` client, comes nearer that control than the fit gap: for
/// each interface and installed face of [`faces`] at scale 1 and 2, as
/// `"<face>, <interface>@<scale>: <label>"`.
#[cfg(test)]
pub(crate) fn short_label_gaps(
    build: impl Fn() -> controls::form::Form,
    size: (i32, i32),
    pairs: &[(&str, &str)],
) -> Vec<String> {
    let mut short = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for family in &faces(i) {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.clone()],
                ..theme_for(i).fonts
            });
            if !text.has_face(family) {
                continue;
            }
            for s in [1, 2] {
                let mut theme = theme_for(i);
                theme.look = theme.look.at_scale(s);
                let form = build();
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, s);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                let px = theme.fonts.size_px;
                controls::form::draw(&mut c, &text, &theme.paint(), &form, false, px);
                for &(label, next) in pairs {
                    let rect = |id| form.rect(id).unwrap_or_else(|| panic!("no item {id}"));
                    let (l, n) = (rect(label), rect(next));
                    let dw = c.device_size().0 as i32;
                    let at = |x: i32, y: i32| c.pixels[(y * dw + x) as usize];
                    let strip = (n.x - controls::fit::GAP) * s..n.x * s;
                    let inked = (l.y * s..l.bottom() * s).any(|y| {
                        let back = at(l.x * s - 1, y);
                        strip.clone().any(|x| at(x, y) != back)
                    });
                    if inked {
                        short.push(format!("{family}, {}@{s}: {label}", i.as_str()));
                    }
                }
            }
        }
    }
    short
}

/// What `check` finds running over, by surface name, part and px, for each interface, its
/// theme at every text size and the text it is measured with, in each installed face of the
/// interface's font ([`faces`]): one line per part, empty when all the text fits. For an audit
/// test of a control that lays out its own text.
pub fn overflows(
    mut check: impl FnMut(Interface, &Theme, &TextRenderer) -> Vec<(String, &'static str, i32)>,
) -> Vec<String> {
    let mut over = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let fonts = theme_for(i).fonts;
        for family in &faces(i) {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.clone()],
                ..fonts.clone()
            });
            if !text.has_face(family) {
                continue;
            }
            for pct in [100, 125, 150, 175, 200] {
                let theme = theme_for(i).with_form_text(pct);
                for (name, id, by) in check(i, &theme, &text) {
                    over.push(format!(
                        "{family}, {}, {pct}%, {name}: {id} {by} px over",
                        i.as_str()
                    ));
                }
            }
        }
    }
    over
}

/// The faces interface `i`'s layouts are drawn for, which its audits measure text in: Tahoma and
/// DejaVu Sans, Glass's [`glass::FACES`] (DejaVu Sans, its last resort, cuts some labels).
pub fn faces(i: Interface) -> Vec<String> {
    match i {
        Interface::Glass => glass::FACES.map(String::from).to_vec(),
        _ => FontConfig::default().family,
    }
}

/// Each line of the property sheets `build` makes for each interface that DejaVu Sans cuts or
/// ellipsizes more often than Tahoma ([`crate::pins::unfit_without_tahoma`]), every page drawn as
/// a program draws it at scale 1 and 2, as `"<interface>@<scale> <sheet>, <tab>"`. For a program's text fit test.
pub fn sheets_unfit_without_tahoma(
    build: impl Fn(Interface) -> Vec<(String, controls::propsheet::PropSheet)> + Sync,
) -> Vec<(String, String)> {
    crate::pins::unfit_without_tahoma(|| {
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let mut theme = theme_for(i);
                theme.look = theme.look.at_scale(s);
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                for (name, mut sheet) in build(i) {
                    for k in 0..sheet.pages.len() {
                        sheet.tabs.open = k;
                        let (w, h) = sheet.size;
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        c.fill_rect(c.bounds(), theme.colors.button_face);
                        let p = theme.paint();
                        controls::propsheet::draw(&mut c, &text, &p, &sheet, true, px);
                        let tab = sheet.tabs.labels.get(k).cloned().unwrap_or_default();
                        crate::pins::surface_drawn(&format!("{}@{s} {name}, {tab}", i.as_str()));
                    }
                }
            }
        }
    })
}

pub fn small_bar(theme: &mut Theme, glass: &glass::Settings) {
    theme.metrics.taskbar_height = glass::SMALL_TASKBAR_HEIGHT;
    theme.look = Look::Styled(glass::small_bar_style(glass));
}

/// `theme`, Glass's as [`theme_with`] (and [`small_bar`] when `small`) built it from `glass`,
/// with its taskbar over opaque glass ([`glass::opaque_bar`]).
pub fn opaque_bar(theme: &Theme, glass: &glass::Settings, small: bool) -> Theme {
    let g = glass::opaque_bar(glass);
    let style = match small {
        true => glass::small_bar_style(&g),
        false => glass::style(&g),
    };
    Theme {
        look: Look::Styled(style),
        ..theme.clone()
    }
}

fn styled(s: Arc<Style>) -> Theme {
    Theme {
        colors: s.colors.clone(),
        metrics: s.metrics.clone(),
        fonts: FontConfig::default(),
        scale: 1,
        look: Look::Styled(s),
        active: true,
        access_keys: false,
        maximized: false,
        text: crate::theme::TextUnits::ONE,
    }
}

/// The task preview grid in `theme`'s look; Onyx sizes its cells to a `picture` of that many px
/// (one window's, the panel showing only it).
pub fn task_preview_grid(
    theme: &Theme,
    glass: &glass::Settings,
    picture: Option<(i32, i32)>,
) -> Grid {
    if onyx_previews(theme, glass) {
        glass::preview::onyx_grid(picture)
    } else if theme.glass().is_some() {
        glass::preview::GRID
    } else {
        controls::taskpreview::CLASSIC.grown(theme.line_growth())
    }
}

/// Whether `theme`'s task preview leaves the titles out of the panel: Onyx shows a one-window
/// panel's title in a tip over it once the panel has stayed up a while. Under a High Contrast
/// scheme Onyx draws Glass's panel, whose parts wear the scheme.
pub fn onyx_previews(theme: &Theme, glass: &glass::Settings) -> bool {
    theme.glass().is_some() && glass.style == glass::Style::Onyx && glass.contrast.is_none()
}

/// The task preview panel in `theme`'s look, then `media`'s buttons. `text`
/// is Classic's renderer for `theme.fonts`; Glass sets the titles in its
/// caption face.
#[allow(clippy::too_many_arguments)]
pub fn draw_task_preview(
    canvas: &mut Canvas,
    theme: &Theme,
    glass: &glass::Settings,
    text: &TextRenderer,
    layout: &TaskPreviewLayout,
    cells: &[Cell],
    hot: Option<usize>,
    media: &controls::taskpreview::Media,
) {
    draw_task_preview_frame(canvas, theme, glass, layout);
    draw_task_preview_cells(canvas, theme, glass, text, layout, cells, hot, media);
}

/// The task preview panel's frame alone, sized to `layout.rect`: drawn apart while the panel glides.
pub fn draw_task_preview_frame(
    canvas: &mut Canvas,
    theme: &Theme,
    glass: &glass::Settings,
    layout: &TaskPreviewLayout,
) {
    match theme.look.style() {
        _ if onyx_previews(theme, glass) => glass::preview::draw_onyx_frame(canvas, glass, layout),
        Some(s) if s.glass.is_some() => glass::preview::draw_frame(canvas, s, layout),
        _ => controls::taskpreview::draw_frame(canvas, theme, layout),
    }
}

/// [`draw_task_preview`] without the frame: the cells and media buttons, onto a clear canvas or
/// over a frame drawn apart.
#[allow(clippy::too_many_arguments)]
pub fn draw_task_preview_cells(
    canvas: &mut Canvas,
    theme: &Theme,
    glass: &glass::Settings,
    text: &TextRenderer,
    layout: &TaskPreviewLayout,
    cells: &[Cell],
    hot: Option<usize>,
    media: &controls::taskpreview::Media,
) {
    match theme.look.style() {
        _ if onyx_previews(theme, glass) => {
            glass::preview::draw_onyx_cells(canvas, layout, cells, hot);
        }
        Some(s) if s.glass.is_some() => {
            let size = s.caption_text.size_px * theme.scale.max(1) as u32;
            let face = look::caption_text(s);
            glass::preview::draw_cells(canvas, s, &face, size, layout, cells, hot);
        }
        _ => controls::taskpreview::draw_cells(canvas, theme, text, layout, cells, hot),
    }
    controls::taskpreview::draw_media(canvas, theme, text, layout, media);
}

pub fn switcher_grid(theme: &Theme) -> switcher::Grid {
    if theme.glass().is_some() {
        glass::switcher::GRID.for_text(theme.text)
    } else {
        controls::switcher::CLASSIC
    }
}

pub fn switcher_icon_grid(theme: &Theme) -> Option<switcher::Grid> {
    (theme.glass()).map(|_| glass::switcher::ICON_GRID.for_text(theme.text))
}

#[expect(clippy::too_many_arguments)]
pub fn draw_switcher(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &SwitcherLayout,
    title: &str,
    cells: &[ThumbCell],
    well: Option<&ThumbCell>,
    selected: usize,
    hot: Option<usize>,
) {
    match theme.look.style() {
        Some(s) if s.glass.is_some() => {
            let (face, size) = glass_switcher_title(s, layout);
            let fallback = glass_fallback(theme, layout, cells.iter().chain(well));
            let cells = with_icons(cells, fallback.as_ref());
            let well = well.map(|w| with_icons(std::slice::from_ref(w), fallback.as_ref())[0]);
            glass::switcher::draw(
                canvas,
                s,
                &face,
                size,
                layout,
                title,
                &cells,
                well.as_ref(),
                selected,
                hot,
            );
        }
        _ => controls::switcher::draw_thumbnails(
            canvas, theme, text, layout, title, cells, selected, hot,
        ),
    }
}

/// The title alone, as [`draw_switcher`] draws it, over a panel drawn with an empty title.
pub fn draw_switcher_title(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &SwitcherLayout,
    title: &str,
) {
    match theme.look.style() {
        Some(s) if s.glass.is_some() => {
            let (face, size) = glass_switcher_title(s, layout);
            glass::switcher::draw_panel_title(canvas, s, &face, size, layout, title);
        }
        _ => controls::switcher::draw_title(canvas, theme, text, layout, title),
    }
}

/// Glass's switcher title face and its size in `layout`'s pixels.
fn glass_switcher_title(s: &Style, layout: &SwitcherLayout) -> (std::rc::Rc<TextRenderer>, u32) {
    let px = layout.grid.map_or(0, |g| g.title_px);
    let px = if px == 0 { s.caption_text.size_px } else { px };
    (look::caption_text(s), px * layout.scale.max(1) as u32)
}

pub fn draw_overview(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &overview::OverviewLayout,
    cells: &[overview::Cell],
    selected: usize,
    hot: Option<usize>,
) {
    match theme.look.style() {
        Some(s) if s.glass.is_some() => {
            let size = s.caption_text.size_px * layout.scale.max(1) as u32;
            let face = look::caption_text(s);
            glass::overview::draw(canvas, s, &face, size, layout, cells, selected, hot);
        }
        Some(_) => blue::overview::draw(canvas, theme, text, layout, cells, selected, hot),
        None => controls::overview::draw(canvas, theme, text, layout, cells, selected, hot),
    }
}

/// The titles [`draw_overview`] is to draw for `layout`'s cells, each with whether its cell has an
/// icon: one that would be cut to the same text as another's is cut before what tells them apart
/// ([`TextRenderer::ellipsize_apart`]), any other is whole.
pub fn overview_titles(
    theme: &Theme,
    text: &TextRenderer,
    layout: &overview::OverviewLayout,
    titles: &[(String, bool)],
) -> Vec<String> {
    let s = layout.scale.max(1);
    let rooms: Vec<(&str, i32)> = (titles.iter().zip(&layout.titles))
        .map(|((t, icon), row)| (t.as_str(), row.width - overview::title_lead(*icon, s)))
        .collect();
    let cut = |text: &TextRenderer, bold, size| {
        (text.ellipsize_apart(&rooms, bold, size).iter().zip(&rooms))
            .map(
                |(cut, &(t, w))| match *cut == text.ellipsize(t, w, bold, size) {
                    true => t.to_string(),
                    false => cut.text.to_string(),
                },
            )
            .collect()
    };
    match theme.look.style() {
        Some(st) if st.glass.is_some() => {
            let size = st.caption_text.size_px * s as u32;
            cut(&look::caption_text(st), st.caption_text.bold, size)
        }
        look => cut(text, look.is_some(), theme.text_px_at(s)),
    }
}

/// The dim the overview lays over the screen (premultiplied RGBA); under Glass drawn from `glass`.
pub fn overview_dim(theme: &Theme, glass: &glass::Settings) -> [f32; 4] {
    match theme.look.style() {
        Some(s) if s.glass.is_some() => glass::overview::dim(glass),
        _ => overview::DIM,
    }
}

/// The overview's desktops `row` (device pixels) into a clear `canvas` over its area, each desktop
/// a cell with its [`overview::draw_map`] of `screen`, `current` selected, `hot` lit and `focus`,
/// the one the keys are on, ringed.
#[expect(clippy::too_many_arguments)]
pub fn draw_overview_desktops(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    row: &overview::OverviewLayout,
    desks: &[overview::Desk],
    screen: Rect,
    current: usize,
    hot: Option<usize>,
    focus: Option<usize>,
) {
    let cells: Vec<overview::Cell> = (desks.iter().zip(&row.pictures))
        .map(|(d, &p)| overview::Cell {
            title: d.name,
            icon: None,
            picture: Some(p),
            stand_in: None,
        })
        .collect();
    draw_overview(canvas, theme, text, row, &cells, current, hot);
    let s = row.scale.max(1);
    for (d, &p) in desks.iter().zip(&row.pictures) {
        overview::draw_map(canvas, &theme.colors, p, screen, d, s);
    }
    if let Some(&cell) = focus.and_then(|f| row.cells.get(f)) {
        let ring = cell.inset(overview::DESK_RING * s);
        let cs = &theme.colors;
        // Under High Contrast Glass fills the current and the hot cell's box with the face.
        let on_face = crate::schemes::is_high_contrast(cs)
            && theme.look.style().is_some_and(|s| s.glass.is_some())
            && (focus == Some(current) || focus == hot);
        let ink = match on_face {
            true => cs.button_text,
            false => crate::schemes::on_dim(cs),
        };
        look::widgets::draw_focus_ring(canvas, &theme.paint(), ring, ink);
    }
}

pub fn draw_snap_assist(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &overview::OverviewLayout,
    cells: &[overview::Cell],
    lit: Option<usize>,
    hot: Option<usize>,
) {
    match theme.look.style() {
        Some(s) if s.glass.is_some() => {
            let size = s.caption_text.size_px * layout.scale.max(1) as u32;
            let face = look::caption_text(s);
            glass::snapassist::draw(canvas, s, &face, size, layout, cells, lit, hot);
        }
        _ => controls::snapassist::draw(canvas, theme, text, layout, cells, lit, hot),
    }
}

pub fn draw_snap_picker(
    theme: &Theme,
    layout: &snaplayouts::PickerLayout,
    icons: &[(snaplayouts::Zone, &Canvas)],
    hot: Option<snaplayouts::Zone>,
) -> Canvas {
    if let Some(s) = theme.look.style()
        && let Some(g) = &s.glass
    {
        let mut c = Canvas::new(layout.width.max(1) as u32, layout.height.max(1) as u32);
        glass::snappicker::draw(&mut c, s, g.accent, layout, icons, hot);
        return c;
    }
    controls::snappicker::draw(theme, layout, icons, hot)
}

/// The display switcher, `layout` in device pixels at `theme.scale`, captions in `text`.
pub fn draw_projector(
    theme: &Theme,
    layout: &projector::ProjectorLayout,
    text: &TextRenderer,
    p: &controls::projector::Projector,
) -> Canvas {
    let size = theme.fonts.size_px;
    if let Some(s) = theme.look.style()
        && let Some(g) = &s.glass
    {
        let mut c = Canvas::new(layout.width.max(1) as u32, layout.height.max(1) as u32);
        let (lit, hot, on) = (p.lit, p.hot, p.enabled);
        glass::projector::draw(&mut c, s, text, size, g.accent, layout, lit, hot, on);
        return c;
    }
    controls::projector::draw(theme, text, layout, p)
}

pub fn draw_switcher_badges(
    canvas: &mut Canvas,
    theme: &Theme,
    layout: &SwitcherLayout,
    cells: &[ThumbCell],
) {
    if theme.glass().is_some() {
        let fallback = glass_fallback(theme, layout, cells.iter());
        glass::switcher::draw_badges(canvas, layout, &with_icons(cells, fallback.as_ref()));
    } else {
        controls::switcher::draw_badges(canvas, theme, layout, cells);
    }
}

fn glass_fallback<'a>(
    theme: &Theme,
    layout: &SwitcherLayout,
    mut cells: impl Iterator<Item = &'a ThumbCell<'a>>,
) -> Option<Canvas> {
    cells
        .any(|c| c.icon.is_none())
        .then(|| crate::icon::chrome_fallback(theme, switcher::ICON_PX * layout.scale.max(1)))
}

fn with_icons<'a>(cells: &[ThumbCell<'a>], fallback: Option<&'a Canvas>) -> Vec<ThumbCell<'a>> {
    cells
        .iter()
        .map(|c| ThumbCell {
            icon: c.icon.or(fallback),
            ..*c
        })
        .collect()
}

/// Draws the Blue Start menu `p` laid out as `l` onto a clear `canvas`, in `variant`'s colours.
pub fn draw_blue_start_panel(
    canvas: &mut Canvas,
    variant: blue::Tone,
    text: &TextRenderer,
    p: &StartPanel,
    l: &startpanel::layout::Layout,
    pressed: Option<startpanel::Spot>,
) {
    blue::startpanel::draw(canvas, variant.scheme(), text, p, l, pressed);
}

/// `theme` for the menus the Blue Start menu opens, in `variant`'s colours: Blue's style at
/// `theme`'s scale with [`blue::menus::look`] as its menu look. Fonts and metrics stay `theme`'s.
pub fn blue_start_menus(theme: &Theme, variant: blue::Tone) -> Theme {
    let st = blue::style_for(variant).at_scale(theme.scale);
    let look = blue::menus::look(variant.scheme());
    Theme {
        colors: st.colors.clone(),
        look: Look::Styled(Arc::new((*st).clone().with_menu(look))),
        ..theme.clone()
    }
}

pub fn start_panel_text(_theme: &Theme) -> TextRenderer {
    TextRenderer::load(&glass::startpanel::font())
}

#[expect(clippy::too_many_arguments)]
pub fn draw_start_panel(
    canvas: &mut Canvas,
    theme: &Theme,
    glass: &glass::Settings,
    text: &TextRenderer,
    p: &StartPanel,
    l: &startpanel::layout::Layout,
    pressed: Option<startpanel::Spot>,
    caret: bool,
) {
    let mut back = glass::startpanel::Backing::default();
    draw_start_panel_backed(&mut back, canvas, theme, glass, text, p, l, pressed, caret);
}

/// [`draw_start_panel`] onto a clear `canvas`, reusing the frame `back` kept from an earlier
/// draw of the same size and look ([`glass::startpanel::draw_backed`]).
#[expect(clippy::too_many_arguments)]
pub fn draw_start_panel_backed(
    back: &mut glass::startpanel::Backing,
    canvas: &mut Canvas,
    theme: &Theme,
    glass: &glass::Settings,
    text: &TextRenderer,
    p: &StartPanel,
    l: &startpanel::layout::Layout,
    pressed: Option<startpanel::Spot>,
    caret: bool,
) {
    // The Onyx menu draws Onyx's parts, the Glass one Glass's, whatever `glass` names.
    let wanted = match p.shape {
        startpanel::Shape::Onyx => glass::Style::Onyx,
        _ => glass::Style::Glass,
    };
    let menu = glass::start_menu(glass, wanted);
    let glassy = theme.glass().is_some() && glass.see_through() && glass.style == wanted;
    let style = match &theme.look {
        Look::Styled(s) if glassy && menu.mode == glass.mode => s.clone(),
        _ => glass::style(&glass::Settings {
            transparency: glassy,
            ..menu
        })
        .at_scale(l.scale.max(1)),
    };
    glass::startpanel::draw_backed(back, canvas, &style, text, p, l, pressed, caret);
    if let Some(bar) = l.tree_bar {
        let look = Look::Styled(style.clone());
        let paint = Paint {
            cs: &style.colors,
            look: &look,
            s: l.scale.max(1),
            back: Backdrop::Face,
            active: true,
            text: p.text,
            access_keys: true,
            maximized: false,
        };
        let o = l.canvas;
        let sb = Rect::new(bar.x - o.x, bar.y - o.y, bar.width, bar.height);
        let rows = p.tree_rows().len();
        let shown = startpanel::layout::tree_capacity(p);
        look::widgets::draw_scrollbar(canvas, &paint, sb, p.tree_top, shown, rows, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Insets;

    #[test]
    fn leaving_a_look_drops_its_pictures_and_this_threads_fonts() {
        let theme = theme_for(Interface::Glass);
        let style = theme.look.style().unwrap();
        let caption = std::rc::Rc::downgrade(&look::caption_text(style));
        let italic = std::rc::Rc::downgrade(&startpanel::search::italic(&theme.fonts));
        let bell = TrayArt::Bell {
            unseen: 0,
            dnd: false,
        };
        tray_art(Interface::Classic, bell, 16);
        // Another test may decode the shared picture again between the two.
        let dropped = (0..100).any(|_| {
            forget(Interface::Classic);
            classic::trayart::SET.bell.decoded_sizes().is_empty()
        });
        assert!(dropped, "the notification area's pictures");
        assert!(caption.upgrade().is_none(), "the caption renderer");
        assert!(italic.upgrade().is_none(), "the search field's italic");
    }

    #[test]
    fn an_onyx_task_preview_in_high_contrast_is_opaque_in_the_scheme() {
        use crate::glass::contrast::Contrast;
        let glass = glass::Settings {
            style: glass::Style::Onyx,
            contrast: Some(Contrast::Black),
            ..Default::default()
        };
        let theme = theme_with(Interface::Glass, crate::blue::Variant::Blue, false, &glass);
        let grid = task_preview_grid(&theme, &glass, Some((400, 300)));
        let button = Rect::new(300, 1040, 60, 40);
        let screen = Rect::new(0, 0, 1920, 1080);
        let l = TaskPreviewLayout::compute(grid, 1, button, screen, crate::taskbar::Edge::Bottom);
        let a = l.canvas();
        let mut c = Canvas::new(a.width as u32, a.height as u32);
        draw_task_preview_frame(&mut c, &theme, &glass, &l);
        let centre = c.get(a.width / 2, a.height / 2);
        let cs = Contrast::Black.colors();
        let opaque = |k: crate::theme::Color| u32::from_be_bytes([0xFF, k.r, k.g, k.b]);
        assert!(
            [opaque(cs.button_face), opaque(cs.window)].contains(&centre),
            "the panel is the scheme's face, not see-through glass: {centre:08X}"
        );
    }

    #[test]
    fn the_overview_desktops_row_marks_the_current_desktop_and_draws_each_ones_windows() {
        use crate::overview::{Desk, desktops_row};
        let area = Rect::new(0, 0, 640, 360);
        let maps = [
            vec![Rect::new(20, 20, 300, 200)],
            vec![Rect::new(40, 30, 280, 200), Rect::new(260, 120, 340, 220)],
            vec![],
        ];
        let desks: Vec<Desk> = (["Desktop 1", "Mail", "Desktop 3"].iter().zip(&maps))
            .map(|(name, windows)| Desk {
                name,
                windows,
                live: &[],
                icons: &[],
                wallpaper: None,
            })
            .collect();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let row = desktops_row(3, area, theme_for(i).line_growth()).scaled(s);
                let mut c = Canvas::new((area.width * s) as u32, (area.height * s) as u32);
                draw_overview_desktops(&mut c, &theme, &text, &row, &desks, area, 1, Some(2), None);
                let edge =
                    |k: usize| c.get(row.cells[k].x, row.cells[k].y + row.cells[k].height / 2);
                assert_ne!(edge(1), edge(0), "{i:?}@{s}: the current desktop is marked");
                assert_ne!(edge(2), edge(0), "{i:?}@{s}: the hot one is lit");
                let p = row.pictures[2];
                let back = theme.colors.background.argb();
                assert_eq!(c.get(p.x + p.width / 2, p.y + p.height / 2), back);
                let q = row.pictures[1];
                assert_ne!(
                    c.get(q.x + q.width / 2, q.y + q.height / 2),
                    back,
                    "{i:?}@{s}: a window in the picture"
                );
                got.push((format!("{i:?}@{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("interfaces/overview_desktops", &got);
    }

    #[test]
    fn the_overview_desktops_row_rings_the_desktop_the_keys_are_on() {
        use crate::glass::contrast::Contrast;
        use crate::overview::{DESK_RING, Desk, desktops_row};
        use crate::theme::Color;
        let area = Rect::new(0, 0, 640, 360);
        let desks: Vec<Desk> = ["Desktop 1", "Mail", "Desktop 3"]
            .iter()
            .map(|name| Desk {
                name,
                windows: &[],
                live: &[],
                icons: &[],
                wallpaper: None,
            })
            .collect();
        let contrasted = |style, c: Contrast| {
            let settings = glass::Settings {
                style,
                contrast: Some(c),
                ..Default::default()
            };
            theme_with(Interface::Glass, Default::default(), false, &settings)
        };
        // Each look with the ring's colour on a desktop beside the current one and on that one.
        let mut looks: Vec<(String, Theme, [Color; 2])> =
            [Interface::Classic, Interface::Blue, Interface::Glass]
                .map(|i| {
                    let theme = theme_for(i);
                    let ink = theme.colors.hilight_text;
                    (format!("{i:?}"), theme, [ink; 2])
                })
                .into();
        let two = Theme {
            colors: Contrast::Two.colors(),
            ..Theme::default()
        };
        let green = two.colors.button_text;
        looks.push(("Classic Two".into(), two, [green; 2]));
        for style in [glass::Style::Glass, glass::Style::Onyx] {
            let theme = contrasted(style, Contrast::White);
            let (white, black) = (theme.colors.hilight_text, theme.colors.button_text);
            looks.push((format!("{style:?} White"), theme, [white, black]));
        }
        let mut got = Vec::new();
        for (name, base, inks) in &looks {
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let row = desktops_row(3, area, base.line_growth()).scaled(s);
                let draw = |focus| {
                    let mut c = Canvas::new((area.width * s) as u32, (area.height * s) as u32);
                    draw_overview_desktops(
                        &mut c, &theme, &text, &row, &desks, area, 1, None, focus,
                    );
                    c
                };
                let plain = draw(None);
                for f in [0, 1] {
                    let ringed = draw(Some(f));
                    let ring = row.cells[f].inset(DESK_RING * s);
                    let band = ring.inset(s);
                    let mut changed = 0;
                    for y in 0..plain.height as i32 {
                        for x in 0..plain.width as i32 {
                            if plain.get(x, y) == ringed.get(x, y) {
                                continue;
                            }
                            assert!(
                                ring.contains(x, y) && !band.contains(x, y),
                                "{name}@{s}: desktop {f}'s ring alone changes, not ({x}, {y})"
                            );
                            assert_eq!(ringed.get(x, y), inks[f].argb());
                            changed += 1;
                        }
                    }
                    assert!(changed > ring.width, "{name}@{s}: desktop {f} is ringed");
                    if f == 0 {
                        got.push((format!("{name}@{s}"), crate::pins::fnv(&ringed)));
                    } else if inks[0] != inks[1] {
                        got.push((format!("{name}@{s} current"), crate::pins::fnv(&ringed)));
                    }
                }
            }
        }
        crate::pins::check("interfaces/overview_desktops_ring", &got);
    }

    #[test]
    fn the_overview_desktops_row_leaves_a_live_window_to_its_picture() {
        use crate::overview::{Desk, desktops_row, map_box};
        let area = Rect::new(0, 0, 640, 360);
        let mail = [Rect::new(40, 30, 280, 200), Rect::new(260, 120, 340, 220)];
        let desks = [
            Desk {
                name: "Desktop 1",
                windows: &[],
                live: &[],
                icons: &[],
                wallpaper: None,
            },
            Desk {
                name: "Mail",
                windows: &mail,
                live: &[false, true],
                icons: &[],
                wallpaper: None,
            },
        ];
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let row = desktops_row(2, area, theme_for(i).line_growth()).scaled(s);
                let mut c = Canvas::new((area.width * s) as u32, (area.height * s) as u32);
                draw_overview_desktops(&mut c, &theme, &text, &row, &desks, area, 1, None, None);
                let q = row.pictures[1];
                let back = theme.colors.background.argb();
                let top = map_box(q, area, mail[1], s);
                let (x, y) = (top.x + top.width / 2, top.y + top.height / 2);
                assert_eq!(c.get(x, y), back, "{i:?}@{s}: the live window is left out");
                let low = map_box(q, area, mail[0], s);
                assert_eq!(
                    c.get(low.x, low.y + low.height / 2),
                    theme.colors.window_frame.argb(),
                    "{i:?}@{s}: the window under it is outlined"
                );
                got.push((format!("{i:?}@{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("interfaces/overview_desktops_live", &got);
    }

    #[test]
    fn the_overview_desktops_row_draws_a_desktops_wallpaper_inside_its_frame_under_its_windows() {
        use crate::overview::{Desk, desktops_row, map_box, wallpaper_box};
        let area = Rect::new(0, 0, 640, 360);
        let mail = [Rect::new(40, 30, 280, 200)];
        let (green, amber) = (Color::rgb(0x20, 0x60, 0x30), Color::rgb(0xC0, 0x90, 0x40));
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let row = desktops_row(2, area, theme_for(i).line_growth()).scaled(s);
                let q = wallpaper_box(row.pictures[1], s);
                let mut still = Canvas::new(q.width as u32, q.height as u32);
                still.fill_rect(still.bounds(), green);
                let half = q.width / 2;
                still.fill_rect(Rect::new(half, 0, q.width - half, q.height), amber);
                let desks = [
                    Desk {
                        name: "Desktop 1",
                        windows: &[],
                        live: &[],
                        icons: &[],
                        wallpaper: None,
                    },
                    Desk {
                        name: "Mail",
                        windows: &mail,
                        live: &[],
                        icons: &[],
                        wallpaper: Some(&still),
                    },
                ];
                let mut c = Canvas::new((area.width * s) as u32, (area.height * s) as u32);
                draw_overview_desktops(&mut c, &theme, &text, &row, &desks, area, 1, None, None);
                let low = q.bottom() - 1;
                assert_eq!(
                    c.get(q.x, low),
                    green.argb(),
                    "{i:?}@{s}: the wallpaper's left"
                );
                assert_eq!(
                    c.get(q.right() - 1, low),
                    amber.argb(),
                    "{i:?}@{s}: its right"
                );
                let p = row.pictures[1];
                let frame = theme.colors.window_frame.argb();
                assert_eq!(c.get(p.x, low), frame, "{i:?}@{s}: the frame round it");
                let w = map_box(p, area, mail[0], s);
                assert_eq!(
                    c.get(w.x, w.y + w.height / 2),
                    frame,
                    "{i:?}@{s}: the window over it"
                );
                let first = wallpaper_box(row.pictures[0], s);
                assert_eq!(
                    c.get(first.x, first.y),
                    theme.colors.background.argb(),
                    "{i:?}@{s}: no wallpaper, the desktop colour"
                );
                got.push((format!("{i:?}@{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("interfaces/overview_desktops_wallpaper", &got);
    }

    #[test]
    fn the_overview_desktops_row_centres_an_icon_in_an_outline_past_its_floor() {
        use crate::overview::{Desk, ICON_PX, MAP_ICON_LEAST, desktops_row, map_box};
        let area = Rect::new(0, 0, 640, 360);
        let mail = [Rect::new(40, 30, 400, 280), Rect::new(520, 20, 60, 60)];
        let red = Color::rgb(0xD0, 0x20, 0x20);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let theme = theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let row = desktops_row(2, area, theme_for(i).line_growth()).scaled(s);
                let mut icon = Canvas::new((ICON_PX * s) as u32, (ICON_PX * s) as u32);
                icon.fill_rect(icon.bounds(), red);
                let icons = [Some(&icon), Some(&icon)];
                let desks = [
                    Desk {
                        name: "Desktop 1",
                        windows: &[],
                        live: &[],
                        icons: &[],
                        wallpaper: None,
                    },
                    Desk {
                        name: "Mail",
                        windows: &mail,
                        live: &[],
                        icons: &icons,
                        wallpaper: None,
                    },
                ];
                let mut c = Canvas::new((area.width * s) as u32, (area.height * s) as u32);
                draw_overview_desktops(&mut c, &theme, &text, &row, &desks, area, 1, None, None);
                let q = row.pictures[1];
                let big = map_box(q, area, mail[0], s);
                let least = MAP_ICON_LEAST * s;
                assert!(
                    big.width >= least && big.height >= least,
                    "{i:?}@{s}: {big:?}"
                );
                let (x, y) = (big.x + big.width / 2, big.y + big.height / 2);
                assert_eq!(c.get(x, y), red.argb(), "{i:?}@{s}: the icon in the middle");
                let small = map_box(q, area, mail[1], s).intersect(&q);
                assert!(small.width < least, "{i:?}@{s}: {small:?}");
                let face = theme.colors.button_face.argb();
                let (x, y) = (small.x + small.width / 2, small.bottom() - 2 * s);
                assert_eq!(c.get(x, y), face, "{i:?}@{s}: too small for its icon");
                got.push((format!("{i:?}@{s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("interfaces/overview_desktops_icons", &got);
    }

    #[test]
    fn an_opaque_bar_draws_its_taskbar_opaque_and_keeps_its_pixels() {
        use crate::raster::{Canvas, Rect};
        use crate::style::{Part, State};
        let mut got = Vec::new();
        for style in glass::Style::ALL {
            for small in [false, true] {
                let g = glass::Settings {
                    style,
                    opaque_when_maximized: true,
                    ..glass::Settings::default()
                };
                let mut base = theme_with(Interface::Glass, blue::Variant::default(), false, &g);
                if small {
                    small_bar(&mut base, &g);
                }
                let opaque = opaque_bar(&base, &g, small);
                assert_eq!(opaque.metrics, base.metrics, "{style:?} small={small}");
                for n in [1, 2] {
                    let t = opaque.scaled(n);
                    let (w, h) = (300 * n, base.metrics.taskbar_height * n);
                    let mut c = Canvas::new(w as u32, h as u32);
                    let st = t.look.style().unwrap();
                    st.draw(
                        &mut c,
                        Rect::new(0, 0, w, h),
                        Part::Taskbar,
                        State::Normal,
                        n,
                    );
                    assert!(
                        c.pixels.iter().all(|p| p >> 24 == 0xFF),
                        "{style:?} small={small} at {n}: opaque"
                    );
                    got.push((
                        format!("{style:?} small={small} at {n}"),
                        crate::pins::fnv(&c),
                    ));
                }
            }
        }
        crate::pins::check("glass/bar_opaque_max", &got);
    }

    #[test]
    fn each_interface_has_its_own_default_wallpaper() {
        assert_eq!(default_wallpaper(Interface::Classic), None);
        let uri = |i| default_wallpaper(i).map(|b| b.uri());
        assert_eq!(uri(Interface::Blue).as_deref(), Some("reprise:tarn/blue"));
        assert_eq!(uri(Interface::Glass).as_deref(), Some("reprise:flow/glass"));
    }

    #[test]
    fn the_glass_default_follows_the_glass_colour_and_mode() {
        let flow = default_wallpaper(Interface::Glass).unwrap();
        let mut g = glass::Settings::default();
        let light = resolve_wallpaper(flow, &g);
        assert!(
            matches!(light.variant, wallpapers::Variant::Hue { dark: false, .. }),
            "light mode tints flow: {light}"
        );
        g.color = glass::swatch("ruby").expect("ruby is a swatch");
        assert_ne!(
            resolve_wallpaper(flow, &g),
            light,
            "a new colour, a new tint"
        );
        g.mode = glass::Mode::Dark;
        assert_eq!(resolve_wallpaper(flow, &g).to_string(), "flow/night");
    }

    #[test]
    fn a_coloured_swatch_keeps_its_hue_wallpaper_and_slate_and_frost_turn_grey() {
        let flow = default_wallpaper(Interface::Glass).unwrap();
        for w in glass::SWATCHES {
            let g = glass::Settings {
                color: w.color,
                ..glass::Settings::default()
            };
            let rgb = w.color.argb() & 0xFF_FFFF;
            let want = match w.name {
                "slate" | "frost" => wallpapers::Variant::Grey { dark: false },
                _ => wallpapers::Variant::Hue {
                    hue: wallpapers::tone::hue_of(wallpapers::tone::hex(rgb)),
                    dark: false,
                },
            };
            assert_eq!(resolve_wallpaper(flow, &g).variant, want, "{}", w.name);
        }
    }

    #[test]
    fn a_sample_takes_the_scheme_of_its_own_interface() {
        let g = glass::Settings::default();
        let brick = crate::schemes::scheme("Brick").expect("Brick is a Classic scheme");
        assert_eq!(
            sample_theme(Interface::Classic, "Brick", false, &g, None).colors,
            brick
        );
        assert_eq!(
            sample_theme(Interface::Blue, "Olive Green", false, &g, None),
            blue_theme(blue::Variant::Olive)
        );
        // A name of another interface's, or none, is the interface's own.
        assert_eq!(
            sample_theme(Interface::Blue, "Brick", false, &g, None),
            blue_theme(blue::Variant::Blue)
        );
        assert_eq!(
            sample_theme(Interface::Classic, "Olive Green", false, &g, None),
            Theme::default()
        );
        assert_eq!(
            sample_theme(Interface::Classic, "", false, &g, None),
            Theme::default()
        );
        let ruby = glass::Settings {
            color: glass::swatch("ruby").expect("ruby is a swatch"),
            ..g
        };
        assert_eq!(
            sample_theme(Interface::Glass, "Brick", false, &ruby, None),
            theme_with(Interface::Glass, blue::Variant::Blue, false, &ruby),
            "Glass has no scheme; its colour is the glass's"
        );
    }

    #[test]
    fn a_sample_draws_its_desktop_in_the_colour_given() {
        let text = crate::text::TextRenderer::load(&FontConfig::default());
        let teal = Color::rgb(0, 128, 128);
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let t = sample_theme(i, "", false, &glass::Settings::default(), Some(teal));
            let c = look::draw_sample(false, &t, 1, &text, None);
            assert_eq!(c.get(1, 1), teal.argb(), "{i:?}");
        }
        let brick = crate::schemes::scheme("Brick").expect("Brick is a Classic scheme");
        let t = sample_theme(
            Interface::Classic,
            "Brick",
            false,
            &glass::Settings::default(),
            None,
        );
        let c = look::draw_sample(false, &t, 1, &text, None);
        assert_eq!(c.get(1, 1), brick.background.argb());
    }

    #[test]
    fn a_glass_sample_lies_on_its_wallpaper_in_the_glass_colour_and_mode() {
        let flow = default_wallpaper(Interface::Glass).unwrap();
        let mut got = Vec::new();
        let mut corners = Vec::new();
        for mode in [glass::Mode::Light, glass::Mode::Dark] {
            for frame in glass::Frame::ALL {
                let g = glass::Settings {
                    color: glass::swatch("ruby").unwrap(),
                    mode,
                    frame,
                    ..glass::Settings::default()
                };
                let desktop = resolve_wallpaper(flow, &g);
                let t = sample_theme(Interface::Glass, "", false, &g, None);
                for s in [1, 2] {
                    let text = crate::text::TextRenderer::load(&t.scaled(s).fonts);
                    let size = look::sample::APPEARANCE_SIZE;
                    let c = look::draw_sample_at(false, &t, s, &text, None, size, Some(desktop));
                    let wall = crate::wallpapers::render(
                        desktop,
                        c.width,
                        c.height,
                        crate::wallpapers::SEED,
                    );
                    let name = format!("{mode:?} {} @{s}", frame.as_str());
                    assert_eq!(c.get(1, 1), wall.get(1, 1), "{name}: the desktop");
                    got.push((name, crate::pins::fnv(&c)));
                    corners.push(c.get(1, 1));
                }
            }
        }
        assert_ne!(corners[0], corners[4], "dark lies on another picture");
        crate::pins::check("interfaces/glass_sample_desktop", &got);
    }

    #[test]
    fn a_blue_sample_lies_on_its_wallpaper_in_each_face() {
        let tarn = default_wallpaper(Interface::Blue).unwrap();
        let mut got = Vec::new();
        let mut corners = Vec::new();
        for mode in [glass::Mode::Light, glass::Mode::Dark] {
            let g = glass::Settings {
                mode,
                ..glass::Settings::default()
            };
            let dark = mode == glass::Mode::Dark;
            let desktop = resolve_wallpaper(tarn, &g);
            let t = sample_theme(Interface::Blue, "", dark, &g, None);
            for s in [1, 2] {
                let text = crate::text::TextRenderer::load(&t.scaled(s).fonts);
                let size = look::sample::APPEARANCE_SIZE;
                let c = look::draw_sample_at(false, &t, s, &text, None, size, Some(desktop));
                let wall =
                    crate::wallpapers::render(desktop, c.width, c.height, crate::wallpapers::SEED);
                let name = format!("{mode:?} @{s}");
                assert_eq!(c.get(1, 1), wall.get(1, 1), "{name}: the desktop");
                got.push((name, crate::pins::fnv(&c)));
                corners.push(c.get(1, 1));
            }
        }
        assert_ne!(corners[0], corners[2], "dark lies on another picture");
        crate::pins::check("interfaces/blue_sample_desktop", &got);
    }

    #[test]
    fn the_small_bar_shrinks_a_glass_sample() {
        let g = glass::Settings::default();
        let mut t = sample_theme(Interface::Glass, "", false, &g, None);
        assert_ne!(t.metrics.taskbar_height, glass::SMALL_TASKBAR_HEIGHT);
        small_bar(&mut t, &g);
        assert_eq!(t.metrics.taskbar_height, 30);
    }

    /// A 1280x720 overview of windows titled `titles`, its cells' titles as `theme` draws them.
    fn overview_of(
        theme: &Theme,
        titles: &[&str],
        scale: i32,
    ) -> (overview::OverviewLayout, Vec<String>) {
        let text = TextRenderer::load(&theme.fonts);
        let area = Rect::new(0, 0, 1280, 720);
        let l = overview::OverviewLayout::compute(titles.len(), area, 0).scaled(scale);
        let titles: Vec<_> = titles.iter().map(|t| (t.to_string(), true)).collect();
        let shown = overview_titles(theme, &text, &l, &titles);
        (l, shown)
    }

    #[test]
    fn overview_titles_are_drawn_twice_as_wide_at_scale_2_and_no_wider() {
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let ink = |scale: i32| {
                let theme = theme_for(i).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let (l, _) = overview_of(&theme, &["Task Manager", "Calculator"], scale);
                let cells = ["Task Manager", "Calculator"].map(|title| overview::Cell {
                    title,
                    icon: None,
                    picture: Some(l.pictures[0]),
                    stand_in: None,
                });
                let mut c = Canvas::new(l.area.width as u32, l.area.height as u32);
                draw_overview(&mut c, &theme, &text, &l, &cells, 9, None);
                let row = l.titles[1];
                let inked = |x: &i32| (row.y..row.bottom()).any(|y| c.get(*x, y) != 0);
                let xs: Vec<i32> = (row.x..row.right()).filter(inked).collect();
                xs.last().expect("a title") - xs[0]
            };
            let (one, two) = (ink(1), ink(2));
            assert!((two - 2 * one).abs() <= one / 4, "{i:?}: {one} then {two}");
        }
    }

    #[test]
    fn overview_titles_that_would_be_cut_alike_keep_what_tells_them_apart() {
        let bill =
            |n: u32| format!("Yearly invoice of the workshop 2026-12 ({n}).pdf - Document Viewer");
        let (a, b) = (bill(32), bill(33));
        let long = "A long title that nothing else on the screen starts with, so it stays whole";
        let mut titles = vec![a.as_str(), b.as_str(), long, "Notes"];
        titles.extend(["Calculator"; 16]);
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for scale in [1, 2] {
                let (_, shown) = overview_of(&theme_for(i).scaled(scale), &titles, scale);
                assert!(shown[0].contains("2)"), "{i:?} {scale}: {:?}", shown[0]);
                assert!(shown[1].contains("3)"), "{i:?} {scale}: {:?}", shown[1]);
                assert_eq!(shown[2..4], [long, "Notes"], "the painter cuts it");
            }
        }
    }

    #[test]
    fn the_switcher_grid_follows_the_look() {
        assert_eq!(
            switcher_grid(&theme_for(Interface::Glass)).shadow,
            glass::switcher::GRID.shadow
        );
        assert_eq!(
            switcher_grid(&theme_for(Interface::Classic)).shadow,
            Insets::ZERO
        );
        assert_eq!(
            switcher_grid(&theme_for(Interface::Blue)).shadow,
            Insets::ZERO
        );
    }

    #[test]
    fn theme_for_blue_takes_the_style_metrics_and_look() {
        let t = theme_for(Interface::Blue);
        assert_eq!(t.metrics.caption_height, 26);
        assert!(matches!(t.look, Look::Styled(_)));
        assert_eq!(theme_for(Interface::Classic), Theme::default());
    }

    #[test]
    fn the_dark_flag_darkens_glass_as_its_own_mode_does() {
        let light = glass::Settings::default();
        let dark = glass::Settings {
            mode: glass::Mode::Dark,
            ..light
        };
        let theme = |flag, g: &glass::Settings| {
            theme_with(Interface::Glass, blue::Variant::Blue, flag, g).colors
        };
        assert_eq!(theme(true, &light), theme(false, &dark));
        assert_ne!(theme(true, &light), theme(false, &light));
    }

    #[test]
    fn theme_with_blue_takes_the_variants_look() {
        let d = glass::Settings::default();
        for v in blue::Variant::ALL {
            let t = theme_with(Interface::Blue, v, false, &d);
            assert_eq!(t.look, blue_theme(v).look, "{v:?}");
        }
        assert_eq!(
            theme_with(Interface::Blue, blue::Variant::Blue, false, &d).look,
            theme_for(Interface::Blue).look
        );
        assert_ne!(
            theme_with(Interface::Blue, blue::Variant::Silver, false, &d).look,
            theme_for(Interface::Blue).look
        );
        assert_eq!(
            theme_with(Interface::Classic, blue::Variant::Olive, false, &d),
            Theme::default()
        );
    }

    #[test]
    fn theme_for_glass_is_translucent_and_rounded() {
        let t = theme_for(Interface::Glass);
        assert_eq!(t.metrics.frame_width, 8, "glass borders are 8 px");
        assert_eq!(
            t.metrics.caption_height, 22,
            "the top band is 8 + 22 = 30 px"
        );
        assert_eq!(t.glass().map(|g| g.corner), Some(&[5, 3, 2, 1, 1, 1][..]));
        assert_eq!(
            theme_for(Interface::Blue).glass(),
            None,
            "Blue has no backdrop"
        );
        assert_eq!(Theme::default().glass(), None, "Classic has no backdrop");
    }

    #[test]
    fn glass_settings_change_the_style() {
        let a = theme_with(
            Interface::Glass,
            blue::Variant::Blue,
            false,
            &glass::Settings::default(),
        );
        let opaque = glass::Settings {
            transparency: false,
            ..Default::default()
        };
        let b = theme_with(Interface::Glass, blue::Variant::Blue, false, &opaque);
        // Row 10 of the caption atlas's stretched middle: plain glass,
        // clear of the outline and the light line.
        let fa = a
            .look
            .style()
            .unwrap()
            .part(crate::style::Part::Caption)
            .unwrap()
            .atlas
            .get(221, 10);
        let fb = b
            .look
            .style()
            .unwrap()
            .part(crate::style::Part::Caption)
            .unwrap()
            .atlas
            .get(221, 10);
        assert!(
            fa >> 24 < 0xff,
            "translucent glass has alpha below 255: {fa:08x}"
        );
        assert_eq!(fb >> 24, 0xff, "opaque glass is opaque: {fb:08x}");
    }

    #[test]
    fn glass_themes_built_from_different_art_settings_differ() {
        let theme =
            |g: &glass::Settings| theme_with(Interface::Glass, blue::Variant::Blue, false, g);
        let sky = glass::Settings {
            color: glass::swatch("sky").unwrap(),
            ..glass::Settings::default()
        };
        let ruby = glass::Settings {
            color: glass::swatch("ruby").unwrap(),
            ..sky
        };
        let smoked = glass::Settings {
            material: glass::Material::Smoked,
            ..sky
        };
        assert_ne!(theme(&sky), theme(&ruby), "the colour tells them apart");
        assert_ne!(theme(&sky), theme(&smoked), "the material tells them apart");
        assert_eq!(
            theme(&sky),
            theme(&glass::Settings { blur: 1, ..sky }),
            "the blur draws no art of the style's"
        );
        assert_eq!(theme(&sky).scaled(2), theme(&sky).scaled(2));
        assert_eq!(
            theme(&sky).with_text_size(150),
            theme(&sky).with_text_size(150)
        );
    }
}
