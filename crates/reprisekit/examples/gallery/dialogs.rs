use super::blurred_stripes;
use super::layout::{desktop, dialog, form_box, grid, look_columns, look_rows, property_sheet};
use crate::interfaces;
use reprisekit::classic::frame::{CaptionButton, Chrome, FrameGeometry, FrameState, Glow};
use reprisekit::controls::askingapp::AskingApp;
use reprisekit::controls::form;
use reprisekit::controls::{
    aboutbox, columnpick, easeofaccess, endsession, favorites, filedlg, fontdlg, importsheet,
    installsheet, locationprompt, namebox, pagesetup, powerbox, printdlg, printprefs, printpreview,
    shellview,
};
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, FontConfig, TextUnits, Theme};

/// Three outputs, then greyed with output 3 copying 1, plus Identify's badge.
pub fn render_monitors() -> Canvas {
    use reprisekit::controls::arrange::{self, Arrange, BADGE, Tile};
    let tile = |number, pos, size| Tile { number, name: format!("OUT-{number}"), pos, size };
    let tiles = vec![
        tile(1, (0, 0), (1920, 1080)),
        tile(2, (1920, 0), (1280, 1024)),
        tile(3, (0, 1080), (1080, 1920)),
    ];
    let themes = interfaces::three_looks();
    let (ww, wh) = (358, 108);
    let col = ww + BADGE + 30;
    let m = reprisekit::look::panel::margin(&themes[themes.len() - 1]);
    let mut c = Canvas::new(
        (themes.len() as i32 * col + 10 + m.left + m.right) as u32,
        (2 * wh + 30) as u32,
    )
    .filled(Color::rgb(58, 110, 165));
    for (i, theme) in themes.iter().enumerate() {
        let text = TextRenderer::load(&theme.fonts);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        let x = 10 + i as i32 * col;
        let mut face =
            Canvas::new((ww + 20) as u32, (2 * wh + 30) as u32).filled(theme.colors.button_face);
        let mut a = Arrange::new(tiles.clone(), 1);
        let well = Rect::new(10, 10, ww, wh);
        arrange::draw(&mut face, &text, &p, &a, &arrange::layout(well, &a), true, px);
        a.enabled = false;
        a.tiles[2].pos = (0, 0);
        let greyed = Rect::new(10, 20 + wh, ww, wh);
        arrange::draw(&mut face, &text, &p, &a, &arrange::layout(greyed, &a), false, px);
        c.blit_canvas(x, 0, &face);
        c.blit_canvas(x + ww + 25, 10, &arrange::draw_badge(theme, &text, &[1, 3]));
    }
    c
}

pub fn render_end_session() -> Canvas {
    let fields = endsession::Fields {
        goal: endsession::Goal::LogOff,
        rows: vec![
            endsession::Row { name: "Untitled - Notepad".into(), reason: String::new() },
            endsession::Row {
                name: "Text Editor".into(),
                reason: "There are unsaved documents".into(),
            },
        ],
        icon: None,
        critical: false,
        unchecked: false,
        closed: endsession::Closed::None,
        room: None,
    };
    look_columns(&interfaces::three_looks(), |theme, text| {
        let (px, u) = (theme.fonts.size_px, TextUnits::ONE);
        let f = endsession::form(&fields, text, px, u);
        vec![dialog(theme, endsession::client(&fields, text, px, u), |c, p, px| {
            form::draw_on_face(c, text, p, &f, px)
        })]
    })
}

/// The install sheet in each stage and for each kind of package.
pub fn render_install_sheet() -> Canvas {
    use installsheet::{Sheet, Stage, Verb};
    let mut icon = Canvas::new(32, 32);
    icon.fill_rect(Rect::new(4, 4, 24, 24), Color::rgb(52, 120, 200));
    let sheet = |stage| Sheet {
        verb: Verb::Uninstall,
        name: "Foot".into(),
        icon: Some(icon.clone()),
        facts: vec![
            ("Package:".into(), "foot".into()),
            ("Version:".into(), "1.28.0-2".into()),
            ("Size:".into(), "812 KB".into()),
            ("Source:".into(), "Arch Linux packages".into()),
        ],
        note: "Uninstalling it also removes 1 package that needs it: foot-terminfo.".into(),
        note_lines: installsheet::NOTE_LINES,
        stage,
        installed: installsheet::Installed::No,
        shield: false,
        only_me: None,
        settings: None,
        run: false,
        clean_up: false,
        uninstall: false,
        open: None,
        save_first: false,
        runs_on: false,
    };
    let reinstall = Sheet {
        verb: Verb::Install,
        note: String::new(),
        installed: installsheet::Installed::Same("1.28.0-2".into()),
        ..sheet(Stage::Asking { ready: true })
    };
    let stages = [
        sheet(Stage::Asking { ready: true }),
        sheet(Stage::Running {
            fraction: Some(0.4),
            doing: "Removing foot".into(),
            cancellable: true,
        }),
        Sheet {
            note: "Uninstalling it would remove glibc (needed by the system).".into(),
            ..sheet(Stage::Refused)
        },
        reinstall.clone(),
        Sheet { shield: true, ..reinstall.clone() },
        Sheet { only_me: Some(true), installed: installsheet::Installed::No, ..reinstall.clone() },
        Sheet {
            installed: installsheet::Installed::There { mine: false },
            note: "Foot is in Start under System Tools.".into(),
            only_me: Some(false),
            run: true,
            ..reinstall
        },
        Sheet {
            verb: Verb::Install,
            note: "It is in Start under System Tools.".into(),
            run: true,
            ..sheet(Stage::Done)
        },
        Sheet { open: Some("Foot Server".into()), ..sheet(Stage::Asking { ready: true }) },
        Sheet { settings: Some(true), shield: true, ..sheet(Stage::Asking { ready: true }) },
        Sheet {
            note: "1.92 GB of Flatpak runtimes that no program uses now stay.".into(),
            clean_up: true,
            ..sheet(Stage::Done)
        },
    ];
    let h = stages.iter().map(|s| installsheet::client(s).1).max().unwrap_or(0);
    look_rows(&interfaces::three_looks(), |theme, text| {
        let one = |s: &Sheet| {
            dialog(theme, (installsheet::client(s).0, h), |c, p, px| {
                let f = installsheet::form(s, text, px, TextUnits::ONE);
                form::draw_on_face(c, text, p, &f, px)
            })
        };
        stages.iter().map(one).collect()
    })
}

