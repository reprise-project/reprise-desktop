//! The Cursor page's host side: installed XCursor themes and the preview bitmap.

use reprisekit::icontheme::IconTheme;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::Color;

/// The pointers the preview shows, each its XCursor names (the CSS one first, older X11 ones
/// after).
const ROLES: &[&[&str]] = &[
    &["default", "left_ptr", "arrow"],
    &["help", "question_arrow", "whats_this"],
    &["progress", "left_ptr_watch", "half-busy"],
    &["wait", "watch"],
    &["crosshair", "cross", "tcross"],
    &["text", "xterm", "ibeam"],
    &["pointer", "hand2", "pointing_hand"],
    &["not-allowed", "crossed_circle", "forbidden"],
    &["fleur", "all-scroll", "move"],
    &["ns-resize", "sb_v_double_arrow", "v_double_arrow"],
    &["ew-resize", "sb_h_double_arrow", "h_double_arrow"],
    &["nwse-resize", "bd_double_arrow", "size_fdiag"],
    &["nesw-resize", "fd_double_arrow", "size_bdiag"],
];

pub fn themes() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for root in IconTheme::default_roots() {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in rd.flatten() {
            if !e.path().join("cursors").is_dir() {
                continue;
            }
            if let Some(name) = e.file_name().to_str()
                && !out.iter().any(|n| n == name)
            {
                out.push(name.to_string());
            }
        }
    }
    out.sort();
    out
}

/// `names`' first pointer in `theme` at `size` device px, read at `scale` ([`pick`]).
fn load(theme: &xcursor::CursorTheme, names: &[&str], size: u32, scale: i32) -> Option<Canvas> {
    let path = names.iter().find_map(|n| theme.load_icon(n))?;
    let bytes = std::fs::read(path).ok()?;
    pick(&xcursor::parser::parse_xcursor(&bytes)?, size, scale)
}

/// `images`' pointer at `size` device px, read at `scale`: the smallest image at least that size,
/// else the largest, resampled to it.
fn pick(images: &[xcursor::parser::Image], size: u32, scale: i32) -> Option<Canvas> {
    let sizes = || images.iter().map(|i| i.size);
    let best = (sizes().filter(|&s| s >= size).min()).or_else(|| sizes().max())?;
    let img = images.iter().find(|i| i.size == best)?;
    let pixels = img
        .pixels_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u32::from_le_bytes(*p))
        .collect();
    let mut c = Canvas::from_pixels(img.width, img.height, pixels);
    if best != size && best > 0 {
        let fit = |v: u32| ((v * size + best / 2) / best).max(1);
        c = c.resample_box(fit(img.width), fit(img.height));
    }
    Some(c.at_scale(scale))
}

/// The pointers' mean colour, each pixel weighted by its cover.
fn mean_ink(pointers: &[Canvas]) -> Option<Color> {
    let (mut sum, mut cover) = ([0u64; 3], 0u64);
    for &px in pointers.iter().flat_map(|p| &p.pixels) {
        let a = u64::from(px >> 24);
        for (i, v) in sum.iter_mut().enumerate() {
            // Premultiplied: a channel already carries its cover.
            *v += u64::from((px >> (16 - 8 * i)) & 0xFF);
        }
        cover += a;
    }
    let c = |v: u64| (v * 255 / cover).min(255) as u8;
    (cover > 0).then(|| Color::rgb(c(sum[0]), c(sum[1]), c(sum[2])))
}

/// What the preview fills behind `pointers`: `window`, or `text` where they contrast with it more.
fn ground(pointers: &[Canvas], (window, text): (Color, Color)) -> Color {
    match mean_ink(pointers) {
        Some(ink) if ink.contrast(text) > ink.contrast(window) => text,
        _ => window,
    }
}

/// The largest square cell of which a grid of every role fits `w` x `h`.
fn largest_cell((w, h): (u32, u32)) -> u32 {
    let n = ROLES.len() as u32;
    (1..=n)
        .map(|cols| (w / cols).min(h / n.div_ceil(cols)))
        .max()
        .unwrap_or(0)
}

/// The size `size` px pointers show at in a `w` x `h` preview: their own, or, where every role
/// would not fit at it with an eighth of it between them, the largest that does.
fn shown_size(size: u32, (w, h): (u32, u32)) -> u32 {
    let most = largest_cell((w, h)) * 8 / 9;
    size.min(most).max(1)
}

/// The pointers a preview shows: `theme`'s (empty is `default`) at the px they show at, read at
/// `scale`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pointers {
    theme: String,
    size: u32,
    scale: i32,
}

