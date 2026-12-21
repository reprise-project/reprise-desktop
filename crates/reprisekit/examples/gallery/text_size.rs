use super::cued;
use crate::interfaces;
use reprisekit::art::viewsicon;
use reprisekit::classic::frame::{Chrome, FrameGeometry, FrameState, Glow};
use reprisekit::controls::form::{self, Control, Item};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::treeview::{self, Node, TreeView};
use reprisekit::controls::{listbox, listview, menubar, msgbox, shellview, toolbar};
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, Theme};

/// A message box over a property sheet (a combo beside a colour button among its controls) over a
/// window's controls (a menu bar with its File menu open, a list view, a tree and a calendar),
/// then a window's and a dialog's frame, in each look, laid out for 100% text and drawn at `pct`;
/// under them each look's taskbar with four windows.
pub fn render_text_size(pct: u32) -> Canvas {
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let themes: Vec<Theme> = looks
        .iter()
        .map(|&i| cued(interfaces::theme_for(i)).with_text_size(pct))
        .collect();
    let u = themes[0].text;
    let notice = msgbox::Fields {
        text: "Reprise cannot find 'zzzzq'.\nCheck the spelling and try again.".into(),
        icon: None,
        buttons: vec!["OK".into(), "Cancel".into()],
        default: 0,
        min_text_h: None,
        min_w: 0,
        max_w: 0,
        shield: [false; 3],
    };
    let page = || {
        form::Form::new(vec![
            Item::group("g", Rect::new(14, 38, 262, 94), "Options"),
            Item::label_at("nl", 24, 58, 60, "&Name:"),
            Item::edit("name", Rect::new(84, 54, 180, 21), "Reprise", true),
            Item::check("c", 24, 84, "&Show the clock").checked(true),
            Item::radio("r1", 24, 104, "&Small icons", "size").checked(true),
            Item::radio("r2", 138, 104, "&Large icons", "size"),
            Item::label_at("sl", 14, 146, 60, "&Size:"),
            Item::combo("size", 84, 142, 110, &["Small", "Medium", "Large"], 3),
            Item::new(
                "color",
                Rect::new(200, 142, 75, 21),
                Control::Color(reprisekit::controls::colorbutton::ColorButton::new(
                    Color::rgb(58, 110, 165),
                    Vec::new(),
                )),
            ),
            Item::new(
                "list",
                Rect::new(14, 172, 262, 3 * listbox::ROW_H + 4),
                Control::ListBox {
                    list: listbox::ListBox::new(
                        vec!["Clock".into(), "Volume".into(), "Network".into()],
                        Some(0),
                    ),
                    icons: Vec::new(),
                },
            ),
        ])
    };
    let sheet_size = (290, 270);
    let (sw, sh) = u.size(sheet_size);
    let base_px = Theme::default().fonts.size_px;
    let text0 = TextRenderer::load(&themes[0].fonts);
    let (mw, mh) = u.size(msgbox::client(&notice, &text0, u.px(base_px), u));
    let col = sw.max(mw) + 10;
    let (cw, ch) = u.size(TEXT_SIZE_CONTROLS);
    let (pw, ph) = u.size(TEXT_SIZE_PANES);
    let (vw, vh) = u.size(TEXT_SIZE_VIEWS);
    let col = col.max(cw + 10).max(pw + 10).max(vw + 10);
    let fh = themes
        .iter()
        .map(|t| {
            FrameGeometry::layout(&t.metrics, 100, 20, false, Chrome::WINDOW)
                .total
                .1
        })
        .max()
        .unwrap_or(0);
    let bars_top = mh + sh + ch + ph + vh + 2 * fh + 80;
    let bar_h = themes
        .iter()
        .map(|t| t.metrics.taskbar_height)
        .max()
        .unwrap_or(0);
    let mut c = Canvas::new(
        (themes.len() as i32 * col + 10) as u32,
        (bars_top + themes.len() as i32 * (bar_h + 10)) as u32,
    );
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (i, theme) in themes.iter().enumerate() {
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let x = 10 + i as i32 * col;
        let (bw, bh) = u.size(msgbox::client(&notice, &text, px, u));
        let mut box_c = Canvas::new(bw as u32, bh as u32);
        box_c.fill_rect(box_c.bounds(), theme.colors.button_face);
        let f = msgbox::form(&notice, &text, px, u);
        form::draw(&mut box_c, &text, &theme.paint(), &f, true, px);
        c.blit_canvas(x, 10, &box_c);
        let sheet = PropSheet::new(&["General"], vec![page()], sheet_size);
        let mut sheet_c = Canvas::new(sw as u32, sh as u32);
        sheet_c.fill_rect(sheet_c.bounds(), theme.colors.button_face);
        propsheet::draw(&mut sheet_c, &text, &theme.paint(), &sheet, true, px);
        c.blit_canvas(x, mh + 20, &sheet_c);
        c.blit_canvas(x, mh + sh + 30, &text_size_controls(theme, &text));
        c.blit_canvas(x, mh + sh + ch + 40, &text_size_panes(theme, &text));
        c.blit_canvas(x, mh + sh + ch + ph + 50, &text_size_views(theme, &text));
        let caption_text = theme.look.style().map_or_else(
            || TextRenderer::load(&theme.fonts),
            |st| TextRenderer::load(&st.caption_text.font()),
        );
        let top = mh + sh + ch + ph + vh + 60;
        for (row, chrome) in [Chrome::WINDOW, Chrome::HELP_DIALOG]
            .into_iter()
            .enumerate()
        {
            let g = FrameGeometry::layout(&theme.metrics, col - 10, 20, false, chrome)
                .translated(-x, -(top + row as i32 * (fh + 10)));
            let st = FrameState {
                title: "Notes",
                active: true,
                maximized: false,
                pressed: None,
                glow: Glow::lit(None),
                icon: None,
                tabbed: false,
            };
            look::draw_frame(&mut c, theme, &text, &caption_text, &g, &st);
            c.fill_rect(g.client, theme.colors.window);
        }
        let bar = text_size_taskbar(theme, &text, c.width as i32 - 20);
        c.blit_canvas(10, bars_top + i as i32 * (bar_h + 10), &bar);
    }
    c
}

