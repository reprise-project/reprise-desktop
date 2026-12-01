use crate::raster::Rect;

/// A cell, the gap between cells and the padding round them, logical px.
pub const CELL: (i32, i32) = (98, 64);
pub const GAP: i32 = 12;
pub const PAD: i32 = 13;
pub const TILE_GAP: i32 = 4;
pub const TILE_RADIUS: i32 = 4;
pub const PANEL_RADIUS: i32 = 8;
/// [`PANEL_RADIUS`] as a corner table (`backdrop::corner_radius`): what
/// each of the top and bottom rows leaves clear at either end.
pub const PANEL_CORNER: &[i32] = &[6, 4, 3, 2, 1, 1, 1];
pub const COLS: usize = 3;
pub const ICON_PX: i32 = 16;
/// The picker's own layouts, which `[window_snapping] layouts` replaces.
pub const PICKER_SPECS: [&str; 6] = ["1|1", "2|1", "1|1|1", "1|1:2", "1:2|1:2", "1|2|1"];
/// [`PickerLayout::preview`]'s cell, gap and padding, logical px, and the
/// work area its cells stand for.
pub const PREVIEW_CELL: (i32, i32) = (26, 17);
pub const PREVIEW_GAP: i32 = 8;
pub const PREVIEW_PAD: i32 = 4;
const PREVIEW_WORK: (i32, i32) = (1600, 1000);

