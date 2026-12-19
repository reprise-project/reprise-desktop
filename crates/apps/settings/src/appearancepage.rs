use reprisekit::blue;
use reprisekit::controls::combo::{COMBO_H, Combo, ListItem};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::glass;
use reprisekit::interface::Interface;
use reprisekit::raster::Rect;
use reprisekit::schemes;
use reprisekit::theme::{Color, ColorScheme, FontConfig, Theme};
use reprisekit::trackbar::{self, TrackBar};
use reprisekit::wallpapers::Builtin;

use crate::model::{
    GLASS_FRAMES, GLASS_MATERIALS, GLASS_STYLES, INTERFACES, MODES, Settings, text_to_list,
};
use crate::pages::{Area, COMBO_MAX, TRACK_MAX, X, choice, time_edit};
use crate::registry::Page;
use repriseconf::config::{AppearanceMode, CLASSIC_DARK_SCHEME};
use reprisekit::tr;

pub const SAMPLE: &str = "sample";
/// The sample's rect at every window size; the rows under it stay put.
pub const SAMPLE_RECT: Rect = Rect::new(X + 4, 44, Area::MIN.w - 8, 188);
/// The scheme combo's id under each interface: each lists its own names, and the id says whose.
pub const CLASSIC_SCHEME: &str = "classic_scheme";
pub const BLUE_SCHEME: &str = "blue_scheme";
pub const GLASS_COLOR: &str = "glass_color";
/// The glass colour list's last row: it stands for `Settings::glass_custom`, and choosing it opens
/// the Color dialog.
pub fn custom_row() -> String {
    tr!("appearancepage-custom")
}

/// The colour list's name for Glass swatch `name`; the config keeps `name`.
fn glass_color(name: &str) -> String {
    tr!("appearancepage-glass-color", name = name)
}

/// The colour list's name for Blue variant `v`; the config keeps `v.name()`.
pub(crate) fn blue_scheme(v: blue::Variant) -> String {
    tr!("appearancepage-blue-scheme", variant = v.as_str())
}

const COMBO_W: i32 = 196;
const RIGHT_X: i32 = 232;
const RIGHT_W: i32 = 146;

fn columns(a: Area) -> (i32, i32, i32) {
    let dw = a.dw().min(2 * (COMBO_MAX - COMBO_W));
    let half = dw / 2;
    (COMBO_W + half, RIGHT_X + half, RIGHT_W + dw - half)
}
const INTENSITY_POSITIONS: usize = 101;
const TIME_W: i32 = 62;
/// The "hours" mode's times, greyed under any other mode.
pub const DARK_HOURS: [&str; 4] = ["dark_hours_label", "dark_from", "dark_to_label", "dark_to"];
/// Classic's dark scheme combo, greyed under Light.
pub const DARK_SCHEME: &str = "dark_scheme";
const DARK_SCHEME_LABEL: &str = "dark_scheme_label";
const BLUR_POSITIONS: usize = glass::BLUR_MAX as usize;
pub const MODE: &str = "mode";
/// The radios under the sample picking the face it draws. They preview only: no key holds them.
pub const FACE_LIGHT: &str = "face_light";
pub const FACE_DARK: &str = "face_dark";
const FACE_LABEL: &str = "face_label";
const FACE: &str = "face";
const FACE_Y: i32 = 235;

/// The interface `s` names; an unknown one is Classic, as the compositor reads it.
pub fn interface(s: &Settings) -> Interface {
    Interface::parse(&s.interface).unwrap_or_default()
}

