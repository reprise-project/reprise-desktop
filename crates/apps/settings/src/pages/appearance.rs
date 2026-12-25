//! Night Light, Fonts and Icons and Effects, the Appearance pages built here.

use super::{
    Area, FONT_BROWSE, GTK_FIXED_ROWS, GX, KELVIN, SHELL_DLG_BROWSE, X, choice, combo, ends_track,
    field, group, radio, spin, theme_combo, time, updown,
};
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::theme::FontConfig;
use reprisekit::trackbar::TrackBar;

use crate::model::{
    CONTRASTS, EFFECTS_MS_MAX, FONT_SMOOTHINGS, MENU_ANIMATIONS, QT_PLATFORM_THEMES, SUBPIXELS,
    reprise_toolkit_row,
};
use crate::registry::ThemeRow;
use reprisekit::tr;

const BROWSE_W: i32 = 66;
const SIZE_W: i32 = updown::WIDTH + 6 + 20;
const SUBPIXEL_COMBO_W: i32 = 100;
const CONTRAST_LABEL_W: i32 = 58;
const CONTRAST_COMBO_W: i32 = 72;

/// `browse` is the button's id, text and accessible name.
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

/// `qt_tools`: qt6ct or qt5ct is installed, which the Qt combo's Reprise row needs.
pub fn fonts_and_icons(
    a: Area,
    icon_themes: &[ThemeRow],
    gtk_themes: &[String],
    qt_tools: bool,
) -> Form {
    let gw = a.gw();
    let mut items = vec![group(a, "fonts_group", 44, 112, &tr!("pages-appearance-fonts"))];
    items.extend(font_field(
        ("family_label", "font_family"),
        (GX, 60),
        gw,
        &tr!("label-fonts-and-icons-font_family"),
        (
            FONT_BROWSE,
            tr!("label-fonts-and-icons-font_browse"),
            tr!("pages-appearance-browse-family-name"),
        ),
    ));
    items.push(Item::label_at(
        "size_label",
        GX,
        98,
        SIZE_W,
        &tr!("label-fonts-and-icons-font_size_px"),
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
        &tr!("label-fonts-and-icons-font_shell_dlg"),
        (
            SHELL_DLG_BROWSE,
            tr!("label-fonts-and-icons-shell_dlg_browse"),
            tr!("pages-appearance-browse-shell-dlg-name"),
        ),
    ));
    items.push(Item::link_at(crate::displaypage::TEXT_SIZE_NOTE, GX, 138, gw, &text_size_note()));

    let cw = a.combo(Area::MIN.gw() - 88);
    let subpixel_x = GX + 88;
    let subpixel_w = SUBPIXEL_COMBO_W - a.under_min();
    let contrast_x = subpixel_x + subpixel_w + 8;
    items.push(group(a, "smoothing_group", 164, 98, &tr!("pages-appearance-font-smoothing")));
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
        &tr!("label-fonts-and-icons-font_antialias"),
    ));
    items.push(
        Item::label_at("subpixel_label", GX, 212, 84, &tr!("label-fonts-and-icons-font_subpixel"))
            .belongs_to("font_subpixel"),
    );
    items.push(choice("font_subpixel", subpixel_x, 208, subpixel_w, SUBPIXELS));
    items.push(
        Item::label_at(
            "contrast_label",
            contrast_x,
            212,
            CONTRAST_LABEL_W,
            &tr!("label-fonts-and-icons-font_contrast"),
        )
        .belongs_to("font_contrast"),
    );
    items.push(choice(
        "font_contrast",
        contrast_x + CONTRAST_LABEL_W + 4,
        208,
        CONTRAST_COMBO_W,
        CONTRASTS,
    ));
    items.push(Item::label_at(
        "smoothing_label",
        GX,
        238,
        84,
        &tr!("label-fonts-and-icons-font_smoothing"),
    ));
    items.push(choice("font_smoothing", GX + 88, 234, cw, FONT_SMOOTHINGS));

    items.push(group(a, "icons_group", 270, 48, &tr!("pages-appearance-icons")));
    items.push(Item::label_at(
        "theme_label",
        GX,
        294,
        56,
        &tr!("label-fonts-and-icons-icon_theme"),
    ));
    let names: Vec<String> = icon_themes.iter().map(|t| t.name.clone()).collect();
    let mut icon_combo = combo("icon_theme", GX + 60, 290, a.combo(Area::MIN.gw() - 60), &names, 8);
    if let Control::Combo(c) = &mut icon_combo.control {
        for (row, theme) in c.items.iter_mut().zip(icon_themes) {
            row.value = Some(theme.id.clone());
        }
    }
    items.push(icon_combo);

    items.push(group(a, "windows_group", 326, 46, &tr!("pages-appearance-window-frames")));
    items.extend(spin(
        "frame_label",
        "frame_width",
        GX,
        348,
        76,
        &tr!("label-fonts-and-icons-frame_width"),
        (0, 32),
    ));
    items.push(Item::label_at("frame_units", GX + 136, 348, 20, &tr!("units-px")));
    items.extend(spin(
        "caption_label",
        "caption_height",
        GX + 164,
        348,
        88,
        &tr!("label-fonts-and-icons-caption_height"),
        (12, 128),
    ));
    items.push(Item::label_at("caption_units", GX + 312, 348, 20, &tr!("units-px")));

    items.push(group(a, "toolkits_group", 380, 88, &tr!("pages-appearance-programs")));
    items.push(Item::label_at("gtk_label", GX, 402, 84, &tr!("label-fonts-and-icons-gtk_theme")));
    items.push(theme_combo("gtk_theme", (GX + 88, 398, cw), GTK_FIXED_ROWS, gtk_themes));
    items.push(Item::label_at(
        "qt_label",
        GX,
        428,
        84,
        &tr!("label-fonts-and-icons-qt_platform_theme"),
    ));
    let mut qt = choice("qt_platform_theme", GX + 88, 424, cw, QT_PLATFORM_THEMES);
    if let Control::Combo(c) = &mut qt.control
        && let Some(row) = c.items.iter_mut().find(|i| i.text == reprise_toolkit_row())
    {
        row.greyed = !qt_tools;
    }
    items.push(qt);
    items.push(Item::check("gtk4_colors", GX, 450, &tr!("label-fonts-and-icons-gtk4_colors")));
    items.push(Item::new(
        "toolkits_note",
        Rect::new(X, 470, a.w, LINE_H),
        Control::Lines(vec![tr!("pages-appearance-qt-and-gtk4-programs-take-a")]),
    ));

    Form::new(items)
}

