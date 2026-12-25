//! Reprise's own picture for a theme icon name, for a host whose lookup found none in the icon
//! theme or its fallbacks.

use crate::art::cmdglyph::{self, CmdGlyph};
use crate::art::goarrow::{self, Arrow};
use crate::art::icons::{self, Icon};
use crate::art::infosign;
use crate::art::programicon;
use crate::raster::Canvas;

static FOLDER: [&Icon; 3] = [&icons::FOLDER_16, &icons::FOLDER_24, &icons::FOLDER_32];
static TRASH: [&Icon; 2] = [&icons::TRASH_16, &icons::TRASH_32];
static COMPUTER: [&Icon; 2] = [&icons::MONITOR, &icons::COMPUTER];

/// `px` device px across.
fn art(name: &str, px: i32) -> Option<Canvas> {
    Some(match name {
        "go-previous" => goarrow::draw(Arrow::Back, px),
        "go-next" | "go-jump" => goarrow::draw(Arrow::Forward, px),
        "go-up" => goarrow::draw(Arrow::Up, px),
        "edit-cut" => cmdglyph::canvas(CmdGlyph::Cut, px, 1),
        "edit-copy" | "folder-copy" => cmdglyph::canvas(CmdGlyph::Copy, px, 1),
        "edit-paste" => cmdglyph::canvas(CmdGlyph::Paste, px, 1),
        "edit-delete" => cmdglyph::canvas(CmdGlyph::Delete, px, 1),
        "folder" | "user-home" | "system-file-manager" => icons::sized(&FOLDER, px),
        n if n.starts_with("folder-") => icons::sized(&FOLDER, px),
        "user-trash" | "user-trash-full" => icons::sized(&TRASH, px),
        "text-x-generic" | "text-plain" => icons::page(px),
        n if n.ends_with("-x-generic") => icons::page(px),
        "computer" | "user-desktop" | "network-server" | "network-workgroup" => {
            icons::sized(&COMPUTER, px)
        }
        "dialog-error" => icons::sized(&[&icons::ERROR], px),
        "dialog-warning" | "dialog-question" => icons::sized(&[&icons::WARNING], px),
        "dialog-information" => infosign::draw(px),
        "audio-speakers" => icons::sized(&[&icons::SPEAKER], px),
        "audio-input-microphone" => icons::sized(&[&icons::MICROPHONE], px),
        _ => return None,
    })
}

/// The picture for the first of `names` that has one, else the program icon.
pub fn draw(names: &[&str], px: i32, scale: i32) -> Canvas {
    let s = scale.max(1);
    let px = px.max(1) * s;
    let own = names.iter().find_map(|n| art(n, px));
    own.unwrap_or_else(|| programicon::draw(px)).at_scale(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::fnv;
    use crate::theme::Color;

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
                    assert!(c.pixels.iter().any(|p| p >> 24 == 0xFF), "{name} {px} at {s} has ink");
                    assert!(!c.pixels.contains(&magenta), "{name} {px} at {s} has no magenta");
                }
            }
        }
    }

    #[test]
    fn the_first_name_with_a_picture_picks_it() {
        let trash = draw(&["user-trash"], 32, 1).pixels;
        assert_eq!(draw(&["no-such-name", "user-trash-full"], 32, 1).pixels, trash);
        assert_ne!(
            draw(&["dialog-error", "dialog-warning"], 32, 1).pixels,
            draw(&["dialog-warning"], 32, 1).pixels
        );
        assert_eq!(draw(&["no-such-name"], 24, 1).pixels, programicon::draw(24).pixels);
    }
}