/// Recycle Bin Properties on Global, then on a drive's tab.
pub fn render_bin_sheet() -> Canvas {
    use reprisekit::controls::binsheet::{BinSheet, Drive, Policy, Rule};
    let drives = vec![
        Drive { key: "home".into(), label: "Local Disk (/home)".into(), size: 21_365_735_424 },
        Drive { key: "5A1F".into(), label: "STICK".into(), size: 7_999_999_999 },
    ];
    let global = Rule { remove_immediately: false, max_percent: 10 };
    let settings = Policy {
        confirm: true,
        independent: false,
        global,
        drives: Default::default(),
        older_than_days: 0,
    };
    let mut apart = Policy { independent: true, ..settings.clone() };
    apart.drives.insert("5A1F".into(), Rule { remove_immediately: true, ..global });
    let mut on_drive = BinSheet::new(apart, drives.clone());
    on_drive.sheet.open_tab(2);
    let sheets = [BinSheet::new(settings, drives), on_drive];
    look_rows(&interfaces::three_looks(), |theme, text| {
        sheets.iter().map(|s| property_sheet(theme, text, &s.sheet)).collect()
    })
}

/// General, View with every box flipped, and File Types.
pub fn render_folder_sheet() -> Canvas {
    use reprisekit::controls::folderopts::{FolderSheet, Settings};
    let flipped = Settings {
        new_window: true,
        single_click: true,
        show_hidden: true,
        hide_extensions: false,
        tips: false,
        cache_thumbnails: false,
    };
    let sheets: Vec<FolderSheet> =
        [(Settings::default(), 0), (flipped, 1), (Settings::default(), 2)]
            .into_iter()
            .map(|(settings, tab)| {
                let mut s = FolderSheet::new(settings);
                s.sheet.open_tab(tab);
                s
            })
            .collect();
    look_rows(&interfaces::three_looks(), |theme, text| {
        sheets.iter().map(|s| property_sheet(theme, text, &s.sheet)).collect()
    })
}

pub fn render_import_sheet() -> Canvas {
    use importsheet::{Line, Sheet, Source};
    let line = |what: &str, now: &str, new: &str, greyed| Line {
        what: what.into(),
        now: now.into(),
        new: new.into(),
        greyed,
        shortcut: false,
    };
    let sources = || {
        vec![
            Source {
                name: "GNOME".into(),
                lines: vec![
                    line("Wallpaper", "None", "/home/sam/Pictures/Fjord.jpg (Stretch)", false),
                    line("Dark style", "Off", "On", false),
                    line("Keyboard layouts", "System default", "us, de (nodeadkeys)", false),
                    line("Touchpad natural scrolling", "Off", "On", false),
                    line("Text size", "100%", "125%", false),
                    line("Quick Launch", "", "Firefox", false),
                    line("Clock", "the clock follows the formats locale", "12-hour", true),
                    line("Input method", "set up in the input method", "ibus: anthy", true),
                ],
            },
            Source { name: "Plasma".into(), lines: vec![line("Tap to click", "On", "Off", false)] },
        ]
    };
    look_rows(&interfaces::three_looks(), |theme, text| {
        let mut asking = Sheet::new(sources(), text, theme);
        asking.list_key(&form::Key::Down, text, theme);
        asking.list_key(&form::Key::Space, text, theme);
        let mut done = Sheet::new(sources(), text, theme);
        done.done("Imported 6 GNOME settings.".into(), text, theme);
        let one = |s: Sheet| {
            dialog(theme, importsheet::CLIENT, |c, p, px| importsheet::draw(c, text, p, &s, px))
        };
        [asking, done].map(one).into()
    })
}