/// `s`'s `[glass]` as reprisekit's settings, dark while `s`'s mode draws dark ([`mode_dark`]); a
/// colour neither a swatch nor "#RRGGBB" is the default's. Blur, streaks and `blur_rate` show
/// only in the desktop's backdrop, which the sample has none of, so it takes their defaults.
pub fn glass(s: &Settings) -> glass::Settings {
    let d = glass::Settings::default();
    glass::Settings {
        color: glass::swatch(&s.glass_color)
            .or_else(|| Color::parse(&s.glass_color))
            .unwrap_or(d.color),
        mode: match mode_dark(s) {
            true => glass::Mode::Dark,
            false => glass::Mode::Light,
        },
        material: glass::Material::parse(&s.glass_material).unwrap_or_default(),
        frame: glass::Frame::parse(&s.glass_frame).unwrap_or_default(),
        style: glass::Style::parse(&s.glass_style).unwrap_or_default(),
        notification: glass::NotifyStyle::parse(&s.glass_notification_style).unwrap_or_default(),
        intensity: s.glass_intensity.clamp(0, 100) as u8,
        transparency: s.glass_transparency,
        fast_drag: s.glass_fast_drag,
        blur_frames: s.glass_blur_frames,
        transmission: s.glass_transmission,
        inactive_lift: s.glass_inactive_lift,
        contrast: (interface(s) == Interface::Glass)
            .then(|| glass::contrast::Contrast::named(&s.color_scheme))
            .flatten(),
        ..d
    }
}

/// The Classic scheme `s` wears while dark: its High Contrast scheme, worn in either mode, else
/// its dark scheme.
pub fn classic_dark(s: &Settings) -> &str {
    if classic_high_contrast(s) {
        return &s.color_scheme;
    }
    match s.dark_color_scheme.as_str() {
        "" => CLASSIC_DARK_SCHEME,
        name => name,
    }
}

/// Whether `s` picks a High Contrast scheme under Classic, which leaves the dark scheme aside.
fn classic_high_contrast(s: &Settings) -> bool {
    interface(s) == Interface::Classic
        && glass::contrast::Contrast::named(&s.color_scheme).is_some()
}

/// Whether `s`'s mode is "night" or "hours", whose state now only the compositor knows.
fn scheduled(s: &Settings) -> bool {
    s.mode == AppearanceMode::Night.as_str() || s.mode == AppearanceMode::Hours.as_str()
}

/// Whether `s`'s mode draws dark: Dark, or a schedule while the session is dark.
pub fn mode_dark(s: &Settings) -> bool {
    s.mode == AppearanceMode::Dark.as_str() || scheduled(s) && repriseapp::session_dark()
}

pub fn theme(s: &Settings) -> Theme {
    face_theme(s, mode_dark(s))
}

/// `s`'s look in its dark face or its light one, whatever its mode says.
pub fn face_theme(s: &Settings, dark: bool) -> Theme {
    face_at_100(s, dark).with_text_size_own_bar(text_pct(s))
}

/// The taskbar's height under `s` at its text size, as the compositor reads it
/// ([`repriseconf::config::own_taskbar`]).
pub fn bar_height(s: &Settings) -> i32 {
    let mut t = face_at_100(s, false);
    if own_bar(s) {
        return t.with_text_size_own_bar(text_pct(s)).metrics.taskbar_height;
    }
    t.metrics.taskbar_height = s.taskbar_height as i32;
    t.with_text_size(text_pct(s)).metrics.taskbar_height
}

/// Whether `s`'s Height is the look's own, which Glass's small icons shorten.
fn own_bar(s: &Settings) -> bool {
    let look_bar = crate::model::defaults(&s.interface, &s.glass_style).taskbar_height;
    repriseconf::config::own_taskbar(Some(s.taskbar_height as i32), look_bar as i32)
}

/// The height Glass's small icons give the bar while they decide it (the Height left at the
/// look's own), before the text size grows it; `None` while the Height decides.
pub fn small_bar_height(s: &Settings) -> Option<i32> {
    (s.interface == "glass" && s.taskbar_small_icons && own_bar(s))
        .then_some(glass::SMALL_TASKBAR_HEIGHT)
}

fn text_pct(s: &Settings) -> u32 {
    s.text_size.clamp(100, 200) as u32
}

/// `s`'s `[glass]` in its dark face or its light one.
fn face_glass(s: &Settings, dark: bool) -> glass::Settings {
    glass::Settings {
        mode: match dark {
            true => glass::Mode::Dark,
            false => glass::Mode::Light,
        },
        ..glass(s)
    }
}

