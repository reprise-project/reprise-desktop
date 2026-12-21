use super::glass_controls::{
    render_glass_balloons, render_glass_choices, render_glass_fields, render_glass_lists,
    render_glass_marquees, render_glass_menus, render_glass_open_lists, render_glass_ranges,
    render_glass_scrollbars, render_glass_toolbars, render_glass_wells,
};
use super::glass_shell::{render_glass_frames, render_glass_spots, render_glass_task_rows};
use super::popups::{
    render_glass_flyouts, render_glass_items, render_glass_notify_sheets, render_glass_popup_parts,
};
use super::sheets::render_glass_sheet;
use super::{blurred_stripes, cued};
use crate::interfaces;
use reprisekit::classic::frame::{CaptionButton, Chrome, FrameGeometry, FrameState, Glow};
use reprisekit::controls::{switcher, taskpreview};
use reprisekit::glass::shadow;
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::pointer::Interaction;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, FontConfig, Theme};
use reprisekit::trayart::TrayArt;

/// Glass's frames, taskbars, flyouts and control sheets (each in its own `render_glass_*`), over a box-blurred stripe backdrop standing in for the blurred desktop. Drawn once: Glass has one scheme.
pub fn render_glass() -> Canvas {
    let theme = cued(interfaces::theme_for(Interface::Glass));
    let frames = render_glass_frames();
    let parts = [
        render_glass_task_rows(),
        render_glass_spots(),
        render_glass_choices(&theme),
        render_glass_sheet(&theme),
        render_glass_fields(&theme),
        render_glass_open_lists(&theme),
        render_glass_scrollbars(&theme),
        render_glass_ranges(&theme),
        render_glass_lists(&theme),
        render_glass_wells(&theme),
        render_glass_popup_parts(&theme),
        render_glass_menus(&theme),
        render_glass_marquees(&theme),
        render_glass_balloons(&theme),
        render_glass_notify_sheets(&theme),
        render_glass_flyouts(&theme),
        render_glass_items(&theme),
        render_glass_toolbars(&theme),
        render_glass_materials(reprisekit::glass::Mode::Light),
        render_glass_square_frames(),
        render_glass_client_glass(&theme),
        render_glass_menu_bands(&theme, 1),
        render_glass_toolbar_on_glass(&theme),
        render_glass_peek_sheet(&theme),
        render_glass_opaque_max(),
    ];
    let height = frames.height + parts.iter().map(|p| p.height).sum::<u32>();
    let mut all = Canvas::new(950, height);
    all.blit_canvas(0, 0, &frames);
    let mut y = frames.height as i32;
    for p in &parts {
        all.blit_canvas(0, y, p);
        y += p.height as i32;
    }
    all
}

/// Dark Glass's captions, then the same control rows as [`render_glass`] under the dark scheme, then its Smoked and Molten captions.
pub fn render_glass_dark() -> Canvas {
    let theme = cued(interfaces::theme_with(
        Interface::Glass,
        reprisekit::blue::Variant::default(),
        false,
        &reprisekit::glass::Settings {
            mode: reprisekit::glass::Mode::Dark,
            ..reprisekit::glass::Settings::default()
        },
    ));
    let parts = [
        render_glass_dark_captions(&theme),
        render_glass_client_glass(&theme),
        render_glass_menu_bands(&theme, 1),
        render_glass_toolbar_on_glass(&theme),
        render_glass_dark_bar(&theme),
        render_glass_choices(&theme),
        render_glass_sheet(&theme),
        render_glass_fields(&theme),
        render_glass_open_lists(&theme),
        render_glass_scrollbars(&theme),
        render_glass_ranges(&theme),
        render_glass_lists(&theme),
        render_glass_wells(&theme),
        render_glass_popup_parts(&theme),
        render_glass_menus(&theme),
        render_glass_marquees(&theme),
        render_glass_balloons(&theme),
        render_glass_notify_sheets(&theme),
        render_glass_flyouts(&theme),
        render_glass_items(&theme),
        render_glass_toolbars(&theme),
        render_glass_materials(reprisekit::glass::Mode::Dark),
        render_glass_peek_sheet(&theme),
    ];
    let mut all = Canvas::new(950, parts.iter().map(|p| p.height).sum::<u32>());
    let mut y = 0;
    for p in &parts {
        all.blit_canvas(0, y, p);
        y += p.height as i32;
    }
    all
}

/// Each Blue scheme beside its dark twin, one row per scheme: a property sheet's buttons, group
/// box and tabs, menus, balloons and the tray's notification balloon, light then dark.
pub fn render_blue_dark_surfaces() -> Canvas {
    let rows = reprisekit::blue::Variant::ALL.map(|v| {
        [false, true].map(|dark| {
            let theme = cued(interfaces::blue_theme_in(v, dark));
            [
                render_glass_sheet(&theme),
                render_glass_menus(&theme),
                render_glass_balloons(&theme),
            ]
        })
    });
    let height = |parts: &[Canvas; 3]| parts.iter().map(|p| p.height).sum::<u32>();
    let total = rows.iter().map(|r| height(&r[0])).sum();
    let mut all = Canvas::new(2 * 950, total);
    let mut y0 = 0;
    for columns in &rows {
        for (i, parts) in columns.iter().enumerate() {
            let mut y = y0;
            for p in parts {
                all.blit_canvas(i as i32 * 950, y, p);
                y += p.height as i32;
            }
        }
        y0 += height(&columns[0]) as i32;
    }
    all
}