pub fn render_location_prompt() -> Canvas {
    let mut icon = Canvas::new(32, 32);
    icon.fill_rect(Rect::new(4, 4, 24, 24), Color::rgb(52, 160, 80));
    let app = AskingApp { name: "Maps".into(), id: "org.example.Maps".into() };
    let fields = locationprompt::Fields { app, icon: Some(icon) };
    look_columns(&interfaces::three_looks(), |theme, text| {
        let (px, u) = (theme.fonts.size_px, TextUnits::ONE);
        let (f, size) = locationprompt::form(&fields, text, px, u);
        vec![dialog(theme, size, |c, p, px| form::draw_on_face(c, text, p, &f, px))]
    })
}

/// Turn Off Computer, Log Off and the login screen's Turn off, in three schemes.
pub fn render_power_box() -> Canvas {
    use reprisekit::powerpanel::{First, Leave, Panel, UpdatesBox};
    let mut turn_off = Panel::turn_off(First::StandBy { live: true, hibernate: true });
    turn_off.restart_into = true;
    turn_off.updates = Some(UpdatesBox { checked: false, touched: false });
    let login = Panel::turn_off(First::StandBy { live: false, hibernate: false });
    let log_off = Panel::log_off(Leave::SwitchUser { live: true });
    let boxes: Vec<powerbox::Fields> =
        [turn_off, log_off, login].iter().map(powerbox::Fields::of).collect();
    let themes: Vec<Theme> = ["Reprise Standard", "High Contrast Black", "Dracula"]
        .into_iter()
        .map(|name| Theme {
            colors: reprisekit::schemes::scheme(name).unwrap(),
            ..interfaces::classic()
        })
        .collect();
    look_rows(&themes, |theme, text| {
        let (px, u) = (theme.fonts.size_px, TextUnits::ONE);
        let one = |f: &powerbox::Fields| {
            dialog(theme, powerbox::client(f, text, px, u, 1), |c, p, px| {
                form::draw_on_face(c, text, p, &powerbox::form(f, text, px, u, 1), px)
            })
        };
        boxes.iter().map(one).collect()
    })
}

/// The login screen's Ease of Access box, then without a screen reader installed.
pub fn render_ease_of_access() -> Canvas {
    use easeofaccess::Fields;
    let states = [
        Fields { high_contrast: true, reader: Some(false) },
        Fields { high_contrast: false, reader: None },
    ];
    look_columns(&interfaces::three_looks(), |theme, text| {
        let one = |f: &Fields| {
            let (form, client) = easeofaccess::form(f);
            form_box(theme, text, client, &form)
        };
        states.iter().map(one).collect()
    })
}

/// Organize Favorites with an unreachable address picked, over Add Favorite.
pub fn render_favorites() -> Canvas {
    let row = |label: &str, address: &str, state| favorites::Row {
        label: label.into(),
        address: address.into(),
        state,
    };
    let rows = [
        row("Projects", "/home/user/Projects", favorites::State::Opens),
        row("Server", "sftp://server/srv/share", favorites::State::Opens),
        row("Backup", "/run/media/user/Backup", favorites::State::Missing),
        row("Recent", "recent:///", favorites::State::Unsupported),
    ];
    let organize = favorites::organize(&rows, Some(3));
    let add = namebox::NameBox::new("Projects").form;
    look_columns(&interfaces::three_looks(), |theme, text| {
        vec![
            form_box(theme, text, favorites::CLIENT, &organize),
            form_box(theme, text, namebox::CLIENT, &add),
        ]
    })
}

/// A form too tall for its client, scrolled to the top, then to the end.
pub fn render_form_scroll() -> Canvas {
    use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
    use reprisekit::controls::form::{Control, Form, Item};
    use reprisekit::controls::formscroll::FormScroll;
    fn as_built(_: &mut Form, _: (i32, i32)) -> (i32, i32) {
        (220, 260)
    }
    let built = || {
        let button = |id, x, label: &str| {
            let control =
                Control::Button { label: label.into(), enabled: true, default: id == "cancel" };
            Item::new(id, Rect::new(x, 228, BUTTON_W, BUTTON_H), control)
        };
        let check = Control::Check {
            label: "&Remember this choice".into(),
            checked: false,
            enabled: true,
            mixed: None,
        };
        Form::new(vec![
            Item::label("note", Rect::new(11, 11, 184, 13), "Choose onl&y one of these."),
            Item::group("group", Rect::new(9, 32, 186, 160), "Sources").enabled(false),
            Item::new("check", Rect::new(9, 200, 180, 13), check),
            button("ok", 56, "OK"),
            button("cancel", 136, "Cancel"),
        ])
    };
    let client = (220, 160);
    look_rows(&interfaces::three_looks(), |theme, text| {
        let mut f = built();
        f.drawn_with(&theme.paint());
        let mut scroll = FormScroll::new(&["ok", "cancel"], as_built);
        scroll.fit(&mut f, client, text, theme.fonts.size_px);
        let mut one = |by| {
            scroll.wheel(&mut f, by);
            dialog(theme, client, |c, p, px| {
                form::draw(c, text, p, &f, true, px);
                scroll.draw(c, p, &f);
            })
        };
        vec![one(0), one(100)]
    })
}

