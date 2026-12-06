//! The Resize group of a picture's resize dialog: By percentage or pixels, the two sides,
//! Maintain aspect ratio and the filter. Paint's Resize and Skew and the Image Viewer's Resize
//! both lay it at [`GROUP`].

use crate::picture::Filter;
use reprisekit::controls::combo::{COMBO_H, Combo};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::tr;

pub const H: &str = "resize-h";
pub const V: &str = "resize-v";
pub const H_UNIT: &str = "resize-h-unit";
pub const V_UNIT: &str = "resize-v-unit";
pub const BY_PERCENT: &str = "by-percent";
pub const BY_PIXELS: &str = "by-pixels";
pub const KEEP_RATIO: &str = "keep-ratio";
pub const FILTER: &str = "filter";

pub const GROUP: Rect = Rect::new(8, 6, 254, 152);
/// The filter the group starts on: smooth, for photos.
pub const FIRST_FILTER: Filter = Filter::Bicubic;
/// The largest percentage a side takes.
pub const MOST_PERCENT: i32 = 500;
/// The largest side a resize makes, in pixels.
pub const MAX_SIDE: i32 = 16384;

/// Two labelled fields at `y` and `y + 28` with a unit after each: the ids of the fields, their
/// labels and their units.
pub fn rows(
    y: i32,
    ids: [&'static str; 6],
    labels: [String; 2],
    value: &str,
    unit: &str,
) -> [Item; 6] {
    let edit = |id, y| Item::edit(id, Rect::new(110, y, 50, 20), value, true);
    [
        Item::label_at(ids[2], 22, y + 3, 84, &labels[0]),
        edit(ids[0], y),
        Item::label_at(ids[4], 166, y + 3, 80, unit),
        Item::label_at(ids[3], 22, y + 31, 84, &labels[1]),
        edit(ids[1], y + 28),
        Item::label_at(ids[5], 166, y + 31, 80, unit),
    ]
}

/// The group's items, at 100 percent with the aspect ratio kept.
pub fn items() -> Vec<Item> {
    let mut items = vec![
        Item::group("resize", GROUP, &tr!("resize-group")),
        Item::label_at("by-label", 22, 27, 40, &tr!("resize-by")),
        Item::radio(BY_PERCENT, 64, 26, &tr!("resize-by-percentage"), "by").checked(true),
        Item::radio(BY_PIXELS, 164, 26, &tr!("resize-by-pixels"), "by"),
    ];
    items.extend(rows(
        50,
        [H, V, "resize-h-label", "resize-v-label", H_UNIT, V_UNIT],
        [tr!("resize-horizontal"), tr!("resize-vertical")],
        "100",
        &tr!("resize-percent"),
    ));
    items.push(Item::check(KEEP_RATIO, 22, 106, &tr!("resize-keep-ratio")).checked(true));
    let filters = Filter::ALL.map(|f| match f {
        Filter::Nearest => tr!("resize-nearest"),
        Filter::Bilinear => tr!("resize-bilinear"),
        Filter::Bicubic => tr!("resize-bicubic"),
        Filter::Lanczos3 => tr!("resize-lanczos"),
    });
    let filters = filters.each_ref().map(String::as_str);
    items.push(Item::label_at(
        "filter-label",
        22,
        131,
        84,
        &tr!("resize-filter"),
    ));
    let first = Filter::ALL.iter().position(|f| *f == FIRST_FILTER);
    items.push(Item::new(
        FILTER,
        Rect::new(110, 128, 136, COMBO_H),
        Control::Combo(Combo::new(&filters, first.unwrap_or(0), filters.len())),
    ));
    items
}

/// `side` scaled by `num / den`, rounded, at least 1.
fn scaled(side: i64, num: i64, den: i64) -> i64 {
    ((side * num + den / 2) / den.max(1)).max(1)
}

/// The fields after field `id` changed, for a `w` x `h` picture whose sides may reach
/// `max_side`. By converts both fields to its unit; with Maintain aspect ratio on, the side not
/// typed follows the one typed (Vertical follows Horizontal when the box is ticked).
pub fn follow(f: &mut Form, id: &str, (w, h): (i32, i32), max_side: i32) {
    let (w, h) = (i64::from(w.max(1)), i64::from(h.max(1)));
    let pixels = f.checked(BY_PIXELS) == Some(true);
    // The largest number a field is read as, so `scaled` cannot overflow.
    let most_typed = i64::from(max_side) * i64::from(MOST_PERCENT);
    let value = |f: &Form, id: &str| {
        let n = f.edit_text(id).trim().parse::<i64>().ok();
        n.filter(|&n| n > 0).map(|n| n.min(most_typed))
    };
    match id {
        BY_PERCENT | BY_PIXELS => {
            for (field, side) in [(H, w), (V, h)] {
                let now = match (pixels, value(f, field)) {
                    (true, Some(pct)) => scaled(side, pct, 100),
                    (false, Some(px)) => scaled(px, 100, side).min(MOST_PERCENT.into()),
                    (true, None) => side,
                    (false, None) => 100,
                };
                f.show_edit_text(field, &now.to_string());
            }
            let unit = match pixels {
                true => tr!("resize-pixels"),
                false => tr!("resize-percent"),
            };
            f.set_text(H_UNIT, &unit);
            f.set_text(V_UNIT, &unit);
        }
        KEEP_RATIO | H | V if f.checked(KEEP_RATIO) == Some(true) => {
            let (from, to, (a, b)) = match id {
                V => (V, H, (w, h)),
                _ => (H, V, (h, w)),
            };
            if let Some(n) = value(f, from) {
                let follows = match pixels {
                    true => scaled(n, a, b),
                    false => n,
                };
                f.show_edit_text(to, &follows.to_string());
            }
        }
        _ => {}
    }
}

/// A whole number in `lo..=hi`.
pub fn number(f: &Form, id: &str, lo: i32, hi: i32) -> Option<i32> {
    f.edit_text(id)
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|n| (lo..=hi).contains(n))
}

/// The size the fields ask a `w` x `h` picture to take, each side at most `max_side`; else the
/// message asking for numbers in range. Percentages that take a side past `max_side` shrink
/// both sides by one factor, so the picture keeps the shape they ask.
pub fn size(f: &Form, (w, h): (i32, i32), max_side: i32) -> Result<(i32, i32), String> {
    let pixels = f.checked(BY_PIXELS) == Some(true);
    let most = if pixels { max_side } else { MOST_PERCENT };
    let (Some(rh), Some(rv)) = (number(f, H, 1, most), number(f, V, 1, most)) else {
        return Err(tr!("resize-bad-size", max = most));
    };
    if pixels {
        return Ok((rh, rv));
    }
    let (sw, sh) = (
        scaled(w.into(), rh.into(), 100),
        scaled(h.into(), rv.into(), 100),
    );
    let (longer, max_side) = (sw.max(sh), i64::from(max_side));
    let fit = |s: i64| match longer > max_side {
        true => scaled(s, max_side, longer),
        false => s,
    };
    Ok((fit(sw) as i32, fit(sh) as i32))
}

/// The filter the combo box picks.
pub fn filter(f: &Form) -> Filter {
    Filter::ALL[f.combo_selected(FILTER).unwrap_or(0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_past_the_largest_side_shrink_both_sides_by_one_factor() {
        let mut f = Form::new(items());
        f.show_edit_text(H, "400");
        f.show_edit_text(V, "400");
        assert_eq!(size(&f, (5000, 200), MAX_SIDE), Ok((16384, 655)));
        assert_eq!(size(&f, (100, 50), MAX_SIDE), Ok((400, 200)));
    }
}
