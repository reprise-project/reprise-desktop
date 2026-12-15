//! The login screen's states and locks in each interface at 800x600, some over a picture, the
//! locks again with a player playing, each login screen with Ease of Access focused, Glass under
//! High Contrast last, written to
//! `target/reprisekit-gallery-logon@<scale>.png`.

mod glass;
pub mod motion;
pub mod security;

use crate::interfaces::{default_wallpaper, theme_with};
use reprisekit::art::userpic;
use reprisekit::blue::{Tone, Variant};
use reprisekit::interface::Interface;
use reprisekit::interfaces::logon::{draw_logon, logon_layout};
use reprisekit::logon::{Logon, LogonKey, LogonUser, Part, PowerAction, UserNote, text};
use reprisekit::media::{NowPlaying, Transport};
use reprisekit::pointer::Interaction;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Color;
use reprisekit::wallpapers;

const OUTPUT: Rect = Rect::new(0, 0, 800, 600);
const GAP: i32 = 10;
const COLS: i32 = 3;

pub fn users() -> Vec<LogonUser> {
    [
        ("alice", "Alice Liddell"),
        ("bob", ""),
        ("carol", "Carol Shaw"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, real))| LogonUser {
        name: name.into(),
        real_name: real.into(),
        picture: Some(userpic::draw(userpic::ALL[i], userpic::SAVED_PX)),
        note: [Some(UserNote::Remote), Some(UserNote::LoggedOn), None][i],
        stock: i,
    })
    .collect()
}

/// Each screen, its Blue scheme and the built-in wallpaper standing in for a picture beneath.
fn screens() -> Vec<(Logon, Tone, Option<&'static str>)> {
    let empty = Logon::new(Interface::Classic, Vec::new(), false, None);
    let mut filled = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    filled.key(LogonKey::Text("hunter2"));
    let mut message = filled.clone();
    message.fail(text::incorrect());
    let mut alt = filled.clone();
    alt.key(LogonKey::Alt);
    let mut busy = filled.clone();
    busy.set_busy(true);
    let mut caps = filled.clone();
    caps.caps_lock = true;
    let mut badge = filled.clone();
    badge.layout = Some("EN".into());
    badge.message = Some(text::power_refused());
    badge.focus = Part::Layout;
    let starts = [Interface::Classic, Interface::Blue, Interface::Glass]
        .map(|i| Logon::new(i, users(), true, Some("carol")));
    let admins = starts.clone().map(|mut m| {
        m.admin(PowerAction::PowerOff);
        m
    });
    let pictured = [
        (filled.clone(), "tarn/dusk"),
        (starts[1].clone(), "tarn/dusk"),
        (starts[1].clone(), "tarn/day"),
    ]
    .map(|(mut m, picture)| {
        m.over_picture = true;
        (m, Variant::Blue.into(), Some(picture))
    });
    let eased = starts.clone().map(|mut m| {
        m.ease_of_access = true;
        m.focus = Part::EaseOfAccess;
        (m, Variant::Blue.into(), None)
    });
    let locks = [Interface::Classic, Interface::Blue, Interface::Glass]
        .map(|i| Logon::locked(i, users().remove(0), true, true));
    let playing = locks.clone().map(|mut m| {
        m.set_media(Some(NowPlaying {
            title: "Night Drive".into(),
            artist: "The Examples".into(),
            playing: true,
            can_previous: true,
            can_next: true,
            can_play: true,
            can_pause: true,
        }));
        m.lit = Some((Part::Media(Transport::Next), Interaction::Hot));
        m
    });
    [empty, filled, message, alt, busy, caps, badge]
        .into_iter()
        .chain(starts)
        .chain(admins)
        .chain(locks)
        .chain(playing)
        .map(|m| (m, Variant::Blue.into()))
        .chain(blue_screens())
        .chain(
            glass::screens()
                .into_iter()
                .map(|m| (m, Variant::Blue.into())),
        )
        .map(|(m, v)| (m, v, None))
        .chain(pictured)
        .chain(eased)
        .collect()
}