/// A wizard in a client cut short at 150% text: a middle page, then a last one.
pub fn render_wizard_cut_short() -> Canvas {
    use reprisekit::controls::form::Item;
    use reprisekit::controls::wizard::{self, Header, INTERIOR_BODY, Wizard};
    let page = |last: bool| {
        let body = INTERIOR_BODY;
        let items = (["a", "b", "c", "d", "e", "f", "g", "h"].into_iter().zip(0..))
            .map(|(id, i)| Item::check(id, body.x, body.y + 28 * i, "&Share this printer"))
            .collect();
        let header = match last {
            true => Header {
                title: "Completing the Add Printer Wizard".into(),
                subtitle: Some("The printer is ready.".into()),
                icon: None,
            },
            false => Header {
                title: "Printer Sharing".into(),
                subtitle: Some("Pick who can print to this printer.".into()),
                icon: None,
            },
        };
        Wizard::new(header, items, false, last)
    };
    let themes = interfaces::three_looks().map(|theme| theme.with_form_text(150));
    let client = (themes[0].text.len(wizard::CLIENT.0), 464);
    look_rows(&themes, |theme, text| {
        let one = |last| {
            let mut w = page(last);
            w.form.drawn_with(&theme.paint());
            w.fit.fit(&mut w.form, client, text, theme.fonts.size_px);
            dialog(theme, client, |c, p, px| {
                wizard::draw(c, text, p, &w, px);
            })
        };
        [false, true].map(one).into()
    })
}

/// The copy progress dialog in each look at `scale`, phase by phase.
pub fn render_copy_progress(scale: i32) -> Canvas {
    use reprisekit::controls::copyprogress::{CopyProgress, Kind, Phase, Status};
    let status = |phase, bytes: u64| Status {
        phase,
        bytes,
        total_bytes: 1_200_000_000,
        items: bytes / 100_000_000,
        total_items: 12,
        current: "holiday-2026.mkv".into(),
        waiting: 1,
        ..Status::default()
    };
    let glass_dark = interfaces::glass_theme(reprisekit::glass::Mode::Dark);
    let mut boxes: Vec<(Theme, Kind, Phase, bool)> = vec![
        (interfaces::classic(), Kind::Move, Phase::Preparing, true),
        (interfaces::classic(), Kind::Move, Phase::Copying, true),
        (interfaces::classic(), Kind::Move, Phase::Finishing, true),
        (interfaces::classic(), Kind::Move, Phase::Waiting, true),
        (interfaces::classic(), Kind::Delete, Phase::Copying, true),
        (interfaces::classic(), Kind::Empty, Phase::Copying, true),
        (interfaces::classic(), Kind::Restore, Phase::Copying, true),
    ];
    for v in [
        reprisekit::blue::Variant::Blue,
        reprisekit::blue::Variant::Olive,
        reprisekit::blue::Variant::Silver,
    ] {
        boxes.push((interfaces::blue_theme(v), Kind::Move, Phase::Copying, true));
    }
    let blue = interfaces::blue_theme(reprisekit::blue::Variant::Blue);
    for kind in [Kind::Delete, Kind::Empty, Kind::Restore] {
        boxes.push((blue.clone(), kind, Phase::Copying, true));
    }
    let olive = interfaces::blue_theme(reprisekit::blue::Variant::Olive);
    boxes.push((olive, Kind::Delete, Phase::Finishing, true));
    let glass = interfaces::theme_for(Interface::Glass);
    boxes.push((glass.clone(), Kind::Move, Phase::Copying, true));
    boxes.push((glass_dark, Kind::Move, Phase::Copying, true));
    boxes.push((glass.clone(), Kind::Move, Phase::Copying, false));
    boxes.push((glass, Kind::Delete, Phase::Copying, true));
    let drawn: Vec<Canvas> = boxes
        .iter()
        .map(|(theme, kind, phase, details)| {
            let text = TextRenderer::load(&theme.fonts);
            let p = theme.paint();
            let mut cp =
                CopyProgress::new(*kind, "Downloads", "KINGSTON", Color::rgb(0x2E, 0x8C, 0xFF));
            cp.follow(&p);
            if !details {
                cp.toggle_details();
            }
            for k in 0..30u64 {
                let b = k * 15_000_000 + (k % 5) * 3_000_000;
                cp.update(status(Phase::Copying, b), k * 300 + 40);
            }
            cp.update(status(*phase, 450_000_000), 30 * 300 + 40);
            let (w, h) = cp.client();
            let mut c = Canvas::with_scale(w as u32, h as u32, scale);
            cp.draw(&mut c, &text, &p, theme.fonts.size_px);
            c
        })
        .collect();
    let cols = 3;
    let cell_w = drawn.iter().map(|c| c.width as i32).max().unwrap_or(0) + 10;
    let cell_h = drawn.iter().map(|c| c.height as i32).max().unwrap_or(0) + 10;
    let rows = drawn.len().div_ceil(cols) as i32;
    let mut c =
        Canvas::with_scale((cols as i32 * cell_w + 10) as u32, (rows * cell_h + 10) as u32, scale);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    for (i, b) in drawn.iter().enumerate() {
        let (col, row) = ((i % cols) as i32, (i / cols) as i32);
        c.blit_canvas(10 + col * cell_w, 10 + row * cell_h, b);
    }
    c
}

