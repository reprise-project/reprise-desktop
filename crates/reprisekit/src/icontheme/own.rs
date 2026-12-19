//! Theme names Reprise draws itself, by four rules.
//!
//! [`Own`]: the configured theme, its inherits and `hicolor` keep their own picture for such a
//! name (or an alias); where none of them has one, or theirs is the same file as the
//! generic icon beside it, Reprise's own drawing stands in. The fallback themes never supply one.
//!
//! [`Sharp`]: the best file a lookup finds keeps its place unless it is a PNG at most three
//! quarters of the slot's device px; then Reprise's drawing at the slot's size stands in. A name
//! no theme has stays missing.
//!
//! [`Badged`]: the configured theme, its inherits and `hicolor` keep their own picture unless it
//! is any file of the base name; else the base name's colour picture, as the cache answers it
//! (Reprise's where that is a glyph), with a badge.
//!
//! [`last`]: a name no theme carries, fallbacks and stand-ins included, is Reprise's drawing.

use super::decode::{open_icon_file, read_icon_file};
use crate::art::goarrow::{self, Arrow};
use crate::art::icons::{self, Icon, PRINTER_16, PRINTER_32};
use crate::art::printbadge::{self, Badge};
use crate::art::programicon;
use crate::raster::Canvas;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

static PRINTER: [&Icon; 2] = [&PRINTER_16, &PRINTER_32];

/// The theme name of Reprise's Show Desktop picture.
pub const SHOW_DESKTOP: &str = "reprise-show-desktop";
/// The theme name of Reprise's Magnifier picture, which the Magnifier's desktop entry names.
pub const MAGNIFIER: &str = "reprise-magnifier";
/// The theme name of Reprise's Run picture, which the Run box's caption asks for.
pub const RUN: &str = "reprise-run";
/// The theme name of a printer in Glass's set; a theme's own `printer` still wins.
pub const GLASS_PRINTER: &str = "reprise-glass-printer";

pub(super) struct Own {
    /// Other names a theme may carry the picture under, tried after the name.
    pub(super) aliases: &'static [&'static str],
    /// The generic name a theme may give this one's file.
    generic: Option<&'static str>,
    /// The drawing at a device px size.
    draw: fn(i32) -> Canvas,
}

impl Own {
    pub(super) fn of(name: &str) -> Option<Own> {
        let (aliases, generic, draw): (_, _, fn(i32) -> Canvas) = match name {
            "text-plain" => (
                &["gnome-mime-text-plain"][..],
                Some("text-x-generic"),
                icons::page,
            ),
            "application-pdf" => (
                &["gnome-mime-application-pdf"][..],
                Some("x-office-document"),
                icons::pdf_page,
            ),
            "printer" => (&["gnome-dev-printer"][..], None, |dpx| {
                icons::sized(&PRINTER, dpx)
            }),
            // No theme carries it: Quick Launch's Show Desktop button asks for it.
            SHOW_DESKTOP => (&[][..], None, |dpx| icons::sized(icons::SHOW_DESKTOP, dpx)),
            MAGNIFIER => (&[][..], None, |dpx| icons::sized(icons::MAGNIFIER, dpx)),
            RUN => (&[][..], None, |dpx| icons::filled(icons::RUN, dpx)),
            GLASS_PRINTER => (&["printer", "gnome-dev-printer"][..], None, |dpx| {
                icons::GLASS_PRINTER.at(dpx)
            }),
            // Control Panel's row: breeze's "other" is a placeholder-like circle of dots.
            "preferences-other" => (&["preferences-system"][..], None, programicon::draw),
            _ => return None,
        };
        Some(Own {
            aliases,
            generic,
            draw,
        })
    }

    /// Whether theme file `path` is the generic icon in its directory: the same file through any
    /// chain of links or a hard link, or a copy of it byte for byte.
    pub(super) fn is_generic(&self, path: &Path) -> bool {
        let Some(generic) = self.generic else {
            return false;
        };
        ["png", "svg", "xpm"]
            .iter()
            .any(|ext| same_file(&path.with_file_name(format!("{generic}.{ext}")), path))
    }

    pub(super) fn draw(&self, dpx: i32) -> Canvas {
        (self.draw)(dpx)
    }
}