/// Glass windows at scale 2 over the stripes, 1300x700 device px, then the Start panel and popups ([`glass_popups_at_2`]) and lit and held caption buttons ([`render_glass_scale2_buttons`]).
pub fn render_glass_scale2() -> Canvas {
    use reprisekit::glass::{self, Frame, Material, Settings};
    let rows = [
        Settings::default(),
        Settings {
            frame: Frame::Square,
            ..Settings::default()
        },
        Settings {
            color: glass::swatch("frost").expect("frost is a swatch"),
            intensity: 100,
            ..Settings::default()
        },
        Settings {
            color: glass::swatch("blush").expect("blush is a swatch"),
            intensity: 100,
            material: Material::Molten,
            ..Settings::default()
        },
    ];
    let text = TextRenderer::load(&FontConfig::default());
    let mut c = blurred_stripes(1300, 700 + GLASS_SCALE2_BARS + POPUPS_AT_2);
    glass_scale2_bars(&mut c, &rows, 700);
    glass_popups_at_2(&mut c, 700 + GLASS_SCALE2_BARS, &text);
    for (row, s) in rows.iter().enumerate() {
        let theme = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            s,
        ));
        let caption_text = TextRenderer::load(&theme.look.style().unwrap().caption_text.font());
        let two = theme.scaled(2);
        for (i, active) in [true, false].into_iter().enumerate() {
            let g = FrameGeometry::layout(&theme.metrics, 290, 30, false, Chrome::WINDOW).scaled(2);
            let st = FrameState {
                title: "before.txt - Notepad",
                active,
                maximized: false,
                pressed: None,
                glow: Glow::lit(None),
                icon: None,
                tabbed: false,
            };
            let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
            look::draw_frame(&mut f, &two, &text, &caption_text, &g, &st);
            f.fill_rect(g.client, Color::rgb(0xFF, 0xFF, 0xFF));
            c.blit_over(20 + 640 * i as i32, 20 + 170 * row as i32, &f);
        }
    }
    let buttons = render_glass_scale2_buttons(&rows);
    let mut all = Canvas::new(c.width, c.height + buttons.height);
    all.blit_canvas(0, 0, &c);
    all.blit_canvas(0, c.height as i32, &buttons);
    all
}

/// Caption buttons at scale 2 over the stripes, 1300x480 device px, a row per setting of [`render_glass_scale2`].
fn render_glass_scale2_buttons(rows: &[reprisekit::glass::Settings]) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let mut c = blurred_stripes(1300, 120 * rows.len() as i32);
    for (row, s) in rows.iter().enumerate() {
        let theme = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            s,
        ));
        let caption_text = TextRenderer::load(&theme.look.style().unwrap().caption_text.font());
        let two = theme.scaled(2);
        let state = |glow, pressed| FrameState {
            title: "Notes",
            active: true,
            maximized: false,
            pressed,
            glow: Glow::lit(glow),
            icon: None,
            tabbed: false,
        };
        let y = 12 + 120 * row as i32;
        for (i, st) in [
            state(Some(CaptionButton::Maximize), None),
            state(None, Some(CaptionButton::Close)),
        ]
        .iter()
        .enumerate()
        {
            let g = FrameGeometry::layout(&theme.metrics, 180, 10, false, Chrome::WINDOW).scaled(2);
            let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
            look::draw_frame(&mut f, &two, &text, &caption_text, &g, st);
            f.fill_rect(g.client, Color::rgb(0xFF, 0xFF, 0xFF));
            c.blit_over(20 + 420 * i as i32, y, &f);
        }
        let g =
            FrameGeometry::layout(&theme.metrics, 180, 10, false, Chrome::HELP_DIALOG).scaled(2);
        let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        look::draw_dialog_frame(
            &mut f,
            &two,
            &text,
            &g,
            &state(None, None),
            Interaction::Hot,
        );
        f.fill_rect(g.client, Color::rgb(0xFF, 0xFF, 0xFF));
        c.blit_over(860, y, &f);
    }
    c
}

/// How many rows [`glass_popups_at_2`] draws, 1300 px wide.
const POPUPS_AT_2: i32 = 1960;