pub fn night_light(a: Area) -> Form {
    let mut items = vec![Item::check("nl_enabled", X, 44, &tr!("label-night-light-nl_enabled"))];
    items.push(group(a, "nl_color_group", 70, 76, &tr!("pages-appearance-color-temperature")));
    items.push(
        Item::label_at(
            "nl_temp_label",
            GX,
            90,
            200,
            &tr!("pages-appearance-screen-color-at-night"),
        )
        .belongs_to("nl_temperature"),
    );
    items.extend(ends_track(
        a,
        ["nl_warm", "nl_temperature", "nl_cool", "nl_temp_value"],
        Some(&tr!("label-night-light-nl_temperature")),
        117,
        27,
        (&tr!("pages-appearance-warmer"), &tr!("pages-appearance-cooler")),
        GX,
        TrackBar::new(0, KELVIN.count),
    ));
    items.push(group(a, "nl_schedule_group", 156, 104, &tr!("pages-appearance-schedule")));
    items.push(radio("nl_sun", "nl_schedule", GX, 178, &tr!("label-night-light-nl_sun")));
    items.push(radio("nl_fixed", "nl_schedule", GX, 200, &tr!("label-night-light-nl_fixed")));
    let times = time("nl_from_label", "nl_from", GX, 230, 36, &tr!("label-night-light-nl_from"))
        .into_iter()
        .chain(time("nl_to_label", "nl_to", GX + 132, 230, 24, &tr!("label-night-light-nl_to")));
    items.extend(times.map(Item::under_check));
    items.push(Item::new(
        "nl_note",
        Rect::new(X, 272, a.w, 4 * LINE_H),
        Control::Lines(vec![tr!("pages-appearance-sunset-and-sunrise-are-worked-out")]),
    ));
    Form::new(items)
}

