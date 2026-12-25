//! Draws every reprisekit control into PNGs in `target/`: `cargo run -p reprisekit --example
//! gallery`.
//!
//! - `REPRISE_SCHEME=<name>`: the colour scheme, a name from `schemes::names()` or `all`.
//! - `REPRISE_GALLERY_SCALE=<n>`: only `PAGES` and the parts pages, at scale `n`.
//! - `REPRISE_GALLERY_TEXT_SIZE=<percent>`: only the pages of `GROWN`, at that text size.
//! - `REPRISE_GALLERY_THREADS=<n>`: threads to draw on (default one per CPU).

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

use reprisekit::glass::{Mode, Style};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::schemes;
use reprisekit::theme::{Color, Theme};
use std::sync::atomic::{AtomicUsize, Ordering};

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
#[path = "gallery/layout.rs"]
mod layout;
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

fn cued(t: Theme) -> Theme {
    Theme { access_keys: true, ..t }
}

/// Light and dark, stacked at scale `n`.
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
    let number = |var| std::env::var(var).ok().map(|v| v.parse::<u32>().expect("a whole number"));
    let pages = if let Some(n) = number("REPRISE_GALLERY_SCALE") {
        pages_at_scale(n.max(1) as i32)
    } else if let Some(pct) = number("REPRISE_GALLERY_TEXT_SIZE") {
        pages_at_text_size(pct)
    } else {
        let wanted = std::env::var("REPRISE_SCHEME").unwrap_or_default();
        let known = wanted.is_empty() || wanted == "all" || schemes::scheme(&wanted).is_some();
        assert!(known, "no scheme {wanted:?}; see schemes::names()");
        all_pages(schemes::names().filter(|name| wanted == "all" || wanted == *name))
    };
    let threads = number("REPRISE_GALLERY_THREADS").map_or_else(
        || std::thread::available_parallelism().map_or(1, |n| n.get()),
        |n| n.max(1) as usize,
    );
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some((name, draw)) = pages.get(next.fetch_add(1, Ordering::Relaxed)) {
                    reprisekit::raster::write_preview(&draw(), &format!("{name}.png"));
                }
            });
        }
    });
}

type Once = fn() -> Canvas;
type At<N> = fn(N) -> Canvas;