/// Glass's Start panel, Alt+Tab panel and task preview at scale 2 in Sky, drawn into `c` from row `y0` down.
fn glass_popups_at_2(c: &mut Canvas, y0: i32, text: &TextRenderer) {
    use reprisekit::startpanel::{self as sp, PlaceRow, ProgramRow, Spot, StartPanel};
    let theme = cued(interfaces::theme_for(Interface::Glass));
    let two = theme.scaled(2);
    let glass = reprisekit::glass::Settings::default();
    let face = interfaces::start_panel_text(&theme);
    let prog = |name: &str| ProgramRow {
        detail: None,
        name: name.into(),
        icon: None,
        jump: false,
        new_pin: false,
    };
    let start = |lit: Spot, keyed: bool| {
        let mut p = StartPanel::new();
        p.pinned = vec![prog("Files"), prog("Terminal")];
        p.frequent = ["Notepad", "Calculator", "Paint"].map(prog).to_vec();
        p.places = ["user", "Documents", "Pictures", "Music", "Computer"]
            .iter()
            .map(|l| PlaceRow {
                label: l.to_string(),
                picture: None,
                rule_before: *l == "Computer",
                submenu: false,
                context: false,
            })
            .collect();
        if keyed {
            p.focus_on(lit);
        } else {
            p.pointer(Some(lit));
        }
        p
    };
    let search = |keys: &[sp::Key]| {
        let mut p = start(Spot::Program(0), false);
        p.pointer(None);
        p.key(sp::Key::Char(reprisekit::textedit::EditKey::Insert(
            "zz".into(),
        )));
        for k in keys {
            p.key(k.clone());
        }
        p
    };
    // At rest, then Shut down under the pointer, keyed and its arrow keyed, then both keyed in Search.
    let panels = [
        start(Spot::Program(1), false),
        start(Spot::Shutdown, false),
        start(Spot::Shutdown, true),
        start(Spot::ShutdownArrow, true),
        search(&[sp::Key::Tab]),
        search(&[sp::Key::Tab, sp::Key::Right]),
    ];
    for (k, p) in panels.iter().enumerate() {
        let l = sp::layout::layout(p).scaled(2);
        let mut panel = Canvas::new(l.canvas.width as u32, l.canvas.height as u32);
        interfaces::draw_start_panel(&mut panel, &two, &glass, &face, p, &l, None, true);
        if k == 0 {
            c.blit_over(20, y0 + 20, &panel);
        } else {
            let o = l.canvas;
            let b = l.rect(Spot::Shutdown).expect("Shut down");
            let a = l.rect(Spot::ShutdownArrow).expect("its arrow half");
            let both = Rect::new(
                b.x - o.x - 20,
                b.y - o.y - 20,
                a.right() - b.x + 40,
                b.height + 40,
            );
            c.blit_over(900, y0 + 20 + (k as i32 - 1) * 150, &panel.copy_rect(both));
        }
    }
    let grid = interfaces::switcher_grid(&theme);
    let l = switcher::SwitcherLayout::thumbnails(3, 1, Rect::new(0, 0, 640, 300), grid).scaled(2);
    let pictures: Vec<Rect> = l
        .wells
        .iter()
        .map(|&w| taskpreview::fit(400, 300, w, 2))
        .collect();
    let stills: Vec<Canvas> = pictures
        .iter()
        .map(|r| {
            let mut s = Canvas::new(r.width as u32, r.height as u32);
            s.fill_rect(s.bounds(), Color::rgb(0xFF, 0xFF, 0xFF));
            s.fill_rect(Rect::new(0, 0, r.width, 12), Color::rgb(0xDD, 0xE6, 0xF2));
            s
        })
        .collect();
    let cells: Vec<switcher::ThumbCell> = pictures
        .iter()
        .zip(&stills)
        .map(|(&r, s)| switcher::ThumbCell {
            icon: None,
            picture: Some(r),
            still: Some(s),
        })
        .collect();
    let a = l.canvas();
    let mut panel = Canvas::new(a.width as u32, a.height as u32);
    interfaces::draw_switcher(
        &mut panel,
        &two,
        text,
        &l,
        "Untitled - Notepad",
        &cells,
        None,
        1,
        Some(2),
    );
    c.blit_over(20, y0 + 1100, &panel);
    let l = taskpreview::TaskPreviewLayout::compute(
        interfaces::task_preview_grid(&theme, &Default::default(), None).with_media(),
        2,
        Rect::new(300, 400, 60, 40),
        Rect::new(0, 0, 640, 400),
        reprisekit::taskbar::Edge::Bottom,
    )
    .scaled(2);
    let cells: Vec<taskpreview::Cell> = ["Untitled - Notepad", "notes.txt - Notepad"]
        .iter()
        .map(|&title| taskpreview::Cell {
            title,
            icon: None,
            active: false,
            picture: None,
        })
        .collect();
    let a = l.canvas();
    let mut panel = Canvas::new(a.width as u32, a.height as u32);
    let players = [None, Some(super::popups::sample_now_playing())];
    let media = taskpreview::Media {
        players: &players,
        lit: Some((
            (1, reprisekit::controls::volumepopup::Transport::PlayPause),
            Interaction::Hot,
        )),
        focus: None,
    };
    interfaces::draw_task_preview(
        &mut panel,
        &two,
        &Default::default(),
        text,
        &l,
        &cells,
        Some(1),
        &media,
    );
    c.blit_over(20, y0 + 1500, &panel);
}

/// How tall [`glass_scale2_bars`] is.
const GLASS_SCALE2_BARS: i32 = 4 * 92 + 90 + 580;

/// Glass taskbars at scale 2 into `c` from row `top`: a 640 px bar per setting in `rows` along the bottom, then 40 px and small bars as columns at least 70 px wide up the left of a 280 px output.
fn glass_scale2_bars(c: &mut Canvas, rows: &[reprisekit::glass::Settings], top: i32) {
    use reprisekit::taskbar::{
        Bands, BarSpan, ClockText, Edge, PagerButton, TaskEntry, TaskRow, TaskbarCounts,
        TaskbarLayout, TaskbarState,
    };
    let text = TextRenderer::load(&FontConfig::default());
    let bar = |c: &mut Canvas, theme: &Theme, edge: Edge, t: i32, length: i32, at: (i32, i32)| {
        let style = theme.look.style().unwrap();
        let shape = theme.taskbar_shape();
        let start_text = TextRenderer::load(&style.start_text.font());
        let clock = ClockText {
            time: text.measure("3:45 PM", false, theme.fonts.size_px),
            date: text.measure("10/04/2026", false, theme.fonts.size_px),
        };
        let counts = TaskbarCounts {
            pager: 2,
            tasks: 4,
            tray: 1,
            show_desktop: true,
            ..TaskbarCounts::default()
        };
        let span = BarSpan {
            edge,
            length,
            thickness: t,
        };
        let mut l = TaskbarLayout::compute_on(
            &theme.metrics,
            &shape,
            span,
            true,
            counts,
            clock,
            Bands::default(),
        );
        l.lay_tasks(&theme.metrics, &shape, &[0, 2, 1, 3], TaskRow::Shared);
        let px = shape.task_icon * 2;
        let task = |title: &str, active: bool, icon: Canvas| TaskEntry {
            title: title.into(),
            active,
            attention: reprisekit::taskbar::Attention::None,
            glow: Some(Color::rgb(0xD0, 0x40, 0x30)),
            icon: Some(icon.into()),
            keep: 0,
        };
        let state = TaskbarState {
            start_pressed: false,
            start_focus: false,
            focus: None,
            start_hot: false,
            start_icon: None,
            orb_glow: 100,
            quick_icons: Vec::new(),
            quick_hot: None,
            quick_pressed: None,
            quick_drop: None,
            tray_drag: None,
            quick_more: Default::default(),
            pager: vec![
                PagerButton::default(),
                PagerButton {
                    current: true,
                    attention: false,
                    occupied: true,
                },
            ],
            pager_hot: None,
            pager_drop: None,
            pager_mark: Default::default(),
            task_hot: Some(3),
            task_pressed: Some(1),
            task_hot_x: Some(12),
            task_spot_fade: None,
            task_shift: Vec::new(),
            task_fade: Vec::new(),
            task_ghosts: Vec::new(),
            task_float: None,
            task_progress: Vec::new(),
            task_badge: Vec::new(),
            show_desktop_hot: true,
            more: Default::default(),
            chevron: Default::default(),
            tasks: vec![
                task(
                    "",
                    false,
                    crate::interfaces::tray_cell(theme, TrayArt::Sharing, px),
                ),
                task(
                    "Command Prompt (2)",
                    false,
                    crate::interfaces::tray_cell(theme, TrayArt::Microphone, px),
                ),
                task(
                    "Untitled - Notepad",
                    true,
                    crate::interfaces::tray_cell(theme, TrayArt::Sharing, px),
                ),
                task(
                    "Pictures (3)",
                    false,
                    crate::interfaces::tray_cell(theme, TrayArt::Microphone, px),
                ),
            ],
            tray_icons: vec![Some(
                crate::interfaces::tray_cell(theme, TrayArt::Sharing, 32).into(),
            )],
            meter: None,
            clock: "3:45 PM".into(),
        };
        let two = theme.scaled(2);
        let l = l.scaled(2);
        let mut canvas = Canvas::new(l.width as u32, l.height as u32);
        look::draw_taskbar(&mut canvas, &two, &text, &start_text, &l, &state);
        c.blit_over(at.0, at.1, &canvas);
    };
    let themes: Vec<Theme> = rows
        .iter()
        .map(|s| {
            cued(interfaces::theme_with(
                Interface::Glass,
                reprisekit::blue::Variant::default(),
                false,
                s,
            ))
        })
        .collect();
    for (i, theme) in themes.iter().enumerate() {
        bar(
            c,
            theme,
            Edge::Bottom,
            40,
            640,
            (10, top + 10 + 92 * i as i32),
        );
    }
    let mut small = themes[0].clone();
    interfaces::small_bar(&mut small, &rows[0]);
    let below = top + 10 + 92 * rows.len() as i32;
    bar(c, &small, Edge::Bottom, 30, 640, (10, below));
    let side = below + 80;
    let clock = text.measure("3:45 PM", false, small.fonts.size_px);
    let wide = |t: &Theme| {
        t.taskbar_shape()
            .side_width(&t.metrics, 0, 1920, clock)
            .max(70)
    };
    let w = wide(&themes[0]);
    bar(c, &themes[0], Edge::Left, w, 280, (10, side));
    bar(
        c,
        &small,
        Edge::Left,
        wide(&small),
        280,
        (10 + 2 * w + 20, side),
    );
}

