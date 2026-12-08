use super::cued;
use super::popups::monitor_icon;
// Classic helpers with no look::widgets twin.
use crate::interfaces;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Item};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::{pagelist, tabstrip};
use reprisekit::interface::Interface;
use reprisekit::look::Paint;
use reprisekit::look::widgets::{
    ICON_BUTTON_W, draw_button, draw_group_box, draw_icon_button, draw_page, draw_tab,
};
use reprisekit::pointer::Interaction;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::EditKey;
use reprisekit::theme::{FontConfig, Theme};

/// Glass's push buttons, icon buttons, group box and tabs on its face, 950x160.
pub fn render_glass_sheet(theme: &Theme) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let p = theme.paint();
    let px = theme.fonts.size_px;
    let mut c = Canvas::new(950, 160);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    let (idle, hot, held) = (Interaction::Idle, Interaction::Hot, Interaction::Pressed);
    for (i, (label, default, ptr, enabled, focus)) in [
        ("Normal", false, idle, true, false),
        ("Hot", false, hot, true, false),
        ("Pressed", false, held, true, false),
        ("Disabled", false, idle, false, false),
        ("Default", true, idle, true, false),
        ("Focused", false, idle, true, true),
        ("Both", true, idle, true, true),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::new(10 + 85 * i as i32, 10, 75, 23);
        draw_button(
            &mut c, &text, &p, r, label, default, ptr, enabled, focus, px,
        );
    }
    let inactive = Paint { active: false, ..p };
    let r = Rect::new(10 + 85 * 7, 10, 75, 23);
    draw_button(
        &mut c, &text, &inactive, r, "Inactive", true, idle, true, false, px,
    );
    let icon = monitor_icon(1);
    for (i, (ptr, enabled)) in [(idle, true), (hot, true), (held, true), (idle, false)]
        .into_iter()
        .enumerate()
    {
        let r = Rect::new(10 + 85 * 8 + 30 * i as i32, 10, ICON_BUTTON_W, 23);
        draw_icon_button(&mut c, &text, &p, r, &icon, enabled, ptr, false, px);
    }
    let wide = Rect::new(10, 45, 160, 23);
    draw_button(
        &mut c, &text, &p, wide, "Wide", false, idle, true, false, px,
    );
    let tall = Rect::new(180, 45, 75, 50);
    draw_button(
        &mut c, &text, &p, tall, "Tall", false, idle, true, false, px,
    );
    let g = Rect::new(270, 50, 180, 90);
    let lr = Rect::new(g.x + 10, g.y - 5, 60, 13);
    draw_group_box(&mut c, &text, &p, g, lr, "&Group box", true, px);
    let mut strip = tabstrip::TabStrip::new(&["First", "Second", "Third"], 0);
    strip.hot = Some(2);
    strip.focused = true;
    let page = Rect::new(470, 65, 300, 85);
    let tabs = tabstrip::layout(
        &text,
        px,
        &strip,
        page.x,
        page.y - 20,
        page.width,
        reprisekit::theme::TextUnits::ONE,
    );
    draw_page(&mut c, &p, page);
    tabstrip::draw(&mut c, &text, &p, &strip, &tabs, page, true, px);
    // The greyed demos grow with the text, so their captions fit at 200%.
    let (w, h) = (p.text.len(52), p.text.len(18));
    let off = Rect::new(page.right() - 4 - w, page.y - h, w, h);
    draw_tab(&mut c, &text, &p, off, "Off", false, false, false, page, px);
    let greyed = Rect::new(g.x + 10, g.y + 25, 160, 55);
    let lh = p.text.len(13);
    let lr = Rect::new(greyed.x + 10, greyed.y + 1 - lh / 2, 60, lh);
    draw_group_box(&mut c, &text, &p, greyed, lr, "&Off", false, px);
    let pg = Rect::new(page.x + 10, page.y + 20, 180, 55);
    let lw = text.measure("On the page", false, px);
    let lr = Rect::new(pg.x + 10, pg.y - 5, lw, 13);
    draw_group_box(
        &mut c,
        &text,
        &p.on_page(page),
        pg,
        lr,
        "On the page",
        true,
        px,
    );
    c
}