pub type Zone = (usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Grid,
    Row,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellSpec {
    pub zones: Vec<Rect>,
    pub suggestion: bool,
    pub filled: Vec<(usize, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerLayout {
    pub width: i32,
    pub height: i32,
    pub cells: Vec<Rect>,
    pub tiles: Vec<Vec<Rect>>,
    pub filled: Vec<Vec<bool>>,
    pub suggestion: Vec<bool>,
    pub scale: i32,
}

impl PickerLayout {
    pub fn compute(shape: Shape, work: (i32, i32), specs: &[CellSpec]) -> PickerLayout {
        PickerLayout::sized(shape, work, specs, (CELL, GAP, PAD))
    }

    /// `layouts` in one row of small cells, each over a 16:10 screen: how
    /// Settings shows what a layouts setting offers.
    pub fn preview(layouts: &[ZoneLayout]) -> PickerLayout {
        let work = Rect::new(0, 0, PREVIEW_WORK.0, PREVIEW_WORK.1);
        let specs: Vec<CellSpec> = (layouts.iter())
            .map(|l| CellSpec {
                zones: l.zones(work),
                ..CellSpec::default()
            })
            .collect();
        let sizes = (PREVIEW_CELL, PREVIEW_GAP, PREVIEW_PAD);
        PickerLayout::sized(Shape::Row, PREVIEW_WORK, &specs, sizes)
    }

    fn sized(
        shape: Shape,
        work: (i32, i32),
        specs: &[CellSpec],
        ((cw, ch), gap, pad): ((i32, i32), i32, i32),
    ) -> PickerLayout {
        let n = specs.len().max(1);
        // A row wider than the work area wraps onto as many rows as it takes.
        let fit = usize::try_from((work.0 - 2 * pad + gap) / (cw + gap)).unwrap_or(0);
        let cols = match shape {
            Shape::Grid => n.min(COLS),
            Shape::Row => n.min(fit.max(1)),
        };
        let rows = n.div_ceil(cols) as i32;
        let cols = cols as i32;
        let cells: Vec<Rect> = (0..specs.len() as i32)
            .map(|i| {
                Rect::new(
                    pad + (i % cols) * (cw + gap),
                    pad + (i / cols) * (ch + gap),
                    cw,
                    ch,
                )
            })
            .collect();
        let tiles = (specs.iter().zip(&cells))
            .map(|(s, c)| s.zones.iter().map(|z| tile(*c, *z, work)).collect())
            .collect();
        let filled = (specs.iter())
            .map(|s| {
                (0..s.zones.len())
                    .map(|z| s.filled.iter().any(|f| f.0 == z))
                    .collect()
            })
            .collect();
        PickerLayout {
            width: 2 * pad + cols * cw + (cols - 1) * gap,
            height: 2 * pad + rows * ch + (rows - 1) * gap,
            cells,
            tiles,
            filled,
            suggestion: specs.iter().map(|s| s.suggestion).collect(),
            scale: 1,
        }
    }

    pub fn scaled(&self, n: i32) -> PickerLayout {
        let n = n.max(1);
        PickerLayout {
            width: self.width * n,
            height: self.height * n,
            cells: self.cells.iter().map(|r| r.scaled(n)).collect(),
            tiles: (self.tiles.iter())
                .map(|ts| ts.iter().map(|r| r.scaled(n)).collect())
                .collect(),
            filled: self.filled.clone(),
            suggestion: self.suggestion.clone(),
            scale: self.scale * n,
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<Zone> {
        self.order()
            .into_iter()
            .find(|&(l, z)| self.tiles[l][z].contains(x, y))
    }

    pub fn order(&self) -> Vec<Zone> {
        (self.tiles.iter().enumerate())
            .flat_map(|(l, ts)| (0..ts.len()).map(move |z| (l, z)))
            .filter(|&(l, z)| !self.filled[l][z])
            .collect()
    }

    /// Whether cell `l` holds the lit tile `hot`: its filled tiles then
    /// draw their edge lit.
    pub fn cell_lit(&self, hot: Option<Zone>, l: usize) -> bool {
        hot.is_some_and(|(h, _)| h == l)
    }
}

/// Zone `z` of a work area `work` big as a tile of `cell`: each side at
/// its share of the cell's side plus one [`TILE_GAP`], the far sides
/// giving the gap back, so an even split's tiles are equal, stand
/// `TILE_GAP` apart and meet the cell's edges. A zone too thin for its
/// gap keeps a pixel at the cell's far edge at most.
fn tile(cell: Rect, z: Rect, work: (i32, i32)) -> Rect {
    let span = |v0: i32, v1: i32, len: i32, total: i32| {
        let at = |v: i32| {
            let total = i64::from(total.max(1));
            ((i64::from(v) * i64::from(len + TILE_GAP) + total / 2) / total) as i32
        };
        let a = at(v0).min(len - 1);
        (a, (at(v1) - TILE_GAP).max(a + 1))
    };
    let (x0, x1) = span(z.x, z.right(), cell.width, work.0);
    let (y0, y1) = span(z.y, z.bottom(), cell.height, work.1);
    Rect::new(cell.x + x0, cell.y + y0, x1 - x0, y1 - y0)
}

/// Spelt as band weights joined by `|` (columns) or `-` (rows), a band cut
/// further as `weight:parts`: "1|1:2" is a half and two quarters.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneLayout {
    pub columns: bool,
    pub bands: Vec<(f64, u32)>,
}

pub const ZONE_MAX: usize = 6;

/// Why a layout spec does not parse ([`ZoneLayout::parse`]). `Display` words it for a log; a
/// program words `fault` for people.
#[derive(Clone, Debug, PartialEq)]
pub struct SpecError {
    /// The spec, trimmed.
    pub spec: String,
    pub fault: SpecFault,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpecFault {
    /// It joins bands with both `|` and `-`.
    Mixed,
    /// A band's weight, the text before its `:`, is not a number above 0.
    Weight(String),
    /// A band's part count, the text after its `:`, is not 1 to [`ZONE_MAX`].
    Parts(String),
    /// It has more than [`ZONE_MAX`] bands.
    Bands,
}

impl std::fmt::Display for SpecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let spec = &self.spec;
        match &self.fault {
            SpecFault::Mixed => write!(f, "{spec:?} mixes | and -"),
            SpecFault::Weight(w) => write!(f, "{spec:?}: {w:?} is not a weight > 0"),
            SpecFault::Parts(p) => write!(
                f,
                "{spec:?}: {p:?} is not a count of parts from 1 to {ZONE_MAX}"
            ),
            SpecFault::Bands => write!(f, "{spec:?}: at most {ZONE_MAX} bands"),
        }
    }
}

impl ZoneLayout {
    pub fn parse(spec: &str) -> Result<ZoneLayout, SpecError> {
        let spec = spec.trim();
        let err = |fault| SpecError {
            spec: spec.to_string(),
            fault,
        };
        let columns = !spec.contains('-');
        if !columns && spec.contains('|') {
            return Err(err(SpecFault::Mixed));
        }
        let sep = if columns { '|' } else { '-' };
        let band = |band: &str| -> Result<(f64, u32), SpecError> {
            let (w, parts) = band.split_once(':').unwrap_or((band, "1"));
            let (w, parts) = (w.trim(), parts.trim());
            let weight = (w.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0);
            let Some(weight) = weight else {
                return Err(err(SpecFault::Weight(w.to_string())));
            };
            match parts.parse::<u32>() {
                Ok(p) if (1..=ZONE_MAX as u32).contains(&p) => Ok((weight, p)),
                _ => Err(err(SpecFault::Parts(parts.to_string()))),
            }
        };
        let bands = spec.split(sep).map(band).collect::<Result<Vec<_>, _>>()?;
        if bands.len() > ZONE_MAX {
            return Err(err(SpecFault::Bands));
        }
        Ok(ZoneLayout { columns, bands })
    }

    pub fn zones(&self, work: Rect) -> Vec<Rect> {
        let weights: Vec<f64> = self.bands.iter().map(|b| b.0).collect();
        let (along, across) = if self.columns {
            ((work.x, work.width), (work.y, work.height))
        } else {
            ((work.y, work.height), (work.x, work.width))
        };
        let cuts = boundaries(along.0, along.1, &weights);
        let mut out = Vec::new();
        for (i, &(_, parts)) in self.bands.iter().enumerate() {
            let parts = boundaries(across.0, across.1, &vec![1.0; parts as usize]);
            for k in 0..parts.len() - 1 {
                let (a0, a1, b0, b1) = (cuts[i], cuts[i + 1], parts[k], parts[k + 1]);
                out.push(if self.columns {
                    Rect::new(a0, b0, a1 - a0, b1 - b0)
                } else {
                    Rect::new(b0, a0, b1 - b0, a1 - a0)
                });
            }
        }
        out
    }

    pub fn zone_count(&self) -> usize {
        self.bands.iter().map(|b| b.1 as usize).sum()
    }
}

fn boundaries(start: i32, size: i32, weights: &[f64]) -> Vec<i32> {
    debug_assert!(!weights.is_empty());
    let total: f64 = weights.iter().sum();
    let mut out = Vec::with_capacity(weights.len() + 1);
    out.push(start);
    let mut cum = 0.0;
    for w in &weights[..weights.len() - 1] {
        cum += w;
        out.push(start + (size as f64 * cum / total).round() as i32);
    }
    out.push(start + size);
    out
}

/// A suggestion with its left half filled, then the six built-in layouts over a 1920x1050 area.
#[cfg(test)]
pub(crate) fn sample_cells() -> Vec<CellSpec> {
    let cols = |cuts: &[i32]| -> Vec<Rect> {
        cuts.windows(2)
            .map(|p| Rect::new(p[0], 0, p[1] - p[0], 1050))
            .collect()
    };
    let spec = |zones| CellSpec {
        zones,
        ..CellSpec::default()
    };
    vec![
        CellSpec {
            zones: cols(&[0, 960, 1920]),
            suggestion: true,
            filled: vec![(0, "Notepad".into())],
        },
        spec(cols(&[0, 960, 1920])),
        spec(cols(&[0, 1280, 1920])),
        spec(cols(&[0, 640, 1280, 1920])),
        spec(vec![
            Rect::new(0, 0, 960, 1050),
            Rect::new(960, 0, 960, 525),
            Rect::new(960, 525, 960, 525),
        ]),
        spec(vec![
            Rect::new(0, 0, 960, 525),
            Rect::new(0, 525, 960, 525),
            Rect::new(960, 0, 960, 525),
            Rect::new(960, 525, 960, 525),
        ]),
        spec(cols(&[0, 480, 1440, 1920])),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_layout_reads_columns_rows_and_split_bands() {
        let z = ZoneLayout::parse("2|1").unwrap();
        let want = vec![(2.0, 1), (1.0, 1)];
        assert_eq!((z.columns, z.bands), (true, want));
        let z = ZoneLayout::parse(" 1 - 1:2 ").unwrap();
        assert_eq!((z.columns, z.bands), (false, vec![(1.0, 1), (1.0, 2)]));
        let fault = |s: &str| ZoneLayout::parse(s).unwrap_err().fault;
        assert_eq!(fault("1|1-1"), SpecFault::Mixed);
        assert_eq!(fault("1|x:2"), SpecFault::Weight("x".into()));
        assert_eq!(fault("1|1:9"), SpecFault::Parts("9".into()));
        assert_eq!(fault("1|1|1|1|1|1|1"), SpecFault::Bands);
        assert_eq!(
            ZoneLayout::parse(" 1|x ").unwrap_err().to_string(),
            r#""1|x": "x" is not a weight > 0"#
        );
        assert!(ZoneLayout::parse("1||1").is_err(), "an empty band");
        assert!(ZoneLayout::parse("0|1").is_err());
        assert!(ZoneLayout::parse("1:0").is_err());
        assert!(ZoneLayout::parse("1:7").is_err());
        assert!(ZoneLayout::parse("1:x").is_err());
        assert!(ZoneLayout::parse("1|1|1|1|1|1|1").is_err(), "seven bands");
    }

    const WORK: (i32, i32) = (1920, 1050);

    fn cols(cuts: &[i32]) -> Vec<Rect> {
        cuts.windows(2)
            .map(|p| Rect::new(p[0], 0, p[1] - p[0], 1050))
            .collect()
    }

    fn fixed() -> Vec<CellSpec> {
        let spec = |zones| CellSpec {
            zones,
            ..CellSpec::default()
        };
        vec![
            spec(cols(&[0, 960, 1920])),
            spec(cols(&[0, 1280, 1920])),
            spec(cols(&[0, 640, 1280, 1920])),
            spec(vec![
                Rect::new(0, 0, 960, 1050),
                Rect::new(960, 0, 960, 525),
                Rect::new(960, 525, 960, 525),
            ]),
            spec(cols(&[0, 480, 1440, 1920])),
        ]
    }

    #[test]
    fn tiles_of_an_even_split_are_equal_and_four_apart() {
        let l = PickerLayout::compute(Shape::Grid, WORK, &fixed());
        assert_eq!(l.cells[0], Rect::new(13, 13, 98, 64));
        assert_eq!(
            l.tiles[0],
            vec![Rect::new(13, 13, 47, 64), Rect::new(64, 13, 47, 64)]
        );
        let w = |l: &PickerLayout, c: usize| l.tiles[c].iter().map(|t| t.width).collect::<Vec<_>>();
        assert_eq!(w(&l, 1), vec![64, 30], "two thirds and a third");
        assert_eq!(w(&l, 2), vec![30, 30, 30], "thirds");
        assert_eq!(w(&l, 4), vec![22, 47, 21], "a wide middle");
        let stack = &l.tiles[3];
        assert_eq!((stack[1].height, stack[2].height), (30, 30));
        assert_eq!(stack[2].y - stack[1].bottom(), TILE_GAP);
    }

    #[test]
    fn the_preview_sets_the_picker_layouts_in_one_row_of_small_cells() {
        let six: Vec<ZoneLayout> = (PICKER_SPECS.iter())
            .map(|s| ZoneLayout::parse(s).unwrap())
            .collect();
        let l = PickerLayout::preview(&six);
        assert_eq!((l.width, l.height), (204, 25));
        assert_eq!(l.cells[1], Rect::new(38, 4, 26, 17));
        assert_eq!(
            l.tiles[0],
            vec![Rect::new(4, 4, 11, 17), Rect::new(19, 4, 11, 17)]
        );
        assert_eq!(l.tiles[3].len(), 3, "a half and two quarters");
        assert_eq!(l.scaled(2).cells[1], Rect::new(76, 8, 52, 34));
    }

    #[test]
    fn a_zone_thinner_than_the_gap_keeps_a_tile_in_its_cell() {
        let spec = CellSpec {
            zones: cols(&[0, 1900, 1920]),
            ..CellSpec::default()
        };
        let l = PickerLayout::compute(Shape::Grid, WORK, &[spec]);
        let (cell, thin) = (l.cells[0], l.tiles[0][1]);
        assert_eq!(thin, Rect::new(cell.right() - 1, cell.y, 1, 64));
        assert_eq!(l.hit(thin.x, thin.y + 10), Some((0, 1)));
    }

    #[test]
    fn a_grid_is_three_wide_and_a_row_is_one_high() {
        let nine: Vec<CellSpec> = fixed().into_iter().cycle().take(9).collect();
        let g = PickerLayout::compute(Shape::Grid, WORK, &nine);
        assert_eq!((g.width, g.height), (344, 242));
        assert_eq!(g.cells[4], Rect::new(123, 89, 98, 64), "the middle cell");
        let eight: Vec<CellSpec> = fixed().into_iter().cycle().take(8).collect();
        let r = PickerLayout::compute(Shape::Row, WORK, &eight);
        assert_eq!((r.width, r.height), (894, 90));
        assert_eq!(r.cells[7], Rect::new(783, 13, 98, 64));
    }

    #[test]
    fn a_row_wider_than_the_work_area_wraps() {
        let eight: Vec<CellSpec> = fixed().into_iter().cycle().take(8).collect();
        let r = PickerLayout::compute(Shape::Row, (720, 410), &eight);
        assert_eq!((r.width, r.height), (674, 166), "six across, two rows");
        assert_eq!(
            r.cells[6],
            Rect::new(13, 89, 98, 64),
            "the seventh starts the second row"
        );
    }

    #[test]
    fn filled_zones_are_inert() {
        let mut specs = fixed();
        specs[0].suggestion = true;
        specs[0].filled = vec![(0, "Notepad".into())];
        let l = PickerLayout::compute(Shape::Grid, WORK, &specs);
        assert_eq!(l.hit(20, 30), None, "the filled half");
        assert_eq!(l.hit(70, 30), Some((0, 1)));
        assert_eq!(l.hit(61, 30), None, "the 4 px between tiles");
        assert_eq!(l.order()[0], (0, 1), "the keys skip it");
        assert!(l.cell_lit(Some((0, 1)), 0));
        let l2 = l.scaled(2);
        assert_eq!(l2.hit(140, 60), Some((0, 1)));
        assert_eq!(l2.tiles[0][1], Rect::new(128, 26, 94, 128));
    }

    #[test]
    fn the_panel_corner_table_steps_an_eight_px_circle() {
        let r = f64::from(crate::backdrop::corner_radius(PANEL_CORNER));
        assert_eq!(r, f64::from(PANEL_RADIUS));
        for (row, &want) in PANEL_CORNER.iter().enumerate() {
            let dy = r - (row as f64 + 0.5);
            assert_eq!(
                (r - (r * r - dy * dy).sqrt()).ceil() as i32,
                want,
                "row {row}"
            );
        }
    }
}