/// Dark Glass's taskbar over the stripes with two windows lacking icons: each shows the light window glyph.
fn render_glass_dark_bar(theme: &Theme) -> Canvas {
    use reprisekit::taskbar::{TaskEntry, TaskbarCounts, TaskbarLayout, TaskbarState};
    let text = TextRenderer::load(&FontConfig::default());
    let style = theme.look.style().unwrap();
    let start_text = TextRenderer::load(&style.start_text.font());
    let layout = TaskbarLayout::compute(
        &theme.metrics,
        &style.taskbar,
        930,
        true,
        TaskbarCounts {
            tasks: 2,
            ..TaskbarCounts::default()
        },
        text.measure("3:45 PM", false, theme.fonts.size_px),
    );
    let entry = |title: &str, active: bool| TaskEntry {
        title: title.into(),
        active,
        attention: reprisekit::taskbar::Attention::None,
        icon: None,
        glow: None,
        keep: 0,
    };
    let state = TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        tasks: vec![entry("xclock", false), entry("xeyes", true)],
        tray_icons: vec![],
        meter: None,
        clock: "3:45 PM".into(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
    };
    let mut c = blurred_stripes(950, 60);
    let mut bar = Canvas::new(930, layout.height as u32);
    look::draw_taskbar(&mut bar, theme, &text, &start_text, &layout, &state);
    c.blit_over(10, 10, &bar);
    c
}

/// Two restored dark Glass windows over the stripes, 950x80, the focused one first.
fn render_glass_dark_captions(theme: &Theme) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let style = theme.look.style().unwrap();
    let caption_text = TextRenderer::load(&style.caption_text.font());
    let mut c = blurred_stripes(950, 80);
    for (i, active) in [true, false].into_iter().enumerate() {
        let g = FrameGeometry::layout(&theme.metrics, 424, 20, false, Chrome::WINDOW);
        let st = FrameState {
            title: "before.txt - Notepad",
            active,
            maximized: false,
            pressed: None,
            glow: Glow::lit(None),
            icon: None,
            tabbed: false,
        };
        let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        look::draw_frame(&mut f, theme, &text, &caption_text, &g, &st);
        f.fill_rect(g.client, theme.colors.button_face);
        c.blit_canvas(15 + 470 * i as i32, 10, &f);
    }
    c
}

/// Two Glass windows over the stripes and a white window, the focused one first, 950x110, each
/// with Explorer's menu bar across its client's top: the bar clear over the frame's glass, its
/// titles glowing, the client below.
fn render_glass_client_glass(theme: &Theme) -> Canvas {
    use reprisekit::controls::menubar::Bar;
    let text = TextRenderer::load(&FontConfig::default());
    let style = theme.look.style().unwrap();
    let caption_text = TextRenderer::load(&style.caption_text.font());
    let mut c = blurred_stripes(950, 110);
    for x in [115, 585] {
        c.fill_rect(Rect::new(x, 0, 220, 110), Color::rgb(0xFF, 0xFF, 0xFF));
    }
    let bar = Bar::new(vec![
        ("&File", vec![]),
        ("&Edit", vec![]),
        ("&View", vec![]),
        ("F&avorites", vec![]),
    ]);
    for (i, active) in [true, false].into_iter().enumerate() {
        let g = FrameGeometry::layout(&theme.metrics, 424, 50, false, Chrome::WINDOW);
        let themed = Theme {
            active,
            access_keys: false,
            ..theme.clone()
        };
        let mut client = Canvas::new(g.client.width as u32, g.client.height as u32);
        client.fill_rect(client.bounds(), theme.colors.button_face);
        let lay = bar.layout(
            &text,
            theme.fonts.size_px,
            client.bounds(),
            &theme.controls(),
        );
        client.clear_rect(lay.bar);
        bar.draw_titles_on_glass(&mut client, &text, &themed, &lay);
        look::glow_on_glass(&mut client, &themed, lay.bar);
        client.report_glass_top(lay.bar.bottom());
        let g = g.with_glass_top(client.take_glass_top());
        let st = FrameState {
            title: "Documents",
            active,
            maximized: false,
            pressed: None,
            glow: Glow::lit(None),
            icon: None,
            tabbed: false,
        };
        let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        look::draw_frame(&mut f, theme, &text, &caption_text, &g, &st);
        let band = Rect::new(g.client.x, g.client.y, g.client.width, g.glass_top);
        look::draw_client_glass(&mut f, &themed, band, g.client.height, false);
        f.blit_over(g.client.x, g.client.y, &client);
        c.blit_over(15 + 470 * i as i32, 10, &f);
    }
    c
}