/// Drawn at any scale. Each file is `reprisekit-gallery-NAME.png`, or `NAME@2.png` at scale 2.
const PAGES: &[(&str, At<i32>)] = &[
    ("file-dialog-glass", |n| dialogs::render_file_dialog_glass(Style::Glass, n)),
    ("file-dialog-onyx", |n| dialogs::render_file_dialog_glass(Style::Onyx, n)),
    ("tray-arrow-blue-schemes", taskbar::render_tray_arrow_schemes),
    ("tray-drag", taskbar::render_tray_drag),
    ("taskbar-rows", taskbar::render_taskbar_rows),
    ("orb-glow-glass", taskbar::render_orb_glow),
    ("glass-tray", tray_pages::render_glass_tray),
    ("blue-tray", tray_pages::render_blue_tray),
    ("classic-tray", tray_pages::render_classic_tray),
    ("onyx-orb", taskbar::render_onyx_orb),
    ("onyx-preview", glass_shell::render_onyx_preview),
    ("onyx-streaks", glass_shell::render_onyx_streaks),
    ("volume-popup", |n| popups::render_volume_popup(Interface::Classic, n)),
    ("volume-popup-stream-tip", |n| popups::render_volume_popup_stream_tip(Interface::Classic, n)),
    ("volume-popup-meters", |n| popups::render_volume_popup_meters(Interface::Classic, n)),
    ("volume-popup-blue", |n| popups::render_volume_popup(Interface::Blue, n)),
    ("volume-popup-stream-tip-blue", |n| {
        popups::render_volume_popup_stream_tip(Interface::Blue, n)
    }),
    ("volume-popup-meters-blue", |n| popups::render_volume_popup_meters(Interface::Blue, n)),
    ("volume-popup-glass", |n| popups::render_volume_popup(Interface::Glass, n)),
    ("volume-popup-stream-tip-glass", |n| {
        popups::render_volume_popup_stream_tip(Interface::Glass, n)
    }),
    ("volume-popup-meters-glass", |n| popups::render_volume_popup_meters(Interface::Glass, n)),
    ("volume-popup-blurred-glass", popups::render_volume_popup_blurred),
    ("glass-navrow", glass::render_glass_navrow),
    ("onyx-navrow", |n| glass::render_navrow(Style::Onyx, n)),
    ("onyx-panes", render_onyx_panes),
    ("onyx-menu-bands", glass::render_onyx_menu_bands),
    ("glass-bare-captions", glass_caption::render_glass_bare_captions),
    ("calendar-events", popups::render_calendar_events),
    ("device-rows", popups::render_device_rows),
    ("clip-pictures", popups::render_clip_pictures),
    ("launcher-windows", gallery_keys::launcher_windows),
    ("key-sheet", gallery_keys::key_sheet),
    ("glass-panes", glass_panes::render_glass_panes),
    ("power", gallery_power::render),
    ("stand-ins", stand_ins::render),
    ("logon", gallery_logon::render),
    ("logon-motion", gallery_logon::motion::render),
    ("security", gallery_logon::security::render),
    ("paint", gallery_paint::render),
    ("mixer", gallery_mixer::render),
    ("glass-sheet-clock", popups::render_glass_sheet_clock),
    ("breadcrumb", gallery_crumbs::render),
    ("glass-cpwindow", |n| gallery_cpwindow::render(Style::Glass, n)),
    ("onyx-cpwindow", |n| gallery_cpwindow::render(Style::Onyx, n)),
    ("doc-tabs", gallery_doctabs::render),
    ("command-bar", gallery_commandbar::render),
    ("command-menus", gallery_commandbar::render_menus),
    ("ribbon", gallery_ribbon::render),
    ("picture-strip", gallery_picturebar::render),
    ("rename", gallery_rename::render),
    ("netconnect", gallery_netconnect::render),
    ("welcome", gallery_welcome::render),
    ("remote-password", gallery_remote_password::render),
    ("fingerprints", gallery_fingerprints::render),
    ("checksums", gallery_checksums::render),
    ("mini-view", gallery_miniview::render),
    ("page-column", gallery_pagecolumn::render),
    ("desk-widgets", gallery_widgets::render),
    ("notes", gallery_notes::render),
    ("shield", gallery_shield::render),
    ("fonts", gallery_fonts::render),
    ("calculator", gallery_programs::calculator),
    ("charmap", gallery_programs::charmap),
    ("colordlg", gallery_programs::colordlg),
    ("perf", gallery_perf::render),
    ("usage-list", gallery_perf::usage_list),
    ("copy-progress", dialogs::render_copy_progress),
    ("task-progress", taskbar::render_task_progress),
    ("task-attention", taskbar::render_task_attention),
    ("task-fade", taskbar::render_task_fade),
    ("glass-contrast", glass_contrast::render_glass_contrast),
    ("glass-contrast-lit", glass_contrast::render_glass_contrast_lit),
    ("onyx-taskbar", taskbar::render_onyx_taskbar),
    ("termgrid", views::render_termgrid),
    ("filepreview", views::render_file_preview),
    ("imageview", views::render_image_view),
    ("grid-drag", views::render_grid_drag),
    ("drives", views::render_drives),
    ("grouped-views", views::render_grouped_views),
    ("view-note", views::render_view_note),
    ("locate-pointer", views::render_locate_rings),
    ("windowed-dialog", dialogs::render_windowed_dialog),
    ("label-ellipsis", dialogs::render_label_ellipsis),
    ("desktop-labels", popups::render_desktop_labels),
    ("blue-start-menu", |n| start::render_blue_start_panel(n, 100)),
    ("blue-start-menus", start::render_blue_start_menus),
    ("start-menu-edits", start::render_start_menu_edits),
    ("path-complete", gallery_pathcomplete::render),
    ("run-box", gallery_pathcomplete::render_run),
    ("search-terms", gallery_pathcomplete::render_terms),
    ("list-sheet-search", sheets::render_list_sheet_search),
    ("list-sheet-no-match", sheets::render_list_sheet_no_match),
    ("glass-settings-page", |n| sheets::render_glass_settings_page(Style::Glass, n)),
    ("onyx-settings-page", |n| sheets::render_glass_settings_page(Style::Onyx, n)),
    ("start-panel-dark", start::render_start_panel_dark),
    ("onyx-start-panel", |n| start::render_onyx_start_panel(n, Mode::Light)),
    ("glass-launcher-dark", popups::render_glass_launcher_dark),
    ("glass-dialogs", glass::render_glass_dialogs),
    ("balloon-pictures", popups::render_balloon_pictures),
    ("customize-page", sheets::render_customize_page),
    ("glass-notify-light", |n| popups::render_glass_notify(Mode::Light, n)),
    ("glass-notify-dark", |n| popups::render_glass_notify(Mode::Dark, n)),
];