impl Pointers {
    /// The pointers of a `w` x `h` preview of `theme` at `size` px (0 for 24): their own size,
    /// smaller only where the preview holds every one of them no other way ([`shown_size`]).
    pub fn of(theme: &str, size: i64, (w, h): (u32, u32), scale: i32) -> Pointers {
        let theme = if theme.is_empty() { "default" } else { theme };
        let size = match size {
            s if s > 0 => s.min(i64::from(u16::MAX)) as u32,
            _ => 24,
        };
        Pointers {
            theme: theme.to_string(),
            size: shown_size(size, (w, h)),
            scale,
        }
    }

    /// Reads them, one per role, from the theme's folders, which may lie under home: a missing
    /// one is None.
    pub fn load(&self) -> Vec<Option<Canvas>> {
        let theme = xcursor::CursorTheme::load(&self.theme);
        let px = self.size * self.scale.max(1) as u32;
        (ROLES.iter())
            .map(|names| load(&theme, names, px, self.scale))
            .collect()
    }

    /// The preview bitmap, `w` x `h`: `pointers` as [`Pointers::load`] read them in equal cells,
    /// on `window` or, where they read better on it, `text`. A missing pointer leaves its cell
    /// blank, and no pointers a blank preview.
    pub fn draw(
        &self,
        pointers: &[Option<Canvas>],
        (w, h): (u32, u32),
        ground: (Color, Color),
    ) -> Canvas {
        cells(pointers, self.size, (w, h), ground, self.scale)
    }

    /// The height of a `w` x `h` preview their rows of cells fill, with half a cell to spare:
    /// a preview cut to it keeps the same cells.
    pub fn rows_height(&self, (w, h): (u32, u32)) -> u32 {
        let (cell, _, rows) = grid(self.size, (w, h));
        ((rows * cell + cell / 2) as u32).min(h)
    }
}

/// The preview of `theme`'s pointers at `size`, read and drawn at once.
#[cfg(test)]
pub fn preview(
    theme: &str,
    size: i64,
    (w, h): (u32, u32),
    ground: (Color, Color),
    scale: i32,
) -> Canvas {
    let p = Pointers::of(theme, size, (w, h), scale);
    p.draw(&p.load(), (w, h), ground)
}

/// The cells of a `w` x `h` preview of `size` px pointers: their side, how many make a row and
/// how many rows. Pointers are half their size apart, closer where that leaves a role out.
fn grid(size: u32, (w, h): (u32, u32)) -> (i32, i32, i32) {
    let cell = (size + size / 2).min(largest_cell((w, h))).max(1) as i32;
    let per_row = (w as i32 / cell).max(1);
    let rows = (ROLES.len() as i32 + per_row - 1) / per_row;
    (cell, per_row, rows)
}

