//! The Rename dialog for several items in Classic, Blue and Glass light and dark, replacing with
//! a clash, with a text in front, numbering and by date taken, then a drive name's limit balloon with its stem up and down, written to
//! `target/reprisekit-gallery-rename@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::batchrename::{self, Fields, Row, Scheme};
use reprisekit::controls::form;
use reprisekit::controls::sortphotos;
use reprisekit::controls::tooltip::{self, Stem};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig, Theme};

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![
        ("Classic".to_string(), interfaces::classic()),
        (
            "Blue".to_string(),
            interfaces::blue_theme(reprisekit::blue::Variant::ALL[0]),
        ),
    ];
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

fn forms() -> Vec<form::Form> {
    let fields = Fields {
        scheme: Scheme::Replace,
        find: "IMG_".into(),
        with: "Holiday ".into(),
        ignore_case: true,
        front: "2024 ".into(),
        base: "Photo".into(),
        zeros: true,
        keep_ext: true,
    };
    let names = ["IMG_0041.jpg", "img_0042.jpg", "IMG_0043.png", "notes.txt"];
    let mut replace = batchrename::form(&fields);
    let rows: Vec<Row> = names
        .iter()
        .enumerate()
        .map(|(i, old)| Row {
            old: old.to_string(),
            new: old.replace("IMG_", "Holiday ").replace("img_", "Holiday "),
            problem: (i == 2).then(|| "in use".to_string()),
            note: None,
            undated: false,
        })
        .collect();
    batchrename::set_preview(&mut replace, &rows, false);
    let mut number = batchrename::form(&Fields {
        scheme: Scheme::Number,
        ..fields.clone()
    });
    let rows: Vec<Row> = names
        .iter()
        .enumerate()
        .map(|(i, old)| {
            let ext = old.rsplit_once('.').map_or("", |(_, e)| e);
            Row {
                old: old.to_string(),
                new: format!("Photo ({:02}).{ext}", i + 1),
                problem: None,
                note: None,
                undated: false,
            }
        })
        .collect();
    batchrename::set_preview(&mut number, &rows, true);
    let mut front = batchrename::form(&Fields {
        scheme: Scheme::Front,
        ..fields.clone()
    });
    let rows = names.map(|old| Row {
        old: old.to_string(),
        new: format!("2024 {old}"),
        problem: None,
        note: None,
        undated: false,
    });
    batchrename::set_preview(&mut front, &rows, true);
    let mut date = batchrename::form(&Fields {
        scheme: Scheme::Date,
        ..fields.clone()
    });
    let rows = names.map(|old| {
        let dated = old != "notes.txt" && old != names[0];
        let ext = old.rsplit_once('.').map_or("", |(_, e)| e);
        let new = match (dated, old == names[1]) {
            (false, _) => old.to_string(),
            (_, second) => {
                let count = if second { " (2)" } else { "" };
                format!("2024-07-15 20.05.00{count}.{ext}")
            }
        };
        Row {
            old: old.to_string(),
            new,
            problem: None,
            note: (!dated).then(|| "no date".into()),
            undated: !dated,
        }
    });
    batchrename::set_preview(&mut date, &rows, true);
    batchrename::set_files(&mut date, 2, 1, 1);
    let mut long = batchrename::form(&fields);
    let rows: Vec<Row> = (43..46)
        .map(|n| Row {
            old: format!("Letter to the housing office number {n}.txt"),
            new: "Letter to the housing office number 44.txt".into(),
            problem: (n != 44).then(|| "name in use".into()),
            note: None,
            undated: false,
        })
        .collect();
    batchrename::set_preview(&mut long, &rows, false);
    let by_month = |changed| sortphotos::Choice {
        changed,
        by_month: true,
        along: true,
    };
    let mut bills = sortphotos::form(by_month(true), false);
    let plan = sortphotos::Plan {
        folders: vec![("2024-07".into(), 12), ("2024-08".into(), 9)],
        along: 2,
        loading: 1,
        ..Default::default()
    };
    sortphotos::set_plan(&mut bills, &plan);
    sortphotos::set_whole(&mut bills);
    let mut sort = sortphotos::form(by_month(false), true);
    let plan = sortphotos::Plan {
        folders: vec![("2024-07".into(), 128), ("2024-08".into(), 1)],
        blocked: vec![("2023-12".into(), 2)],
        by_name: vec![("2024-08".into(), vec!["IMG-20240801-WA0001.jpg".into()])],
        along: 5,
        companions: 1,
        undated: ["IMG_0001.jpg", "scan.png", "clip.avi"]
            .map(String::from)
            .into(),
        placed: 0,
        loading: 0,
    };
    sortphotos::set_plan(&mut sort, &plan);
    vec![replace, front, number, date, long, sort, bills]
}

pub fn render(s: i32) -> Canvas {
    let (cw, ch) = batchrename::CLIENT;
    let looks = looks();
    let forms = forms();
    let label_w = 90;
    let balloons_x = label_w + forms.len() as i32 * (cw + 10);
    let (w, h) = (balloons_x + 360, looks.len() as i32 * (ch + 10));
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    for (i, (name, base)) in looks.iter().enumerate() {
        let y = i as i32 * (ch + 10);
        head.draw(
            &mut c,
            Rect::new(4, y + 4, label_w - 8, 16).scaled(s),
            name,
            true,
            Color::rgb(0xFF, 0xFF, 0xFF),
            Align::Left,
            11 * s as u32,
        );
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        for (j, f) in forms.iter().enumerate() {
            let mut d = Canvas::new((cw * s) as u32, (ch * s) as u32);
            d.fill_rect(d.bounds(), p.cs.button_face);
            form::draw(&mut d, &text, &p, f, true, theme.fonts.size_px);
            c.blit_canvas((label_w + j as i32 * (cw + 10)) * s, y * s, &d);
        }
        let (title, body) = (
            "Name too long",
            "This drive's name can be at most 11 characters long.",
        );
        let mut by = y;
        for stem in [Stem::Up, Stem::Down] {
            let b = tooltip::draw_balloon_tip_at(&theme, &text, title, body, 1, stem);
            c.blit_over(balloons_x * s, by * s, &b);
            by += b.height as i32 / s + 10;
        }
    }
    c
}