/// Drawn at scale 1 only.
const ONCE: &[(&str, Once)] = &[
    ("file-dialog", dialogs::render_file_dialog),
    ("list-tree", || text_size::render_list_tree(100)),
    ("about-system", || dialogs::render_about_system(100)),
    ("end-session", dialogs::render_end_session),
    ("monitors", dialogs::render_monitors),
    ("location-prompt", dialogs::render_location_prompt),
    ("power-box", dialogs::render_power_box),
    ("font-dialog", || dialogs::render_font_dialog(1)),
    ("font-dialog-2x", || dialogs::render_font_dialog(2)),
    ("print-dialogs", || dialogs::render_print_dialogs(1)),
    ("print-dialogs-2x", || dialogs::render_print_dialogs(2)),
    ("print-preview", || dialogs::render_print_preview(1)),
    ("print-preview-2x", || dialogs::render_print_preview(2)),
    ("favorites", dialogs::render_favorites),
    ("column-pick", dialogs::render_column_pick),
    ("form-scroll", dialogs::render_form_scroll),
    ("wizard-cut-short", dialogs::render_wizard_cut_short),
    ("install-sheet", dialogs::render_install_sheet),
    ("bin-sheet", dialogs::render_bin_sheet),
    ("folder-sheet", dialogs::render_folder_sheet),
    ("import-sheet", dialogs::render_import_sheet),
    ("stats-panel", dialogs::render_stats_panel),
    ("glass", glass::render_glass),
    ("glass-dark", glass::render_glass_dark),
    ("glass-scale2", glass::render_glass_scale2),
    ("glass-contrast-controls", glass_contrast::render_glass_contrast_controls),
    ("show-desktop", views::render_show_desktop),
    ("taskbar-top", taskbar::render_taskbar_top),
    ("taskbar-hidden", taskbar::render_taskbar_hidden),
    ("taskbar-edges", taskbar::render_taskbar_edges),
    ("taskbar-clock-off", taskbar::render_taskbar_clock_off),
    ("taskbar-drag", taskbar::render_taskbar_drag),
    ("taskbar-cells", taskbar::render_taskbar_cells),
    ("taskbar-keys", taskbar::render_taskbar_keys),
    ("quick-more", taskbar::render_quick_more),
    ("tray-arrow", taskbar::render_tray_arrow),
    ("glass-preview", glass_shell::render_glass_preview),
    ("glass-switcher", glass_shell::render_glass_switcher),
    ("overview", windowing::render_overview),
    ("snap-layouts", windowing::render_snap_layouts),
    ("glass-popups", popups::render_glass_popups),
    ("start-panel", || start::render_start_panel(100)),
    ("onyx-start-panel-dark", || start::render_onyx_start_panel(1, Mode::Dark)),
    ("list-sheet", sheets::render_list_sheets),
    ("list-sheet-links", sheets::render_list_sheet_links),
    ("list-sheet-scrolled", sheets::render_long_list_sheets),
    ("now-playing", popups::render_now_playing),
    ("preview-media", popups::render_preview_media),
    ("tray-customize", sheets::render_tray_customize),
    ("system-icons", sheets::render_system_icons),
    ("backgrounds", views::render_backgrounds),
    ("screensavers", views::render_savers),
    ("caption-tabs", || windowing::render_caption_tabs(100)),
    ("blue-variants", gallery_p3::render),
    ("blue-variants-dark", gallery_p3::render_dark),
    ("blue-dark-surfaces", glass::render_blue_dark_surfaces),
    ("file-dialog-blue-dark", dialogs::render_file_dialog_blue_dark),
];