/// A program's menu bar in four Glass windows over the stripes and a white window, 950x110 at
/// scale `n` under a theme scaled `n`: a pale band inside the client under the frame's glass,
/// focused at rest, with Edit hot and with View open, then unfocused at rest.
fn render_glass_menu_bands(theme: &Theme, n: i32) -> Canvas {
    use reprisekit::controls::menubar::{self, Title};
    let text = TextRenderer::load(&FontConfig::default());
    let style = theme.look.style().unwrap();
    let caption_text = TextRenderer::load(&style.caption_text.font());
    let mut c = blurred_stripes(950 * n, 110 * n);
    c.fill_rect(
        Rect::new(475 * n, 0, 475 * n, 110 * n),
        Color::rgb(0xFF, 0xFF, 0xFF),
    );
    let titles: Vec<Title> = ["&File", "&Edit", "&View", "&Help"]
        .into_iter()
        .map(Title::new)
        .collect();
    let states = [
        (true, None, None),
        (true, None, Some(1)),
        (true, Some(2), None),
        (false, None, None),
    ];
    for (i, (active, open, hot)) in states.into_iter().enumerate() {
        let g = FrameGeometry::layout(&theme.metrics, 220 * n, 50 * n, false, Chrome::WINDOW);
        let themed = Theme {
            active,
            access_keys: false,
            ..theme.clone()
        };
        let mut client = Canvas::new(g.client.width as u32, g.client.height as u32);
        client.fill_rect(client.bounds(), theme.colors.window);
        let cm = theme.controls();
        let px = theme.fonts.size_px;
        let lay = menubar::Layout::compute(&text, px, client.bounds(), &titles, &cm.menubar.plain);
        let p = themed.paint();
        menubar::draw(
            &mut client,
            &text,
            &p,
            &lay,
            &titles,
            open,
            hot,
            false,
            false,
            px,
        );
        let st = FrameState {
            title: "Notes",
            active,
            maximized: false,
            pressed: None,
            glow: Glow::lit(None),
            icon: None,
            tabbed: false,
        };
        let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        look::draw_frame(&mut f, theme, &text, &caption_text, &g, &st);
        f.blit_over(g.client.x, g.client.y, &client);
        c.blit_over((10 + 235 * i as i32) * n, 10 * n, &f);
    }
    c
}

/// Onyx's menu bar in its windows ([`render_glass_menu_bands`]), light above dark, 950x220 at
/// scale `n`.
pub fn render_onyx_menu_bands(n: i32) -> Canvas {
    let mut c = Canvas::new((950 * n) as u32, (220 * n) as u32);
    for (i, mode) in reprisekit::glass::Mode::ALL.into_iter().enumerate() {
        let theme = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &reprisekit::glass::Settings {
                mode,
                style: reprisekit::glass::Style::Onyx,
                ..reprisekit::glass::Settings::default()
            },
        ))
        .scaled(n);
        c.blit_canvas(0, 110 * n * i as i32, &render_glass_menu_bands(&theme, n));
    }
    c
}

/// Explorer's toolbar strip clear over a client's glass, 950x50: over the stripes, then over a
/// bright backdrop, Back and Forward greyed, Up and Folders live, the label glow under them.
fn render_glass_toolbar_on_glass(theme: &Theme) -> Canvas {
    use reprisekit::controls::toolbar::{self, Item, ToolBar};
    let text = TextRenderer::load(&FontConfig::default());
    let p = theme.paint();
    let ink = look::ink_on_glass(theme).unwrap_or(theme.colors.button_text);
    let icon = || Some(reprisekit::art::icons::COMPUTER.canvas());
    let tb = ToolBar {
        items: vec![
            Item::DropButton {
                id: toolbar::BACK,
                icon: icon(),
                label: Some("Back".into()),
                enabled: false,
            },
            Item::DropButton {
                id: toolbar::FORWARD,
                icon: icon(),
                label: Some(String::new()),
                enabled: false,
            },
            Item::Button {
                id: toolbar::UP,
                icon: icon(),
                label: None,
                enabled: true,
            },
            Item::Separator,
            Item::Button {
                id: toolbar::FOLDERS,
                icon: icon(),
                label: Some("Folders".into()),
                enabled: true,
            },
        ],
        hot: None,
        pressed: None,
        latched: None,
        big: true,
        more_hot: false,
        more_held: false,
    };
    let mut c = blurred_stripes(950, 50);
    c.fill_rect(Rect::new(475, 0, 475, 50), Color::rgb(0xF4, 0xF6, 0xF8));
    for x in [15, 490] {
        let r = Rect::new(0, 0, 440, 40);
        let rects = toolbar::layout(&tb, &text, theme.fonts.size_px, r, &theme.controls());
        let mut strip = Canvas::new(r.width as u32, r.height as u32);
        toolbar::draw_over_glass(
            &mut strip,
            &text,
            &p,
            &tb,
            r,
            &rects,
            ink,
            theme.fonts.size_px,
        );
        look::glow_on_glass(&mut strip, theme, r);
        toolbar::draw_glass_separators(&mut strip, &p, &tb, &rects);
        c.blit_over(x, 5, &strip);
    }
    c
}