/// Labels too long for their rects, cut to an ellipsis, with the pointed one's tip.
pub fn render_label_ellipsis(scale: i32) -> Canvas {
    use reprisekit::controls::form::{self, Form, Item};
    let text = TextRenderer::load(&FontConfig::default());
    let looks = [
        interfaces::classic(),
        interfaces::blue_theme(reprisekit::blue::Variant::Blue),
        interfaces::theme_for(Interface::Glass),
    ];
    let (w, h) = (230, 110);
    let mut c = Canvas::new((w * looks.len() as i32 * scale) as u32, (h * scale) as u32);
    for (i, theme) in looks.iter().enumerate() {
        let theme = theme.scaled(scale);
        let mut cell =
            Canvas::new((w * scale) as u32, (h * scale) as u32).filled(theme.colors.button_face);
        let model = "HP LaserJet 4250 PostScript Printer Driver";
        let mut f = Form::new(vec![
            Item::label_at("model_label", 10, 10, 50, "Model:"),
            Item::label_at("model", 64, 10, 150, model),
            Item::label_at(
                "status",
                10,
                30,
                204,
                "Error unlocking /dev/sdc: Failed to activate device: Operation not permitted",
            ),
            Item::label_at("grey", 10, 50, 204, model).enabled(false),
        ]);
        let px = theme.fonts.size_px;
        f.motion(120, 55, None);
        f.tip_tick();
        form::draw(&mut cell, &text, &theme.paint(), &f, false, px);
        form::draw_tip(&mut cell, &text, &theme);
        c.blit_canvas(w * scale * i as i32, 0, &cell);
    }
    c
}

pub fn render_windowed_dialog(scale: i32) -> Canvas {
    use reprisekit::blue::Variant;
    use reprisekit::glass::{Frame, Mode, Settings};
    let glass = |mode, frame| {
        let s = Settings { mode, frame, ..Settings::default() };
        interfaces::glass(&s)
    };
    let looks = [
        interfaces::classic(),
        interfaces::blue_theme(Variant::Blue),
        interfaces::blue_theme(Variant::Olive),
        interfaces::blue_theme(Variant::Silver),
        glass(Mode::Light, Frame::Rounded),
        glass(Mode::Dark, Frame::Rounded),
        glass(Mode::Light, Frame::Square),
    ];
    let min = Some(CaptionButton::Minimize);
    let states = [(true, None, None), (true, min, None), (true, None, min), (false, None, None)];
    let (cw, ch) = (200, 40);
    let totals = looks
        .iter()
        .map(|t| FrameGeometry::layout(&t.metrics, cw, ch, false, Chrome::WINDOWED_DIALOG).total);
    let cell = totals.fold((0, 0), |c, t| (c.0.max(t.0 + 20), c.1.max(t.1 + 20)));
    let mut c = Canvas::new(
        ((states.len() as i32 * cell.0 + 20) * scale) as u32,
        ((looks.len() as i32 * cell.1 + 20) * scale) as u32,
    )
    .filled(Color::rgb(58, 110, 165));
    for (row, theme) in looks.iter().enumerate() {
        let g = FrameGeometry::layout(&theme.metrics, cw, ch, false, Chrome::WINDOWED_DIALOG)
            .scaled(scale);
        let theme = theme.scaled(scale);
        let text = TextRenderer::load(&theme.fonts);
        for (col, &(active, hot, pressed)) in states.iter().enumerate() {
            let mut f = Canvas::new(g.total.0 as u32, g.total.1 as u32);
            let st = FrameState {
                pressed,
                glow: Glow::lit(hot),
                ..FrameState::titled("Copying...", active)
            };
            look::draw_dialog_frame(
                &mut f,
                &theme,
                &text,
                &g,
                &st,
                reprisekit::pointer::Interaction::Idle,
            );
            let (x, y) = (10 + col as i32 * cell.0, 10 + row as i32 * cell.1);
            c.blit_over(x * scale, y * scale, &f);
        }
    }
    c
}

pub fn render_stats_panel() -> Canvas {
    use reprisekit::controls::statspanel::{self, Row, StatsPanel};
    let p = StatsPanel {
        title: "DP-1 (1920x1080 at 60 Hz)".into(),
        rows: vec![
            Row::new("Renders/s", "58"),
            Row::new("CPU/render", "1.4 ms avg, 3.9 max"),
            Row::new("Flip interval", "16.7 ms avg, 33.3 max"),
            Row::new("Damage", "3.2 rects, 12.5% area"),
            Row::new("Clients", "9"),
            Row::new("Windows", "4"),
            Row::new("Surfaces", "37"),
            Row::new("Memory", "84.2 MB"),
        ],
    };
    let themes = interfaces::three_looks();
    let (w, h) = statspanel::size(p.rows.len(), themes[0].text);
    let step = w + 40;
    let mut c = blurred_stripes(themes.len() as i32 * step + 20, h + 60);
    for (i, theme) in themes.iter().enumerate() {
        let text = TextRenderer::load(&theme.fonts);
        let m = reprisekit::look::panel::margin(theme);
        let panel = statspanel::draw(theme, &text, &p);
        c.blit_over(30 + i as i32 * step - m.left, 30 - m.top, &panel);
    }
    c
}