/// Drawn at a text size in percent, which ends the file name.
const GROWN: &[(&str, At<u32>)] = &[
    ("text-size", text_size::render_text_size),
    ("about-system", dialogs::render_about_system),
    ("glass-launcher", popups::render_glass_launcher),
    ("glass-clock-popup", popups::render_glass_clock_popup),
    ("launcher", popups::render_launchers),
    ("caption-tabs", windowing::render_caption_tabs),
    ("popups-text-size", popups::render_popups_text_size),
    ("start-panel", start::render_start_panel),
    ("blue-start-menu", |pct| start::render_blue_start_panel(1, pct)),
    ("menu-icons", text_size::render_menu_icons),
    ("menu-columns", text_size::render_menu_columns),
    ("menu-scroll", text_size::render_menu_scroll),
    ("list-icons", text_size::render_list_icons),
    ("list-tree", text_size::render_list_tree),
    ("taskpane-icons", text_size::render_taskpane_icons),
    ("tree-icons", text_size::render_tree_icons),
    ("trackbars", text_size::render_trackbars),
    ("views-chevrons", text_size::render_views_chevrons),
];

/// A page's file name without `.png`, and what draws it.
type Page = (String, Box<dyn Fn() -> Canvas + Sync>);

fn named(name: &str, draw: impl Fn() -> Canvas + Sync + 'static) -> Page {
    (format!("reprisekit-gallery-{name}"), Box::new(draw))
}

fn pages_at_scale(n: i32) -> Vec<Page> {
    let at = if n == 1 { String::new() } else { format!("@{n}") };
    let pages = PAGES.iter().map(|&(name, draw)| named(&format!("{name}{at}"), move || draw(n)));
    pages.chain(gallery_parts::pages(n, &at)).collect()
}

fn pages_at_text_size(pct: u32) -> Vec<Page> {
    GROWN.iter().map(|&(name, draw)| named(&format!("{name}-{pct}"), move || draw(pct))).collect()
}

/// The main page in the look's own colours and in each of `schemes`, then every other page.
fn all_pages(schemes: impl Iterator<Item = &'static str>) -> Vec<Page> {
    let own: Page =
        ("reprisekit-gallery".into(), Box::new(|| page::render(&cued(interfaces::classic()))));
    let main = schemes.map(|name| {
        named(&slug(name), move || {
            let colors = schemes::scheme(name).unwrap();
            page::render(&Theme { colors, ..cued(interfaces::classic()) })
        })
    });
    let once = ONCE.iter().map(|&(name, draw)| named(name, draw));
    std::iter::once(own).chain(main).chain(pages_at_scale(1)).chain(once).collect()
}

/// `name` as a file-name part: ASCII alphanumerics lowercased, the rest '-'.
fn slug(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect()
}

/// Opaque diagonal light and dark blue stripes, box blurred three times.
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
            if (x + y) / 24 % 2 == 0 { [40.0, 90.0, 160.0] } else { [190.0, 215.0, 240.0] }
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
        out.fill_rect(Rect::new((i % wu) as i32, (i / wu) as i32, 1, 1), Color::rgb(r, g, b));
    }
    out
}

#[cfg(test)]
#[test]
fn folded_stripes_are_the_full_blur() {
    for (w, h) in [(132, 132), (133, 300), (300, 181), (950, 60)] {
        assert_eq!(blurred_stripes(w, h).pixels, blur_stripes(w, h).pixels, "{w}x{h}");
    }
}
