//! The fixture theme's pointers: one 32 px XCursor file per role of the Settings cursor preview,
//! plain black shapes ringed in white, written into each session.

use std::path::Path;

const SIZE: usize = 32;

/// A filled area in pointer pixels.
enum Shape {
    Poly(Vec<(f32, f32)>),
    /// Centre, outer and inner radius.
    Ring(f32, f32, f32, f32),
}

impl Shape {
    fn holds(&self, x: f32, y: f32) -> bool {
        match self {
            Shape::Ring(cx, cy, outer, inner) => {
                let d = (x - cx).hypot(y - cy);
                (*inner..=*outer).contains(&d)
            }
            Shape::Poly(points) => {
                let mut inside = false;
                let mut j = points.len() - 1;
                for (i, &(xi, yi)) in points.iter().enumerate() {
                    let (xj, yj) = points[j];
                    if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                        inside = !inside;
                    }
                    j = i;
                }
                inside
            }
        }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Shape {
    Shape::Poly(vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
}

/// A bar `half` px either side of the line from `a` to `b`.
fn bar((x0, y0): (f32, f32), (x1, y1): (f32, f32), half: f32) -> Shape {
    let len = (x1 - x0).hypot(y1 - y0);
    let (nx, ny) = (-(y1 - y0) / len * half, (x1 - x0) / len * half);
    Shape::Poly(vec![
        (x0 + nx, y0 + ny),
        (x1 + nx, y1 + ny),
        (x1 - nx, y1 - ny),
        (x0 - nx, y0 - ny),
    ])
}

/// A shaft from `a` to `b` with a head at each end.
fn double_arrow(a: (f32, f32), b: (f32, f32)) -> Vec<Shape> {
    let len = (b.0 - a.0).hypot(b.1 - a.1);
    let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
    let head = |(tx, ty): (f32, f32), s: f32| {
        let (bx, by) = (tx + s * ux * 6.0, ty + s * uy * 6.0);
        Shape::Poly(vec![
            (tx, ty),
            (bx - uy * 5.0, by + ux * 5.0),
            (bx + uy * 5.0, by - ux * 5.0),
        ])
    };
    let shaft = |(x, y): (f32, f32), s: f32| (x + s * ux * 5.0, y + s * uy * 5.0);
    vec![
        bar(shaft(a, 1.0), shaft(b, -1.0), 1.5),
        head(a, 1.0),
        head(b, -1.0),
    ]
}

fn hourglass(x: f32, y: f32, w: f32, h: f32) -> Vec<Shape> {
    let waist = (x + w / 2.0, y + h / 2.0);
    vec![
        Shape::Poly(vec![(x, y), (x + w, y), waist]),
        Shape::Poly(vec![(x, y + h), (x + w, y + h), waist]),
        rect(x - 1.0, y - 2.0, w + 2.0, 2.0),
        rect(x - 1.0, y + h, w + 2.0, 2.0),
    ]
}

fn arrow() -> Shape {
    let points = [
        (2, 1),
        (2, 24),
        (7, 19),
        (11, 28),
        (14, 27),
        (10, 18),
        (17, 18),
    ];
    Shape::Poly(points.map(|(x, y)| (x as f32, y as f32)).to_vec())
}

/// Each role's file name (the CSS name the preview tries first), hotspot and shapes.
fn roles() -> Vec<(&'static str, (u32, u32), Vec<Shape>)> {
    let centre = (16, 16);
    let tip = (2, 1);
    vec![
        ("default", tip, vec![arrow()]),
        (
            "help",
            tip,
            vec![
                arrow(),
                Shape::Ring(23.0, 8.0, 6.0, 3.0),
                rect(21.5, 16.0, 3.0, 3.0),
            ],
        ),
        ("progress", tip, {
            let mut s = vec![arrow()];
            s.extend(hourglass(19.0, 17.0, 10.0, 12.0));
            s
        }),
        ("wait", centre, hourglass(9.0, 5.0, 14.0, 22.0)),
        (
            "crosshair",
            centre,
            vec![rect(15.0, 3.0, 2.0, 26.0), rect(3.0, 15.0, 26.0, 2.0)],
        ),
        (
            "text",
            centre,
            vec![
                rect(15.0, 6.0, 2.0, 20.0),
                rect(11.0, 4.0, 10.0, 2.0),
                rect(11.0, 26.0, 10.0, 2.0),
            ],
        ),
        (
            "pointer",
            (10, 2),
            vec![
                rect(8.0, 2.0, 4.0, 15.0),
                rect(13.0, 9.0, 3.0, 7.0),
                rect(17.0, 10.0, 3.0, 6.0),
                rect(21.0, 11.0, 3.0, 6.0),
                rect(8.0, 16.0, 16.0, 7.0),
                Shape::Poly(vec![(8.0, 16.0), (3.0, 12.0), (2.0, 14.0), (8.0, 23.0)]),
                rect(10.0, 23.0, 12.0, 5.0),
            ],
        ),
        (
            "not-allowed",
            centre,
            vec![
                Shape::Ring(16.0, 16.0, 12.0, 8.0),
                bar((8.0, 8.0), (24.0, 24.0), 2.0),
            ],
        ),
        ("fleur", centre, {
            let mut s = double_arrow((16.0, 2.0), (16.0, 30.0));
            s.extend(double_arrow((2.0, 16.0), (30.0, 16.0)));
            s
        }),
        ("ns-resize", centre, double_arrow((16.0, 3.0), (16.0, 29.0))),
        ("ew-resize", centre, double_arrow((3.0, 16.0), (29.0, 16.0))),
        (
            "nwse-resize",
            centre,
            double_arrow((6.0, 6.0), (26.0, 26.0)),
        ),
        (
            "nesw-resize",
            centre,
            double_arrow((26.0, 6.0), (6.0, 26.0)),
        ),
    ]
}

/// Premultiplied ARGB words: `shapes` in black, sampled at pixel centres, over their one-pixel
/// spread in white.
fn pixels(shapes: &[Shape]) -> Vec<u32> {
    let ink: Vec<bool> = (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = ((i % SIZE) as f32 + 0.5, (i / SIZE) as f32 + 0.5);
            shapes.iter().any(|s| s.holds(x, y))
        })
        .collect();
    let near = |x: usize, y: usize| {
        let span = |v: usize| v.saturating_sub(1)..=(v + 1).min(SIZE - 1);
        span(y).any(|j| span(x).any(|i| ink[j * SIZE + i]))
    };
    (0..SIZE * SIZE)
        .map(|i| match (ink[i], near(i % SIZE, i / SIZE)) {
            (true, _) => 0xFF00_0000,
            (false, true) => 0xFFFF_FFFF,
            (false, false) => 0,
        })
        .collect()
}

/// One `SIZE` px image in the XCursor file format.
fn xcursor((xhot, yhot): (u32, u32), shapes: &[Shape]) -> Vec<u8> {
    const IMAGE: u32 = 0xFFFD_0002;
    const HEADER: u32 = 16;
    const CHUNK_HEADER: u32 = 36;
    let size = SIZE as u32;
    let words = [
        u32::from_le_bytes(*b"Xcur"),
        HEADER,
        0x1_0000,
        1,
        IMAGE,
        size,
        HEADER + 12,
        CHUNK_HEADER,
        IMAGE,
        size,
        1,
        size,
        size,
        xhot,
        yhot,
        0,
    ];
    (words.into_iter().chain(pixels(shapes)))
        .flat_map(u32::to_le_bytes)
        .collect()
}

/// Writes every role's pointer into `dir`.
pub(super) fn write(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    for (name, hot, shapes) in roles() {
        let _ = std::fs::write(dir.join(name), xcursor(hot, &shapes));
    }
}