pub fn render_about_system(pct: u32) -> Canvas {
    let g = |label: &str, lines: &[&str]| aboutbox::Group {
        label: label.into(),
        lines: lines.iter().map(|s| s.to_string()).collect(),
    };
    let mut logo = Canvas::new(aboutbox::LOGO as u32, aboutbox::LOGO as u32);
    logo.fill_rect(Rect::new(8, 8, 48, 48), Color::rgb(23, 147, 209));
    let system = aboutbox::System {
        logo: Some(logo),
        groups: vec![
            g("Reprise:", &["Version 0.1.0 (build a1b2c3d)", "Classic interface"]),
            g("Operating system:", &["Arch Linux", "Linux 6.9.0-1-generic (x86_64)"]),
            g("Computer:", &["den", "QEMU Standard PC (Q35 + ICH9, 2009)"]),
            g("Processor:", &["Example CPU @ 2.00GHz", "4 cores, 8 threads, up to 3.40 GHz"]),
            g("Graphics:", &["Red Hat Virtio 1.0 GPU"]),
            g("Memory:", &["16,777,216 KB", "9,542,041 KB available"]),
            g("Disk (/):", &["500.0 GB (120.0 GB free)"]),
            g("Display:", &["1920x1080 at 60 Hz"]),
            g("Session:", &["Jo Doe (jo)", "Up 3 hours, 12 minutes"]),
        ],
    };
    let themes = interfaces::three_looks().map(|t| t.with_text_size(pct));
    let size = themes[0].text.size(aboutbox::system_size(&system));
    look_columns(&themes, |theme, text| {
        let px = theme.fonts.size_px;
        let f = aboutbox::system_form(&system, text, theme.text.base_px(px), theme.text);
        vec![form_box(theme, text, size, &f)]
    })
}

/// In Details, sorted by Size twice: files first, largest first, then folders Z to A.
pub fn render_file_dialog() -> Canvas {
    render_file_dialog_in(&interfaces::classic())
}

pub fn render_file_dialog_blue_dark() -> Canvas {
    render_file_dialog_in(&interfaces::blue_theme_in(reprisekit::blue::Variant::Blue, true))
}

fn render_file_dialog_in(theme: &Theme) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let mut d = filedlg::FileDlg::new(
        filedlg::Fields {
            title: "Open".into(),
            accept_label: "Open".into(),
            mode: filedlg::DlgMode::Open,
            filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
        },
        vec![],
    );
    let entry = |id: u64, name: &str, is_dir: bool, size: u64| shellview::Entry {
        id,
        name: name.into(),
        is_dir,
        size,
        kind: if is_dir { "File Folder" } else { "Text Document" }.into(),
        modified: "9/12/2026 10:13 AM".into(),
        ..Default::default()
    };
    d.set_listing(filedlg::Folder {
        id: 1,
        parent: None,
        crumbs: vec![filedlg::Crumb { id: 1, label: "Documents".into(), depth: 0, icon: None }],
        entries: vec![
            entry(2, "Letters", true, 0),
            entry(3, "notes.txt", false, 1_024),
            entry(4, "Reports", true, 0),
            entry(5, "setup.log", false, 114_688),
            entry(6, "todo.txt", false, 32_768),
        ],
    });
    d.set_size((filedlg::CLIENT.0 + 168, filedlg::CLIENT.1 + 55));
    let (w, h) = d.client();
    let r = Rect::new(0, 0, w, h);
    d.click(r, Some(filedlg::Hit::ToolBar(3)), Default::default());
    d.click(r, Some(filedlg::Hit::Menu { level: 0, row: Some(5) }), Default::default());
    let size = Some(filedlg::Hit::Shell(shellview::Hit::Header(1)));
    for _ in 0..2 {
        d.click(r, size, Default::default());
        d.release();
    }
    let mut dc = Canvas::new(w as u32, h as u32);
    d.draw(&mut dc, &text, &theme.paint(), r, theme.fonts.size_px);
    let mut c = Canvas::new(w as u32 + 20, h as u32 + 20).filled(theme.colors.background);
    c.blit_canvas(10, 10, &dc);
    c
}

