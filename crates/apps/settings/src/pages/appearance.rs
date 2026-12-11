//! Night Light, Fonts & Icons and Effects, the Appearance pages built here.

use super::{
    Area, FONT_BROWSE, GTK_FIXED_ROWS, GX, KELVIN_STEPS, SHELL_DLG_BROWSE, X, choice, combo,
    ends_track, field, group, radio, spin, time, updown,
};
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::theme::{FontConfig, Theme};
use reprisekit::trackbar::TrackBar;

use crate::model::{
    CONTRASTS, EFFECTS_MS_MAX, FONT_SMOOTHINGS, MENU_ANIMATIONS, QT_PLATFORM_THEMES, SUBPIXELS,
    reprise_toolkit_row,
};
use crate::registry::ThemeRow;
use reprisekit::tr;

const BROWSE_W: i32 = 66;
/// The Fonts group's Size column: its up-down and the px after it.
const SIZE_W: i32 = updown::WIDTH + 6 + 20;
/// The Subpixels and Contrast labels and choices, one after the other. They sit at
/// [`SUBPIXEL_BESIDE`] in the group, right of the "Smooth the edges" check box, when the column is
/// [`SUBPIXEL_SHARED_GW`] wide and the box with its label is at most [`SMOOTH_W`] wide; else on a
/// row of their own under it.
const SUBPIXEL_LABEL_W: i32 = 60;
const SUBPIXEL_COMBO_W: i32 = 100;
const CONTRAST_LABEL_W: i32 = 58;
const CONTRAST_COMBO_W: i32 = 72;
/// The room the "Smooth the edges" check box and its label have left of the Subpixels label.
pub const SMOOTH_W: i32 = 128;
const SUBPIXEL_BESIDE: i32 = 88 + SMOOTH_W + 8;
const SUBPIXEL_SHARED_GW: i32 = SUBPIXEL_BESIDE
    + SUBPIXEL_LABEL_W
    + 4
    + SUBPIXEL_COMBO_W
    + 8
    + CONTRAST_LABEL_W
    + 4
    + CONTRAST_COMBO_W;