/// The nav row's Back and Forward pill, recent places drop and search field over the stripes in
/// each state, light Glass above dark, drawn at scale `n`: 520x(2 x 5 x 36), rows taller with
/// the text. Glass adds light rows in black glass at intensity 0 and red glass at 75.
pub fn render_glass_navrow(n: i32) -> Canvas {
    render_navrow(reprisekit::glass::Style::Glass, n)
}

/// [`render_glass_navrow`] in `style`.
pub fn render_navrow(style: reprisekit::glass::Style, n: i32) -> Canvas {
    use reprisekit::controls::navbuttons::{self, Hit, NavButtons};
    use reprisekit::controls::searchfield::{self, SearchField};
    use reprisekit::textedit::EditKey;
    const ROW: i32 = 36;
    let nav = |back: bool, forward: bool| NavButtons {
        can_back: back,
        can_forward: forward,
        ..NavButtons::default()
    };
    let mut typed = SearchField::default();
    typed.set_cue("Documents");
    let mut cued = typed.clone();
    cued.hot = Some(searchfield::Hit::Field);
    typed.key(EditKey::Insert("report".into()));
    typed.hot = Some(searchfield::Hit::Clear);
    let mut held = typed.clone();
    held.clearing = true;
    let mut rest = SearchField::default();
    rest.set_cue("Documents");
    let rows: [(NavButtons, SearchField, bool); 5] = [
        (nav(false, false), rest.clone(), false),
        (
            NavButtons {
                hot: Some(Hit::Back),
                ..nav(true, false)
            },
            cued,
            false,
        ),
        (
            NavButtons {
                pressed: Some(Hit::Back),
                ..nav(true, true)
            },
            rest.clone(),
            true,
        ),
        (
            NavButtons {
                hot: Some(Hit::Recent),
                ..nav(true, true)
            },
            typed,
            false,
        ),
        (
            NavButtons {
                open: true,
                ..nav(true, false)
            },
            held,
            true,
        ),
    ];
    use reprisekit::glass::{Mode, Settings};
    let plain = |mode| Settings {
        mode,
        style,
        ..Settings::default()
    };
    let coloured = |rgb: [u8; 3], intensity| Settings {
        color: Color::rgb(rgb[0], rgb[1], rgb[2]),
        intensity,
        ..plain(Mode::Light)
    };
    let mut looks = vec![plain(Mode::Light), plain(Mode::Dark)];
    if style == reprisekit::glass::Style::Glass {
        looks.extend([coloured([0, 0, 0], 0), coloured([201, 24, 15], 75)]);
    }
    let u = interfaces::theme_for(Interface::Glass).controls().text;
    let row_h = ROW.max(u.len(22) + 14);
    let h = row_h * (rows.len() * looks.len()) as i32;
    let mut c = blurred_stripes(520 * n, h * n);
    let text = TextRenderer::load(&FontConfig::default());
    for (m, g) in looks.iter().enumerate() {
        let theme =
            interfaces::theme_with(Interface::Glass, Default::default(), false, g).scaled(n);
        let p = theme.paint();
        let px = theme.fonts.size_px;
        for (i, (nb, sf, focused)) in rows.iter().enumerate() {
            let y = row_h * (m * rows.len() + i) as i32;
            let row = Rect::new(4, y, 512, row_h);
            navbuttons::draw(&mut c, &p, nb, &navbuttons::layout(row, theme.text));
            let u = theme.controls().text;
            let field = searchfield::nav_layout(row, u.len(22), u);
            let caret = reprisekit::textedit::Caret::new(*focused, true);
            searchfield::draw_nav(&mut c, &text, &p, sf, field, *focused, caret, px);
        }
    }
    c
}

/// An inactive window, then the glass sheet and the outline a peek draws in its place, over the
/// stripes, 950x150.
fn render_glass_peek_sheet(theme: &Theme) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let caption_text = TextRenderer::load(&theme.look.style().unwrap().caption_text.font());
    let mut c = blurred_stripes(950, 150);
    let g = FrameGeometry::layout(&theme.metrics, 290, 90, false, Chrome::WINDOW);
    let st = FrameState {
        title: "before.txt - Notepad",
        active: false,
        maximized: false,
        pressed: None,
        glow: Glow::lit(None),
        icon: None,
        tabbed: false,
    };
    let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
    look::draw_frame(&mut f, theme, &text, &caption_text, &g, &st);
    f.fill_rect(g.client, Color::rgb(0xFF, 0xFF, 0xFF));
    c.blit_over(15, 10, &f);
    for (x, kind) in [(330, look::Sheet::Glass), (645, look::Sheet::Outline)] {
        let mut sheet = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        let r = sheet.bounds();
        look::draw_sheet(&mut sheet, theme, r, kind);
        c.blit_over(x, 10, &sheet);
    }
    c
}

/// Smoked then Molten windows in `mode` over the stripes, 950x150.
fn render_glass_materials(mode: reprisekit::glass::Mode) -> Canvas {
    use reprisekit::glass::{Material, Settings};
    let text = TextRenderer::load(&FontConfig::default());
    let mut c = blurred_stripes(950, 150);
    for (row, material) in [Material::Smoked, Material::Molten].into_iter().enumerate() {
        let theme = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &Settings {
                mode,
                material,
                ..Settings::default()
            },
        ));
        let style = theme.look.style().unwrap();
        let caption_text = TextRenderer::load(&style.caption_text.font());
        for (i, active) in [true, false].into_iter().enumerate() {
            let g = FrameGeometry::layout(&theme.metrics, 424, 20, false, Chrome::WINDOW);
            let st = FrameState {
                title: "before.txt - Notepad",
                active,
                maximized: false,
                pressed: None,
                glow: Glow::lit(None),
                icon: None,
                tabbed: false,
            };
            let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
            look::draw_frame(&mut f, &theme, &text, &caption_text, &g, &st);
            f.fill_rect(g.client, theme.colors.button_face);
            c.blit_canvas(15 + 470 * i as i32, 10 + 70 * row as i32, &f);
        }
    }
    c
}