/// The list-mode property sheet in each look: four headings over nine pages, the third open, the list focused.
pub fn render_list_sheets() -> Canvas {
    use pagelist::Item::Page;
    let groups: &[(&str, &[pagelist::Item])] = &[
        (
            "Personalize",
            &[Page("Appearance"), Page("Fonts & Icons"), Page("Effects")],
        ),
        ("Taskbar & Windows", &[Page("Taskbar"), Page("Start Menu")]),
        ("Devices", &[Page("Keyboard"), Page("Mouse & Touchpad")]),
        ("System", &[Page("Power"), Page("Advanced")]),
    ];
    render_list_sheets_of(groups, 2, |_| {})
}

/// The list sheets with seven headings over 26 pages, the last open and scrolled into view.
pub fn render_long_list_sheets() -> Canvas {
    use pagelist::Item::Page;
    let groups: &[(&str, &[pagelist::Item])] = &[
        (
            "Personalize",
            &[
                Page("Appearance"),
                Page("Background"),
                Page("Screen Saver & Lock"),
                Page("Fonts & Icons"),
                Page("Effects"),
            ],
        ),
        (
            "Taskbar & Windows",
            &[
                Page("Taskbar"),
                Page("Start Menu"),
                Page("Search"),
                Page("Window Switcher"),
                Page("Virtual Desktops"),
                Page("Window Behavior"),
            ],
        ),
        (
            "Display & Sound",
            &[Page("Display"), Page("Night Light"), Page("Sound")],
        ),
        (
            "Devices",
            &[
                Page("Keyboard"),
                Page("Mouse & Touchpad"),
                Page("Cursor"),
                Page("Tablet"),
            ],
        ),
        (
            "Accessibility",
            &[Page("Text & Keys"), Page("Magnifier & Filters")],
        ),
        ("Network", &[Page("Remote Desktop")]),
        (
            "System",
            &[
                Page("Power"),
                Page("Startup"),
                Page("Default Programs"),
                Page("Privacy"),
                Page("Advanced"),
                Page("Backup"),
            ],
        ),
    ];
    render_list_sheets_of(groups, 26, |_| {})
}

pub fn link(label: &str) -> pagelist::Item<'_> {
    link_named(label, label)
}

fn link_named<'a>(label: &'a str, name: &'a str) -> pagelist::Item<'a> {
    pagelist::Item::Link { label, name }
}

/// The list sheets with link rows among the pages, Printers greyed.
pub fn render_list_sheet_links() -> Canvas {
    use pagelist::Item::Page;
    let groups: &[(&str, &[pagelist::Item])] = &[
        ("Personalize", &[Page("Appearance"), Page("Effects")]),
        (
            "Devices",
            &[
                Page("Keyboard"),
                Page("Mouse & Touchpad"),
                link("Bluetooth"),
                link("Printers"),
            ],
        ),
        (
            "Network",
            &[
                link_named("Connections", "Network Connections"),
                Page("Remote Desktop"),
            ],
        ),
    ];
    render_list_sheets_of(groups, 1, |sheet| {
        if let propsheet::Nav::List(list) = &mut sheet.nav {
            list.set_link_enabled(1, false);
        }
    })
}

/// The list sheets with "power" typed in the focused search field and the list filtered to
/// Screen Saver & Lock, Power Options and Advanced; Printers greyed.
pub fn render_list_sheet_search(scale: i32) -> Canvas {
    use pagelist::Item::Page;
    let groups: &[(&str, &[pagelist::Item])] = &[
        (
            "Personalize",
            &[Page("Appearance"), Page("Screen Saver & Lock")],
        ),
        (
            "Devices",
            &[Page("Keyboard"), link("Bluetooth"), link("Printers")],
        ),
        ("System", &[link("Power Options"), Page("Advanced")]),
    ];
    render_list_sheets_at(groups, 1, scale, |sheet| {
        let list = sheet.list_mut().expect("a list sheet");
        list.set_link_enabled(1, false);
        list.set_filter(Some(&pagelist::Filter {
            pages: vec![false, true, false, true],
            links: vec![false, false, true],
        }));
        sheet.click(Some(propsheet::Hit::Search(0)));
        sheet.key(form::Key::Edit(EditKey::Insert("power".into())), None);
    })
}