/// Under Glass's `style`, light then dark, the dark one with Organize open.
pub fn render_file_dialog_glass(style: reprisekit::glass::Style, scale: i32) -> Canvas {
    let text = TextRenderer::load(&FontConfig::default());
    let modes = [reprisekit::glass::Mode::Light, reprisekit::glass::Mode::Dark];
    let (w, h) = filedlg::SHELL_CLIENT;
    let mut c = Canvas::with_scale((2 * w + 30) as u32, (h + 20) as u32, scale)
        .filled(Color::rgb(0x23, 0x60, 0x9C));
    for (i, mode) in modes.into_iter().enumerate() {
        let g = reprisekit::glass::Settings { mode, style, ..Default::default() };
        let theme = interfaces::glass(&g);
        let place = |label: &str, pinned| reprisekit::controls::placesbar::Place {
            label: label.into(),
            icon: None,
            enabled: true,
            pinned,
        };
        let mut d = filedlg::FileDlg::new(
            filedlg::Fields {
                title: "Open".into(),
                accept_label: "Open".into(),
                mode: filedlg::DlgMode::Open,
                filters: vec!["Text Documents (*.txt)".into(), "All Files (*.*)".into()],
            },
            vec![
                place("Recent Items", false),
                place("Home", false),
                place("Desktop", false),
                place("Documents", false),
                place("Computer", false),
                place("Projects", true),
            ],
        );
        d.set_place_folders(vec![Some(7), Some(8), Some(9), Some(1), Some(10), Some(11)]);
        d.set_drives(Some(4), vec![filedlg::NavDrive { label: "Data".into(), icon: None, id: 12 }]);
        let entry = |id: u64, name: &str, is_dir: bool, size: u64| shellview::Entry {
            id,
            name: name.into(),
            is_dir,
            size,
            kind: if is_dir { "File Folder" } else { "Text Document" }.into(),
            modified: "9/12/2026 10:13 AM".into(),
            ..Default::default()
        };
        let crumb = |id: u64, label: &str, depth: usize| filedlg::Crumb {
            id,
            label: label.into(),
            depth,
            icon: None,
        };
        d.set_listing(filedlg::Folder {
            id: 1,
            parent: Some(8),
            crumbs: vec![crumb(8, "Home", 0), crumb(1, "Documents", 1)],
            entries: vec![
                entry(2, "Letters", true, 0),
                entry(3, "notes.txt", false, 1_024),
                entry(4, "Reports", true, 0),
                entry(5, "setup.log", false, 114_688),
                entry(6, "todo.txt", false, 32_768),
            ],
        });
        d.set_place_text("/home/user/Documents");
        d.follow_look(&theme.paint());
        d.restore(filedlg::Remembered { mode: shellview::Mode::Details, ..Default::default() });
        let r = Rect::new(0, 0, w, h);
        let mut dc = Canvas::with_scale(w as u32, h as u32, scale);
        d.draw(&mut dc, &text, &theme.paint(), r, theme.fonts.size_px);
        if mode == reprisekit::glass::Mode::Dark {
            let at = (60, filedlg_command_y(&theme));
            let hit = d.hit(&text, theme.fonts.size_px, r, at.0, at.1);
            let click = theme.metrics.click(at.0, at.1, 0);
            d.fit_popups(popup_fit(&theme));
            d.press_with(&text, theme.fonts.size_px, r, hit, click, false);
            d.draw(&mut dc, &text, &theme.paint(), r, theme.fonts.size_px);
            draw_file_dialog_popup(&mut d, &mut dc, &theme);
        }
        c.blit_over(10 + i as i32 * (w + 10), 10, &dc);
    }
    c
}

fn popup_fit(theme: &Theme) -> filedlg::Fit {
    let text = std::rc::Rc::new(TextRenderer::load(&FontConfig::default()));
    filedlg::Fit { text, px: theme.fonts.size_px, ..Default::default() }
}

/// `d`'s open list or menu, over the dialog drawn at (0, 0) of `c`.
pub fn draw_file_dialog_popup(d: &mut filedlg::FileDlg, c: &mut Canvas, theme: &Theme) {
    use reprisekit::controls::hosted::Hosted;
    let fit = popup_fit(theme);
    let text = fit.text.clone();
    d.fit_popups(fit);
    let p = filedlg::Popped { dlg: d };
    (0..p.spots().len()).for_each(|level| p.draw_level(level, c, (0, 0), theme, &text));
}

/// A point over Organize on the Glass dialog's command bar.
fn filedlg_command_y(theme: &Theme) -> i32 {
    use reprisekit::controls::{commandbar, navrow};
    let cm = theme.controls();
    navrow::height(&cm) + cm.rebar.closing + commandbar::height(&cm) / 2
}

/// On Tahoma Bold 14 pt, then with the family alone, then family and size.
pub fn render_font_dialog(scale: i32) -> Canvas {
    let families = ["Arial", "DejaVu Sans", "DejaVu Sans Mono", "Lucida Console", "Tahoma"]
        .map(String::from)
        .to_vec();
    let pick = fontdlg::Pick { family: "Tahoma".into(), style: fontdlg::Style::Bold, size: 14 };
    let sample = TextRenderer::load(&FontConfig {
        family: vec![pick.family.clone()],
        antialias: true,
        ..FontConfig::default()
    });
    let forms = [
        fontdlg::form(&families, &pick),
        fontdlg::family_form(&families, &pick.family),
        fontdlg::size_form(&families, &pick.family, pick.size),
    ];
    let themes = interfaces::three_looks().map(|theme| theme.scaled(scale));
    look_columns(&themes, |theme, text| {
        let one = |(row, f): (usize, &form::Form)| {
            let s = fontdlg::Sample {
                text: &sample,
                bold: pick.style.bold() && row == 0,
                px: fontdlg::px(pick.size) * scale as u32,
            };
            dialog(theme, fontdlg::CLIENT, |c, p, px| fontdlg::draw(c, text, p, f, px, &s))
        };
        forms.iter().enumerate().map(one).collect()
    })
}

