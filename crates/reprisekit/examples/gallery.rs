//! Draws every reprisekit control into PNGs in `target/`. Run with
//! `cargo run -p reprisekit --example gallery`; output names are in `main`.
//! `REPRISE_SCHEME=<name>` (a name from `schemes::names()`, or `all`) picks the
//! colour scheme. `REPRISE_GALLERY_SCALE=<n>` writes only the parts pages, drawn
//! by styles built for scale `n` (see `gallery_parts`), and the Blue tray arrow
//! page. `REPRISE_GALLERY_LOOK=classic` leaves the Blue bands blank and skips
//! the Blue, Glass and taskbar PNGs. `REPRISE_GALLERY_TEXT_SIZE=<percent>` writes
//! only a message box, a property sheet, window controls, panes and the shell
//! view's icon modes and each look's taskbar at that text size, About's system view, the caption tabs,
//! the popups (media keys, notification and clipboard history, emoji) and the Start menus.
//! `REPRISE_GALLERY_THREADS=<n>` draws the pages on `n` threads (default one per CPU).
//! `REPRISE_GALLERY_LCD=rgb|bgr` writes only a page of smoothed text drawn in greys and per
//! subpixel in that order.

#[path = "gallery_checksums/mod.rs"]
mod gallery_checksums;
#[path = "gallery_commandbar/mod.rs"]
mod gallery_commandbar;
#[path = "gallery_cpwindow/mod.rs"]
mod gallery_cpwindow;
#[path = "gallery_crumbs/mod.rs"]
mod gallery_crumbs;
#[path = "gallery_doctabs/mod.rs"]
mod gallery_doctabs;
#[path = "gallery_fingerprints/mod.rs"]
mod gallery_fingerprints;
#[path = "gallery_fonts/mod.rs"]
mod gallery_fonts;
#[path = "gallery_keys/mod.rs"]
mod gallery_keys;
#[path = "gallery_logon/mod.rs"]
mod gallery_logon;
#[path = "gallery_miniview/mod.rs"]
mod gallery_miniview;
#[path = "gallery_mixer/mod.rs"]
mod gallery_mixer;
#[path = "gallery_netconnect/mod.rs"]
mod gallery_netconnect;
#[path = "gallery_notes/mod.rs"]
mod gallery_notes;
#[path = "gallery_p3/mod.rs"]
mod gallery_p3;
#[path = "gallery_pagecolumn/mod.rs"]
mod gallery_pagecolumn;
#[path = "gallery_paint/mod.rs"]
mod gallery_paint;
#[path = "gallery_parts/mod.rs"]
mod gallery_parts;
#[path = "gallery_pathcomplete/mod.rs"]
mod gallery_pathcomplete;
#[path = "gallery_perf/mod.rs"]
mod gallery_perf;
#[path = "gallery_picturebar/mod.rs"]
mod gallery_picturebar;
#[path = "gallery_power/mod.rs"]
mod gallery_power;
#[path = "gallery_programs/mod.rs"]
mod gallery_programs;
#[path = "gallery_remote_password/mod.rs"]
mod gallery_remote_password;
#[path = "gallery_rename/mod.rs"]
mod gallery_rename;
#[path = "gallery_ribbon/mod.rs"]
mod gallery_ribbon;
#[path = "gallery_shield/mod.rs"]
mod gallery_shield;
#[path = "gallery_welcome/mod.rs"]
mod gallery_welcome;
#[path = "gallery_widgets/mod.rs"]
mod gallery_widgets;

use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::schemes;
use reprisekit::theme::{Color, Theme};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[cfg(test)]
#[path = "gallery/clip_test.rs"]
mod clip_test;
#[path = "gallery/dialogs.rs"]
mod dialogs;
#[cfg(test)]
#[path = "gallery/fit_test.rs"]
mod fit_test;
#[path = "gallery/glass.rs"]
mod glass;
#[path = "gallery/glass_caption.rs"]
mod glass_caption;
#[path = "gallery/glass_contrast.rs"]
mod glass_contrast;
#[path = "gallery/glass_controls.rs"]
mod glass_controls;
#[path = "gallery/glass_panes.rs"]
mod glass_panes;
#[path = "gallery/glass_shell.rs"]
mod glass_shell;
#[path = "gallery/interfaces.rs"]
mod interfaces;
#[path = "gallery/page.rs"]
mod page;
#[path = "gallery/page_files.rs"]
mod page_files;
#[path = "gallery/page_shell.rs"]
mod page_shell;
#[path = "gallery/popups.rs"]
mod popups;
#[path = "gallery/sheets.rs"]
mod sheets;
#[path = "gallery/stand_ins.rs"]
mod stand_ins;
#[path = "gallery/start.rs"]
mod start;
#[path = "gallery/taskbar.rs"]
mod taskbar;
#[path = "gallery/text_size.rs"]
mod text_size;
#[path = "gallery/tray_pages.rs"]
mod tray_pages;
#[path = "gallery/views.rs"]
mod views;
#[path = "gallery/windowing.rs"]
mod windowing;
use dialogs::{
    render_about_system, render_bin_sheet, render_column_pick, render_copy_progress,
    render_end_session, render_favorites, render_file_dialog, render_file_dialog_blue_dark,
    render_file_dialog_glass, render_folder_sheet, render_font_dialog, render_form_scroll,
    render_import_sheet, render_install_sheet, render_label_ellipsis, render_location_prompt,
    render_monitors, render_power_box, render_print_dialogs, render_print_preview,
    render_stats_panel, render_windowed_dialog, render_wizard_cut_short,
};
use glass::{
    render_glass, render_glass_dark, render_glass_dialogs, render_glass_navrow, render_glass_scale2,
};
use glass_shell::{
    render_glass_preview, render_glass_switcher, render_onyx_preview, render_onyx_streaks,
};
use page::render;
use popups::{
    render_balloon_pictures, render_calendar_events, render_clip_pictures, render_desktop_labels,
    render_device_rows, render_glass_clock_popup, render_glass_launcher,
    render_glass_launcher_dark, render_glass_notify_sheets, render_glass_popups,
    render_glass_sheet_clock, render_launchers, render_now_playing, render_popups_text_size,
    render_preview_media, write_volume_popups,
};
use sheets::{
    render_customize_page, render_glass_settings_page, render_list_sheet_links,
    render_list_sheet_no_match, render_list_sheet_search, render_list_sheets,
    render_long_list_sheets, render_system_icons, render_tray_customize,
};
use start::{
    render_blue_start_menus, render_blue_start_panel, render_onyx_start_panel,
    render_start_menu_edits, render_start_panel, render_start_panel_dark,
};
use taskbar::{
    render_onyx_orb, render_onyx_taskbar, render_orb_glow, render_quick_more,
    render_task_attention, render_task_fade, render_task_progress, render_taskbar_cells,
    render_taskbar_clock_off, render_taskbar_drag, render_taskbar_edges, render_taskbar_hidden,
    render_taskbar_keys, render_taskbar_rows, render_taskbar_top, render_tray_arrow,
    render_tray_arrow_schemes, render_tray_drag,
};
use text_size::{
    render_list_icons, render_list_tree, render_menu_columns, render_menu_icons,
    render_menu_scroll, render_taskpane_icons, render_text_size, render_trackbars,
    render_tree_icons, render_views_chevrons,
};
use views::{
    render_backgrounds, render_drives, render_file_preview, render_grid_drag, render_grouped_views,
    render_image_view, render_locate_rings, render_savers, render_show_desktop, render_termgrid,
    render_view_note,
};
use windowing::{render_caption_tabs, render_overview, render_snap_layouts};