/// The list sheets with "qzx" typed in the focused search field, which matches no row: the list
/// says so.
pub fn render_list_sheet_no_match(scale: i32) -> Canvas {
    use pagelist::Item::Page;
    let groups: &[(&str, &[pagelist::Item])] = &[
        ("Personalize", &[Page("Appearance"), Page("Keyboard")]),
        ("System", &[link("Power Options"), Page("Advanced")]),
    ];
    render_list_sheets_at(groups, 1, scale, |sheet| {
        let list = sheet.list_mut().expect("a list sheet");
        list.set_filter(Some(&pagelist::Filter {
            pages: vec![false; 3],
            links: vec![false],
        }));
        sheet.click(Some(propsheet::Hit::Search(0)));
        sheet.key(form::Key::Edit(EditKey::Insert("qzx".into())), None);
    })
}

/// A list sheet as the settings page of Glass's `style`, light then dark, side by side at
/// `scale`: the nav row over the glass with Back live and the crumbs Control Panel ▸ System ▸
/// Power Options, the side pane with its open page marked (boxed, or bulleted under Onyx) and
/// the pointer on the next row, a heading, a section over plans, two links and a dead link.
pub fn render_glass_settings_page(style: reprisekit::glass::Style, scale: i32) -> Canvas {
    use reprisekit::glass::{Mode, Settings};
    let text = TextRenderer::load(&FontConfig::default());
    let groups: &[(&str, &[pagelist::Item])] = &[
        (
            "Power Options",
            &[
                pagelist::Item::Page("Power Plans"),
                pagelist::Item::Page("Alarms"),
            ],
        ),
        (
            "See also",
            &[pagelist::Item::Link {
                label: "User Accounts",
                name: "User Accounts",
            }],
        ),
    ];
    let page = || {
        form::Form::new(vec![
            Item::group("plans", Rect::new(20, 48, 358, 112), "Preferred plans"),
            Item::radio("balanced", 32, 66, "Balanced", "plan").checked(true),
            Item::label_at(
                "balanced_note",
                50,
                81,
                300,
                "Balances speed against energy.",
            ),
            Item::radio("saver", 32, 96, "Power saver", "plan"),
            Item::label_at("saver_note", 50, 111, 300, "Saves energy where it can."),
            Item::link_at("change", 32, 170, 200, "Change plan settings"),
            Item::link_at("dead", 32, 190, 200, "Restore plan defaults").enabled(false),
            Item::link_at("buttons", 32, 210, 200, "Choose what the buttons do"),
        ])
    };
    let row_h = reprisekit::controls::navrow::height(&Theme::default().controls());
    let (w, h) = (544 + 10, 424 + row_h + 10);
    let mut c = Canvas::new((2 * w * scale) as u32, (h * scale) as u32);
    c.fill_rect(c.bounds(), Theme::default().colors.background);
    for (k, mode) in [Mode::Light, Mode::Dark].into_iter().enumerate() {
        let g = Settings {
            mode,
            style,
            ..Settings::default()
        };
        let theme = cued(interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &g,
        ))
        .scaled(scale);
        let mut sheet = PropSheet::with_list(groups, vec![page(), page()], (398, 424));
        let unscaled = interfaces::theme_with(
            Interface::Glass,
            reprisekit::blue::Variant::default(),
            false,
            &g,
        );
        sheet.set_row(true, &unscaled.controls());
        let crumb = |label: &str| reprisekit::controls::breadcrumb::Crumb {
            label: label.into(),
            target: label.into(),
        };
        let crumbs = ["Control Panel", "System", "Power Options"]
            .map(crumb)
            .to_vec();
        let text_at = "Control Panel\\System\\Power Options";
        sheet.set_trail(crumbs, text_at, "Power Options", None);
        sheet.set_open(1);
        sheet.set_open(0);
        sheet.tabs.focused = true;
        sheet.open_mut().set_focus(None);
        if let Some(list) = sheet.list_mut() {
            list.hover(Some(pagelist::Pick::Page(1)));
        }
        sheet.drawn_with(&theme.paint());
        sheet.fit_list(&text, theme.fonts.size_px / scale as u32);
        let (sw, sh) = sheet.size;
        let sh = sh + sheet.row_height();
        let mut sc = Canvas::new((sw * scale) as u32, (sh * scale) as u32);
        sc.fill_rect(sc.bounds(), theme.colors.button_face);
        let px = theme.fonts.size_px;
        propsheet::draw(&mut sc, &text, &theme.paint(), &sheet, true, px);
        c.blit_canvas((5 + k as i32 * w) * scale, 5 * scale, &sc);
    }
    c
}

