//! Theme names Reprise draws itself, by two rules.
//!
//! [`Own`]: the configured theme, its inherits and `hicolor` keep their own picture for such a
//! name (or its legacy alias); where none of them has one, or theirs is the same file as the
//! generic icon beside it, Reprise's own drawing stands in. The fallback themes never supply one.
//!
//! [`Sharp`]: the best file a lookup finds keeps its place unless it is a PNG at most three
//! quarters of the slot's device px; then Reprise's drawing at the slot's size stands in. A name
//! no theme has stays missing.

use super::decode::{open_icon_file, read_icon_file};
use crate::art::goarrow::{self, Arrow};
use crate::art::icons::{self, Icon, TEXT_16, TEXT_32, TEXT_48};
use crate::art::programicon;
use crate::raster::Canvas;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

static TEXT: [&Icon; 3] = [&TEXT_16, &TEXT_32, &TEXT_48];

pub(super) struct Own {
    /// Other spellings a theme may carry the picture under, tried after the name.
    pub(super) aliases: &'static [&'static str],
    /// The generic name a theme may give this one's file.
    generic: &'static str,
    /// Smallest first.
    icons: &'static [&'static Icon],
}

impl Own {
    pub(super) fn of(name: &str) -> Option<Own> {
        match name {
            "text-plain" => Some(Own {
                aliases: &["gnome-mime-text-plain"],
                generic: "text-x-generic",
                icons: &TEXT,
            }),
            _ => None,
        }
    }

    /// Whether theme file `path` is the generic icon in its directory: the same file through any
    /// chain of links or a hard link, or a copy of it byte for byte.
    pub(super) fn is_generic(&self, path: &Path) -> bool {
        let Ok(mine) = std::fs::metadata(path) else {
            return false;
        };
        ["png", "svg", "xpm"].iter().any(|ext| {
            let generic = path.with_file_name(format!("{}.{ext}", self.generic));
            let Ok(g) = std::fs::metadata(&generic) else {
                return false;
            };
            let same_bytes = || match (read_icon_file(&generic), read_icon_file(path)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            };
            (g.dev(), g.ino()) == (mine.dev(), mine.ino())
                || (g.len() == mine.len() && same_bytes())
        })
    }

    /// The drawing at `dpx` device px ([`icons::sized`]).
    pub(super) fn draw(&self, dpx: i32) -> Canvas {
        icons::sized(self.icons, dpx)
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
            assert!(
                Own::of(n).is_none() || Sharp::of(n).is_none(),
                "\"{n}\" has one rule"
            );
        }
    }
}