/// Blue's tiles with one hot, a tile open empty, with a message, Caps Lock and the badge, and
/// busy, the typed screen plain and with Alt's underlines, then the open tile with its message
/// and the badge focused in Olive Green and Silver, and the hot tile and the open tile with its
/// message in Blue's dark twin.
fn blue_screens() -> Vec<(Logon, Tone)> {
    let rest = Logon::new(Interface::Blue, users(), true, Some("carol"));
    let mut hot = rest.clone();
    hot.lit = Some((Part::Tile(0), Interaction::Hot));
    let mut open = rest.clone();
    open.click(Part::Tile(1));
    let mut message = open.clone();
    message.key(LogonKey::Text("x"));
    message.fail(text::incorrect());
    message.caps_lock = true;
    message.layout = Some("EN".into());
    let mut busy = open.clone();
    busy.key(LogonKey::Text("hunter2"));
    busy.set_busy(true);
    let typed = Logon::new(Interface::Blue, Vec::new(), false, None);
    let mut typed_alt = typed.clone();
    typed_alt.key(LogonKey::Alt);
    let mut focused = message.clone();
    focused.focus = Part::Layout;
    let dark = Tone::new(Variant::Blue, true);
    [hot.clone(), open, message.clone(), busy, typed, typed_alt]
        .map(|m| (m, Variant::Blue.into()))
        .into_iter()
        .chain([Variant::Olive, Variant::Silver].map(|v| (focused.clone(), v.into())))
        .chain([(hot, dark), (message, dark)])
        .collect()
}

pub fn render(scale: i32) -> Canvas {
    let screens: Vec<_> = (screens().into_iter())
        .map(|(m, v, picture)| (m, v, picture, None))
        .chain(
            (glass::contrast_screens().into_iter())
                .map(|(m, k)| (m, Variant::Blue.into(), None, Some(k))),
        )
        .collect();
    let rows = (screens.len() as i32 + COLS - 1) / COLS;
    let at = |i: i32, n: i32| (GAP + i * (n + GAP)) * scale;
    let mut c = Canvas::new(
        at(COLS, OUTPUT.width) as u32,
        at(rows, OUTPUT.height) as u32,
    );
    c.fill_rect(c.bounds(), Color::rgb(0x60, 0x60, 0x60));
    for (i, (m, v, picture, contrast)) in screens.iter().enumerate() {
        let g = reprisekit::glass::Settings {
            contrast: *contrast,
            ..Default::default()
        };
        let theme = theme_with(m.interface, v.variant, v.dark, &g).scaled(scale);
        let text = TextRenderer::load(&theme.fonts);
        let l = logon_layout(m, &theme, &text, OUTPUT);
        let (w, h) = (
            (OUTPUT.width * scale) as u32,
            (OUTPUT.height * scale) as u32,
        );
        let mut screen = match default_wallpaper(m.interface) {
            _ if contrast.is_some() => {
                let mut c = Canvas::new(w, h);
                c.fill_rect(c.bounds(), theme.colors.background);
                c
            }
            Some(b) if m.interface == Interface::Glass => wallpapers::render(b, w, h, 0),
            _ => Canvas::new(w, h),
        };
        if let Some(picture) = picture {
            let picture = wallpapers::Builtin::parse(picture).expect("a built-in");
            let mut over = Canvas::new(w, h);
            draw_logon(&mut over, m, &l, &theme, text.for_output(scale), scale);
            screen = wallpapers::render(picture, w, h, 0);
            screen.blit_over(0, 0, &over);
        } else {
            draw_logon(&mut screen, m, &l, &theme, text.for_output(scale), scale);
        }
        let i = i as i32;
        c.blit_canvas(
            at(i % COLS, OUTPUT.width),
            at(i / COLS, OUTPUT.height),
            &screen,
        );
    }
    c
}
