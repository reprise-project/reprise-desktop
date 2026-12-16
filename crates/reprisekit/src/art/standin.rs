//! Reprise's own picture for a theme icon name, for a host whose lookup found none of its names in
//! the icon theme or its fallbacks. Names with a drawing of their kind (arrows, folders, the bin,
//! dialog signs, devices, edit commands, a generic file) get it; any other gets the program icon.

use crate::art::cmdglyph::{self, CmdGlyph};
use crate::art::goarrow::{self, Arrow};
use crate::art::icons::{self, Icon};
use crate::art::infosign;
use crate::art::programicon;
use crate::raster::Canvas;

enum Art {
    Arrow(Arrow),
    Glyph(CmdGlyph),
    Set(&'static [&'static Icon]),
    Page,
    Info,
    One(&'static Icon),
}

static FOLDER: [&Icon; 3] = [&icons::FOLDER_16, &icons::FOLDER_24, &icons::FOLDER_32];
static TRASH: [&Icon; 2] = [&icons::TRASH_16, &icons::TRASH_32];
static COMPUTER: [&Icon; 2] = [&icons::MONITOR, &icons::COMPUTER];

fn art(name: &str) -> Option<Art> {
    Some(match name {
        "go-previous" => Art::Arrow(Arrow::Back),
        "go-next" | "go-jump" => Art::Arrow(Arrow::Forward),
        "go-up" => Art::Arrow(Arrow::Up),
        "edit-cut" => Art::Glyph(CmdGlyph::Cut),
        "edit-copy" | "folder-copy" => Art::Glyph(CmdGlyph::Copy),
        "edit-paste" => Art::Glyph(CmdGlyph::Paste),
        "edit-delete" => Art::Glyph(CmdGlyph::Delete),
        "folder" | "user-home" | "system-file-manager" => Art::Set(&FOLDER),
        n if n.starts_with("folder-") => Art::Set(&FOLDER),
        "user-trash" | "user-trash-full" => Art::Set(&TRASH),
        "text-x-generic" | "text-plain" => Art::Page,
        n if n.ends_with("-x-generic") => Art::Page,
        "computer" | "user-desktop" | "network-server" | "network-workgroup" => Art::Set(&COMPUTER),
        "dialog-error" => Art::One(&icons::ERROR),
        "dialog-warning" | "dialog-question" => Art::One(&icons::WARNING),
        "dialog-information" => Art::Info,
        "audio-speakers" => Art::One(&icons::SPEAKER),
        "audio-input-microphone" => Art::One(&icons::MICROPHONE),
        _ => return None,
    })
}

/// The picture for the first of `names` that has one, else the program icon, `px` logical px
/// square on a canvas at `scale`.
pub fn draw(names: &[&str], px: i32, scale: i32) -> Canvas {
    let s = scale.max(1);
    let dpx = px.max(1) * s;
    let device = match names.iter().find_map(|n| art(n)) {
        Some(Art::Arrow(a)) => goarrow::draw(a, dpx),
        Some(Art::Glyph(g)) => return cmdglyph::canvas(g, px, s),
        Some(Art::Set(set)) => icons::sized(set, dpx),
        Some(Art::Page) => icons::page(dpx),
        Some(Art::Info) => infosign::draw(dpx),
        Some(Art::One(icon)) => icons::sized(&[icon], dpx),
        None => programicon::draw(dpx),
    };
    device.at_scale(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::fnv;
    use crate::theme::Color;

    /// Every kind of picture, at each size a host asks for it.
    const CASES: &[(&str, &[i32])] = &[
        ("go-previous", &[20, 24]),
        ("go-jump", &[20]),
        ("go-up", &[24]),
        ("edit-cut", &[16]),
        ("edit-copy", &[16]),
        ("edit-delete", &[16]),
        ("folder", &[16, 24, 32]),
        ("folder-documents", &[16]),
        ("user-desktop", &[16]),
        ("user-trash-full", &[16, 32]),
        ("text-x-generic", &[32]),
        ("computer", &[16, 32]),
        ("dialog-error", &[32]),
        ("dialog-warning", &[32]),
        ("dialog-information", &[32]),
        ("audio-speakers", &[32]),
        ("audio-input-microphone", &[32]),
        ("web-browser", &[16, 32]),
    ];

    #[test]
    fn stand_ins_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        for &(name, sizes) in CASES {
            for &px in sizes {
                for s in [1, 2] {
                    got.push((format!("{name} {px} at {s}"), fnv(&draw(&[name], px, s))));
                }
            }
        }
        crate::pins::check("art/standin", &got);
    }

    #[test]
    fn a_stand_in_fills_its_slot_at_the_asked_scale_with_no_magenta() {
        let magenta = Color::rgb(0xFF, 0x00, 0xFF).argb();
        for &(name, sizes) in CASES {
            for &px in sizes {
                for s in [1, 2] {
                    let c = draw(&[name], px, s);
                    assert_eq!(
                        (c.width, c.scale(), c.device_size()),
                        (px as u32, s, ((px * s) as u32, (px * s) as u32)),
                        "{name} {px} at {s}"
                    );
                    assert!(
                        c.pixels.iter().any(|p| p >> 24 == 0xFF),
                        "{name} {px} at {s} has ink"
                    );
                    assert!(
                        !c.pixels.contains(&magenta),
                        "{name} {px} at {s} has no magenta"
                    );
                }
            }
        }
    }

    #[test]
    fn the_first_name_with_a_picture_picks_it() {
        let trash = draw(&["user-trash"], 32, 1).pixels;
        assert_eq!(
            draw(&["no-such-name", "user-trash-full"], 32, 1).pixels,
            trash
        );
        assert_ne!(
            draw(&["dialog-error", "dialog-warning"], 32, 1).pixels,
            draw(&["dialog-warning"], 32, 1).pixels
        );
        assert_eq!(
            draw(&["no-such-name"], 24, 1).pixels,
            programicon::draw(24).pixels
        );
    }
}