/// A font box in the Fonts group, its label on row `y`, its Browse... button (`browse`: id, text,
/// accessible name) at the right of the edit.
fn font_field(
    ids: (&'static str, &'static str),
    (x, y): (i32, i32),
    w: i32,
    text: &str,
    browse: (&'static str, String, String),
) -> [Item; 3] {
    let (label, edit_id) = ids;
    let [label, edit] = field(label, edit_id, x, y, w - BROWSE_W - 4, text);
    let (id, text, name) = browse;
    let button = Item::button_at(id, x + w - BROWSE_W, y + 15, BROWSE_W, &text, true).named(name);
    [label, edit, button]
}

/// The "Smooth the edges" check box's width with its label at 100% text, drawn with `text` in
/// `forms`: [`fonts_and_icons`] takes it to place the Subpixels row.
pub fn smooth_w(text: &TextRenderer, forms: &Theme) -> i32 {
    let label = tr!("pages-appearance-smooth-the-edges");
    let (shown, _) = reprisekit::text::split_mnemonic(&label);
    let w = forms.controls().check_label + text.measure(&shown, false, forms.fonts.size_px);
    forms.text.design(w)
}

/// `qt_tools` is whether qt6ct or qt5ct is installed, which the Qt combo's Reprise row needs; without either it is greyed.
/// `smooth_w` is what [`smooth_w`] measured.
pub fn fonts_and_icons(
    a: Area,
    icon_themes: &[ThemeRow],
    gtk_themes: &[String],
    qt_tools: bool,
    smooth_w: i32,
) -> Form {
    let gw = a.gw();
    let mut items = vec![group(
        a,
        "fonts_group",
        44,
        112,
        &tr!("pages-appearance-fonts"),
    )];
    items.extend(font_field(
        ("family_label", "font_family"),
        (GX, 60),
        gw,
        &tr!("pages-appearance-family-comma-separated"),
        (
            FONT_BROWSE,
            tr!("pages-appearance-browse-family"),
            tr!("pages-appearance-browse-family-name"),
        ),
    ));
    items.push(Item::label_at(
        "size_label",
        GX,
        98,
        SIZE_W,
        &tr!("pages-appearance-size"),
    ));
    items.push(updown(
        "font_size_px",
        GX,
        114,
        FontConfig::SIZE_PX_MIN as i32,
        FontConfig::SIZE_PX_MAX as i32,
    ));
    items.push(Item::label_at(
        "font_size_units",
        GX + updown::WIDTH + 6,
        118,
        20,
        &tr!("units-px"),
    ));
    items.extend(font_field(
        ("shell_dlg_label", "font_shell_dlg"),
        (GX + SIZE_W + 8, 98),
        gw - SIZE_W - 8,
        &tr!("pages-appearance-second-dialog-font"),
        (
            SHELL_DLG_BROWSE,
            tr!("pages-appearance-browse-shell-dlg"),
            tr!("pages-appearance-browse-shell-dlg-name"),
        ),
    ));
    items.push(Item::link_at(
        crate::displaypage::TEXT_SIZE_NOTE,
        GX,
        138,
        gw,
        &text_size_note(),
    ));

    let cw = a.combo(Area::MIN.gw() - 88);
    let shared = a.gw() >= SUBPIXEL_SHARED_GW && smooth_w <= SMOOTH_W;
    let (label_x, label_w, y) = match shared {
        true => (GX + SUBPIXEL_BESIDE, SUBPIXEL_LABEL_W, 182),
        false => (GX, 84, 208),
    };
    let subpixel_x = label_x + label_w + 4;
    let contrast_x = subpixel_x + SUBPIXEL_COMBO_W + 8;
    let dy = if shared { 0 } else { 26 };
    items.push(group(
        a,
        "smoothing_group",
        164,
        72 + dy,
        &tr!("pages-appearance-font-smoothing"),
    ));
    items.push(Item::label_at(
        "reprise_text_label",
        GX,
        186,
        84,
        &tr!("pages-appearance-reprise-text"),
    ));
    items.push(Item::check(
        "font_antialias",
        GX + 88,
        186,
        &tr!("pages-appearance-smooth-the-edges"),
    ));
    items.push(Item::label_at(
        "subpixel_label",
        label_x,
        y + 4,
        label_w,
        &tr!("pages-appearance-subpixels"),
    ));
    items.push(choice(
        "font_subpixel",
        subpixel_x,
        y,
        SUBPIXEL_COMBO_W,
        SUBPIXELS,
    ));
    items.push(Item::label_at(
        "contrast_label",
        contrast_x,
        y + 4,
        CONTRAST_LABEL_W,
        &tr!("pages-appearance-contrast"),
    ));
    items.push(choice(
        "font_contrast",
        contrast_x + CONTRAST_LABEL_W + 4,
        y,
        CONTRAST_COMBO_W,
        CONTRASTS,
    ));
    items.push(Item::label_at(
        "smoothing_label",
        GX,
        212 + dy,
        84,
        &tr!("pages-appearance-other-programs"),
    ));
    items.push(choice(
        "font_smoothing",
        GX + 88,
        208 + dy,
        cw,
        FONT_SMOOTHINGS,
    ));

    items.push(group(
        a,
        "icons_group",
        244 + dy,
        48,
        &tr!("pages-appearance-icons"),
    ));
    items.push(Item::label_at(
        "theme_label",
        GX,
        268 + dy,
        56,
        &tr!("pages-appearance-theme"),
    ));
    let names: Vec<String> = icon_themes.iter().map(|t| t.name.clone()).collect();
    let mut icon_combo = combo(
        "icon_theme",
        GX + 60,
        264 + dy,
        a.combo(Area::MIN.gw() - 60),
        &names,
        8,
    );
    if let Control::Combo(c) = &mut icon_combo.control {
        for (row, theme) in c.items.iter_mut().zip(icon_themes) {
            row.value = Some(theme.id.clone());
        }
    }
    items.push(icon_combo);

    items.push(group(
        a,
        "windows_group",
        300 + dy,
        46,
        &tr!("pages-appearance-window-frames"),
    ));
    items.extend(spin(
        "frame_label",
        "frame_width",
        GX,
        322 + dy,
        76,
        &tr!("pages-appearance-frame-width"),
        (0, 32),
    ));
    items.push(Item::label_at(
        "frame_units",
        GX + 136,
        322 + dy,
        20,
        &tr!("units-px"),
    ));
    items.extend(spin(
        "caption_label",
        "caption_height",
        GX + 164,
        322 + dy,
        88,
        &tr!("pages-appearance-caption-height"),
        (12, 128),
    ));
    items.push(Item::label_at(
        "caption_units",
        GX + 312,
        322 + dy,
        20,
        &tr!("units-px"),
    ));

    let mut gtk: Vec<String> = GTK_FIXED_ROWS.iter().map(|(_, row)| row()).collect();
    gtk.extend(gtk_themes.iter().cloned());
    items.push(group(
        a,
        "toolkits_group",
        354 + dy,
        88,
        &tr!("pages-appearance-programs"),
    ));
    items.push(Item::label_at(
        "gtk_label",
        GX,
        376 + dy,
        84,
        &tr!("pages-appearance-gtk-theme"),
    ));
    items.push(combo("gtk_theme", GX + 88, 372 + dy, cw, &gtk, 8));
    items.push(Item::label_at(
        "qt_label",
        GX,
        402 + dy,
        84,
        &tr!("pages-appearance-qt-style"),
    ));
    let mut qt = choice(
        "qt_platform_theme",
        GX + 88,
        398 + dy,
        cw,
        QT_PLATFORM_THEMES,
    );
    if let Control::Combo(c) = &mut qt.control
        && let Some(row) = c.items.iter_mut().find(|i| i.text == reprise_toolkit_row())
    {
        row.greyed = !qt_tools;
    }
    items.push(qt);
    items.push(Item::check(
        "gtk4_colors",
        GX,
        424 + dy,
        &tr!("pages-appearance-gtk4-and-libadwaita-in-the-looks"),
    ));
    items.push(Item::new(
        "toolkits_note",
        Rect::new(X, 444 + dy, a.w, LINE_H),
        Control::Lines(vec![tr!("pages-appearance-qt-and-gtk4-programs-take-a")]),
    ));

    Form::new(items)
}

/// The night light's controls that grey with its check box, and those that also need the fixed schedule.
pub(super) const NL_CONTROLS: [&str; 7] = [
    "nl_temp_label",
    "nl_temp_value",
    "nl_warm",
    "nl_temperature",
    "nl_cool",
    "nl_sun",
    "nl_fixed",
];

pub(super) const NL_TIMES: [&str; 4] = ["nl_from_label", "nl_from", "nl_to_label", "nl_to"];

pub fn night_light(a: Area) -> Form {
    let mut items = vec![Item::check(
        "nl_enabled",
        X,
        44,
        &tr!("pages-appearance-warm-the-screens-colors-at-night"),
    )];
    items.push(group(
        a,
        "nl_color_group",
        70,
        76,
        &tr!("pages-appearance-color-temperature"),
    ));
    items.push(Item::label_at(
        "nl_temp_label",
        GX,
        90,
        200,
        &tr!("pages-appearance-screen-color-at-night"),
    ));
    items.extend(ends_track(
        a,
        ["nl_warm", "nl_temperature", "nl_cool", "nl_temp_value"],
        &tr!("pages-appearance-color-temperature-2"),
        117,
        27,
        (
            &tr!("pages-appearance-warmer"),
            &tr!("pages-appearance-cooler"),
        ),
        GX,
        TrackBar::new(0, KELVIN_STEPS),
    ));
    items.push(group(
        a,
        "nl_schedule_group",
        156,
        104,
        &tr!("pages-appearance-schedule"),
    ));
    items.push(radio(
        "nl_sun",
        "nl_schedule",
        GX,
        178,
        &tr!("pages-appearance-from-sunset-to-sunrise"),
    ));
    items.push(radio(
        "nl_fixed",
        "nl_schedule",
        GX,
        200,
        &tr!("pages-appearance-at-fixed-times"),
    ));
    // The times row starts at the choices' label column: the check box's, which is the radio's too in looks that draw them alike.
    let times = time(
        "nl_from_label",
        "nl_from",
        GX,
        230,
        36,
        &tr!("pages-appearance-from"),
    )
    .into_iter()
    .chain(time(
        "nl_to_label",
        "nl_to",
        GX + 132,
        230,
        24,
        &tr!("pages-appearance-to"),
    ));
    items.extend(times.map(Item::under_check));
    items.push(Item::new(
        "nl_note",
        Rect::new(X, 272, a.w, 4 * LINE_H),
        Control::Lines(vec![
            tr!("pages-appearance-sunset-and-sunrise-are-worked-out"),
            tr!("pages-appearance-the-latitude-and-longitude-in-config"),
            tr!("pages-appearance-fades-over-30-minutes-the-tray"),
        ]),
    ));
    Form::new(items)
}

/// The Effects page: reduce motion over every other motion, then window animations and the fade of
/// hovered buttons, each a check with its two durations indented under it, then a check per other
/// motion ([`effects_checks`]); then the menus' shadow, timings and opening.
pub fn effects(a: Area) -> Form {
    let mut items = vec![
        Item::check(
            "reduce_motion",
            GX,
            66,
            &tr!("pages-appearance-reduce-motion-everywhere"),
        ),
        Item::check(
            "window_animation",
            GX,
            88,
            &tr!("pages-appearance-animate-windows-opening-and-closing"),
        ),
    ];
    let mut anim = Vec::new();
    anim.extend(ms_spin(
        ["open_label", "window_open_ms", "open_units"],
        GX,
        114,
        &tr!("pages-appearance-open"),
    ));
    anim.extend(ms_spin(
        ["close_label", "window_close_ms", "close_units"],
        GX + 140,
        114,
        &tr!("pages-appearance-close"),
    ));
    items.extend(anim.into_iter().map(Item::under_check));
    items.push(Item::check(
        "hover_fade",
        GX,
        144,
        &tr!("pages-appearance-fade-button-highlights"),
    ));
    let mut hover = Vec::new();
    hover.extend(ms_spin(
        ["in_label", "hover_in_ms", "in_units"],
        GX,
        170,
        &tr!("pages-appearance-in"),
    ));
    hover.extend(ms_spin(
        ["out_label", "hover_out_ms", "out_units"],
        GX + 140,
        170,
        &tr!("pages-appearance-out"),
    ));
    items.extend(hover.into_iter().map(Item::under_check));
    let mut y = 200;
    for (id, label) in effects_checks() {
        items.push(Item::check(id, GX, y, &label));
        y += 22;
    }
    items.insert(
        0,
        group(
            a,
            "effects_group",
            44,
            y - 42,
            &tr!("pages-appearance-animation"),
        ),
    );
    let m = y + 12;
    items.push(group(
        a,
        "menus_group",
        m,
        74,
        &tr!("pages-appearance-menus"),
    ));
    items.extend(spin(
        "shadow_label",
        "menu_shadow",
        GX,
        m + 22,
        60,
        &tr!("pages-appearance-shadow"),
        (0, 32),
    ));
    items.push(Item::label_at(
        "shadow_units",
        GX + 118,
        m + 22,
        20,
        &tr!("units-px"),
    ));
    items.extend(spin(
        "hover_label",
        "menu_hover_ms",
        GX + 140,
        m + 22,
        70,
        &tr!("pages-appearance-hover"),
        (0, 9999),
    ));
    items.push(Item::label_at(
        "menu_hover_units",
        GX + 268,
        m + 22,
        20,
        &tr!("units-ms"),
    ));
    items.extend(spin(
        "fade_label",
        "menu_fade_ms",
        GX,
        m + 48,
        60,
        &tr!("pages-appearance-time"),
        (0, 9999),
    ));
    items.push(Item::label_at(
        "menu_fade_units",
        GX + 118,
        m + 48,
        20,
        &tr!("units-ms"),
    ));
    items.push(Item::label_at(
        "menu_animation_label",
        GX + 140,
        m + 48,
        70,
        &tr!("pages-appearance-animation-2"),
    ));
    items.push(choice(
        "menu_animation",
        GX + 214,
        m + 44,
        110,
        MENU_ANIMATIONS,
    ));
    Form::new(items)
}

/// The Effects page's one-line motion checks under the hover fade's durations, 22 px apart, by id
/// and label.
fn effects_checks() -> Vec<(&'static str, String)> {
    vec![
        (
            "session_fade",
            tr!("pages-appearance-fade-the-screen-at-log-on"),
        ),
        (
            "logon_animation",
            tr!("pages-appearance-animate-the-lock-screen"),
        ),
        ("peek_fade", tr!("pages-appearance-fade-windows-in-a-peek")),
        ("tooltip_fade", tr!("pages-appearance-fade-tooltips")),
        ("preview_fade", tr!("pages-appearance-fade-task-previews")),
        (
            "switcher_fade",
            tr!("pages-appearance-fade-the-alt-tab-panel"),
        ),
        (
            "minimize_animation",
            tr!("pages-appearance-animate-windows-minimizing"),
        ),
        (
            "task_button_slide",
            tr!("pages-appearance-slide-task-buttons"),
        ),
        (
            "switcher_glide",
            tr!("pages-appearance-glide-the-alt-tab-selection"),
        ),
    ]
}

/// A 40 px label, an up-down of milliseconds and its "ms" unit, starting at `x`.
fn ms_spin(ids: [&'static str; 3], x: i32, y: i32, text: &str) -> [Item; 3] {
    let [label, updown] = spin(ids[0], ids[1], x, y, 40, text, (0, EFFECTS_MS_MAX as i32));
    [
        label,
        updown,
        Item::label_at(ids[2], x + 98, y, 20, &tr!("units-ms")),
    ]
}

pub(super) const ANIM_CONTROLS: [&str; 6] = [
    "open_label",
    "window_open_ms",
    "open_units",
    "close_label",
    "window_close_ms",
    "close_units",
];

/// The Effects page's motion controls, greyed while reduce motion is on.
pub(super) const MOTION_CONTROLS: [&str; 15] = [
    "window_animation",
    "hover_fade",
    "session_fade",
    "logon_animation",
    "peek_fade",
    "tooltip_fade",
    "preview_fade",
    "switcher_fade",
    "minimize_animation",
    "task_button_slide",
    "switcher_glide",
    "fade_label",
    "menu_fade_ms",
    "menu_fade_units",
    "menu_animation_label",
];

pub(super) const HOVER_CONTROLS: [&str; 6] = [
    "in_label",
    "hover_in_ms",
    "in_units",
    "out_label",
    "hover_out_ms",
    "out_units",
];

/// The note sending a reader to the setting that enlarges all text.
pub fn text_size_note() -> String {
    tr!(
        "pages-appearance-text-size-note",
        page = crate::registry::Page::TextKeys.label().to_string()
    )
}