/// `groups` as list sheets in each look, page `open` open and revealed, after `prep`.
fn render_list_sheets_of(
    groups: &[(&str, &[pagelist::Item])],
    open: usize,
    prep: impl Fn(&mut PropSheet),
) -> Canvas {
    render_list_sheets_at(groups, open, 1, prep)
}

/// [`render_list_sheets_of`] drawn at `scale`.
fn render_list_sheets_at(
    groups: &[(&str, &[pagelist::Item])],
    open: usize,
    scale: i32,
    prep: impl Fn(&mut PropSheet),
) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let count = groups
        .iter()
        .flat_map(|g| g.1.iter())
        .filter(|it| matches!(it, pagelist::Item::Page(_)))
        .count();
    let page = || {
        form::Form::new(vec![
            Item::group("group", Rect::new(20, 44, 358, 84), "Menus"),
            Item::check("check", 32, 66, "&Animate windows opening and closing"),
            Item::button(
                "button",
                Rect::new(291, 96, BUTTON_W, BUTTON_H),
                "Ad&vanced...",
                true,
                false,
            ),
        ])
    };
    let mut c = Canvas::new((564 * scale) as u32, (1312 * scale) as u32);
    c.fill_rect(c.bounds(), Theme::default().colors.background);
    let mut y = 10;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = cued(interfaces::theme_for(i)).scaled(scale);
        let pages = (0..count).map(|_| page()).collect();
        let mut sheet = PropSheet::with_list(groups, pages, (398, 424));
        sheet.tabs.open = open;
        sheet.reveal_open();
        sheet.tabs.focused = true;
        sheet.open_mut().set_focus(None);
        sheet.set_apply_enabled(true);
        prep(&mut sheet);
        sheet.drawn_with(&theme.paint());
        sheet.fit_list(&text, theme.fonts.size_px / scale as u32);
        let (w, h) = sheet.size;
        let mut sc = Canvas::new((w * scale) as u32, (h * scale) as u32);
        sc.fill_rect(sc.bounds(), theme.colors.button_face);
        propsheet::draw(
            &mut sc,
            &text,
            &theme.paint(),
            &sheet,
            true,
            theme.fonts.size_px,
        );
        c.blit_canvas(10 * scale, y * scale, &sc);
        y += h + 10;
    }
    c
}

fn swatch(argb: u32) -> std::sync::Arc<[reprisekit::icon::IconSource]> {
    std::sync::Arc::from([reprisekit::icon::IconSource {
        width: 16,
        height: 16,
        pixels: vec![argb; 256],
    }])
}

/// The tray's Customize dialog client in Classic and Blue side by side, Glass's under them; Classic's combo list is open.
pub fn render_tray_customize() -> Canvas {
    use reprisekit::controls::traycustomize::{Behaviour, Entry, TrayCustomize, Wording};
    let entry = |key: &str, name: &str, argb, passive, behaviour| Entry {
        key: key.into(),
        name: name.into(),
        detail: format!("{name}: all is well"),
        icon: swatch(argb),
        passive,
        behaviour,
    };
    tray_dialogs(|i, theme| {
        let w = Wording::of(theme);
        let mut t = TrayCustomize::new(
            w,
            vec![
                entry("nm-applet", "Network", 0xFF20_60C0, false, Behaviour::Auto),
                entry("volume", "Volume", 0xFF40_A040, true, Behaviour::Hide),
            ],
            vec![entry(
                "sticky",
                "Sticky Keys",
                0xFF80_8080,
                false,
                Behaviour::Show,
            )],
            (w == Wording::Glass).then_some(false),
            theme.controls(),
        );
        t.select(1);
        if i == Interface::Classic {
            t.combo.toggle();
        }
        t
    })
}

/// The tray's system icons list in Classic and Blue side by side, Glass's under them; volume is
/// off.
pub fn render_system_icons() -> Canvas {
    use reprisekit::controls::traycustomize::{Behaviour, Entry, TrayCustomize, Wording};
    use reprisekit::trayart::SystemIcon;
    let colours = [0xFF80_8080, 0xFF40_A040, 0xFF20_60C0, 0xFFC0_A020];
    tray_dialogs(|_, theme| {
        let entries = (SystemIcon::ALL.into_iter().zip(colours))
            .map(|(icon, argb)| Entry {
                key: icon.name().into(),
                name: icon.label(),
                detail: String::new(),
                icon: swatch(argb),
                passive: false,
                behaviour: if icon == SystemIcon::Volume {
                    Behaviour::Hide
                } else {
                    Behaviour::Show
                },
            })
            .collect();
        let mut t = TrayCustomize::system(Wording::of(theme), entries, theme.controls());
        t.select(1);
        t
    })
}