/// `t` with its access keys underlined, as a window showing its keyboard cues draws.
fn cued(t: Theme) -> Theme {
    Theme {
        access_keys: true,
        ..t
    }
}

/// Onyx's command bar, address, panes and headings, light and dark, stacked at scale `n`.
fn render_onyx_panes(n: i32) -> Canvas {
    let onyx = reprisekit::glass::Style::Onyx;
    let pages = [
        gallery_commandbar::render_in(onyx, n),
        gallery_crumbs::render_in(onyx, n),
        glass_panes::render_panes(onyx, n),
    ];
    let w = pages.iter().map(|p| p.width).max().unwrap_or(0);
    let h = pages.iter().map(|p| p.height).sum::<u32>();
    let mut c = Canvas::new(w, h);
    c.fill_rect(c.bounds(), Color::rgb(0x80, 0x80, 0x80));
    let mut y = 0;
    for p in &pages {
        c.blit_over(0, y, p);
        y += p.height as i32;
    }
    c
}

fn main() {
    if let Ok(order) = std::env::var("REPRISE_GALLERY_LCD") {
        let setting = match order.as_str() {
            "rgb" => reprisekit::raster::Subpixel::Rgb,
            "bgr" => reprisekit::raster::Subpixel::Bgr,
            _ => panic!("REPRISE_GALLERY_LCD is rgb or bgr"),
        };
        write_preview(
            || render_subpixel_text(setting),
            &format!("reprisekit-gallery-subpixel-text-{order}.png"),
        );
        return;
    }
    if std::env::var_os("REPRISE_GALLERY_CONTRAST").is_some() {
        write_preview(render_text_contrast, "reprisekit-gallery-text-contrast.png");
        return;
    }
    if let Ok(n) = std::env::var("REPRISE_GALLERY_SCALE") {
        let n: i32 = n.parse().expect("REPRISE_GALLERY_SCALE is a whole number");
        draw_shared(|| write_scale(n));
        return;
    }
    if let Ok(pct) = std::env::var("REPRISE_GALLERY_TEXT_SIZE") {
        let pct: u32 = pct
            .parse()
            .expect("REPRISE_GALLERY_TEXT_SIZE is a percentage");
        draw_shared(|| write_text_size(pct));
        return;
    }
    let with_blue = std::env::var("REPRISE_GALLERY_LOOK").as_deref() != Ok("classic");
    let wanted = std::env::var("REPRISE_SCHEME").ok();
    let names: Vec<Option<&str>> = match wanted.as_deref() {
        None => vec![None],
        Some("all") => std::iter::once(None)
            .chain(schemes::names().map(Some))
            .collect(),
        Some(name) => vec![Some(name)],
    };
    draw_shared(|| write_pages(with_blue, &names));
}

/// Smoothed text in greys and per subpixel in `setting`'s order, dark on white and white on the
/// selection colour, one row each.
fn render_subpixel_text(setting: reprisekit::raster::Subpixel) -> Canvas {
    use reprisekit::raster::{Order, Subpixel, Target, Turn};
    use reprisekit::text::{Align, TextRenderer};
    let text = TextRenderer::load(&reprisekit::theme::FontConfig {
        family: vec!["Noto Sans".into(), "DejaVu Sans".into()],
        size_px: 12,
        antialias: true,
        ..Default::default()
    });
    let (w, row) = (360, 22);
    let hilight = Theme::default().colors.hilight;
    let rows = [
        (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0)),
        (hilight, Color::rgb(0xFF, 0xFF, 0xFF)),
    ];
    let mut out = Canvas::new(w, row * 2 * rows.len() as u32);
    for (i, (ground, ink)) in rows.into_iter().enumerate() {
        for (j, s) in [Subpixel::Off, setting].into_iter().enumerate() {
            let target = Target::screen(s, Order::Unknown, Turn::Normal, 1.0, false);
            let mut c = Canvas::with_target(w, row, target);
            c.fill_rect(c.bounds(), ground);
            let label = if j == 0 { "greys" } else { "subpixels" };
            let line = format!("Reprise draws this line of text in {label}");
            let r = Rect::new(6, 0, w as i32 - 12, row as i32);
            text.draw(&mut c, r, &line, false, ink, Align::Left, 12);
            out.blit_canvas(0, ((i * 2 + j) as u32 * row) as i32, &c);
        }
    }
    out
}

/// Smoothed text at each `[fonts] contrast` level, dark on white and light on dark, one row each.
fn render_text_contrast() -> Canvas {
    use reprisekit::text::{Align, Contrast, TextRenderer};
    let text = TextRenderer::load(&reprisekit::theme::FontConfig {
        family: vec!["Noto Sans".into(), "DejaVu Sans".into()],
        size_px: 12,
        antialias: true,
        ..Default::default()
    });
    let (w, row) = (360, 22);
    let rows = [
        (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0)),
        (Color::rgb(0x20, 0x20, 0x20), Color::rgb(0xB0, 0xB0, 0xB0)),
    ];
    let levels = [
        (Contrast::Off, "off"),
        (Contrast::Mild, "mild"),
        (Contrast::Strong, "strong"),
    ];
    let mut out = Canvas::new(w, row * (rows.len() * levels.len()) as u32);
    for (i, (ground, ink)) in rows.into_iter().enumerate() {
        for (j, (level, name)) in levels.into_iter().enumerate() {
            let mut c = Canvas::new(w, row);
            c.fill_rect(c.bounds(), ground);
            let line = format!("Reprise draws this line of text at {name} contrast");
            let r = Rect::new(6, 0, w as i32 - 12, row as i32);
            let t = text.with_contrast(level);
            t.draw(&mut c, r, &line, false, ink, Align::Left, 12);
            let y = (i * levels.len() + j) as u32 * row;
            out.blit_canvas(0, y as i32, &c);
        }
    }
    out
}

