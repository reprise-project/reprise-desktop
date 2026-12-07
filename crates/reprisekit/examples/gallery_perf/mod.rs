//! The performance graph and meters, and three peak meters (low, loud, greyed), in Classic, Blue
//! and Glass light and dark, written to `target/reprisekit-gallery-perf@<scale>.png`; and a usage
//! list (wide, narrow), written to `target/reprisekit-gallery-usage-list@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::peakmeter::{self, PeakMeter};
use reprisekit::controls::perfgraph::{self, History};
use reprisekit::controls::usagelist::{self, Row, Spacing};
use reprisekit::interface::Interface;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;

fn looks() -> Vec<Theme> {
    let mut out = vec![
        interfaces::classic(),
        interfaces::theme_for(Interface::Blue),
    ];
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        out.push(interfaces::theme_with(
            Interface::Glass,
            Default::default(),
            false,
            &g,
        ));
    }
    out
}

pub fn render(scale: i32) -> Canvas {
    let mut cpu = History::new(100);
    let mut mem = History::new(100);
    let mut swap = History::new(100);
    for i in 0..140 {
        let t = f64::from(i);
        cpu.push(0.35 + (t * 0.21).sin() * 0.25 + (t * 0.05).cos() * 0.1);
        mem.push(0.55 + t * 0.001);
        swap.push(0.08);
    }
    let (w, h) = (420, 120);
    let looks = looks();
    let mut c = Canvas::with_scale(w as u32, (h * looks.len() as i32) as u32, scale);
    for (i, theme) in looks.iter().enumerate() {
        let look = theme.look.at_scale(scale);
        let p = Paint {
            look: &look,
            ..theme.paint()
        };
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let y = i as i32 * h;
        c.fill_rect(Rect::new(0, y, w, h), theme.colors.button_face);
        perfgraph::draw_meter(
            &mut c,
            &text,
            &p,
            Rect::new(8, y + 8, 60, 104),
            0.42,
            "42 %",
            px,
        );
        perfgraph::draw(&mut c, &p, Rect::new(76, y + 8, 140, 104), &[&cpu]);
        perfgraph::draw(&mut c, &p, Rect::new(224, y + 8, 148, 104), &[&mem, &swap]);
        for (k, (level, enabled)) in [(0.2, true), (0.85, true), (0.5, false)].iter().enumerate() {
            let x = 382 + k as i32 * (peakmeter::WIDTH + 4);
            let lay = peakmeter::layout(Rect::new(x, y + 8, peakmeter::WIDTH, 104));
            let m = PeakMeter {
                level: *level,
                hold: None,
                enabled: *enabled,
            };
            peakmeter::draw(&mut c, &p, &m, &lay);
        }
    }
    c
}

pub fn usage_list(scale: i32) -> Canvas {
    let row = |name: &str, aside: &str, lines: &str, fill: Option<f64>, used: &str| Row {
        name: name.into(),
        aside: aside.into(),
        lines: lines.into(),
        share: fill.map_or_else(String::new, |f| format!("{:.0} %", f * 100.0)),
        fill,
        used: used.into(),
        total: "476 GB".into(),
    };
    let rows = [
        row("/dev/nvme0n1p1", "vfat", "/boot", Some(0.11), "52.4 GB"),
        row(
            "/dev/nvme0n1p2",
            "btrfs",
            "/, /home, /srv, /var/lib/containers/storage",
            Some(0.64),
            "305 GB",
        ),
        row("/dev/nvme0n1p3", "", "Not mounted", None, ""),
    ];
    let spacing = Spacing {
        line: 13,
        step: 15,
        gap: 8,
        between: 9,
    };
    let (w, h) = (420, 250);
    let looks = looks();
    let mut c = Canvas::with_scale(w as u32, (h * looks.len() as i32) as u32, scale);
    for (i, theme) in looks.iter().enumerate() {
        let look = theme.look.at_scale(scale);
        let p = Paint {
            look: &look,
            ..theme.paint()
        };
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let y = i as i32 * h;
        c.fill_rect(Rect::new(0, y, w, h), theme.colors.button_face);
        for (x, width) in [(8, 240), (264, 140)] {
            let lay = usagelist::layout(&rows, &text, px, (x, y + 8), width, spacing);
            usagelist::draw(&mut c, &text, &p, &rows, &lay, px);
        }
    }
    c
}