/// [`Pointers::draw`]'s bitmap of `pointers`, one per role, each clipped to its cell of [`grid`]'s for
/// `size` px.
fn cells(
    pointers: &[Option<Canvas>],
    size: u32,
    (w, h): (u32, u32),
    (window, text): (Color, Color),
    scale: i32,
) -> Canvas {
    let mut c = Canvas::with_scale(w, h, scale);
    let shown: Vec<Canvas> = pointers.iter().flatten().cloned().collect();
    let ground = ground(&shown, (window, text));
    c.fill_rect(Rect::new(0, 0, w as i32, h as i32), ground);
    let (cell, per_row, rows) = grid(size, (w, h));
    let x0 = (w as i32 - per_row.min(ROLES.len() as i32) * cell) / 2;
    let y0 = ((h as i32 - rows * cell) / 2).max(0);
    for (i, p) in pointers.iter().enumerate() {
        let Some(p) = p else {
            continue;
        };
        let (col, row) = (i as i32 % per_row, i as i32 / per_row);
        let at = Rect::new(x0 + col * cell, y0 + row * cell, cell, cell);
        let x = at.x + (cell - p.width as i32) / 2;
        let y = at.y + (cell - p.height as i32) / 2;
        // A theme's image may be padded past its size: it stays in its own cell.
        c.blit_over_clipped(x, y, p, at);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A black arrow with a white outline: a 12x12 black square ringed in white.
    fn black_pointer() -> Canvas {
        let mut c = Canvas::new(14, 14);
        c.fill_rect(Rect::new(0, 0, 14, 14), Color::rgb(0xFF, 0xFF, 0xFF));
        c.fill_rect(Rect::new(1, 1, 12, 12), Color::rgb(0, 0, 0));
        c
    }

    #[test]
    fn the_rows_height_holds_every_cell_with_half_a_cell_to_spare() {
        let at = (330, 204);
        let rows = |size| Pointers::of("", size, at, 1).rows_height(at);
        assert_eq!(
            rows(0),
            2 * 36 + 18,
            "24 px pointers in 36 px cells, nine a row"
        );
        assert_eq!(rows(96), 204, "never past the preview");
        let cut = (330, rows(0));
        assert_eq!(grid(24, cut), grid(24, at), "the same cells once cut");
    }

    #[test]
    fn black_pointers_show_on_the_text_colour_in_a_dark_scheme() {
        let dark = (Color::rgb(14, 22, 37), Color::rgb(0xE8, 0xEC, 0xF2));
        let light = (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0));
        let pointers = [black_pointer()];
        assert_eq!(ground(&pointers, dark), dark.1);
        assert_eq!(ground(&pointers, light), light.0);
        assert_eq!(ground(&[], dark), dark.0, "no pointers keep the window");
    }

    /// An xcursor image `size` px square: a black square ringed in white.
    fn image(size: u32) -> xcursor::parser::Image {
        let px = |x: u32, y: u32| match x.min(y).min(size - 1 - x).min(size - 1 - y) {
            0 => [0xFF; 4],
            _ => [0, 0, 0, 0xFF],
        };
        let pixels_rgba = (0..size * size)
            .flat_map(|i| px(i % size, i / size))
            .collect();
        xcursor::parser::Image {
            size,
            width: size,
            height: size,
            xhot: 0,
            yhot: 0,
            delay: 0,
            pixels_rgba,
            pixels_argb: Vec::new(),
        }
    }

    #[test]
    fn a_pointer_shows_at_its_size_whatever_images_the_theme_has() {
        let only_1x = [image(24), image(32)];
        let at = |images: &[_], size, scale| {
            let c = pick(images, size, scale).unwrap();
            (c.width, c.height, c.scale())
        };
        assert_eq!(at(&only_1x, 48, 2), (24, 24, 2), "32 grown to 48 device px");
        assert_eq!(at(&only_1x, 24, 1), (24, 24, 1));
        assert_eq!(at(&only_1x, 32, 2), (16, 16, 2), "32 as it is");
        assert_eq!(at(&[image(32), image(64)], 48, 1), (48, 48, 1), "64 shrunk");
        assert_eq!(
            at(&[image(24), image(48)], 48, 2),
            (24, 24, 2),
            "48 as it is"
        );
    }

    #[test]
    fn the_preview_at_scale_2_pins() {
        let theme = [image(24), image(32)];
        let pointers: Vec<Option<Canvas>> = (0..ROLES.len()).map(|_| pick(&theme, 48, 2)).collect();
        let ground = (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0));
        let c = cells(&pointers, 24, (240, 120), ground, 2);
        let got = [("Black on white 2".to_string(), reprisekit::pins::fnv(&c))];
        let file = reprisekit::crate_dir!().join("tests/pins/cursor_preview_2x.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// The preview's inside at 100% and 150% text.
    const BOXES: [(u32, u32); 2] = [(330, 204), (495, 306)];

    #[test]
    fn every_role_shows_whole_at_every_size() {
        for b in BOXES {
            for size in [24, 32, 48, 64, 72, 96, 128] {
                let (cell, per_row, rows) = grid(shown_size(size, b), b);
                assert!(
                    per_row * rows >= ROLES.len() as i32
                        && per_row * cell <= b.0 as i32
                        && rows * cell <= b.1 as i32,
                    "{size} px in {b:?}: {per_row} x {rows} cells of {cell}"
                );
            }
        }
    }

    #[test]
    fn pointers_keep_their_size_until_the_preview_is_full() {
        let [small, large] = BOXES;
        assert_eq!(shown_size(48, small), 48);
        assert_eq!(
            shown_size(96, small),
            shown_size(64, small),
            "both as large as fits"
        );
        assert_eq!(shown_size(48, large), 48);
        assert_eq!(shown_size(64, large), 64);
        assert!(
            shown_size(96, large) > 64,
            "96 px larger than 64 px at 150%"
        );
    }

    #[test]
    fn the_preview_of_large_pointers_pins() {
        let theme = [image(24), image(96)];
        let size = shown_size(96, BOXES[1]);
        let pointers: Vec<Option<Canvas>> =
            (0..ROLES.len()).map(|_| pick(&theme, size, 1)).collect();
        let ground = (Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0, 0, 0));
        let c = cells(&pointers, size, BOXES[1], ground, 1);
        let got = [(
            "Black on white 96 at 150%".to_string(),
            reprisekit::pins::fnv(&c),
        )];
        let file = reprisekit::crate_dir!().join("tests/pins/cursor_preview_large.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn a_white_pointer_theme_shows_on_the_window_in_a_dark_scheme() {
        let mut white = Canvas::new(14, 14);
        white.fill_rect(Rect::new(0, 0, 14, 14), Color::rgb(0, 0, 0));
        white.fill_rect(Rect::new(1, 1, 12, 12), Color::rgb(0xFF, 0xFF, 0xFF));
        let dark = (Color::rgb(14, 22, 37), Color::rgb(0xE8, 0xEC, 0xF2));
        assert_eq!(ground(&[white], dark), dark.0);
    }
}