/// The pages `REPRISE_GALLERY_SCALE=<n>` writes, drawn at scale `n` (at least 1).
fn write_scale(n: i32) {
    gallery_parts::write_all(n.max(1));
    write_preview(
        || render_file_dialog_glass(reprisekit::glass::Style::Glass, n.max(1)),
        &format!("reprisekit-gallery-file-dialog-glass@{}.png", n.max(1)),
    );
    write_preview(
        || render_file_dialog_glass(reprisekit::glass::Style::Onyx, n.max(1)),
        &format!("reprisekit-gallery-file-dialog-onyx@{}.png", n.max(1)),
    );
    write_preview(
        || render_tray_arrow_schemes(n.max(1)),
        "reprisekit-gallery-tray-arrow-blue-schemes.png",
    );
    write_preview(
        || render_tray_drag(n.max(1)),
        "reprisekit-gallery-tray-drag.png",
    );
    write_preview(
        || render_taskbar_rows(n.max(1)),
        "reprisekit-gallery-taskbar-rows.png",
    );
    write_preview(
        || render_orb_glow(n.max(1)),
        "reprisekit-gallery-orb-glow-glass.png",
    );
    write_preview(
        || tray_pages::render_glass_tray(n.max(1)),
        &format!("reprisekit-gallery-glass-tray@{}.png", n.max(1)),
    );
    write_preview(
        || tray_pages::render_blue_tray(n.max(1)),
        &format!("reprisekit-gallery-blue-tray@{}.png", n.max(1)),
    );
    write_preview(
        || tray_pages::render_classic_tray(n.max(1)),
        &format!("reprisekit-gallery-classic-tray@{}.png", n.max(1)),
    );
    write_preview(
        || render_onyx_orb(n.max(1)),
        &format!("reprisekit-gallery-onyx-orb@{}.png", n.max(1)),
    );
    write_preview(
        || render_onyx_preview(n.max(1)),
        &format!("reprisekit-gallery-onyx-preview@{}.png", n.max(1)),
    );
    write_preview(
        || render_onyx_streaks(n.max(1)),
        &format!("reprisekit-gallery-onyx-streaks@{}.png", n.max(1)),
    );
    write_volume_popups(true, n.max(1));
    write_preview(
        || render_glass_navrow(n.max(1)),
        &format!("reprisekit-gallery-glass-navrow@{}.png", n.max(1)),
    );
    write_preview(
        || glass::render_navrow(reprisekit::glass::Style::Onyx, n.max(1)),
        &format!("reprisekit-gallery-onyx-navrow@{}.png", n.max(1)),
    );
    write_preview(
        || render_onyx_panes(n.max(1)),
        &format!("reprisekit-gallery-onyx-panes@{}.png", n.max(1)),
    );
    write_preview(
        || glass::render_onyx_menu_bands(n.max(1)),
        &format!("reprisekit-gallery-onyx-menu-bands@{}.png", n.max(1)),
    );
    write_preview(
        || glass_caption::render_glass_bare_captions(n.max(1)),
        &format!("reprisekit-gallery-glass-bare-captions@{}.png", n.max(1)),
    );
    write_preview(
        || render_calendar_events(n.max(1)),
        &format!("reprisekit-gallery-calendar-events@{}.png", n.max(1)),
    );
    write_preview(
        || render_device_rows(n.max(1)),
        &format!("reprisekit-gallery-device-rows@{}.png", n.max(1)),
    );
    write_preview(
        || render_clip_pictures(n.max(1)),
        &format!("reprisekit-gallery-clip-pictures@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_keys::launcher_windows(n.max(1)),
        &format!("reprisekit-gallery-launcher-windows@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_keys::key_sheet(n.max(1)),
        &format!("reprisekit-gallery-key-sheet@{}.png", n.max(1)),
    );
    write_preview(
        || glass_panes::render_glass_panes(n.max(1)),
        &format!("reprisekit-gallery-glass-panes@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_power::render(n.max(1)),
        &format!("reprisekit-gallery-power@{}.png", n.max(1)),
    );
    write_preview(
        || stand_ins::render(n.max(1)),
        &format!("reprisekit-gallery-stand-ins@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_logon::render(n.max(1)),
        &format!("reprisekit-gallery-logon@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_logon::motion::render(n.max(1)),
        &format!("reprisekit-gallery-logon-motion@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_logon::security::render(n.max(1)),
        &format!("reprisekit-gallery-security@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_paint::render(n.max(1)),
        &format!("reprisekit-gallery-paint@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_mixer::render(n.max(1)),
        &format!("reprisekit-gallery-mixer@{}.png", n.max(1)),
    );
    write_preview(
        || render_glass_sheet_clock(n.max(1)),
        &format!("reprisekit-gallery-glass-sheet-clock@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_crumbs::render(n.max(1)),
        &format!("reprisekit-gallery-breadcrumb@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_cpwindow::render(reprisekit::glass::Style::Glass, n.max(1)),
        &format!("reprisekit-gallery-glass-cpwindow@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_cpwindow::render(reprisekit::glass::Style::Onyx, n.max(1)),
        &format!("reprisekit-gallery-onyx-cpwindow@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_doctabs::render(n.max(1)),
        &format!("reprisekit-gallery-doc-tabs@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_commandbar::render(n.max(1)),
        &format!("reprisekit-gallery-command-bar@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_commandbar::render_menus(n.max(1)),
        &format!("reprisekit-gallery-command-menus@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_ribbon::render(n.max(1)),
        &format!("reprisekit-gallery-ribbon@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_picturebar::render(n.max(1)),
        &format!("reprisekit-gallery-picture-strip@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_rename::render(n.max(1)),
        &format!("reprisekit-gallery-rename@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_netconnect::render(n.max(1)),
        &format!("reprisekit-gallery-netconnect@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_welcome::render(n.max(1)),
        &format!("reprisekit-gallery-welcome@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_remote_password::render(n.max(1)),
        &format!("reprisekit-gallery-remote-password@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_fingerprints::render(n.max(1)),
        &format!("reprisekit-gallery-fingerprints@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_checksums::render(n.max(1)),
        &format!("reprisekit-gallery-checksums@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_miniview::render(n.max(1)),
        &format!("reprisekit-gallery-mini-view@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_pagecolumn::render(n.max(1)),
        &format!("reprisekit-gallery-page-column@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_widgets::render(n.max(1)),
        &format!("reprisekit-gallery-desk-widgets@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_notes::render(n.max(1)),
        &format!("reprisekit-gallery-notes@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_shield::render(n.max(1)),
        &format!("reprisekit-gallery-shield@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_fonts::render(n.max(1)),
        &format!("reprisekit-gallery-fonts@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_programs::calculator(n.max(1)),
        &format!("reprisekit-gallery-calculator@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_programs::charmap(n.max(1)),
        &format!("reprisekit-gallery-charmap@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_programs::colordlg(n.max(1)),
        &format!("reprisekit-gallery-colordlg@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_perf::render(n.max(1)),
        &format!("reprisekit-gallery-perf@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_perf::usage_list(n.max(1)),
        &format!("reprisekit-gallery-usage-list@{}.png", n.max(1)),
    );
    write_preview(
        || render_copy_progress(true, n.max(1)),
        &format!("reprisekit-gallery-copy-progress@{}.png", n.max(1)),
    );
    write_preview(
        || render_task_progress(n.max(1)),
        &format!("reprisekit-gallery-task-progress@{}.png", n.max(1)),
    );
    write_preview(
        || render_task_attention(n.max(1)),
        &format!("reprisekit-gallery-task-attention@{}.png", n.max(1)),
    );
    write_preview(
        || render_task_fade(n.max(1)),
        &format!("reprisekit-gallery-task-fade@{}.png", n.max(1)),
    );
    write_preview(
        || glass_contrast::render_glass_contrast(n.max(1)),
        &format!("reprisekit-gallery-glass-contrast@{}.png", n.max(1)),
    );
    write_preview(
        || glass_contrast::render_glass_contrast_lit(n.max(1)),
        &format!("reprisekit-gallery-glass-contrast-lit@{}.png", n.max(1)),
    );
    write_preview(
        || render_onyx_taskbar(n.max(1)),
        &format!("reprisekit-gallery-onyx-taskbar@{}.png", n.max(1)),
    );
    write_preview(
        || render_termgrid(n.max(1)),
        &format!("reprisekit-gallery-termgrid@{}.png", n.max(1)),
    );
    write_preview(
        || render_file_preview(n.max(1)),
        &format!("reprisekit-gallery-filepreview@{}.png", n.max(1)),
    );
    write_preview(
        || render_image_view(n.max(1)),
        &format!("reprisekit-gallery-imageview@{}.png", n.max(1)),
    );
    write_preview(
        || render_grid_drag(n.max(1)),
        &format!("reprisekit-gallery-grid-drag@{}.png", n.max(1)),
    );
    write_preview(
        || render_drives(n.max(1)),
        &format!("reprisekit-gallery-drives@{}.png", n.max(1)),
    );
    write_preview(
        || render_grouped_views(n.max(1)),
        &format!("reprisekit-gallery-grouped-views@{}.png", n.max(1)),
    );
    write_preview(
        || render_view_note(n.max(1)),
        &format!("reprisekit-gallery-view-note@{}.png", n.max(1)),
    );
    write_preview(
        || render_locate_rings(n.max(1)),
        &format!("reprisekit-gallery-locate-pointer@{}.png", n.max(1)),
    );
    write_preview(
        || render_windowed_dialog(n.max(1)),
        &format!("reprisekit-gallery-windowed-dialog@{}.png", n.max(1)),
    );
    write_preview(
        || render_label_ellipsis(n.max(1)),
        &format!("reprisekit-gallery-label-ellipsis@{}.png", n.max(1)),
    );
    write_preview(
        || render_desktop_labels(n.max(1)),
        &format!("reprisekit-gallery-desktop-labels@{}.png", n.max(1)),
    );
    write_preview(
        || render_blue_start_panel(n.max(1), 100),
        &format!("reprisekit-gallery-blue-start-menu@{}.png", n.max(1)),
    );
    write_preview(
        || render_blue_start_menus(n.max(1)),
        &format!("reprisekit-gallery-blue-start-menus@{}.png", n.max(1)),
    );
    write_preview(
        || render_start_menu_edits(n.max(1)),
        &format!("reprisekit-gallery-start-menu-edits@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_pathcomplete::render(n.max(1)),
        &format!("reprisekit-gallery-path-complete@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_pathcomplete::render_run(n.max(1)),
        &format!("reprisekit-gallery-run-box@{}.png", n.max(1)),
    );
    write_preview(
        || gallery_pathcomplete::render_terms(n.max(1)),
        &format!("reprisekit-gallery-search-terms@{}.png", n.max(1)),
    );
    write_preview(
        || render_list_sheet_search(n.max(1)),
        &format!("reprisekit-gallery-list-sheet-search@{}.png", n.max(1)),
    );
    write_preview(
        || render_list_sheet_no_match(n.max(1)),
        &format!("reprisekit-gallery-list-sheet-no-match@{}.png", n.max(1)),
    );
    write_preview(
        || render_glass_settings_page(reprisekit::glass::Style::Glass, n.max(1)),
        &format!("reprisekit-gallery-glass-settings-page@{}.png", n.max(1)),
    );
    write_preview(
        || render_glass_settings_page(reprisekit::glass::Style::Onyx, n.max(1)),
        &format!("reprisekit-gallery-onyx-settings-page@{}.png", n.max(1)),
    );
    write_preview(
        || render_start_panel_dark(n.max(1)),
        &format!("reprisekit-gallery-start-panel-dark@{}.png", n.max(1)),
    );
    write_preview(
        || render_onyx_start_panel(n.max(1), reprisekit::glass::Mode::Light),
        &format!("reprisekit-gallery-onyx-start-panel@{}.png", n.max(1)),
    );
    write_preview(
        || render_glass_launcher_dark(n.max(1)),
        &format!("reprisekit-gallery-glass-launcher-dark@{}.png", n.max(1)),
    );
    write_preview(
        || render_glass_dialogs(n.max(1)),
        &format!("reprisekit-gallery-glass-dialogs@{}.png", n.max(1)),
    );
    write_preview(
        || render_balloon_pictures(n.max(1)),
        &format!("reprisekit-gallery-balloon-pictures@{}.png", n.max(1)),
    );
    write_preview(
        || render_customize_page(n.max(1)),
        &format!("reprisekit-gallery-customize-page@{}.png", n.max(1)),
    );
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            ..reprisekit::glass::Settings::default()
        };
        let theme = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &g,
        ))
        .scaled(n.max(1));
        let name = if mode == reprisekit::glass::Mode::Dark {
            "dark"
        } else {
            "light"
        };
        write_preview(
            || render_glass_notify_sheets(&theme),
            &format!("reprisekit-gallery-glass-notify-{name}@{}.png", n.max(1)),
        );
    }
}

/// The pages `REPRISE_GALLERY_TEXT_SIZE=<pct>` writes.
fn write_text_size(pct: u32) {
    {
        write_preview(
            || render_text_size(pct),
            &format!("reprisekit-gallery-text-size-{pct}.png"),
        );
        write_preview(
            || render_about_system(true, pct),
            &format!("reprisekit-gallery-about-system-{pct}.png"),
        );
        write_preview(
            || render_glass_launcher(pct),
            &format!("reprisekit-gallery-glass-launcher-{pct}.png"),
        );
        write_preview(
            || render_glass_clock_popup(pct),
            &format!("reprisekit-gallery-glass-clock-popup-{pct}.png"),
        );
        write_preview(
            || render_launchers(pct),
            &format!("reprisekit-gallery-launcher-{pct}.png"),
        );
        write_preview(
            || render_caption_tabs(pct),
            &format!("reprisekit-gallery-caption-tabs-{pct}.png"),
        );
        write_preview(
            || render_popups_text_size(pct),
            &format!("reprisekit-gallery-popups-text-size-{pct}.png"),
        );
        write_preview(
            || render_start_panel(pct),
            &format!("reprisekit-gallery-start-panel-{pct}.png"),
        );
        write_preview(
            || render_blue_start_panel(1, pct),
            &format!("reprisekit-gallery-blue-start-menu-{pct}.png"),
        );
        write_preview(
            || render_menu_icons(pct),
            &format!("reprisekit-gallery-menu-icons-{pct}.png"),
        );
        write_preview(
            || render_menu_columns(pct),
            &format!("reprisekit-gallery-menu-columns-{pct}.png"),
        );
        write_preview(
            || render_menu_scroll(pct),
            &format!("reprisekit-gallery-menu-scroll-{pct}.png"),
        );
        write_preview(
            || render_list_icons(pct),
            &format!("reprisekit-gallery-list-icons-{pct}.png"),
        );
        write_preview(
            || render_list_tree(pct),
            &format!("reprisekit-gallery-list-tree-{pct}.png"),
        );
        write_preview(
            || render_taskpane_icons(pct),
            &format!("reprisekit-gallery-taskpane-icons-{pct}.png"),
        );
        write_preview(
            || render_tree_icons(pct),
            &format!("reprisekit-gallery-tree-icons-{pct}.png"),
        );
        write_preview(
            || render_trackbars(pct),
            &format!("reprisekit-gallery-trackbars-{pct}.png"),
        );
        write_preview(
            || render_views_chevrons(pct),
            &format!("reprisekit-gallery-views-chevrons-{pct}.png"),
        );
    }
}

/// The default pages: the main page in each of `names`' schemes (`None` for the look's own),
/// then every other page, the Blue and Glass ones `with_blue`.
fn write_pages(with_blue: bool, names: &[Option<&str>]) {
    for &name in names {
        let mut theme = cued(interfaces::classic());
        let mut out = "reprisekit-gallery.png".to_string();
        if let Some(name) = name {
            theme.colors = schemes::scheme(name)
                .unwrap_or_else(|| panic!("no scheme {name:?}; see schemes::names()"));
            out = format!("reprisekit-gallery-{}.png", slug(name));
        }
        write_preview(|| render(&theme, with_blue), &out);
    }
    write_preview(render_file_dialog, "reprisekit-gallery-file-dialog.png");
    write_preview(|| render_termgrid(1), "reprisekit-gallery-termgrid.png");
    write_preview(
        || render_file_preview(1),
        "reprisekit-gallery-filepreview.png",
    );
    write_preview(|| render_image_view(1), "reprisekit-gallery-imageview.png");
    write_preview(|| render_grid_drag(1), "reprisekit-gallery-grid-drag.png");
    write_preview(|| render_drives(1), "reprisekit-gallery-drives.png");
    write_preview(
        || render_grouped_views(1),
        "reprisekit-gallery-grouped-views.png",
    );
    write_preview(|| render_list_tree(100), "reprisekit-gallery-list-tree.png");
    write_preview(|| render_view_note(1), "reprisekit-gallery-view-note.png");
    write_preview(
        || glass_panes::render_glass_panes(1),
        "reprisekit-gallery-glass-panes.png",
    );
    write_preview(
        || render_label_ellipsis(1),
        "reprisekit-gallery-label-ellipsis.png",
    );
    write_preview(
        || render_desktop_labels(1),
        "reprisekit-gallery-desktop-labels.png",
    );
    write_preview(
        || gallery_pathcomplete::render(1),
        "reprisekit-gallery-path-complete.png",
    );
    write_preview(
        || gallery_pathcomplete::render_run(1),
        "reprisekit-gallery-run-box.png",
    );
    write_preview(
        || gallery_pathcomplete::render_terms(1),
        "reprisekit-gallery-search-terms.png",
    );
    write_preview(
        || render_about_system(with_blue, 100),
        "reprisekit-gallery-about-system.png",
    );
    write_preview(
        || render_end_session(with_blue),
        "reprisekit-gallery-end-session.png",
    );
    write_preview(
        || render_monitors(with_blue),
        "reprisekit-gallery-monitors.png",
    );
    write_preview(
        || render_location_prompt(with_blue),
        "reprisekit-gallery-location-prompt.png",
    );
    write_preview(render_power_box, "reprisekit-gallery-power-box.png");
    write_preview(
        || render_font_dialog(with_blue, 1),
        "reprisekit-gallery-font-dialog.png",
    );
    write_preview(
        || render_font_dialog(with_blue, 2),
        "reprisekit-gallery-font-dialog-2x.png",
    );
    write_preview(
        || render_print_dialogs(with_blue, 1),
        "reprisekit-gallery-print-dialogs.png",
    );
    write_preview(
        || render_print_dialogs(with_blue, 2),
        "reprisekit-gallery-print-dialogs-2x.png",
    );
    write_preview(
        || render_print_preview(with_blue, 1),
        "reprisekit-gallery-print-preview.png",
    );
    write_preview(
        || render_print_preview(with_blue, 2),
        "reprisekit-gallery-print-preview-2x.png",
    );
    write_preview(
        || render_favorites(with_blue),
        "reprisekit-gallery-favorites.png",
    );
    write_preview(
        || render_column_pick(with_blue),
        "reprisekit-gallery-column-pick.png",
    );
    write_preview(
        || render_form_scroll(with_blue),
        "reprisekit-gallery-form-scroll.png",
    );
    write_preview(
        || render_wizard_cut_short(with_blue),
        "reprisekit-gallery-wizard-cut-short.png",
    );
    write_preview(
        || render_install_sheet(with_blue),
        "reprisekit-gallery-install-sheet.png",
    );
    write_preview(
        || render_bin_sheet(with_blue),
        "reprisekit-gallery-bin-sheet.png",
    );
    write_preview(
        || render_folder_sheet(with_blue),
        "reprisekit-gallery-folder-sheet.png",
    );
    write_preview(
        || render_import_sheet(with_blue),
        "reprisekit-gallery-import-sheet.png",
    );
    write_preview(
        || render_copy_progress(with_blue, 1),
        "reprisekit-gallery-copy-progress.png",
    );
    write_preview(
        || render_task_progress(1),
        "reprisekit-gallery-task-progress.png",
    );
    write_preview(
        || render_task_attention(1),
        "reprisekit-gallery-task-attention.png",
    );
    write_preview(|| render_task_fade(1), "reprisekit-gallery-task-fade.png");
    write_preview(
        || render_onyx_taskbar(1),
        "reprisekit-gallery-onyx-taskbar.png",
    );
    write_preview(
        || render_locate_rings(1),
        "reprisekit-gallery-locate-pointer.png",
    );
    write_preview(
        || render_stats_panel(with_blue),
        "reprisekit-gallery-stats-panel.png",
    );
    write_volume_popups(with_blue, 1);
    write_preview(
        || tray_pages::render_classic_tray(1),
        "reprisekit-gallery-classic-tray@1.png",
    );
    write_preview(
        || gallery_crumbs::render(1),
        "reprisekit-gallery-breadcrumb@1.png",
    );
    write_preview(
        || gallery_cpwindow::render(reprisekit::glass::Style::Glass, 1),
        "reprisekit-gallery-glass-cpwindow@1.png",
    );
    write_preview(
        || gallery_cpwindow::render(reprisekit::glass::Style::Onyx, 1),
        "reprisekit-gallery-onyx-cpwindow@1.png",
    );
    write_preview(
        || gallery_doctabs::render(1),
        "reprisekit-gallery-doc-tabs@1.png",
    );
    write_preview(
        || gallery_commandbar::render(1),
        "reprisekit-gallery-command-bar@1.png",
    );
    write_preview(
        || glass::render_navrow(reprisekit::glass::Style::Onyx, 1),
        "reprisekit-gallery-onyx-navrow@1.png",
    );
    write_preview(
        || render_onyx_panes(1),
        "reprisekit-gallery-onyx-panes@1.png",
    );
    write_preview(
        || glass::render_onyx_menu_bands(1),
        "reprisekit-gallery-onyx-menu-bands@1.png",
    );
    write_preview(
        || gallery_commandbar::render_menus(1),
        "reprisekit-gallery-command-menus@1.png",
    );
    write_preview(
        || gallery_ribbon::render(1),
        "reprisekit-gallery-ribbon@1.png",
    );
    write_preview(
        || gallery_picturebar::render(1),
        "reprisekit-gallery-picture-strip@1.png",
    );
    write_preview(
        || gallery_rename::render(1),
        "reprisekit-gallery-rename@1.png",
    );
    write_preview(
        || gallery_netconnect::render(1),
        "reprisekit-gallery-netconnect@1.png",
    );
    write_preview(
        || gallery_welcome::render(1),
        "reprisekit-gallery-welcome@1.png",
    );
    write_preview(
        || gallery_remote_password::render(1),
        "reprisekit-gallery-remote-password@1.png",
    );
    write_preview(
        || gallery_fingerprints::render(1),
        "reprisekit-gallery-fingerprints@1.png",
    );
    write_preview(
        || gallery_checksums::render(1),
        "reprisekit-gallery-checksums@1.png",
    );
    write_preview(
        || gallery_widgets::render(1),
        "reprisekit-gallery-desk-widgets@1.png",
    );
    write_preview(
        || gallery_notes::render(1),
        "reprisekit-gallery-notes@1.png",
    );
    write_preview(
        || gallery_shield::render(1),
        "reprisekit-gallery-shield@1.png",
    );
    write_preview(
        || gallery_fonts::render(1),
        "reprisekit-gallery-fonts@1.png",
    );
    write_preview(
        || gallery_programs::calculator(1),
        "reprisekit-gallery-calculator@1.png",
    );
    write_preview(
        || gallery_programs::charmap(1),
        "reprisekit-gallery-charmap@1.png",
    );
    write_preview(
        || gallery_programs::colordlg(1),
        "reprisekit-gallery-colordlg@1.png",
    );
    write_preview(
        || gallery_power::render(1),
        "reprisekit-gallery-power@1.png",
    );
    write_preview(
        || stand_ins::render(1),
        "reprisekit-gallery-stand-ins@1.png",
    );
    write_preview(
        || gallery_logon::render(1),
        "reprisekit-gallery-logon@1.png",
    );
    write_preview(
        || gallery_logon::motion::render(1),
        "reprisekit-gallery-logon-motion@1.png",
    );
    write_preview(
        || gallery_logon::security::render(1),
        "reprisekit-gallery-security@1.png",
    );
    write_preview(
        || gallery_miniview::render(1),
        "reprisekit-gallery-mini-view@1.png",
    );
    write_preview(
        || gallery_paint::render(1),
        "reprisekit-gallery-paint@1.png",
    );
    write_preview(
        || gallery_mixer::render(1),
        "reprisekit-gallery-mixer@1.png",
    );
    write_preview(
        || render_glass_sheet_clock(1),
        "reprisekit-gallery-glass-sheet-clock@1.png",
    );
    write_preview(|| gallery_perf::render(1), "reprisekit-gallery-perf@1.png");
    write_preview(
        || gallery_perf::usage_list(1),
        "reprisekit-gallery-usage-list@1.png",
    );
    if with_blue {
        write_preview(
            || gallery_keys::launcher_windows(1),
            "reprisekit-gallery-launcher-windows@1.png",
        );
        write_preview(
            || gallery_keys::key_sheet(1),
            "reprisekit-gallery-key-sheet@1.png",
        );
        write_preview(
            || render_tray_arrow_schemes(1),
            "reprisekit-gallery-tray-arrow-blue-schemes.png",
        );
        write_preview(
            || render_orb_glow(1),
            "reprisekit-gallery-orb-glow-glass.png",
        );
        write_preview(
            || tray_pages::render_glass_tray(1),
            "reprisekit-gallery-glass-tray@1.png",
        );
        write_preview(
            || tray_pages::render_blue_tray(1),
            "reprisekit-gallery-blue-tray@1.png",
        );
        write_preview(|| render_onyx_orb(1), "reprisekit-gallery-onyx-orb@1.png");
        write_preview(
            || render_windowed_dialog(1),
            "reprisekit-gallery-windowed-dialog.png",
        );
        write_preview(render_glass, "reprisekit-gallery-glass.png");
        write_preview(render_glass_dark, "reprisekit-gallery-glass-dark.png");
        write_preview(render_glass_scale2, "reprisekit-gallery-glass-scale2.png");
        write_preview(
            || render_glass_navrow(1),
            "reprisekit-gallery-glass-navrow.png",
        );
        write_preview(
            || glass_caption::render_glass_bare_captions(1),
            "reprisekit-gallery-glass-bare-captions.png",
        );
        write_preview(
            || render_glass_dialogs(1),
            "reprisekit-gallery-glass-dialogs.png",
        );
        write_preview(
            glass_contrast::render_glass_contrast_controls,
            "reprisekit-gallery-glass-contrast-controls.png",
        );
        write_preview(
            || glass_contrast::render_glass_contrast_lit(1),
            "reprisekit-gallery-glass-contrast-lit.png",
        );
        write_preview(render_show_desktop, "reprisekit-gallery-show-desktop.png");
        write_preview(render_taskbar_top, "reprisekit-gallery-taskbar-top.png");
        write_preview(
            render_taskbar_hidden,
            "reprisekit-gallery-taskbar-hidden.png",
        );
        write_preview(render_taskbar_edges, "reprisekit-gallery-taskbar-edges.png");
        write_preview(
            render_taskbar_clock_off,
            "reprisekit-gallery-taskbar-clock-off.png",
        );
        write_preview(render_taskbar_drag, "reprisekit-gallery-taskbar-drag.png");
        write_preview(render_taskbar_cells, "reprisekit-gallery-taskbar-cells.png");
        write_preview(render_taskbar_keys, "reprisekit-gallery-taskbar-keys.png");
        write_preview(render_quick_more, "reprisekit-gallery-quick-more.png");
        write_preview(render_tray_arrow, "reprisekit-gallery-tray-arrow.png");
        write_preview(|| render_tray_drag(1), "reprisekit-gallery-tray-drag.png");
        write_preview(
            || render_taskbar_rows(1),
            "reprisekit-gallery-taskbar-rows.png",
        );
        write_preview(render_glass_preview, "reprisekit-gallery-glass-preview.png");
        write_preview(
            || render_onyx_preview(1),
            "reprisekit-gallery-onyx-preview@1.png",
        );
        write_preview(
            || render_onyx_streaks(1),
            "reprisekit-gallery-onyx-streaks@1.png",
        );
        write_preview(
            render_glass_switcher,
            "reprisekit-gallery-glass-switcher.png",
        );
        write_preview(render_overview, "reprisekit-gallery-overview.png");
        write_preview(render_snap_layouts, "reprisekit-gallery-snap-layouts.png");
        write_preview(render_glass_popups, "reprisekit-gallery-glass-popups.png");
        write_preview(
            || render_start_panel(100),
            "reprisekit-gallery-start-panel.png",
        );
        write_preview(
            || render_start_panel_dark(1),
            "reprisekit-gallery-start-panel-dark.png",
        );
        write_preview(
            || render_onyx_start_panel(1, reprisekit::glass::Mode::Light),
            "reprisekit-gallery-onyx-start-panel.png",
        );
        write_preview(
            || render_onyx_start_panel(1, reprisekit::glass::Mode::Dark),
            "reprisekit-gallery-onyx-start-panel-dark.png",
        );
        write_preview(
            || render_glass_launcher_dark(1),
            "reprisekit-gallery-glass-launcher-dark.png",
        );
        write_preview(
            || render_blue_start_panel(1, 100),
            "reprisekit-gallery-blue-start-menu.png",
        );
        write_preview(
            || render_blue_start_menus(1),
            "reprisekit-gallery-blue-start-menus.png",
        );
        write_preview(
            || render_start_menu_edits(1),
            "reprisekit-gallery-start-menu-edits.png",
        );
        write_preview(render_list_sheets, "reprisekit-gallery-list-sheet.png");
        write_preview(
            render_list_sheet_links,
            "reprisekit-gallery-list-sheet-links.png",
        );
        write_preview(
            || render_list_sheet_search(1),
            "reprisekit-gallery-list-sheet-search.png",
        );
        write_preview(
            || render_list_sheet_no_match(1),
            "reprisekit-gallery-list-sheet-no-match.png",
        );
        write_preview(
            || render_glass_settings_page(reprisekit::glass::Style::Glass, 1),
            "reprisekit-gallery-glass-settings-page.png",
        );
        write_preview(
            || render_glass_settings_page(reprisekit::glass::Style::Onyx, 1),
            "reprisekit-gallery-onyx-settings-page.png",
        );
        write_preview(
            render_long_list_sheets,
            "reprisekit-gallery-list-sheet-scrolled.png",
        );
        write_preview(render_now_playing, "reprisekit-gallery-now-playing.png");
        write_preview(render_preview_media, "reprisekit-gallery-preview-media.png");
        write_preview(
            || render_calendar_events(1),
            "reprisekit-gallery-calendar-events.png",
        );
        write_preview(
            || render_device_rows(1),
            "reprisekit-gallery-device-rows.png",
        );
        write_preview(
            || render_clip_pictures(1),
            "reprisekit-gallery-clip-pictures.png",
        );
        write_preview(
            || render_balloon_pictures(1),
            "reprisekit-gallery-balloon-pictures.png",
        );
        write_preview(
            || render_customize_page(1),
            "reprisekit-gallery-customize-page.png",
        );
        write_preview(
            render_tray_customize,
            "reprisekit-gallery-tray-customize.png",
        );
        write_preview(render_system_icons, "reprisekit-gallery-system-icons.png");
        write_preview(render_backgrounds, "reprisekit-gallery-backgrounds.png");
        write_preview(render_savers, "reprisekit-gallery-screensavers.png");
        write_preview(
            || render_caption_tabs(100),
            "reprisekit-gallery-caption-tabs.png",
        );
        write_preview(gallery_p3::render, "reprisekit-gallery-blue-variants.png");
        write_preview(
            gallery_p3::render_dark,
            "reprisekit-gallery-blue-variants-dark.png",
        );
        write_preview(
            glass::render_blue_dark_surfaces,
            "reprisekit-gallery-blue-dark-surfaces.png",
        );
        write_preview(
            render_file_dialog_blue_dark,
            "reprisekit-gallery-file-dialog-blue-dark.png",
        );
        write_preview(
            || render_file_dialog_glass(reprisekit::glass::Style::Glass, 1),
            "reprisekit-gallery-file-dialog-glass.png",
        );
        write_preview(
            || render_file_dialog_glass(reprisekit::glass::Style::Onyx, 1),
            "reprisekit-gallery-file-dialog-onyx.png",
        );
    }
}

/// What a test hands each page and its file name to instead of writing it.
type Sink = Box<dyn FnMut(&Canvas, &str)>;

/// The names of the pages some thread of [`draw_shared`] has taken.
type Taken = Arc<Mutex<HashSet<String>>>;

thread_local! {
    static SINK: std::cell::RefCell<Option<Sink>> = const { std::cell::RefCell::new(None) };
    static SHARED: std::cell::RefCell<Option<Taken>> = const { std::cell::RefCell::new(None) };
}

/// Draws page `name` and writes it, or hands it to the sink a test set with [`collect_pages`].
/// Under [`draw_shared`] only the first thread to reach `name` draws it.
fn write_preview(draw: impl FnOnce() -> Canvas, name: &str) {
    let mine = SHARED.with_borrow(|s| {
        s.as_ref()
            .is_none_or(|taken| taken.lock().unwrap().insert(name.to_owned()))
    });
    if !mine {
        return;
    }
    let c = draw();
    let taken = SINK.with_borrow_mut(|s| s.as_mut().map(|f| f(&c, name)).is_some());
    if !taken {
        reprisekit::raster::write_preview(&c, name);
    }
}

/// Runs `pages` on `REPRISE_GALLERY_THREADS` threads (default one per CPU), which share its
/// pages out between them: each draws the pages no other thread took first.
fn draw_shared(pages: impl Fn() + Sync) {
    let threads = match std::env::var("REPRISE_GALLERY_THREADS") {
        Ok(n) => n
            .parse()
            .expect("REPRISE_GALLERY_THREADS is a whole number"),
        Err(_) => std::thread::available_parallelism().map_or(1, |n| n.get()),
    };
    let taken = Taken::default();
    let pages = &pages;
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            let taken = taken.clone();
            s.spawn(move || {
                SHARED.set(Some(taken));
                pages();
            });
        }
    });
}

/// Hands every page this thread writes to `sink` instead of a file, until `None`.
#[cfg(test)]
fn collect_pages(sink: Option<Sink>) {
    SINK.set(sink);
}

/// `name` as a file-name part: ASCII alphanumerics lowercased, the rest '-'.
fn slug(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

/// A `w` x `h` opaque backdrop of diagonal light and dark blue stripes, box blurred three times.
fn blurred_stripes(w: i32, h: i32) -> Canvas {
    let (sw, sh) = (stripes_fold(w), stripes_fold(h));
    let small = blur_stripes(sw, sh);
    let mut out = Canvas::new(w as u32, h as u32);
    for y in 0..h {
        let row = stripes_from(y, h, sh) * sw;
        for x in 0..w {
            out.pixels[(y * w + x) as usize] =
                small.pixels[(row + stripes_from(x, w, sw)) as usize];
        }
    }
    out
}

// The stripes repeat every 48 px along x + y and three blurs of radius 6 reach 18 px in from an
// edge, so a pixel past that is the one 48 px over, to the bit: only a folded copy is blurred.
const STRIPES_PERIOD: i32 = 48;
const STRIPES_REACH: i32 = 18;

fn stripes_fold(n: i32) -> i32 {
    let edges = 2 * STRIPES_REACH;
    if n <= edges + 2 * STRIPES_PERIOD {
        return n;
    }
    edges + STRIPES_PERIOD + (n - edges) % STRIPES_PERIOD
}

/// The pixel of a side folded from `n` to `folded` px that `at` copies.
fn stripes_from(at: i32, n: i32, folded: i32) -> i32 {
    if folded == n || at < STRIPES_REACH {
        at
    } else if at >= n - STRIPES_REACH {
        at - (n - folded)
    } else {
        STRIPES_REACH + (at - STRIPES_REACH) % STRIPES_PERIOD
    }
}

fn blur_stripes(w: i32, h: i32) -> Canvas {
    let (wu, hu) = (w as usize, h as usize);
    let mut px: Vec<[f32; 3]> = (0..wu * hu)
        .map(|i| {
            let (x, y) = ((i % wu) as i32, (i / wu) as i32);
            if (x + y) / 24 % 2 == 0 {
                [40.0, 90.0, 160.0]
            } else {
                [190.0, 215.0, 240.0]
            }
        })
        .collect();
    let r = 6i32;
    for _ in 0..3 {
        for (dx, dy) in [(1, 0), (0, 1)] {
            let src = px.clone();
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0.0f32; 3];
                    for d in -r..=r {
                        let sx = (x + d * dx).clamp(0, w - 1) as usize;
                        let sy = (y + d * dy).clamp(0, h - 1) as usize;
                        let p = src[sy * wu + sx];
                        for ch in 0..3 {
                            sum[ch] += p[ch];
                        }
                    }
                    px[y as usize * wu + x as usize] = sum.map(|v| v / (2 * r + 1) as f32);
                }
            }
        }
    }
    let mut out = Canvas::new(w as u32, h as u32);
    for (i, p) in px.iter().enumerate() {
        let [r, g, b] = p.map(|v| v.round() as u8);
        out.fill_rect(
            Rect::new((i % wu) as i32, (i / wu) as i32, 1, 1),
            Color::rgb(r, g, b),
        );
    }
    out
}

#[cfg(test)]
#[test]
fn folded_stripes_are_the_full_blur() {
    for (w, h) in [(132, 132), (133, 300), (300, 181), (950, 60)] {
        assert_eq!(
            blurred_stripes(w, h).pixels,
            blur_stripes(w, h).pixels,
            "{w}x{h}"
        );
    }
}