/// Glass's Square frame (`[glass] frame = "square"`) over the stripes, 950x980: windows, caption button states, dialogs, dark Glass and an overlong title.
fn render_glass_square_frames() -> Canvas {
    use reprisekit::glass::{self, square};
    let square_settings = |mode| glass::Settings {
        frame: glass::Frame::Square,
        mode,
        ..glass::Settings::default()
    };
    let themes = [glass::Mode::Light, glass::Mode::Dark].map(|m| {
        cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &square_settings(m),
        ))
    });
    let text = TextRenderer::load(&FontConfig::default());
    let caption_text = TextRenderer::load(&themes[0].look.style().unwrap().caption_text.font());
    let mut c = blurred_stripes(950, 980);
    let mut frame = |theme: &Theme,
                     (x, y): (i32, i32),
                     (cw, ch): (i32, i32),
                     chrome: Chrome,
                     help: Option<Interaction>,
                     st: &FrameState| {
        let g = FrameGeometry::layout(&theme.metrics, cw, ch, st.maximized, chrome);
        let r = Rect::new(x, y, g.total.0, g.total.1);
        for (i, p) in shadow::place(r, st.active, st.maximized).iter().enumerate() {
            let piece = square::shadow_piece(st.active, i, 1);
            c.blit_canvas(p.dest.x, p.dest.y, &stretched(&piece, p));
        }
        let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
        if chrome == Chrome::WINDOW {
            look::draw_frame(&mut f, theme, &text, &caption_text, &g, st);
            f.fill_rect(g.client, Color::rgb(0xFF, 0xFF, 0xFF));
        } else {
            look::draw_dialog_frame(
                &mut f,
                theme,
                &text,
                &g,
                st,
                help.unwrap_or(Interaction::Idle),
            );
        }
        c.blit_over(x, y, &f);
    };
    let st = |title: &'static str,
              active: bool,
              maximized: bool,
              hot: Option<CaptionButton>,
              pressed: Option<CaptionButton>| FrameState {
        title,
        active,
        maximized,
        pressed,
        glow: Glow::lit(hot),
        icon: None,
        tabbed: false,
    };
    let [light, dark] = &themes;
    let win = Chrome::WINDOW;
    use CaptionButton::{Close, Maximize, Minimize};
    frame(
        light,
        (15, 15),
        (424, 100),
        win,
        None,
        &st("Notes", true, false, None, None),
    );
    frame(
        light,
        (485, 15),
        (424, 100),
        win,
        None,
        &st("Notes", false, false, None, None),
    );
    frame(
        light,
        (15, 190),
        (910, 60),
        win,
        None,
        &st("Notes", true, true, None, None),
    );
    for (i, b) in [Minimize, Maximize, Close].into_iter().enumerate() {
        let x = 15 + 310 * i as i32;
        let lit = st("Notes", true, false, Some(b), None);
        frame(light, (x, 295), (284, 32), win, None, &lit);
        let held = st("Notes", true, false, None, Some(b));
        frame(light, (x, 395), (284, 32), win, None, &held);
    }
    let unfocused_lit = st("Notes", false, false, Some(Close), None);
    frame(light, (15, 495), (284, 32), win, None, &unfocused_lit);
    let dialog = Chrome::DIALOG;
    for (i, active) in [true, false].into_iter().enumerate() {
        let x = 325 + 310 * i as i32;
        frame(
            light,
            (x, 495),
            (284, 32),
            dialog,
            None,
            &st("Run", active, false, None, None),
        );
    }
    let (idle, hot, held) = (Interaction::Idle, Interaction::Hot, Interaction::Pressed);
    for (i, (active, ptr, close_lit)) in [
        (true, idle, None),
        (true, hot, None),
        (true, held, None),
        (true, idle, Some(Close)),
        (false, idle, None),
    ]
    .into_iter()
    .enumerate()
    {
        let at = (15 + 186 * i as i32, 595);
        let s = st("Run", active, false, close_lit, None);
        frame(light, at, (160, 2), Chrome::HELP_DIALOG, Some(ptr), &s);
    }
    let restore_lit = st("Notes", true, true, Some(Maximize), None);
    frame(light, (15, 670), (450, 40), win, None, &restore_lit);
    let close_held = st("Notes", true, true, None, Some(Close));
    frame(light, (485, 670), (450, 40), win, None, &close_held);
    frame(
        dark,
        (15, 750),
        (424, 60),
        win,
        None,
        &st("Notes", true, false, None, None),
    );
    frame(
        dark,
        (485, 750),
        (424, 60),
        win,
        None,
        &st("Notes", false, false, None, None),
    );
    let long = "A title too long to sit centred in so narrow a window";
    frame(
        light,
        (15, 890),
        (220, 20),
        win,
        None,
        &st(long, true, false, None, None),
    );
    c
}

/// `p.src` of `piece` stretched to `p.dest`'s size, as the scene shows a shadow piece.
pub fn stretched(piece: &Canvas, p: &shadow::Placed) -> Canvas {
    let (d, s) = (p.dest, p.src);
    let mut out = Canvas::new(d.width.max(0) as u32, d.height.max(0) as u32);
    for y in 0..d.height {
        for x in 0..d.width {
            let px = piece.get(s.x + x * s.width / d.width, s.y + y * s.height / d.height);
            out.put_raw(x, y, px);
        }
    }
    out
}