/// Page Setup over Print over Printing Preferences.
pub fn render_print_dialogs(scale: i32) -> Canvas {
    let setup = pagesetup::PageSetup {
        landscape: true,
        header: "&f".into(),
        footer: "Page &p".into(),
        ..pagesetup::PageSetup::on(&pagesetup::PAPERS[0])
    };
    let setting = |choices: &[&str]| printprefs::Setting {
        choices: choices.iter().map(|c| c.to_string()).collect(),
        default: choices.first().map(|c| c.to_string()),
    };
    let options = printprefs::Options {
        media: setting(&["na_letter_8.5x11in", "iso_a4_210x297mm"]),
        sides: setting(&["one-sided", "two-sided-long-edge", "two-sided-short-edge"]),
        color: setting(&["color", "monochrome"]),
        quality: setting(&["3", "4", "5"]),
    };
    let mut prefs = printprefs::Prefs::new(options.clone());
    let mut picked = prefs.form();
    picked.set_combo(printprefs::SIDES, 1);
    prefs.ok(&picked);
    let mut dests = printdlg::Dests::new(printdlg::Dest {
        name: "Laser".into(),
        info: "Office laser".into(),
        location: "Second floor".into(),
        state: printdlg::DestState::Ready,
        options: options.clone(),
    });
    dests.push(printdlg::Dest {
        name: "PDF".into(),
        info: "Virtual PDF Printer".into(),
        ..Default::default()
    });
    let forms = [
        (pagesetup::form(&setup, pagesetup::Kind::Text), pagesetup::CLIENT),
        (printdlg::form(Some(&dests), 0, 4), printdlg::CLIENT),
        (prefs.form(), printprefs::CLIENT),
    ];
    let themes = interfaces::three_looks().map(|theme| theme.scaled(scale));
    look_columns(&themes, |theme, text| {
        let one = |(i, (f, client)): (usize, &(form::Form, (i32, i32)))| {
            dialog(theme, *client, |c, p, px| match i {
                0 => pagesetup::draw(c, text, p, f, px),
                _ => form::draw(c, text, p, f, true, px),
            })
        };
        forms.iter().enumerate().map(one).collect()
    })
}

/// Page 2 of 3 of a text with a header and footer.
pub fn render_print_preview(scale: i32) -> Canvas {
    let a4 = (21000, 29700);
    let (w, h) = printpreview::CLIENT;
    let mut page = Canvas::new(2480, 3508).filled(Color::rgb(255, 255, 255));
    let ink = Color::rgb(0, 0, 0);
    page.fill_rect(Rect::new(1040, 110, 400, 40), ink);
    for row in 0..44 {
        let len = 1890 * (4 + row % 5) / 8;
        page.fill_rect(Rect::new(236, 236 + row * 68, len, 40), ink);
    }
    page.fill_rect(Rect::new(1140, 3360, 200, 40), ink);
    let looks = interfaces::three_looks().map(|theme| {
        let theme = Theme { look: theme.look.at_scale(scale), ..theme };
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let mut pv = printpreview::Preview::new(a4);
        pv.laid(3);
        pv.go(1);
        let r = Rect::new(0, 0, w, h);
        let units = theme.text;
        let lay = printpreview::layout(&pv, r, scale, units, &theme.controls());
        if let Some((n, size)) = pv.wanted(&lay) {
            let at = Rect::new(0, 0, a4.0, a4.1);
            pv.show(n, printpreview::sheet(&page, at, a4, size));
        }
        let lay = printpreview::layout(&pv, r, scale, units, &theme.controls());
        let mut win = Canvas::with_scale(w as u32, h as u32, scale).filled(p.cs.button_face);
        printpreview::draw(&mut win, &text, &p, &pv, &lay, theme.fonts.size_px);
        win
    });
    grid(desktop, 10 * scale, &[looks.into()])
}

/// Choose Details with widths, and the plain column picker.
pub fn render_column_pick() -> Canvas {
    let rows = |widths: bool| {
        ["Name", "Size", "Type", "Date Modified"]
            .iter()
            .enumerate()
            .map(|(i, label)| columnpick::Row {
                id: i,
                label: label.to_string(),
                shown: i != 2,
                width: widths.then_some(100 + i as i32 * 10),
            })
            .collect()
    };
    let mut sized = columnpick::ColumnPick::new("Pick the details this folder shows.", rows(true));
    sized.select(3);
    let plain = columnpick::ColumnPick::new("Pick the columns.", rows(false));
    look_columns(&interfaces::three_looks(), |theme, text| {
        vec![
            form_box(theme, text, columnpick::client(true), &sized.form),
            form_box(theme, text, columnpick::client(false), &plain.form),
        ]
    })
}