/// The pending built-in wallpaper as the desktop resolves it in `s`'s `dark` face, for the
/// sample's desktop under Blue and Glass. None draws the flat desktop colour.
pub fn sample_desktop(s: &Settings, dark: bool) -> Option<Builtin> {
    let g = face_glass(s, dark);
    let shown = match interface(s) {
        Interface::Classic => false,
        Interface::Blue => true,
        // High Contrast keeps its desktop colour, even with an image set explicitly.
        Interface::Glass => g.contrast.is_none(),
    };
    if !shown || crate::backgroundpage::slideshow(s) {
        return None;
    }
    let b = crate::backgroundpage::builtin(&s.wallpaper)?;
    Some(reprisekit::interfaces::resolve_wallpaper(b, &g))
}

/// [`face_theme`] before the text size grows it.
fn face_at_100(s: &Settings, dark: bool) -> Theme {
    let i = interface(s);
    let g = face_glass(s, dark);
    let scheme = match (i, dark) {
        (Interface::Classic, true) => classic_dark(s),
        _ => &s.color_scheme,
    };
    let background = Color::parse(&s.background);
    let mut t = reprisekit::interfaces::sample_theme(i, scheme, dark, &g, background);
    let picked_over = match dark {
        true => {
            let light = glass::Settings {
                mode: glass::Mode::Light,
                ..g
            };
            reprisekit::interfaces::sample_theme(i, &s.color_scheme, false, &light, background)
                .colors
        }
        false => t.colors.clone(),
    };
    let pins: Vec<(&str, Color)> = (s.colors.iter())
        .filter_map(|(name, value)| Some((name.as_str(), Color::parse(value)?)))
        .collect();
    // A name that is no colour fails the compositor's read; the sample draws the others.
    let _ = t.colors.pin(&picked_over, &pins);
    if i == Interface::Glass && s.taskbar_small_icons {
        reprisekit::interfaces::small_bar(&mut t, &g);
    }
    let family = text_to_list(&s.font_family);
    if !family.is_empty() {
        t.fonts.family = family;
    }
    t.fonts.size_px = s.font_size_px.clamp(
        FontConfig::SIZE_PX_MIN as i64,
        FontConfig::SIZE_PX_MAX as i64,
    ) as u32;
    t.fonts.antialias = s.font_antialias;
    t
}

/// The Classic scheme an absent `color_scheme` stands for.
pub fn classic_default() -> &'static str {
    schemes::name_of(&ColorScheme::DEFAULT).expect("the default scheme has a name")
}

/// The scheme combo's id under `i`.
pub fn scheme_id(i: Interface) -> &'static str {
    match i {
        Interface::Classic => CLASSIC_SCHEME,
        Interface::Blue => BLUE_SCHEME,
        Interface::Glass => GLASS_COLOR,
    }
}

/// The note under Blue saying where the High Contrast schemes are.
pub const HIGH_CONTRAST_NOTE: &str = "high_contrast_note";

/// Glass's High Contrast list: None, then each High Contrast scheme.
pub const CONTRAST: &str = "high_contrast";
const CONTRAST_W: i32 = 150;

/// The High Contrast list's row for `[appearance] color_scheme` = `name`: None's for any name
/// but a High Contrast scheme's.
pub fn contrast_row(name: &str) -> usize {
    glass::contrast::Contrast::named(name).map_or(0, |c| c as usize + 1)
}

/// Classic's schemes, the High Contrast ones last.
pub(crate) fn classic_rows() -> impl Iterator<Item = &'static str> {
    let contrast = |n: &&str| n.starts_with("High Contrast");
    (schemes::names().filter(move |n| !contrast(n))).chain(schemes::names().filter(contrast))
}

fn scheme_rows(i: Interface) -> Vec<ListItem> {
    match i {
        Interface::Classic => classic_rows().map(ListItem::new).collect(),
        Interface::Blue => (blue::Variant::ALL.iter())
            .map(|v| ListItem::new(blue_scheme(*v)))
            .collect(),
        Interface::Glass => (glass::SWATCHES.iter())
            .map(|w| ListItem::new(glass_color(w.name)).with_swatch(Some(w.color)))
            .chain([ListItem::new(custom_row())])
            .collect(),
    }
}

