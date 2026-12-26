use super::layout::property_sheet;
use crate::interfaces;
use reprisekit::classic::widgets::CheckState;
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::controls::{
    filesheet, form, iconview, replacebox, shellview, switcher, taskpreview,
};
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, Theme};

pub fn page_files(mut c: Canvas, theme: &Theme, text: &TextRenderer) -> Canvas {
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let p = theme.paint();

    {
        let l = switcher::SwitcherLayout::thumbnails(
            3,
            1,
            Rect::new(20, 9362, 448, 138),
            switcher::CLASSIC,
        );
        let canvas = l.canvas();
        let mut panel = Canvas::new(canvas.width as u32, canvas.height as u32);
        let mut icon = Canvas::new(32, 32);
        icon.fill_rect(Rect::new(2, 4, 28, 24), Color::rgb(80, 193, 255));
        let pic = |k: usize| Some(taskpreview::fit(400, 300, l.wells[k], 1));
        let cells = [
            switcher::ThumbCell { icon: Some(&icon), picture: pic(0), still: None },
            switcher::ThumbCell { icon: Some(&icon), picture: pic(1), still: None },
            switcher::ThumbCell { icon: Some(&icon), picture: None, still: None },
        ];
        switcher::draw_thumbnails(&mut panel, theme, &l, &cells, 1, Some(2));
        switcher::draw_title(&mut panel, theme, text, &l, "Terminal");
        for r in cells.iter().filter_map(|c| c.picture) {
            panel.fill_rect(r, Color::rgb(255, 255, 255));
        }
        let mut badges = Canvas::new(canvas.width as u32, canvas.height as u32);
        switcher::draw_badges(&mut badges, theme, &l, &cells);
        panel.blit_canvas(0, 0, &badges);
        c.blit_canvas(l.rect.x, l.rect.y, &panel);
    }

    {
        let facts = filesheet::BinFacts {
            type_name: "Text Document".into(),
            origin: "Desktop".into(),
            size: "1.00 KB".into(),
            deleted: Some("Today, September 23, 2026, 10:02:15 AM".into()),
            created: Some("Today, September 23, 2026, 9:41:07 AM".into()),
            read_only: false,
            hidden: false,
        };
        let page = filesheet::bin_page(&facts, "readme.txt", None);
        let sheet =
            PropSheet::new(&["General"], vec![page], (filesheet::SHEET_W, filesheet::BIN_SHEET_H));
        c.blit_canvas(10, 9823, &property_sheet(theme, text, &sheet));
    }

    {
        for (x, has_dir, read_only) in
            [(10, false, CheckState::Mixed), (400, true, CheckState::Off)]
        {
            let choice = |selected, enabled| filesheet::Choice {
                rows: ["No access", "Can open", "Can open and change"].map(String::from).into(),
                selected,
                enabled,
            };
            let facts = filesheet::SetFacts {
                has_dir,
                count: if has_dir { "2 Files, 2 Folders" } else { "2 Files, 0 Folders" }.into(),
                type_text: if has_dir { "Multiple Types" } else { "All of type Text Document" }
                    .into(),
                location: "All in /home/user/Desktop".into(),
                size: "148 bytes (148 bytes)".into(),
                on_disk: "8.00 KB (8,192 bytes)".into(),
                read_only,
                hidden: CheckState::Off,
                fixed: Default::default(),
                rights: has_dir.then(|| filesheet::RightsFacts {
                    owner: ("user (you)".into(), 6),
                    lines: vec![
                        ("Owner: open, add and delete items".into(), 0),
                        ("Group domain-users-of-the-company:".into(), 1),
                        ("Everyone else:".into(), 0),
                    ],
                    choices: Some(filesheet::ChoiceFacts {
                        group: choice(1, true),
                        others: choice(0, false),
                        inside: Some(true),
                        folder: None,
                        notes: vec![("Folder 'home' above lets no one else in anyway.".into(), 0)],
                    }),
                }),
            };
            let icon = Some(filesheet::set_picture(1));
            let (page, height) = filesheet::set_page(&facts, icon);
            let sheet = PropSheet::new(&["General"], vec![page], (filesheet::SHEET_W, height));
            c.blit_canvas(x, 10253, &property_sheet(theme, text, &sheet));
        }
    }

    {
        let rows = |is_dir| {
            let facts = filesheet::Facts {
                is_dir,
                type_name: "File Folder".into(),
                location: "/home/user".into(),
                size: "4.00 KB (4,096 bytes)".into(),
                on_disk: "4.00 KB (4,096 bytes)".into(),
                contains: Some("1 Files, 0 Folders".into()),
                ..Default::default()
            };
            filesheet::general_page(&facts, "Reports", None, None)
        };
        for (x, tab) in [(10, filesheet::Tab::Sharing), (400, filesheet::Tab::Compatibility)] {
            let (page, height) = rows(true);
            let mut sheet = filesheet::sheet(page, height, &[tab], |_| unreachable!());
            sheet.open_tab(1);
            c.blit_canvas(x, 10741, &property_sheet(theme, text, &sheet));
        }
        let values: [String; 6] =
            ["Report", "", "Ann", "", "q3", "First draft\nfor review"].map(String::from);
        let photo = filesheet::PhotoFacts {
            taken: Some("Monday, September 14, 2026, 3:43:34 PM".into()),
            camera: Some("Canon EOS 5D".into()),
        };
        for (x, values, photo) in [(10, Some(&values), photo), (400, None, Default::default())] {
            let (page, height) = rows(false);
            let mut sheet = filesheet::sheet(page, height, &[filesheet::Tab::Summary], |_| {
                filesheet::summary_page(values, &photo)
            });
            sheet.open_tab(1);
            c.blit_canvas(x, 11229, &property_sheet(theme, text, &sheet));
        }
        let (page, height) = rows(true);
        let mut sheet =
            filesheet::sheet(page, height, &[filesheet::Tab::Customize], |_| unreachable!());
        sheet.open_tab(1);
        c.blit_canvas(10, 11717, &property_sheet(theme, text, &sheet));
        let names: Vec<String> =
            filesheet::FOLDER_ICON_NAMES.iter().map(|n| n.to_string()).collect();
        let swatches = (0..names.len())
            .map(|i| {
                let mut ic = Canvas::new(32, 32);
                let shade = (40 + (i * 37) % 180) as u8;
                ic.fill_rect(Rect::new(4, 4, 24, 24), Color::rgb(shade, 90, 200 - shade / 2));
                Some(ic)
            })
            .collect();
        let mut list = reprisekit::controls::iconlist::IconList::new(names, swatches, None);
        list.pick("folder-music");
        let (cw, ch) = filesheet::CHANGE_ICON_SIZE;
        let mut ci_c = Canvas::new(cw as u32, ch as u32);
        ci_c.fill_rect(ci_c.bounds(), cs.button_face);
        form::draw(
            &mut ci_c,
            text,
            &p,
            &filesheet::change_icon_form("hicolor", list, true),
            true,
            px,
        );
        c.blit_canvas(400, 11717, &ci_c);
        {
            use reprisekit::art::userpic::{ALL, draw};
            use reprisekit::controls::iconlist::{self, Flow, IconList};
            let flow = Flow::Grid { icon: 48 };
            let pictures = ALL.iter().map(|p| Some(draw(*p, 48))).collect();
            let names = ALL.iter().map(|p| p.name()).collect();
            let list = IconList { flow, ..IconList::new(names, pictures, Some(5)) };
            let r = Rect::new(0, 0, 228, 116);
            let cm = theme.controls();
            let lay = iconlist::layout_grown(flow, r, &cm, reprisekit::theme::TextUnits::ONE);
            let mut grid = Canvas::new(r.width as u32, r.height as u32);
            iconlist::draw(&mut grid, &p, &list, &lay, true, None);
            c.blit_canvas(704, 11717, &grid);
        }

        c.fill_rect(Rect::new(0, 12163, 950, 494), cs.background);
        let (page, height) = rows(false);
        let facts = filesheet::ShortcutFacts {
            name: "Firefox".into(),
            target_type: "Application".into(),
            target_location: "bin".into(),
            symlink: false,
            fields: ["firefox %u".into(), "/home/user".into(), "Browse the web".into()],
        };
        let sheet = filesheet::sheet(
            page,
            height,
            &filesheet::sheet_tabs(filesheet::Over::Launcher),
            |_| filesheet::shortcut_page(&facts, None),
        );
        c.blit_canvas(10, 12171, &property_sheet(theme, text, &sheet));
        let mut list = reprisekit::controls::iconlist::IconList::new(
            vec!["firefox".into(), "web-browser".into()],
            vec![None, None],
            None,
        );
        list.pick("firefox");
        let mut ci_c = Canvas::new(cw as u32, ch as u32);
        ci_c.fill_rect(ci_c.bounds(), cs.button_face);
        form::draw(
            &mut ci_c,
            text,
            &p,
            &filesheet::change_icon_form("hicolor", list, false),
            true,
            px,
        );
        c.blit_canvas(400, 12171, &ci_c);
    }

    {
        c.fill_rect(Rect::new(400, 9823, 260, 190), cs.background);
        let ghost = |at, name| iconview::Ghost { at, name, icon: None, shortcut: false };
        let ghosts =
            [ghost((0, 0), "a.txt"), ghost((75, 0), "Photos"), ghost((0, 75), "Shortcut to Notes")];
        if let Some((img, _)) = iconview::drag_image(
            theme,
            text,
            &ghosts,
            iconview::Cell::square(iconview::CELL),
            (37, 37),
            iconview::Ground::Wallpaper,
        ) {
            c.blit_over(420, 9843, &img);
        }
    }

    {
        c.fill_rect(Rect::new(670, 9823, 270, 190), cs.background);
        let sv = shellview::sample(shellview::Mode::List, false);
        let lay = shellview::layout(&sv, Rect::new(0, 0, 250, 150), &theme.controls());
        let rows: Vec<shellview::DragRow> = [2, 3, 5]
            .iter()
            .map(|&index| shellview::DragRow { index, icon: sv.entries[index].icon.as_deref() })
            .collect();
        let at = (lay.cells[2].x + 30, lay.cells[2].y + 8);
        if let Some((img, _)) = shellview::drag_image(theme, text, &sv, &lay, &rows, at) {
            c.blit_over(690, 9843, &img);
        }
    }

    c
}