/// Onyx under `opaque_when_maximized` over the stripes, 950x300: a maximized window's frame,
/// focused then not, its navy band under a white title, then the bar over glass and over opaque
/// glass ([`interfaces::opaque_bar`]).
fn render_glass_opaque_max() -> Canvas {
    use reprisekit::glass;
    let g = glass::Settings {
        style: glass::Style::Onyx,
        opaque_when_maximized: true,
        ..glass::Settings::default()
    };
    let mut theme = interfaces::theme_with(
        Interface::Glass,
        reprisekit::blue::Variant::default(),
        false,
        &g,
    );
    interfaces::small_bar(&mut theme, &g);
    let theme = cued(theme);
    let text = TextRenderer::load(&FontConfig::default());
    let caption_text = TextRenderer::load(&theme.look.style().unwrap().caption_text.font());
    let mut c = blurred_stripes(950, 300);
    for (i, active) in [true, false].into_iter().enumerate() {
        let geom = FrameGeometry::layout(&theme.metrics, 930, 60, true, Chrome::WINDOW);
        let mut f = Canvas::new(geom.total.0 as u32, geom.total.1 as u32);
        let st = FrameState {
            title: "Untitled - Notes",
            active,
            maximized: true,
            pressed: None,
            glow: Glow::lit(None),
            icon: None,
            tabbed: false,
        };
        look::draw_frame(&mut f, &theme, &text, &caption_text, &geom, &st);
        f.fill_rect(geom.client, Color::rgb(0xFF, 0xFF, 0xFF));
        c.blit_over(10, 10 + 90 * i as i32, &f);
    }
    let opaque = interfaces::opaque_bar(&theme, &g, true);
    for (i, t) in [&theme, &opaque].into_iter().enumerate() {
        let bar = render_glass_dark_bar(t);
        c.blit_canvas(0, 180 + 60 * i as i32, &bar);
    }
    c
}

/// Glass's dialogs at scale `n`, light over dark, 1290x780: an interior wizard page with the
/// round Back button, a
/// Yes/No/Cancel box and the folder picker, each with its buttons on the band under the content,
/// and a tile list with its second row selected in the item box.
pub fn render_glass_dialogs(n: i32) -> Canvas {
    use reprisekit::controls::tilelist::{self, Entry, TILE_H, Tile, TileList};
    use reprisekit::controls::treeview::{self, Node, TreeView};
    use reprisekit::controls::{browsefolder, form, msgbox, wizard};
    use reprisekit::glass::{Mode, Settings};
    use reprisekit::look::Paint;
    let text = TextRenderer::load(&FontConfig::default());
    let row_h = 390;
    let mut all = Canvas::with_scale(1290, 2 * row_h as u32, n);
    for (k, mode) in [Mode::Light, Mode::Dark].into_iter().enumerate() {
        let g = Settings {
            mode,
            ..Settings::default()
        };
        let base = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &g,
        ));
        let theme = base.scaled(n);
        let (p, px, cs) = (
            Paint {
                s: 1,
                ..theme.paint()
            },
            theme.fonts.size_px,
            &theme.colors,
        );
        let y0 = k as i32 * row_h;
        all.fill_rect(Rect::new(0, y0, 1290, row_h), cs.background);

        let mut wiz = wizard::Wizard::new(
            wizard::Header {
                title: "Searching for devices".into(),
                subtitle: Some("This may take a moment.".into()),
                icon: None,
            },
            vec![],
            false,
            false,
        );
        wiz.arrange(&p);
        let (cw, ch) = wizard::CLIENT;
        let mut c = Canvas::with_scale(cw as u32, ch as u32, n);
        wizard::draw(&mut c, &text, &p, &wiz, true, px);
        all.blit_canvas(10, y0 + 10, &c);

        let f = msgbox::Fields {
            text: "Do you want to save the changes to Untitled?".into(),
            icon: None,
            buttons: vec!["&Yes".into(), "&No".into(), "Cancel".into()],
            default: 0,
            min_text_h: None,
            min_w: 0,
            max_w: 0,
            shield: [false; 3],
        };
        let (w, h) = msgbox::client(&f, &text, px, theme.text);
        let mut c = Canvas::with_scale(w as u32, h as u32, n);
        c.fill_rect(c.bounds(), cs.button_face);
        let built = msgbox::form(&f, &text, px, theme.text);
        form::draw(&mut c, &text, &p, &built, true, px);
        all.blit_canvas(520, y0 + 10, &c);

        let mut list = TileList::new(TILE_H);
        list.entries = vec![
            Entry::Header("Paired".into()),
            Entry::Row(0),
            Entry::Row(1),
            Entry::Row(2),
        ];
        list.select_row(Some(1));
        let rows = [
            ("Headphones", "Connected"),
            ("Keyboard", "Paired"),
            ("Phone", "Not connected"),
        ];
        let r = Rect::new(4, 4, 300, 3 * TILE_H + 31 + 4);
        let mut c = Canvas::with_scale(308, r.height as u32 + 8, n);
        c.fill_rect(c.bounds(), cs.button_face);
        let lay = tilelist::layout(&list, r, &theme.look.controls_at_100());
        tilelist::draw(&mut c, &text, &p, &list, &lay, px, |c, rr, i, sel| {
            let (title, caption) = rows[i];
            let tile = Tile {
                icon: None,
                title,
                tag: "",
                detail: "",
                caption,
                greyed: i == 2,
            };
            tilelist::draw_tile(c, &text, &p, rr, &tile, sel, px, lay.text);
        });
        all.blit_canvas(520, y0 + 140, &c);

        let mut desk = Node::new("Desktop", true);
        desk.expanded = true;
        desk.children = vec![Node::new("Documents", true), Node::new("Stuff", false)];
        let mut tv = TreeView::new(vec![desk], treeview::Style::Picker);
        tv.selected = Some(vec![0, 1]);
        let mut bf = browsefolder::BrowseFolder::new(
            "Pick the folder to extract to.".into(),
            "Extract".into(),
            tv,
        );
        // As a program draws it: text at the 100% px on a canvas at scale `n`.
        let (cm, bpx) = (base.controls(), base.fonts.size_px);
        let (bw, bh) = browsefolder::client(&cm);
        bf.set_size((bw, bh), &text, bpx, &cm);
        let lay = bf.layout(&text, bpx, &cm);
        let mut c = Canvas::with_scale(bw as u32, bh as u32, n);
        bf.draw(&mut c, &text, &p, &lay, bpx);
        all.blit_canvas(960, y0 + 10, &c);
    }
    all
}