/// The glass colour list's row for `value`: its swatch's, else the Custom row, the last of `rows`.
pub fn glass_row(value: &str, rows: usize) -> usize {
    crate::model::glass_swatch(value)
        .and_then(|n| glass::swatch_names().position(|m| m == n))
        .unwrap_or(rows.saturating_sub(1))
}

/// The page for `s`'s interface in `a`, before any value is pushed in. Under Glass the Style list
/// shares the scheme's row. Items go row by row, left to right: that order is the Tab order.
pub fn page(s: &Settings, a: Area) -> Form {
    let i = interface(s);
    let glass = i == Interface::Glass;
    let rows = scheme_rows(i);
    let drop = rows.len().min(8);
    let (lw, rx, rw) = columns(a);
    let half_w = (lw - 16) / 2;
    let frame_x = X + half_w + 16;
    let tw = rw.min(TRACK_MAX);
    let scheme_w = if glass { half_w } else { lw };
    let mut items = vec![
        Item::new(
            SAMPLE,
            Rect {
                width: SAMPLE_RECT.width - a.under_min(),
                ..SAMPLE_RECT
            },
            Control::Sample {
                themes: false,
                theme: theme(s),
                icon: None,
                desktop: sample_desktop(s, mode_dark(s)),
            },
        ),
        Item::label_at(FACE_LABEL, X, FACE_Y, 52, &tr!("appearancepage-preview")),
        Item::radio(
            FACE_LIGHT,
            X + 56,
            FACE_Y,
            &tr!("appearancepage-preview-light"),
            FACE,
        )
        .named(tr!("appearancepage-preview-light-name"))
        .checked(!mode_dark(s)),
        Item::radio(
            FACE_DARK,
            X + 116,
            FACE_Y,
            &tr!("appearancepage-preview-dark"),
            FACE,
        )
        .named(tr!("appearancepage-preview-dark-name"))
        .checked(mode_dark(s)),
        Item::label_at(
            "interface_label",
            X,
            252,
            lw,
            &tr!("appearancepage-interface"),
        ),
        choice("interface", X, 268, lw, INTERFACES),
        Item::label_at("mode_label", rx, 252, rw, &tr!("appearancepage-mode")),
        choice(MODE, rx, 268, rw, MODES),
        Item::label_at(
            "scheme_label",
            X,
            298,
            scheme_w,
            &tr!("appearancepage-color-scheme"),
        ),
        Item::new(
            scheme_id(i),
            Rect::new(X, 314, scheme_w, COMBO_H),
            Control::Combo(Combo::with_items(rows, 0, drop)),
        ),
    ];
    let dark_hours = |hours_y: i32| {
        [
            Item::label_at(
                DARK_HOURS[0],
                rx,
                hours_y,
                rw,
                &tr!("appearancepage-dark-hours"),
            ),
            time_edit(DARK_HOURS[1], rx, hours_y + 16, TIME_W),
            Item::label_at(
                DARK_HOURS[2],
                rx + TIME_W + 4,
                hours_y + 20,
                14,
                &tr!("appearancepage-dark-hours-to"),
            ),
            time_edit(DARK_HOURS[3], rx + TIME_W + 22, hours_y + 16, TIME_W)
                .named(tr!("appearancepage-dark-until")),
        ]
    };
    if i != Interface::Glass {
        items.extend(dark_hours(298));
    }
    let contrast_note = |y: i32, w: i32| {
        Item::label_at(
            HIGH_CONTRAST_NOTE,
            X,
            y,
            w,
            &tr!("appearancepage-high-contrast-note"),
        )
    };
    if i == Interface::Blue {
        items.push(contrast_note(344, a.w));
    }
    if i == Interface::Classic {
        let dark: Vec<&str> = classic_rows()
            .filter(|n| schemes::scheme(n).is_some_and(|c| c.is_dark()))
            .collect();
        items.extend([
            Item::label_at(
                DARK_SCHEME_LABEL,
                X,
                344,
                lw,
                &tr!("appearancepage-dark-color-scheme"),
            ),
            Item::combo(DARK_SCHEME, X, 360, lw, &dark, dark.len().min(8)),
        ]);
    }
    if glass {
        items.extend([
            Item::label_at(
                "style_label",
                frame_x,
                298,
                half_w,
                &tr!("appearancepage-style"),
            ),
            choice("glass_style", frame_x, 314, half_w, GLASS_STYLES),
            Item::label_at(
                "intensity_label",
                rx,
                298,
                rw,
                &tr!("appearancepage-color-intensity"),
            ),
            Item::new(
                "glass_intensity",
                Rect::new(rx, 314, tw, trackbar::HEIGHT),
                Control::TrackBar(TrackBar::new(42, INTENSITY_POSITIONS).paged(10, 5)),
            ),
            Item::label_at(
                "material_label",
                X,
                344,
                half_w,
                &tr!("appearancepage-material"),
            ),
            choice("glass_material", X, 360, half_w, GLASS_MATERIALS),
            Item::label_at(
                "frame_label",
                frame_x,
                344,
                half_w,
                &tr!("appearancepage-frame"),
            ),
            choice("glass_frame", frame_x, 360, half_w, GLASS_FRAMES),
            Item::label_at("blur_label", rx, 344, rw, &tr!("appearancepage-blur")),
            Item::new(
                "glass_blur",
                Rect::new(rx, 360, tw, trackbar::HEIGHT),
                Control::TrackBar(TrackBar::new(1, BLUR_POSITIONS).paged(1, 1)),
            ),
            Item::check(
                "glass_transparency",
                X,
                390,
                &tr!("appearancepage-enable-transparency"),
            ),
            Item::check(
                "glass_streaks",
                rx,
                390,
                &tr!("appearancepage-show-reflections"),
            ),
            Item::check(
                "glass_fast_drag",
                X,
                410,
                &tr!("appearancepage-faster-glass-while-dragging"),
            ),
        ]);
        // Under the intensity and blur that fill the column below Mode.
        items.extend(dark_hours(410));
        items.extend([
            Item::check(
                "glass_blur_frames",
                X,
                430,
                &tr!("appearancepage-show-frames-behind-glass"),
            ),
            Item::check(
                "glass_opaque_max",
                X,
                450,
                &tr!("appearancepage-opaque-when-maximized"),
            ),
        ]);
    }
    if glass {
        let rows: Vec<String> = std::iter::once(tr!("appearancepage-high-contrast-none"))
            .chain(glass::contrast::Contrast::ALL.map(|c| c.name().to_string()))
            .collect();
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        items.extend([
            Item::label_at(
                "high_contrast_label",
                X,
                474,
                lw,
                &tr!("appearancepage-high-contrast"),
            ),
            Item::combo(CONTRAST, rx, 470, rw.min(CONTRAST_W), &rows, rows.len()),
        ]);
    }
    Form::new(items)
}