pub fn effects(a: Area) -> Form {
    let mut items = vec![
        Item::check("reduce_motion", GX, 66, &tr!("label-effects-reduce_motion")),
        Item::check("window_animation", GX, 88, &tr!("label-effects-window_animation")),
    ];
    let mut anim = Vec::new();
    anim.extend(ms_spin(
        ["open_label", "window_open_ms", "open_units"],
        GX,
        114,
        &tr!("label-effects-window_open_ms"),
    ));
    anim.extend(ms_spin(
        ["close_label", "window_close_ms", "close_units"],
        GX + 140,
        114,
        &tr!("label-effects-window_close_ms"),
    ));
    items.extend(anim.into_iter().map(Item::under_check));
    items.push(Item::check("hover_fade", GX, 144, &tr!("label-effects-hover_fade")));
    let mut hover = Vec::new();
    hover.extend(ms_spin(
        ["in_label", "hover_in_ms", "in_units"],
        GX,
        170,
        &tr!("label-effects-hover_in_ms"),
    ));
    hover.extend(ms_spin(
        ["out_label", "hover_out_ms", "out_units"],
        GX + 140,
        170,
        &tr!("label-effects-hover_out_ms"),
    ));
    items.extend(hover.into_iter().map(Item::under_check));
    let mut y = 200;
    for (id, label) in effects_checks() {
        items.push(Item::check(id, GX, y, &label));
        y += 22;
    }
    items.insert(0, group(a, "effects_group", 44, y - 42, &tr!("pages-appearance-animation")));
    let m = y + 12;
    items.push(group(a, "menus_group", m, 74, &tr!("pages-appearance-menus")));
    items.extend(spin(
        "shadow_label",
        "menu_shadow",
        GX,
        m + 22,
        60,
        &tr!("label-effects-menu_shadow"),
        (0, 32),
    ));
    items.push(Item::label_at("shadow_units", GX + 118, m + 22, 20, &tr!("units-px")));
    items.extend(spin(
        "hover_label",
        "menu_hover_ms",
        GX + 140,
        m + 22,
        70,
        &tr!("label-effects-menu_hover_ms"),
        (0, 9999),
    ));
    items.push(Item::label_at("menu_hover_units", GX + 268, m + 22, 20, &tr!("units-ms")));
    items.extend(spin(
        "fade_label",
        "menu_fade_ms",
        GX,
        m + 48,
        60,
        &tr!("label-effects-menu_fade_ms"),
        (0, 9999),
    ));
    items.push(
        Item::label_at("menu_fade_units", GX + 118, m + 48, 20, &tr!("units-ms"))
            .belongs_to("menu_fade_ms"),
    );
    items.push(
        Item::label_at(
            "menu_animation_label",
            GX + 140,
            m + 48,
            70,
            &tr!("label-effects-menu_animation"),
        )
        .belongs_to("menu_animation"),
    );
    items.push(choice("menu_animation", GX + 214, m + 44, 110, MENU_ANIMATIONS));
    Form::new(items)
}

fn effects_checks() -> Vec<(&'static str, String)> {
    vec![
        ("session_fade", tr!("label-effects-session_fade")),
        ("logon_animation", tr!("label-effects-logon_animation")),
        ("peek_fade", tr!("label-effects-peek_fade")),
        ("tooltip_fade", tr!("label-effects-tooltip_fade")),
        ("preview_fade", tr!("label-effects-preview_fade")),
        ("switcher_fade", tr!("label-effects-switcher_fade")),
        ("minimize_animation", tr!("label-effects-minimize_animation")),
        ("task_button_slide", tr!("label-effects-task_button_slide")),
        ("switcher_glide", tr!("label-effects-switcher_glide")),
    ]
}

fn ms_spin(ids: [&'static str; 3], x: i32, y: i32, text: &str) -> [Item; 3] {
    let [label, updown] = spin(ids[0], ids[1], x, y, 40, text, (0, EFFECTS_MS_MAX as i32));
    [label, updown, Item::label_at(ids[2], x + 98, y, 20, &tr!("units-ms")).belongs_to(ids[1])]
}

pub fn text_size_note() -> String {
    tr!(
        "pages-appearance-text-size-note",
        page = crate::registry::Page::TextKeys.label().to_string()
    )
}