/// `theme`'s taskbar `width` px wide with four windows, their buttons as wide as its text size
/// lets them grow.
fn text_size_taskbar(theme: &Theme, text: &TextRenderer, width: i32) -> Canvas {
    use reprisekit::taskbar::{Attention, TaskEntry, TaskbarCounts, TaskbarLayout, TaskbarState};
    let start_text = theme.look.style().map_or_else(
        || TextRenderer::load(&theme.fonts),
        |st| TextRenderer::load(&st.start_text.font()),
    );
    let counts = TaskbarCounts {
        tasks: 4,
        tray: 1,
        ..TaskbarCounts::default()
    };
    let clock_w = text.measure("3:45 PM", false, theme.fonts.size_px);
    let shape = theme.taskbar_shape();
    let layout = TaskbarLayout::compute(&theme.metrics, &shape, width, true, counts, clock_w);
    let titles = [
        "Reprise Settings",
        "Sounds and Audio",
        "Date and Time",
        "Notepad",
    ];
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
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: titles
            .iter()
            .map(|t| TaskEntry {
                title: (*t).into(),
                active: *t == "Notepad",
                attention: Attention::None,
                icon: None,
                glow: None,
                keep: 0,
            })
            .collect(),
        tray_icons: vec![None],
        meter: None,
        clock: "3:45 PM".into(),
    };
    let mut c = Canvas::new(layout.width as u32, layout.height as u32);
    look::draw_taskbar(&mut c, theme, text, &start_text, &layout, &state);
    c
}

/// The shell views' panel in `render_text_size`, 100% px.
const TEXT_SIZE_VIEWS: (i32, i32) = (700, 250);