/// Rebuild the page when it was built for another interface than `s`'s, keeping the focus and the
/// preview face, grey the backdrop rows while the glass is opaque, put the intensity slider on
/// `s`'s intensity, and draw the sample in `s`'s look, in the face the preview radios pick.
pub fn follow(sheet: &mut PropSheet, s: &Settings) {
    let at = Page::Appearance.index();
    let id = scheme_id(interface(s));
    if sheet.pages[at].item(id).is_none() {
        let old = &sheet.pages[at];
        let focused = old.focus().and_then(|f| old.items.get(f)).map(|i| i.id);
        let dark = face_dark(old);
        sheet.set_page(at, page(s, Area::of(sheet)));

        crate::pages::write_form(&mut sheet.pages[at], s);
        pick_face(&mut sheet.pages[at], dark);
        match focused {
            Some(CLASSIC_SCHEME | BLUE_SCHEME | GLASS_COLOR) => sheet.pages[at].focus_id(id),
            Some(f) if sheet.pages[at].item(f).is_some() => sheet.pages[at].focus_id(f),
            _ => {}
        }
    }
    let form = &mut sheet.pages[at];
    // A High Contrast scheme leaves the glass's colour and backdrop aside.
    let glassy = glass(s).contrast.is_none();
    for id in [
        "glass_fast_drag",
        "glass_blur_frames",
        "blur_label",
        "glass_blur",
    ] {
        form.set_enabled(id, glassy && s.glass_transparency);
    }
    // Onyx's maximized band follows the box with or without transparency.
    let onyx = glass::Style::parse(&s.glass_style).unwrap_or_default() == glass::Style::Onyx;
    form.set_enabled("glass_opaque_max", glassy && (s.glass_transparency || onyx));
    let frosted =
        glass::Material::parse(&s.glass_material).unwrap_or_default() == glass::Material::Frosted;
    form.set_enabled("glass_streaks", glassy && s.glass_transparency && frosted);
    for id in [
        "scheme_label",
        GLASS_COLOR,
        "glass_intensity",
        "intensity_label",
        "glass_material",
        "material_label",
        "glass_transparency",
    ] {
        form.set_enabled(id, glassy);
    }
    if let Some(Control::TrackBar(t)) = form.item_mut("glass_intensity").map(|i| &mut i.control) {
        t.set(s.glass_intensity.clamp(0, 100) as usize);
    }
    for id in DARK_HOURS {
        form.set_enabled(id, s.mode == AppearanceMode::Hours.as_str());
    }
    for id in [DARK_SCHEME_LABEL, DARK_SCHEME] {
        form.set_enabled(
            id,
            s.mode != AppearanceMode::Light.as_str() && !classic_high_contrast(s),
        );
    }
    let dark = face_dark(form);
    // Set every time: `Theme`'s equality cannot see the glass settings (the look compares by name).
    show_face(form, s, dark);
}

