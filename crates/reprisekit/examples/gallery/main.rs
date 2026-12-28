//! Draws every reprisekit control into PNGs in `target/`: `cargo run -p reprisekit --example
//! gallery`.
//!
//! - `REPRISE_SCHEME=<name>`: the colour scheme, a name from `schemes::names()` or `all`.
//! - `REPRISE_GALLERY_SCALE=<n>`: only `PAGES` and the parts pages, at scale `n`.
//! - `REPRISE_GALLERY_TEXT_SIZE=<percent>`: only the pages of `GROWN`, at that text size.
//! - `REPRISE_GALLERY_THREADS=<n>`: threads to draw on (default one per CPU).

mod blue_variants;
mod checksums;
#[cfg(test)]
mod clip_test;
mod commandbar;
mod cpwindow;
mod crumbs;
mod dialogs;
mod doctabs;
mod fingerprints;
#[cfg(test)]
mod fit_test;
mod fonts;
mod glass;
mod glass_caption;
mod glass_contrast;
mod glass_controls;
mod glass_panes;
mod glass_shell;
mod interfaces;
mod keys;
mod layout;
mod logon;
mod miniview;
mod mixer;
mod netconnect;
mod notes;
mod page;
mod page_files;
mod page_shell;
mod pagecolumn;
mod paint;
mod parts;
mod pathcomplete;
mod perf;
mod picturebar;
mod popups;
mod power;
mod programs;
mod remote_password;
mod rename;
mod ribbon;
mod sheets;
mod shield;
mod stand_ins;
mod start;
mod taskbar;
mod text_size;
mod tray_pages;
mod views;
mod welcome;
mod widgets;
mod windowing;

use reprisekit::glass::{Mode, Style};
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
use reprisekit::schemes;
use reprisekit::theme::{Color, Theme};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Light and dark, stacked at scale `n`.
fn render_onyx_panes(n: i32) -> Canvas {
    let onyx = reprisekit::glass::Style::Onyx;
    let pages = [
        commandbar::render_in(onyx, n),
        crumbs::render_in(onyx, n),
        glass_panes::render_panes(onyx, n),
    ];
    let w = pages.iter().map(|p| p.width).max().unwrap_or(0);
    let h = pages.iter().map(|p| p.height).sum::<u32>();
    let mut c = Canvas::new(w, h).filled(Color::rgb(0x80, 0x80, 0x80));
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
    ("launcher-windows", keys::launcher_windows),
    ("key-sheet", keys::key_sheet),
    ("glass-panes", glass_panes::render_glass_panes),
    ("power", power::render),
    ("stand-ins", stand_ins::render),
    ("logon", logon::render),
    ("logon-motion", logon::motion::render),
    ("security", logon::security::render),
    ("paint", paint::render),
    ("mixer", mixer::render),
    ("glass-sheet-clock", popups::render_glass_sheet_clock),
    ("breadcrumb", crumbs::render),
    ("glass-cpwindow", |n| cpwindow::render(Style::Glass, n)),
    ("onyx-cpwindow", |n| cpwindow::render(Style::Onyx, n)),
    ("doc-tabs", doctabs::render),
    ("command-bar", commandbar::render),
    ("command-menus", commandbar::render_menus),
    ("ribbon", ribbon::render),
    ("picture-strip", picturebar::render),
    ("rename", rename::render),
    ("netconnect", netconnect::render),
    ("welcome", welcome::render),
    ("remote-password", remote_password::render),
    ("fingerprints", fingerprints::render),
    ("checksums", checksums::render),
    ("mini-view", miniview::render),
    ("page-column", pagecolumn::render),
    ("desk-widgets", widgets::render),
    ("notes", notes::render),
    ("shield", shield::render),
    ("fonts", fonts::render),
    ("calculator", programs::calculator),
    ("charmap", programs::charmap),
    ("colordlg", programs::colordlg),
    ("perf", perf::render),
    ("usage-list", perf::usage_list),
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
    ("path-complete", pathcomplete::render),
    ("run-box", pathcomplete::render_run),
    ("search-terms", pathcomplete::render_terms),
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
    ("ease-of-access", dialogs::render_ease_of_access),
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
    ("blue-variants", blue_variants::render),
    ("blue-variants-dark", blue_variants::render_dark),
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
    pages.chain(parts::pages(n, &at)).collect()
}

fn pages_at_text_size(pct: u32) -> Vec<Page> {
    GROWN.iter().map(|&(name, draw)| named(&format!("{name}-{pct}"), move || draw(pct))).collect()
}

/// The main page in the look's own colours and in each of `schemes`, then every other page.
fn all_pages(schemes: impl Iterator<Item = &'static str>) -> Vec<Page> {
    let own: Page =
        ("reprisekit-gallery".into(), Box::new(|| page::render(&interfaces::classic())));
    let main = schemes.map(|name| {
        named(&slug(name), move || {
            let colors = schemes::scheme(name).unwrap();
            page::render(&Theme { colors, ..interfaces::classic() })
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

/// Opaque diagonal dark and light blue stripes that fade into each other, 48 px apart along x + y.
fn blurred_stripes(w: i32, h: i32) -> Canvas {
    let line = std::array::from_fn::<u32, 48, _>(|k| {
        let t = (k as f64 * std::f64::consts::TAU / 48.0).sin();
        let ch = |mid: f64, amplitude: f64| (mid - amplitude * t) as u8;
        Color::rgb(ch(115.0, 46.0), ch(152.0, 37.0), ch(200.0, 24.0)).argb()
    });
    let mut c = Canvas::new(w as u32, h as u32);
    for (i, px) in c.pixels.iter_mut().enumerate() {
        *px = line[(i % w as usize + i / w as usize) % 48];
    }
    c
}
