//! The Volume Control body under Glass light and dark: the Playback view with icons, meters
//! (one line muted) and a cut title, then the Recording view, written to
//! `target/reprisekit-gallery-mixer@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::mixer::{self, Check, Line, Mixer};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, Theme};

const GAP: i32 = 12;

fn line(key: &str, title: &str, volume: usize, check: Check, checked: bool) -> Line {
    Line {
        key: key.into(),
        title: title.into(),
        volume,
        balance: Some(mixer::BALANCE_CENTRE),
        check,
        checked,
        live: true,
        boost: false,
        output: None,
    }
}

/// A 32 px stand-in icon: a square in `colour`.
fn icon(colour: Color) -> Canvas {
    let mut c = Canvas::new(32, 32);
    c.fill_rect(Rect::new(4, 4, 24, 24), colour);
    c
}

pub fn render(scale: i32) -> Canvas {
    let looks: Vec<Theme> = [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ]
    .into_iter()
    .map(|mode| {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
    })
    .collect();
    let playback = [
        line("master", "Speakers", 42, Check::MuteAll, false),
        line("app:a", "Firefox", 50, Check::Mute, false),
        line(
            "app:b",
            "speech-dispatcher-espeak-ng",
            30,
            Check::Mute,
            true,
        ),
    ];
    let recording = [
        line("source:a", "Microphone", 36, Check::Select, true),
        line("source:b", "Line In", 18, Check::Select, false),
    ];
    let mut play = Mixer::new(&playback, false);
    let colours = [(0x30, 0x70, 0xC0), (0xE0, 0x70, 0x20), (0x40, 0xA0, 0x40)];
    for (l, (r, g, b)) in playback.iter().zip(colours) {
        play.icons.insert(l.key.clone(), icon(Color::rgb(r, g, b)));
    }
    for (key, level) in [("master", 0.8), ("app:a", 0.7), ("app:b", 0.4)] {
        play.levels.insert(key.into(), level);
    }
    let rec = Mixer::new(&recording, false);
    let (pw, ph) = play.size(&looks[0]);
    let (rw, rh) = rec.size(&looks[0]);
    let w = GAP + pw + GAP + rw + GAP;
    let h = GAP + looks.len() as i32 * (ph.max(rh) + GAP);
    let mut c = Canvas::with_scale(w as u32, h as u32, scale);
    c.fill_rect(Rect::new(0, 0, w, h), Color::rgb(0x60, 0x60, 0x60));
    for (i, theme) in looks.iter().enumerate() {
        let text = TextRenderer::load(&theme.fonts);
        let y = GAP + i as i32 * (ph.max(rh) + GAP);
        for (m, x) in [(&play, GAP), (&rec, GAP + pw + GAP)] {
            let (mw, mh) = m.size(theme);
            let lay = mixer::layout(m, theme, &text, Rect::new(x, y, mw, mh));
            mixer::draw(&mut c, theme, &text, m, &lay);
        }
    }
    c
}