/// Explorer's big toolbar over the shell view in Icons, grouped Tiles and Thumbnails, laid out
/// with `theme`'s controls grown by its text.
fn text_size_views(theme: &Theme, text: &TextRenderer) -> Canvas {
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let u = theme.text;
    let (w, h) = u.size(TEXT_SIZE_VIEWS);
    let mut c = Canvas::new(w as u32, h as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    let p = theme.paint();
    let labelled = |id, label: &str| toolbar::Item::DropButton {
        id,
        icon: None,
        label: Some(label.into()),
        enabled: true,
    };
    let tb = toolbar::ToolBar {
        items: vec![
            labelled(toolbar::BACK, "Back"),
            toolbar::Item::Separator,
            toolbar::Item::Button {
                id: toolbar::FOLDERS,
                icon: None,
                label: Some("Folders".into()),
                enabled: true,
            },
            toolbar::Item::DropButton {
                id: toolbar::VIEWS,
                icon: Some(viewsicon::draw24_grown(toolbar::big_icon(u), 1)),
                label: None,
                enabled: true,
            },
        ],
        hot: None,
        pressed: None,
        latched: Some(2),
        big: true,
        more_hot: false,
        more_held: false,
    };
    let strip = Rect::new(0, 0, w, toolbar::height(true, &cm));
    let rects = toolbar::layout(&tb, text, px, strip, &cm);
    toolbar::draw(&mut c, text, &p, &tb, strip, &rects, px);
    let views = [
        (shellview::Mode::Icons, false),
        (shellview::Mode::Tiles, true),
        (shellview::Mode::Thumbnails, false),
    ];
    let vw = (w - 4 * 4) / 3;
    for (i, (mode, grouped)) in views.into_iter().enumerate() {
        let sv = shellview::sample(mode, grouped);
        let r = Rect::new(
            4 + i as i32 * (vw + 4),
            strip.bottom() + 4,
            vw,
            h - strip.bottom() - 8,
        );
        let lay = shellview::layout(&sv, r, &cm);
        shellview::draw(&mut c, text, &p, &sv, &lay, None, px);
    }
    c
}

/// The panes' panel in `render_text_size`, 100% px.
const TEXT_SIZE_PANES: (i32, i32) = (600, 330);

/// A grouped tile list over a task pane, beside a mixer, laid out with `theme`'s controls grown by
/// its text.
fn text_size_panes(theme: &Theme, text: &TextRenderer) -> Canvas {
    use reprisekit::controls::mixer;
    use reprisekit::controls::taskpane::{self, Row, Section, TaskPane};
    use reprisekit::controls::tilelist::{self, Entry, TILE_H, Tile, TileList};
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let u = theme.text;
    let (w, h) = u.size(TEXT_SIZE_PANES);
    let mut c = Canvas::new(w as u32, h as u32);
    let cs = &theme.colors;
    c.fill_rect(c.bounds(), cs.button_face);
    let p = theme.paint();
    let mut list = TileList::new(TILE_H);
    list.entries = vec![Entry::Header("Audio".into()), Entry::Row(0), Entry::Row(1)];
    list.select_row(Some(1));
    let lr = Rect::new(4, 4, u.len(220), u.len(31 + 2 * TILE_H + 4));
    let lay = tilelist::layout(&list, lr, &cm);
    let rows = [
        ("Headphones", "Connected", "80%"),
        ("Speaker", "Not connected", ""),
    ];
    tilelist::draw(&mut c, text, &p, &list, &lay, px, |c, rr, i, sel| {
        let (title, caption, tag) = rows[i];
        let tile = Tile {
            icon: None,
            title,
            tag,
            detail: "",
            caption,
            greyed: false,
        };
        tilelist::draw_tile(c, text, &p, rr, &tile, sel, px, lay.text);
    });
    let tp = TaskPane {
        sections: vec![
            Section::links(
                "Network Tasks",
                vec![Row::new("View available networks", None)],
            ),
            Section::lines("Details", vec![("Local Area Connection".into(), true)]),
        ],
        ..Default::default()
    };
    let pr = Rect::new(4, lr.bottom() + 6, u.len(220), h - lr.bottom() - 10);
    let pl = taskpane::layout(&tp, text, px, pr, &cm);
    taskpane::draw(&mut c, text, &p, &tp, &pl, px);
    let line = |key: &str, volume, check| mixer::Line {
        key: key.into(),
        title: key.into(),
        volume,
        balance: Some(10),
        check,
        checked: false,
        live: true,
        boost: false,
        output: None,
    };
    let m = mixer::Mixer::new(
        &[
            line("Volume Control", 42, mixer::Check::MuteAll),
            line("Firefox", 48, mixer::Check::Mute),
        ],
        true,
    );
    let (mw, mh) = m.size(theme);
    let body = Rect::new(lr.right() + 8, 4, mw, mh);
    let ml = mixer::layout(&m, theme, text, body);
    mixer::draw(&mut c, theme, text, &m, &ml);
    c
}

/// The window controls' panel in `render_text_size`, 100% px.
const TEXT_SIZE_CONTROLS: (i32, i32) = (420, 330);

/// A menu bar with its File menu open over a grouped list view, a tree and a calendar, laid out
/// with `theme`'s controls grown by its text.
fn text_size_controls(theme: &Theme, text: &TextRenderer) -> Canvas {
    use reprisekit::controls::calendar;
    use reprisekit::controls::menubar::Bar;
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let u = theme.text;
    let (w, h) = u.size(TEXT_SIZE_CONTROLS);
    let mut c = Canvas::new(w as u32, h as u32);
    let cs = &theme.colors;
    c.fill_rect(c.bounds(), cs.button_face);
    let p = theme.paint();
    let mut lv = listview::sample();
    lv.edit = None;
    lv.groups = vec![listview::Group {
        title: "Documents".into(),
        first: 2,
    }];
    let top = menubar::bar_h(&cm);
    let lr = Rect::new(4, top + 4, w - 8, u.len(130));
    listview::draw(
        &mut c,
        text,
        &p,
        &lv,
        &listview::layout(&lv, lr, &cm),
        None,
        px,
    );
    let mut docs = Node::new("My Documents", true);
    docs.expanded = true;
    docs.children = vec![Node::new("Letters", false), Node::new("Photos", true)];
    let mut tv = TreeView::new(
        vec![docs, Node::new("Recycle Bin", false)],
        treeview::Style::Classic,
    );
    tv.selected = Some(vec![0, 1]);
    let tr = Rect::new(4, lr.bottom() + 6, u.len(190), u.len(130));
    let tl = treeview::layout(&tv, text, px, tr, &cm);
    treeview::draw(&mut c, text, &p, &tv, &tl, None, px);
    let mut cal = calendar::Calendar::new(2026, 9, Some(24), 0);
    cal.today = Some((2026, 9, 3));
    let (gw, gh) = calendar::size(&cm);
    let gl = calendar::layout(Rect::new(tr.right() + 8, tr.y, gw, gh), &cm);
    calendar::draw(&mut c, text, &p, &cal, &gl, false, None, px);
    let mut bar = Bar::new(vec![
        (
            "&File",
            vec![
                MenuItem::item("&New"),
                MenuItem::item("&Open..."),
                MenuItem::Separator,
                MenuItem::item("E&xit"),
            ],
        ),
        ("&Edit", vec![MenuItem::item("&Undo")]),
        ("&View", vec![MenuItem::item("&Status Bar")]),
    ]);
    let lay = bar.layout(text, px, Rect::new(0, 0, w, h), &cm);
    bar.open_title(0, &lay, text, theme, px, true);
    bar.underline = true;
    bar.draw(&mut c, text, theme, &lay);
    c
}

/// A Start submenu and a context menu with icons in each look, a look a row, at `pct` text and
/// at scale 1 and 2: the icon column grows with the text.
pub fn render_menu_icons(pct: u32) -> Canvas {
    use reprisekit::controls::menu::{ContextBitmaps, MenuLayout, MenuStyle, draw_menu_at};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let (cell_w, cell_h) = (330, 160);
    let mut c = Canvas::new(
        (6 * cell_w) as u32,
        (looks.len() as i32 * cell_h * 2) as u32,
    );
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (row, &look) in looks.iter().enumerate() {
        let base = interfaces::theme_for(look).with_text_size(pct);
        let text = TextRenderer::load(&base.fonts);
        let styles = [
            MenuStyle::submenu(&base),
            MenuStyle::context(&base, ContextBitmaps::Icons),
        ];
        for (k, style) in styles.into_iter().enumerate() {
            for (j, s) in [1, 2].into_iter().enumerate() {
                let square = |rgb: Color| {
                    let px = style.icon_px() * s;
                    let mut i = Canvas::new(px as u32, px as u32);
                    i.fill_rect(Rect::new(s, s, px - 2 * s, px - 2 * s), rgb);
                    i
                };
                let folder = Color::rgb(230, 200, 90);
                let program = Color::rgb(40, 120, 220);
                let items = [
                    MenuItem::entry("Accessories")
                        .icon(Some(square(folder)))
                        .submenu(true),
                    MenuItem::entry("Calculator").icon(Some(square(program))),
                    MenuItem::Separator,
                    MenuItem::entry("Notepad").icon(Some(square(program))),
                ];
                let style = style.fit(&text, &items, base.fonts.size_px, cell_w - 20);
                let l = MenuLayout::compute_styled(&style, &items, usize::MAX).scaled(s);
                let at = (
                    (3 * k + j) as i32 * cell_w + 10,
                    row as i32 * cell_h * 2 + 10,
                );
                let theme = base.scaled(s);
                let text = text.for_output(s);
                draw_menu_at(&mut c, at, &theme, text, &l, &items, Some(1), "", false);
            }
        }
    }
    c
}

/// Twenty program folders in a Start submenu wrapped into columns to fit a 720x410 work area, in
/// each look, a look a row, at `pct` text and at scale 1, the second column's fourth row lit.
pub fn render_menu_columns(pct: u32) -> Canvas {
    use reprisekit::controls::menu::{MenuStyle, draw_menu_at};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let room = (720, 410);
    let mut c = Canvas::new(
        (room.0 + 20) as u32,
        (looks.len() as i32 * (room.1 + 10) + 10) as u32,
    );
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (row, &look) in looks.iter().enumerate() {
        let theme = interfaces::theme_for(look).with_text_size(pct);
        let text = TextRenderer::load(&theme.fonts);
        let style = MenuStyle::submenu(&theme);
        let px = style.icon_px();
        let mut folder = Canvas::new(px as u32, px as u32);
        folder.fill_rect(Rect::new(1, 1, px - 2, px - 2), Color::rgb(230, 200, 90));
        let items: Vec<MenuItem> = (0..20)
            .map(|i| {
                MenuItem::entry(format!("Folder {i}"))
                    .icon(Some(folder.clone()))
                    .submenu(true)
            })
            .collect();
        let l = style.layout_within(&text, &items, theme.fonts.size_px, room);
        let lit = Some((l.rows_per_column + 3).min(items.len() - 1));
        let at = (10, row as i32 * (room.1 + 10) + 10);
        draw_menu_at(&mut c, at, &theme, &text, &l, &items, lit, "", false);
    }
    c
}

/// Sixty long-named programs in a Start submenu too wide for columns in a 720x410 work area, so
/// it scrolls in one column, in each look, a look a column, at `pct` text and at scale 1: scrolled
/// to its twentieth row, the row under the top arrow lit.
pub fn render_menu_scroll(pct: u32) -> Canvas {
    use reprisekit::controls::menu::{MenuStyle, draw_menu_at};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let room = (720, 410);
    let mut x = 10;
    let mut drawn = Vec::new();
    for &look in &looks {
        let theme = interfaces::theme_for(look).with_text_size(pct);
        let text = TextRenderer::load(&theme.fonts);
        let style = MenuStyle::submenu(&theme);
        let px = style.icon_px();
        let mut icon = Canvas::new(px as u32, px as u32);
        icon.fill_rect(Rect::new(1, 1, px - 2, px - 2), Color::rgb(60, 60, 60));
        let items: Vec<MenuItem> = (1..=60)
            .map(|i| {
                MenuItem::entry(format!("Test Program Number {i:02} With A Long Name"))
                    .icon(Some(icon.clone()))
            })
            .collect();
        let mut l = style.layout_within(&text, &items, theme.fonts.size_px, room);
        l.scroll_to(20);
        let lit = l.scroll.map(|sc| sc.first);
        drawn.push((x, theme, text, l, items, lit));
        x += drawn.last().map_or(0, |d| d.3.width) + 10;
    }
    let mut c = Canvas::new(x as u32, (room.1 + 20) as u32);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (x, theme, text, l, items, lit) in &drawn {
        draw_menu_at(&mut c, (*x, 10), theme, text, l, items, *lit, "", false);
    }
    c
}

/// A list box with icons, one with check boxes and icons, and a checked one with its detail in a
/// right column, in each look, a look a row, at `pct` text and at scale 1 and 2: the icon column
/// grows with the text.
pub fn render_list_icons(pct: u32) -> Canvas {
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let (cell_w, cell_h) = (480, 140);
    let mut c = Canvas::new((6 * cell_w) as u32, (looks.len() as i32 * cell_h) as u32);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (row, &look) in looks.iter().enumerate() {
        let base = interfaces::theme_for(look).with_text_size(pct);
        let text = TextRenderer::load(&base.fonts);
        let cm = base.controls();
        for (k, (checked, right)) in [(false, false), (true, false), (true, true)]
            .into_iter()
            .enumerate()
        {
            let mut lb = listbox::ListBox::new(
                vec!["Calculator".into(), "Notepad".into(), "Paint".into()],
                Some(1),
            );
            lb.detail = vec![String::new(), "~/Documents".into(), String::new()];
            if checked {
                lb.checks = vec![true, false, true];
            }
            if right {
                lb.detail = ["1.24 MB", "340 KB", "0 bytes"].map(String::from).to_vec();
                lb.greyed = vec![false, false, true];
                lb.greyed_unavailable = true;
                lb.detail_right = true;
            }
            let frame = Rect::new(0, 0, base.text.len(220), 3 * cm.list_row + 4);
            let lay = listbox::layout(&lb, frame, &cm);
            for (j, s) in [1, 2].into_iter().enumerate() {
                let px = lay.icon * s;
                let mut icon = Canvas::new(px as u32, px as u32);
                icon.fill_rect(
                    Rect::new(s, s, px - 2 * s, px - 2 * s),
                    Color::rgb(40, 120, 220),
                );
                let theme = base.scaled(s);
                let mut list = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                let icons = vec![Some(icon); 3];
                let font = theme.fonts.size_px;
                let text = text.for_output(s);
                listbox::draw(
                    &mut list,
                    text,
                    &theme.paint(),
                    &lb,
                    &lay,
                    &icons,
                    None,
                    font,
                );
                let x = (2 * k + j) as i32 * cell_w + 10;
                c.blit_canvas(x, row as i32 * cell_h + 10, &list);
            }
        }
    }
    c
}

/// The list view's tree sample with an icon per row in each look, a look a row, at `pct` text
/// and at scale 1 and 2.
pub fn render_list_tree(pct: u32) -> Canvas {
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let frame = |cm: &ControlMetrics| {
        let h = cm.list_header + 6 * cm.text.len(listview::ROW_H) + 4;
        Rect::new(0, 0, cm.text.len(300), h)
    };
    let most = (looks.iter())
        .map(|&i| frame(&interfaces::theme_for(i).with_text_size(pct).controls()))
        .fold(Rect::new(0, 0, 0, 0), |a, f| a.union(&f));
    let (cell_w, cell_h) = (most.width + 20, 2 * most.height + 20);
    let mut c = Canvas::new((3 * cell_w) as u32, (looks.len() as i32 * cell_h) as u32);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (row, &look) in looks.iter().enumerate() {
        let base = interfaces::theme_for(look).with_text_size(pct);
        let cm = base.controls();
        let frame = frame(&cm);
        let text = TextRenderer::load(&base.fonts);
        for (x, s) in [(10, 1), (10 + cell_w, 2)] {
            let n = listview::ICON_PX * s;
            let mut icon = Canvas::new(n as u32, n as u32);
            icon.fill_rect(
                Rect::new(s, s, n - 2 * s, n - 2 * s),
                Color::rgb(40, 120, 220),
            );
            let icon = std::rc::Rc::new(icon);
            let mut lv = listview::tree_sample();
            for (r, _) in lv.rows.iter_mut() {
                r.icon = Some(icon.clone());
            }
            let lay = listview::layout(&lv, frame, &cm);
            let theme = base.scaled(s);
            let mut list = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
            let text = text.for_output(s);
            let px = theme.fonts.size_px;
            listview::draw(&mut list, text, &theme.paint(), &lv, &lay, None, px);
            c.blit_canvas(x, row as i32 * cell_h + 10, &list);
        }
    }
    c
}

/// A task pane's links with icons in each look, a look a row, at `pct` text and at scale 1 and 2:
/// the icon column grows with the text.
pub fn render_taskpane_icons(pct: u32) -> Canvas {
    use reprisekit::controls::taskpane::{self, Row, Section, TaskPane};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let (cell_w, cell_h) = (440, 300);
    let mut c = Canvas::new(
        (3 * cell_w) as u32,
        (looks.len() as i32 * cell_h * 2) as u32,
    );
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (row, &look) in looks.iter().enumerate() {
        let base = interfaces::theme_for(look).with_text_size(pct);
        let text = TextRenderer::load(&base.fonts);
        let (px, u) = (base.fonts.size_px, base.text);
        let icon = taskpane::icon_px(u);
        for (j, s) in [1, 2].into_iter().enumerate() {
            let square = |rgb: Color| {
                let n = icon * s;
                let mut i = Canvas::new(n as u32, n as u32);
                i.fill_rect(Rect::new(s, s, n - 2 * s, n - 2 * s), rgb);
                Some(i)
            };
            let folder = Color::rgb(230, 200, 90);
            let web = Color::rgb(40, 120, 220);
            let tp = TaskPane {
                sections: vec![
                    Section::links(
                        "File and Folder Tasks",
                        vec![
                            Row::new("Make a new folder", square(folder)),
                            Row::new("Publish this folder to the Web", square(web)),
                        ],
                    ),
                    Section::links("Other Places", vec![Row::new("Desktop", square(web))]),
                ],
                ..Default::default()
            };
            let r = Rect::new(0, 0, u.len(200), cell_h - 20);
            let lay = taskpane::layout(&tp, &text, px, r, &base.controls());
            let theme = base.scaled(s);
            let mut pane = Canvas::new((r.width * s) as u32, (r.height * s) as u32);
            let text = text.for_output(s);
            taskpane::draw(&mut pane, text, &theme.paint(), &tp, &lay, px * s as u32);
            let at = (j as i32 * cell_w + 10, row as i32 * cell_h * 2 + 10);
            c.blit_canvas(at.0, at.1, &pane);
        }
    }
    c
}

/// A Start menu tree, an Open With list and a list view of programs, each with icons, in each
/// look, a look a row, at `pct` text and at scale 1 and 2: the icon columns grow with the text.
pub fn render_tree_icons(pct: u32) -> Canvas {
    use reprisekit::controls::grouplist::{self, GroupList, Row};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let mut drawn: Vec<Vec<Canvas>> = Vec::new();
    let icon = |px: i32, s: i32| {
        let px = px * s;
        let mut icon = Canvas::new(px as u32, px as u32);
        icon.fill_rect(
            Rect::new(s, s, px - 2 * s, px - 2 * s),
            Color::rgb(40, 120, 220),
        );
        icon
    };
    for &look in &looks {
        let base = interfaces::theme_for(look).with_text_size(pct);
        let text = TextRenderer::load(&base.fonts);
        let cm = base.controls();
        let mut parts = Vec::new();
        for s in [1, 2] {
            let theme = base.scaled(s);
            let font = theme.fonts.size_px;
            let text = text.for_output(s);
            let px = treeview::icon_px(cm.text);
            let node = |label: &str, kids: Vec<Node>| Node {
                icon: Some(icon(px, s)),
                has_children: !kids.is_empty(),
                expanded: !kids.is_empty(),
                children: kids,
                ..Node::new(label, false)
            };
            let programs = node(
                "Programs",
                vec![node("Notepad", vec![]), node("Paint", vec![])],
            );
            let mut tv = TreeView::new(
                vec![node("Start Menu", vec![programs, node("Terminal", vec![])])],
                treeview::Style::Classic,
            );
            tv.selected = Some(vec![0, 0, 1]);
            let frame = Rect::new(0, 0, base.text.len(200), 5 * tv.row_h(&cm) + 4);
            let lay = treeview::layout_without_text(&tv, frame, &cm);
            let mut tree = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
            treeview::draw(&mut tree, text, &theme.paint(), &tv, &lay, None, font);
            parts.push(tree);

            let rows = vec![
                Row::Group("Recommended Programs:".into()),
                Row::Item {
                    name: "Notepad".into(),
                    data: (),
                },
                Row::Group("Other Programs:".into()),
                Row::Item {
                    name: "Paint".into(),
                    data: (),
                },
            ];
            let list = GroupList::new(rows);
            let frame = Rect::new(
                0,
                0,
                base.text.len(220),
                4 * cm.text.len(grouplist::ROW_H) + 4,
            );
            let lay = grouplist::layout(&list, frame, &cm);
            let art = icon(grouplist::icon_px(cm.text), s);
            let icons = vec![Some(&art); 4];
            let mut gl = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
            let shown = grouplist::Shown::Focused;
            grouplist::draw(
                &mut gl,
                text,
                &theme.paint(),
                &list,
                &lay,
                &icons,
                shown,
                font,
            );
            parts.push(gl);

            let art = std::rc::Rc::new(icon(listview::icon_px(cm.text), s));
            let rows = ["Notepad", "Paint", "Terminal"].map(|n| listview::Row {
                icon: Some(art.clone()),
                cells: vec![n.into(), "Allowed".into()],
            });
            let lv = listview::ListView {
                columns: vec![
                    listview::Column::new("Program", 120),
                    listview::Column::new("Answer", 80),
                ],
                rows: listview::IconRows(rows.to_vec()),
                ..listview::ListView::default()
            };
            let frame = Rect::new(
                0,
                0,
                base.text.len(210),
                cm.list_header + 3 * cm.text.len(listview::ROW_H) + 4,
            );
            let lay = listview::layout(&lv, frame, &cm);
            let bare = listview::ListView {
                rows: (lv.rows.iter())
                    .map(|r| listview::Row {
                        icon: None,
                        ..r.clone()
                    })
                    .collect(),
                columns: lv.columns.clone(),
                ..listview::ListView::default()
            };
            let missed = listview::ListView {
                rows: listview::IconRows::default(),
                columns: lv.columns.clone(),
                note: Some(reprisekit::controls::shellview::no_match()),
                ..listview::ListView::default()
            };
            for lv in [&lv, &bare, &missed] {
                let mut l = Canvas::new((frame.width * s) as u32, (frame.height * s) as u32);
                listview::draw(&mut l, text, &theme.paint(), lv, &lay, None, font);
                parts.push(l);
            }
        }
        drawn.push(parts);
    }
    let w = (drawn.iter())
        .map(|r| r.iter().map(|p| p.width as i32 + 10).sum::<i32>())
        .max()
        .unwrap_or(0);
    let heights: Vec<i32> = (drawn.iter())
        .map(|r| r.iter().map(|p| p.height as i32 + 10).max().unwrap_or(0))
        .collect();
    let mut c = Canvas::new((w + 10) as u32, (heights.iter().sum::<i32>() + 10) as u32);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    let mut y = 10;
    for (parts, h) in drawn.iter().zip(heights) {
        let mut x = 10;
        for p in parts {
            c.blit_canvas(x, y, p);
            x += p.width as i32 + 10;
        }
        y += h;
    }
    c
}

/// Trackbars in each look, a look a row, at `pct` text and at scale 1 and 2: ticked, at rest,
/// focused, greyed, and a flat and an upright volume slider past 100%, each grown with the text.
pub fn render_trackbars(pct: u32) -> Canvas {
    use reprisekit::look::widgets::draw_trackbar;
    use reprisekit::pointer::Interaction;
    use reprisekit::trackbar::{self, TrackBar};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let mut rows: Vec<Vec<Canvas>> = Vec::new();
    for &look in &looks {
        let base = interfaces::theme_for(look).with_text_size(pct);
        let k = base.text.small();
        let mut parts = Vec::new();
        for s in [1, 2] {
            let theme = base.scaled(s);
            let w = base.text.len(120);
            let flat = TrackBar::new(3, 11);
            let loud = TrackBar::new(13, 16).boosted(Some(10));
            let upright = TrackBar::new(12, 16).boosted(Some(10));
            let thumb = theme.look.controls_at_100().vtrack_thumb;
            let tall = base.text.len(90);
            let lays = [
                (trackbar::layout_grown(&flat, 4, 4, w, k), true, false),
                (trackbar::layout_grown(&flat, 4, 4, w, k), true, true),
                (trackbar::layout_grown(&flat, 4, 4, w, k), false, false),
                (trackbar::layout_grown(&loud, 4, 4, w, k), true, false),
                (
                    trackbar::layout_vertical_with(&upright, 4, 4, tall, thumb, k),
                    true,
                    false,
                ),
            ];
            for (lay, enabled, focused) in lays {
                let (pw, ph) = (lay.bounds.width + 8, lay.bounds.height + 8);
                let mut part = Canvas::new((pw * s) as u32, (ph * s) as u32);
                part.fill_rect(part.bounds(), theme.colors.button_face);
                draw_trackbar(
                    &mut part,
                    &theme.paint(),
                    &lay,
                    enabled,
                    focused,
                    Interaction::Idle,
                );
                parts.push(part);
            }
        }
        rows.push(parts);
    }
    let w = (rows.iter())
        .map(|r| r.iter().map(|p| p.width as i32 + 10).sum::<i32>())
        .max()
        .unwrap_or(0);
    let heights: Vec<i32> = (rows.iter())
        .map(|r| r.iter().map(|p| p.height as i32 + 10).max().unwrap_or(0))
        .collect();
    let mut c = Canvas::new((w + 10) as u32, (heights.iter().sum::<i32>() + 10) as u32);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    let mut y = 10;
    for (parts, h) in rows.iter().zip(heights) {
        let mut x = 10;
        for p in parts {
            c.blit_canvas(x, y, p);
            x += p.width as i32 + 10;
        }
        y += h;
    }
    c
}

/// Explorer's Views button over a task pane's fold chevrons, open and folded, in each look, a look
/// a row, at `pct` text and at scale 1 and 2.
pub fn render_views_chevrons(pct: u32) -> Canvas {
    use reprisekit::controls::taskpane::{self, Row, Section, TaskPane};
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let cell_h = 280;
    let pane_w = Theme::default().with_text_size(pct).text.len(180);
    let mut c = Canvas::new(
        (3 * pane_w + 30) as u32,
        (looks.len() as i32 * cell_h * 2) as u32,
    );
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (row, &look) in looks.iter().enumerate() {
        let base = cued(interfaces::theme_for(look)).with_text_size(pct);
        let text = TextRenderer::load(&base.fonts);
        let (px, u) = (base.fonts.size_px, base.text);
        let cm = base.controls();
        for (j, s) in [1, 2].into_iter().enumerate() {
            let theme = base.scaled(s);
            let text = text.for_output(s);
            let (w, h) = (u.len(180), cell_h - 20);
            let mut cell = Canvas::new((w * s) as u32, (h * s) as u32);
            cell.fill_rect(cell.bounds(), base.colors.button_face);
            let tb = toolbar::ToolBar {
                items: vec![toolbar::Item::DropButton {
                    id: toolbar::VIEWS,
                    icon: Some(viewsicon::draw24_grown(toolbar::big_icon(u), s)),
                    label: None,
                    enabled: true,
                }],
                hot: None,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            };
            let strip = Rect::new(0, 0, w, toolbar::height(true, &cm));
            let rects = toolbar::layout(&tb, text, px, strip, &cm);
            toolbar::draw(
                &mut cell,
                text,
                &theme.paint(),
                &tb,
                strip,
                &rects,
                px * s as u32,
            );
            let mut folded = Section::links("Other Places", vec![Row::new("Desktop", None)]);
            folded.open = false;
            let tp = TaskPane {
                sections: vec![
                    Section::links(
                        "File and Folder Tasks",
                        vec![Row::new("Make a new folder", None)],
                    ),
                    folded,
                ],
                ..Default::default()
            };
            let r = Rect::new(0, strip.bottom() + 6, w, h - strip.bottom() - 6);
            let lay = taskpane::layout(&tp, text, px, r, &cm);
            taskpane::draw(&mut cell, text, &theme.paint(), &tp, &lay, px * s as u32);
            c.blit_canvas(
                10 + j as i32 * (pane_w + 10),
                row as i32 * cell_h * 2 + 10,
                &cell,
            );
        }
    }
    c
}