/// The dialog `make` builds for each look, fitted and drawn: Classic and Blue side by side,
/// Glass's under them.
fn tray_dialogs(
    make: impl Fn(Interface, &Theme) -> reprisekit::controls::traycustomize::TrayCustomize,
) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let mut pages = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = cued(interfaces::theme_for(i));
        let mut t = make(i, &theme);
        let px = theme.fonts.size_px;
        t.fit(&text, px);
        let lay = t.layout(&text, px, (0, 0));
        let (cw, ch) = t.client();
        let mut sc = Canvas::new(cw as u32, ch as u32);
        t.draw(
            &mut sc,
            &text,
            &theme.paint(),
            &lay,
            reprisekit::cues::Cues::NONE,
            px,
        );
        pages.push(sc);
    }
    let top_w: i32 = pages[..2].iter().map(|p| p.width as i32 + 10).sum();
    let top_h = pages[..2]
        .iter()
        .map(|p| p.height as i32)
        .max()
        .unwrap_or(0);
    let glass_y = (20 + top_h).max(411);
    let w = (10 + top_w).max(20 + pages[2].width as i32).max(1204);
    let h = (glass_y + pages[2].height as i32 + 10).max(1033);
    let mut c = Canvas::new(w as u32, h as u32);
    c.fill_rect(c.bounds(), Theme::default().colors.background);
    let mut x = 10;
    for page in &pages[..2] {
        c.blit_canvas(x, 10, page);
        x += page.width as i32 + 10;
    }
    c.blit_canvas(10, glass_y, &pages[2]);
    c
}

/// The folder Properties Customize tab in each look, a look a row, at `scale`: with no picture
/// chosen, then with one (Choose Picture... and Restore Default on).
pub fn render_customize_page(scale: i32) -> Canvas {
    use reprisekit::controls::filesheet::{
        self, CHOOSE_PICTURE, CUSTOM_PREVIEW, FOLDER_SHEET_H, PREVIEW_PX, RESTORE_PICTURE, SHEET_W,
    };
    use reprisekit::theme::Color;
    let looks = [Interface::Classic, Interface::Blue, Interface::Glass];
    let (cw, ch) = ((SHEET_W + 10) * scale, (FOLDER_SHEET_H + 10) * scale);
    let mut c = Canvas::new(
        (2 * cw + 10 * scale) as u32,
        (looks.len() as i32 * ch) as u32,
    );
    for (row, &look) in looks.iter().enumerate() {
        let theme = cued(interfaces::theme_for(look)).scaled(scale);
        let text = TextRenderer::load(&theme.fonts);
        c.fill_rect(
            Rect::new(0, row as i32 * ch, c.width as i32, ch),
            theme.colors.background,
        );
        for (col, picture) in [false, true].into_iter().enumerate() {
            let mut sheet = filesheet::sheet(
                form::Form::new(Vec::new()),
                FOLDER_SHEET_H,
                &[filesheet::Tab::Customize],
                |_| unreachable!(),
            );
            sheet.open_tab(1);
            if picture {
                let mut photo = Canvas::new((PREVIEW_PX * scale) as u32, (72 * scale) as u32);
                photo.fill_rect(photo.bounds(), Color::rgb(40, 120, 200));
                photo.fill_rect(
                    Rect::new(0, 40 * scale, PREVIEW_PX * scale, 32 * scale),
                    Color::rgb(230, 200, 90),
                );
                let page = &mut sheet.pages[1];
                page.set_enabled(CHOOSE_PICTURE, true);
                page.set_enabled(RESTORE_PICTURE, true);
                page.set_picture(CUSTOM_PREVIEW, photo);
            }
            let (w, h) = sheet.size;
            let mut sheet_c = Canvas::new((w * scale) as u32, (h * scale) as u32);
            sheet_c.fill_rect(sheet_c.bounds(), theme.colors.button_face);
            propsheet::draw(
                &mut sheet_c,
                &text,
                &theme.paint(),
                &sheet,
                true,
                theme.fonts.size_px,
            );
            c.blit_canvas(
                col as i32 * (cw + 10 * scale) + 5 * scale,
                row as i32 * ch + 5 * scale,
                &sheet_c,
            );
        }
    }
    c
}