pub fn page_blue(mut c: Canvas, theme: &Theme, text: &TextRenderer) -> Canvas {
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let p = theme.paint();

    {
        let blue_theme = interfaces::theme_for(Interface::Blue);
        c.fill_rect(Rect::new(0, 9575, 950, 238), cs.background);
        let size = look::sample::APPEARANCE_SIZE;
        c.blit_canvas(10, 9585, &look::draw_sample(&blue_theme, 1, text, size, None));
    }

    {
        let band_y = 12657;
        c.fill_rect(Rect::new(0, band_y, 950, 494), cs.background);
        let general = || {
            let facts = filesheet::Facts {
                type_name: "Shortcut".into(),
                description: Some("Documents".into()),
                location: "/home/user/Desktop".into(),
                size: "20 bytes (20 bytes)".into(),
                on_disk: "0 bytes".into(),
                modified: "Today, October 04, 2026, 11:39:12 AM".into(),
                accessed: "Today, October 04, 2026, 11:39:12 AM".into(),
                ..Default::default()
            };
            filesheet::general_page(&facts, "Docs", None, None)
        };
        let link = filesheet::ShortcutFacts {
            name: "Docs".into(),
            target_type: "File Folder".into(),
            target_location: "user".into(),
            symlink: true,
            fields: ["/home/user/Documents".into(), String::new(), String::new()],
        };
        let web =
            filesheet::WebFacts { name: "Example".into(), url: "https://example.org/".into() };
        let sheets =
            [(filesheet::Over::Symlink { runs: false }, 10), (filesheet::Over::WebLink, 400)];
        for (over, x) in sheets {
            let (page, height) = general();
            let sheet =
                filesheet::sheet(page, height, &filesheet::sheet_tabs(over), |tab| match tab {
                    filesheet::Tab::WebDocument => filesheet::web_page(&web, None),
                    _ => filesheet::shortcut_page(&link, None),
                });
            c.blit_canvas(x, band_y + 8, &property_sheet(theme, text, &sheet));
        }
    }

    {
        let band_y = 13151;
        c.fill_rect(Rect::new(0, band_y, 950, 440), cs.background);
        let facts = filesheet::DriveFacts {
            type_name: "USB Drive".into(),
            file_system: "vfat".into(),
            used: "12.3 GB (13,207,024,435 bytes)".into(),
            free: "47.6 GB (51,110,054,707 bytes)".into(),
            capacity: "59.9 GB (64,317,079,142 bytes)".into(),
            space: (13_207_024_435, 64_317_079_142),
            device: "/dev/sdb1".into(),
            eject: true,
            label: Some("KINGSTON".into()),
        };
        let page = filesheet::drive_page(&facts, "USB Drive", None);
        let sheet = PropSheet::new(
            &["General"],
            vec![page],
            (filesheet::SHEET_W, filesheet::DRIVE_SHEET_H),
        );
        c.blit_canvas(10, band_y + 8, &property_sheet(theme, text, &sheet));

        let side = |size: &str, dims| {
            Box::new(replacebox::Side {
                size: size.into(),
                dims: Some(dims),
                modified: "Monday, September 21, 2026, 4:05:12 PM".into(),
                icon: None,
                picture: None,
            })
        };
        let fields = replacebox::Fields {
            for_good: true,
            op: replacebox::Op::Put,
            name: "Beach.jpg".into(),
            folder: Some("Album".into()),
            subject: replacebox::Subject::File {
                existing: side("0.98 MB", (2000, 1500)),
                incoming: side("3.41 MB", (4000, 3000)),
            },
            icon: None,
            for_all: Some(false),
            skip_same: Some(replacebox::SkipSame { ticked: true, moves: true }),
            comparing: None,
            pictures: true,
            same: false,
            cancels: Some(replacebox::Work::Move),
            keep_both: true,
        };
        let (w, h) = replacebox::client(&fields, text, px, theme.text);
        let mut box_c = Canvas::new(w as u32, h as u32);
        let f = replacebox::form(&fields, text, px, theme.text);
        form::draw_on_face(&mut box_c, text, &p, &f, px);
        c.blit_canvas(400, band_y + 8, &box_c);
    }

    c
}