/// Whether `a` and `b` are the same file through any chain of links or a hard link, or copies
/// byte for byte.
pub(super) fn same_file(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    let same_bytes = || match (read_icon_file(a), read_icon_file(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    (ma.dev(), ma.ino()) == (mb.dev(), mb.ino()) || (ma.len() == mb.len() && same_bytes())
}

pub(super) struct Badged {
    /// The [`Own`] name whose picture carries the badge.
    pub(super) base: &'static str,
    own: Own,
    badge: Badge,
}

impl Badged {
    pub(super) fn of(name: &str) -> Option<Badged> {
        let (base, badge) = match name {
            "printer-error" => ("printer", Badge::Error),
            _ => return None,
        };
        Some(Badged {
            base,
            own: Own::of(base)?,
            badge,
        })
    }

    /// The base name and its aliases.
    pub(super) fn base_names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.base).chain(self.own.aliases.iter().copied())
    }

    /// `base`, the base name's picture at `dpx` device px, with the badge. A glyph gives way to
    /// Reprise's drawing: under a colour badge the bar could no longer ink it.
    pub(super) fn draw(&self, base: Canvas, dpx: i32) -> Canvas {
        let base = match crate::icon::is_symbolic(&base) {
            true => self.own.draw(dpx).at_scale(base.scale()),
            false => base,
        };
        printbadge::over_ink(&base, self.badge)
    }
}

/// The drawing at a device px size for a name no theme carries.
pub(super) fn last(name: &str) -> Option<fn(i32) -> Canvas> {
    match name {
        // Bluetooth Devices wears it, and Adwaita 50 has no picture by this name.
        "bluetooth" => Some(|dpx| icons::sized(&[&icons::BLUETOOTH], dpx)),
        _ => None,
    }
}

pub(super) struct Sharp {
    /// The name, then other spellings a theme may carry the picture under.
    pub(super) names: &'static [&'static str],
    /// The drawing at a device px size.
    pub(super) draw: fn(i32) -> Canvas,
}

impl Sharp {
    pub(super) fn of(name: &str) -> Option<Sharp> {
        let (names, draw): (&'static [&'static str], fn(i32) -> Canvas) = match name {
            "go-previous" => (&["go-previous"], |px| goarrow::draw(Arrow::Back, px)),
            "go-next" => (&["go-next"], |px| goarrow::draw(Arrow::Forward, px)),
            "go-up" => (&["go-up"], |px| goarrow::draw(Arrow::Up, px)),
            "application-x-executable" => (
                &[
                    "application-x-executable",
                    "gnome-mime-application-x-executable",
                ],
                programicon::draw,
            ),
            _ => return None,
        };
        Some(Sharp { names, draw })
    }
}

/// Whether `path` is a PNG whose larger side is at most three quarters of `dpx`, by its header.
pub(super) fn too_small(path: &Path, dpx: i32) -> bool {
    let png = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    let mut head = [0u8; 24];
    let read = png && open_icon_file(path).is_ok_and(|mut f| f.read_exact(&mut head).is_ok());
    if !read || head[..8] != *b"\x89PNG\r\n\x1a\n" || head[12..16] != *b"IHDR" {
        return false;
    }
    let side = |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    u64::from(side(16).max(side(20))) * 4 <= u64::from(dpx.max(0).unsigned_abs()) * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_name_is_drawn_by_both_rules() {
        let seeds = [
            "text-plain",
            "application-pdf",
            "printer",
            "printer-error",
            GLASS_PRINTER,
            RUN,
            "preferences-other",
            "bluetooth",
            "go-previous",
            "go-next",
            "go-up",
            "application-x-executable",
        ];
        let names: Vec<&str> = (seeds.into_iter())
            .flat_map(|n| {
                let own = Own::of(n).map_or(&[][..], |o| o.aliases);
                let sharp = Sharp::of(n).map_or(&[][..], |s| s.names);
                std::iter::once(n)
                    .chain(own.iter().copied())
                    .chain(sharp.iter().copied())
            })
            .collect();
        for n in names {
            let rules = [
                Own::of(n).is_some(),
                Sharp::of(n).is_some(),
                Badged::of(n).is_some(),
                last(n).is_some(),
            ];
            assert!(
                rules.iter().filter(|&&r| r).count() <= 1,
                "\"{n}\" has one rule"
            );
        }
    }
}