/// Draw the sample in `s`'s look in its `dark` face, on the desktop that face shows.
fn show_face(form: &mut Form, s: &Settings, dark: bool) {
    if let Some(Control::Sample { theme, desktop, .. }) =
        form.item_mut(SAMPLE).map(|i| &mut i.control)
    {
        *theme = face_theme(s, dark);
        *desktop = sample_desktop(s, dark);
    }
}

/// Whether the sample draws its dark face: the Dark radio is picked.
pub fn face_dark(form: &Form) -> bool {
    form.checked(FACE_DARK).unwrap_or(false)
}

fn pick_face(form: &mut Form, dark: bool) {
    form.set_check(FACE_LIGHT, !dark);
    form.set_check(FACE_DARK, dark);
}

/// Turn the sample and its face radios to the face `s`'s mode draws now.
pub fn show_mode_face(sheet: &mut PropSheet, s: &Settings) {
    let form = &mut sheet.pages[Page::Appearance.index()];
    pick_face(form, mode_dark(s));
    show_face(form, s, mode_dark(s));
}

/// Under a schedule, show the face the session wears now ([`show_mode_face`]), which can turn
/// with no event; runs before each draw while no face is picked.
pub fn follow_session(sheet: &mut PropSheet, s: &Settings) {
    if scheduled(s) {
        show_mode_face(sheet, s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::interfaces::theme_for;

    #[test]
    fn the_sample_takes_the_small_bar_and_the_fonts() {
        let small = Settings {
            interface: "glass".into(),
            taskbar_small_icons: true,
            ..Settings::default()
        };
        assert_eq!(
            theme(&small).metrics.taskbar_height,
            glass::SMALL_TASKBAR_HEIGHT
        );
        let classic = Settings {
            taskbar_small_icons: true,
            ..Settings::default()
        };
        assert_eq!(
            theme(&classic).metrics.taskbar_height,
            theme_for(Interface::Classic).metrics.taskbar_height
        );
        let fonts = Settings {
            font_family: "Verdana, DejaVu Sans".into(),
            font_size_px: 14,
            font_antialias: true,
            ..Settings::default()
        };
        let f = theme(&fonts).fonts;
        assert_eq!(
            (f.family, f.size_px, f.antialias),
            (vec!["Verdana".to_string(), "DejaVu Sans".into()], 14, true)
        );
    }

    #[test]
    fn a_dark_onyx_sample_on_the_small_bar_draws_its_controls_dark() {
        let onyx = |mode: &str| Settings {
            interface: "glass".into(),
            glass_style: "onyx".into(),
            taskbar_small_icons: true,
            mode: mode.into(),
            ..Settings::default()
        };
        let name = |s: &Settings| theme(s).look.style().map(|st| st.name);
        assert_eq!(name(&onyx("dark")), Some("glass-dark"), "mode dark");
        repriseapp::set_session_dark(true);
        assert_eq!(
            name(&onyx("hours")),
            Some("glass-dark"),
            "hours, inside them"
        );
        repriseapp::set_session_dark(false);
        assert_eq!(name(&onyx("hours")), Some("glass"), "hours, outside them");
    }

    #[test]
    fn the_sample_lays_the_files_colors_over_the_picked_scheme() {
        let s = crate::model::load(
            "[appearance]\ncolor_scheme = \"Storm\"\n[colors]\nactive_title = \"#000080\"\nbackground = \"#102030\"\n",
        );
        assert_eq!(
            s.colors,
            [("active_title".to_string(), "#000080".to_string())]
        );
        let t = theme(&s);
        assert_eq!(t.colors.active_title, Color::rgb(0, 0, 0x80));
        assert_eq!(t.colors.background, Color::rgb(0x10, 0x20, 0x30));
        let storm = reprisekit::schemes::scheme("Storm").unwrap();
        assert_eq!(t.colors.inactive_title, storm.inactive_title);
    }

    #[test]
    fn at_200_percent_the_sample_fills_the_room_above_the_preview_row() {
        let f = page(&Settings::default(), Area::MIN);
        let room = |pct| {
            f.drawn_with(&Theme::default().with_text_size(pct).paint());
            let sample = f.rect(SAMPLE).expect("the page has a sample");
            let face = f.rect(FACE_LIGHT).expect("the page has the preview row");
            (sample.height, face.y - sample.bottom())
        };
        assert_eq!(room(100), (188, 3));
        assert_eq!(room(200), (376, 6));
    }

    #[test]
    fn a_maximized_window_keeps_the_sample_and_the_rows_under_it_in_place() {
        let at = |a: Area| {
            let f = page(&Settings::default(), a);
            let y = |id: &str| f.item(id).expect("on the page").rect.y;
            (
                f.item(SAMPLE).unwrap().rect,
                y("interface_label"),
                y("mode"),
            )
        };
        let large = Area {
            w: 1500,
            dh: 600,
            ..Area::MIN
        };
        assert_eq!(at(large), at(Area::MIN));
    }

    #[test]
    fn the_sample_draws_at_the_picked_text_size() {
        for i in ["classic", "blue", "glass"] {
            let at = |pct| {
                theme(&Settings {
                    interface: i.into(),
                    text_size: pct,
                    ..Settings::default()
                })
            };
            let (small, big) = (at(100), at(200));
            assert!(big.fonts.size_px > small.fonts.size_px, "{i}");
            assert!(
                big.metrics.caption_height > small.metrics.caption_height,
                "{i}"
            );
        }
    }

    #[test]
    fn the_bar_height_is_the_compositors_for_any_written_height() {
        let glass = theme_for(Interface::Glass).metrics.taskbar_height;
        for text in [
            "[appearance]\ninterface = \"blue\"\n[accessibility]\ntext_size = 150\n".to_string(),
            "[appearance]\ninterface = \"blue\"\n[accessibility]\ntext_size = 150\n\
             [metrics]\ntaskbar_height = 30\n"
                .to_string(),
            format!(
                "[appearance]\ninterface = \"glass\"\n[accessibility]\ntext_size = 150\n\
                 [taskbar]\nsmall_icons = true\n[metrics]\ntaskbar_height = {glass}\n"
            ),
            "[accessibility]\ntext_size = 150\n[metrics]\ntaskbar_height = 40\n".to_string(),
        ] {
            let compositor = repriseconf::config::Config::parse(&text).unwrap();
            assert_eq!(
                bar_height(&crate::model::load(&text)),
                compositor.theme.metrics.taskbar_height,
                "{text}"
            );
        }
    }
}
