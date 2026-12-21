//! Where a window goes when the outputs, their scale, the work areas or the text size change.
//!
//! Each window has at most one [`Way`]: the place the user gave it, kept relative to the output it
//! was on (its home) while the layout keeps that place from it. One pass (`State::place_all`) puts
//! every window from its way after each change; a window that resizes itself is put again on its
//! own (`State::place_one`), moved but never cut. The rule for a window's frame:
//! - On its home: the user's place, translated with the home, each edge sticking out of the work
//!   area no further than it did at the user's place; the right and top edges win when the frame
//!   is too large. A frame whose title bar's left end was on an output keeps it on one, its left
//!   overhang dropped, and one whose caption buttons were keeps them, its top and right dropped.
//!   A window that grew past its work area on its own, with no way a layout change made, or that
//!   was larger than the area at its left edge with its caption buttons on no output
//!   ([`Way::grown`]), keeps its left and top edges on the area instead, so its title bar's left
//!   end stays reachable.
//! - Home gone: centred on the output the pointer was on when it went (`lodged`), kept there
//!   until the home comes back or that output goes too.
//! - Maximized or fullscreen: its home is the output at its frame's origin; it stays in that
//!   state and fills its home, or the output it is lodged on while the home is gone.
//! - Only a change of the room a frame was laid out in (its work area, or its frame's chrome)
//!   cuts it to the room, and gives the size back once there is room, at the text size it was
//!   taken at. A window displaced onto a spot another's caption buttons hold steps a cascade step
//!   at a time until they are clear, moved whole and never cut, and never out of a room it fits
//!   in ([`spaced`]).
//! - Each pass derives the frame from the user's place (held, then pulled for its caption
//!   buttons, or centred when lodged). It keeps the spot an earlier pass stepped it to only while
//!   that derived frame is the one the spot came from and the spot still passes the checks a new
//!   step must pass ([`Bounds::takes`]); otherwise it spaces the frame again from the derived one.
//!   So a second pass over any layout changes nothing.
//!
//! Restore rects (`saved`, `saved_fullscreen`, `snapped`) follow the same rule without spacing.
//! The way goes once the window is back at the user's place and size, or the user moves or
//! sizes it; one a lock-mode carry took ([`Way::taken`]) stays until the user does.

use crate::raster::Rect;

/// The restore rects a window keeps a way for: `saved`, `saved_fullscreen`, `snapped`.
pub const RESTORES: usize = 3;

/// An output as a way names it: its monitor id, and the connector it was on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub id: String,
    pub connector: String,
}

/// One output in the layout: its name, box and work area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Laid {
    pub screen: Screen,
    pub b: Rect,
    pub area: Rect,
}

/// The place the user gave a frame, kept while the layout keeps it from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    /// The output under the frame's centre at the user's place, or for a frame larger than a work
    /// area with its top-left corner on that area's left edge, that output; None when on none.
    pub home: Option<Screen>,
    /// The home's box when last laid out.
    pub home_box: Rect,
    /// Where the frame went while its home is gone ([`crate::window::lodge_on`]).
    pub lodged: Option<Screen>,
    /// The frame origin relative to `home_box`.
    pub at: (i32, i32),
    /// The frame size at the user's place.
    pub size: (i32, i32),
    /// The client size at the user's place and the text size it had then.
    pub client: (i32, i32),
    pub text: u32,
    /// How far the frame stuck out of the home's work area: left, top, right, bottom.
    pub over: [i32; 4],
    /// Its caption buttons were on an output at the user's place.
    pub reach: bool,
    /// Its title bar's left end ([`title_end`]) was on an output at the user's place.
    pub title: bool,
    /// The frame the last pass put it at, and the work area it put it in.
    pub put: Option<(Rect, Rect)>,
    /// The work area and the frame chrome (frame size less client size) it was last laid out
    /// under; a pass cuts or regrows it only when these changed.
    pub under: Option<(Rect, (i32, i32))>,
    /// Where a pass put it off the user's place (lodged, held against an edge, stepped clear).
    pub spot: Option<Spot>,
    /// A pass asked it for a client size smaller than `client`.
    pub cut: bool,
    /// A pass met it under the user's hand (`State::user_placed` settles it).
    pub spanned: bool,
    /// It was made as the program resized itself (`State::place_one`), not by a layout change.
    pub own: bool,
    /// The frame is larger than its work area, as the program grew it (`own`), or as it was when
    /// the way was made, its left edge on the area's and its caption buttons on no output:
    /// [`held`] keeps its left edge, and its caption buttons need not stay on an output.
    pub grown: bool,
    /// Reprise asked it for another size while a pass met it under the user's hand
    /// (`State::request_size`): the user sized it.
    pub sized: bool,
    /// Where lock mode first carried the way from: each carry scales from there, so rounding
    /// never adds up, and a pass keeps the way at the user's place until the user moves it.
    pub taken: Option<Taken>,
}

/// The user's frame, its home's box and its work area when lock mode first carried a way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    pub user: Rect,
    pub home_box: Rect,
    pub area: Rect,
    /// The place scales by the work area, as a window no carry pressed keeps its relative place;
    /// else by the box, since a place a panel keeps the window from lies outside the work area.
    pub by_area: bool,
}

/// A frame origin a pass chose off the user's place, and what it chose it from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub at: (i32, i32),
    /// The frame the pass derived from the user's place, which spacing stepped from.
    pub from: Rect,
    /// An output lay past the room's left edge at `from`'s rows ([`Bounds::left_at`]).
    pub left: bool,
}

impl Way {
    /// The way of a frame `r` with client `client` at text size `text`, on the outputs `laid`.
    /// `buttons` is the frame's caption-button point.
    pub fn of(r: Rect, client: (i32, i32), text: u32, laid: &[Laid], buttons: (i32, i32)) -> Way {
        let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
        let larger = |l: &Laid| r.width > l.area.width || r.height > l.area.height;
        let home = (laid.iter().find(|l| l.b.contains(cx, cy))).or_else(|| {
            let at_left = |l: &&Laid| r.x == l.area.x && l.area.contains(r.x, r.y);
            laid.iter().filter(at_left).find(|l| larger(l))
        });
        let on = |(x, y): (i32, i32)| laid.iter().any(|l| l.b.contains(x, y));
        let reach = on(buttons);
        let (home_box, over) =
            home.map_or((Rect::default(), [0; 4]), |l| (l.b, overhang(r, l.area)));
        let chrome = (r.width - client.0, r.height - client.1);
        let outgrown = home.is_some_and(|l| larger(l) && r.x == l.area.x);
        Way {
            home: home.map(|l| l.screen.clone()),
            home_box,
            lodged: None,
            at: (r.x - home_box.x, r.y - home_box.y),
            size: (r.width, r.height),
            client,
            text,
            over,
            reach,
            title: on(title_end(r, buttons)),
            put: None,
            under: home.map(|l| (l.area, chrome)),
            spot: None,
            cut: false,
            spanned: false,
            own: false,
            grown: outgrown && !reach,
            sized: false,
            taken: None,
        }
    }

    /// The user's frame on `home_box`, as it was given.
    pub fn user_frame(&self) -> Rect {
        Rect::new(
            self.home_box.x + self.at.0,
            self.home_box.y + self.at.1,
            self.size.0,
            self.size.1,
        )
    }
}

impl Screen {
    /// The monitor id without the connector a twin monitor in the layout adds to it.
    fn monitor(&self) -> &str {
        let tail = format!("|{}", self.connector);
        self.id.strip_suffix(tail.as_str()).unwrap_or(&self.id)
    }
}

/// The entry of `laid` that names `s`: its monitor id, else the same monitor on the same
/// connector (its id gains or loses the connector as a twin comes or goes).
pub fn find<'a>(laid: &'a [Laid], s: &Screen) -> Option<&'a Laid> {
    (laid.iter().find(|l| l.screen.id == s.id)).or_else(|| {
        let same =
            |l: &&Laid| l.screen.connector == s.connector && l.screen.monitor() == s.monitor();
        laid.iter().find(same)
    })
}

/// The left end of frame `r`'s title bar: as far in from its left edge as its caption-button
/// point `buttons` is from its right.
pub fn title_end(r: Rect, buttons: (i32, i32)) -> (i32, i32) {
    (r.x + r.right() - buttons.0, buttons.1)
}

/// The overhang `over` keeps for a frame whose title bar's left end must stay on an output
/// (`shows`): all of it, else all but the left edge's, else all but the top's, else neither.
pub fn title_over(over: [i32; 4], mut shows: impl FnMut([i32; 4]) -> bool) -> [i32; 4] {
    let [l, t, r, b] = over;
    ([over, [0, t, r, b], [l, 0, r, b]].into_iter())
        .find(|&o| shows(o))
        .unwrap_or([0, 0, r, b])
}

/// How far `r` sticks out of `area` past its left, top, right and bottom edges, 0 where inside.
pub fn overhang(r: Rect, area: Rect) -> [i32; 4] {
    [
        area.x - r.x,
        area.y - r.y,
        r.right() - area.right(),
        r.bottom() - area.bottom(),
    ]
    .map(|d| d.max(0))
}

/// The room a frame may take in `area` sticking out by `over`: (x, y, right, bottom) limits.
pub fn room(area: Rect, over: [i32; 4]) -> Rect {
    let [l, t, r, b] = over;
    Rect::new(
        area.x - l,
        area.y - t,
        area.width + l + r,
        area.height + t + b,
    )
}

/// A `size` frame wanted at `at` held inside `room` on each axis; on an axis where it is
/// longer than the room, its top edge meets the room's, and its right edge, or its left one when
/// `grown`.
pub fn held(at: (i32, i32), size: (i32, i32), room: Rect, grown: bool) -> (i32, i32) {
    let axis = |v: i32, len: i32, lo: i32, span: i32, far: bool| {
        if len > span {
            if far { lo + span - len } else { lo }
        } else {
            v.clamp(lo, lo + span - len)
        }
    };
    (
        axis(at.0, size.0, room.x, room.width, !grown),
        axis(at.1, size.1, room.y, room.height, false),
    )
}

/// `size` cut to `room` on each axis, when `cut`.
pub fn fitted(size: (i32, i32), room: Rect, cut: bool) -> (i32, i32) {
    match cut {
        true => (
            size.0.min(room.width).max(1),
            size.1.min(room.height).max(1),
        ),
        false => size,
    }
}

/// Where spacing may move a frame.
#[derive(Clone, Debug)]
pub struct Bounds {
    /// The room the frame was held in: its caption buttons stay inside.
    pub room: Rect,
    /// The output boxes one of which keeps its caption buttons, when the room reaches past its
    /// output; empty when anywhere in the room will do.
    pub screens: Vec<Rect>,
    /// The box of the output it is placed on: its centre stays inside, or no further off it
    /// than the frame a step leaves from.
    pub output: Rect,
    /// The boxes of the other outputs past the room's left edge: a step takes the frame further
    /// past that edge only at rows none of them holds, unless none is free elsewhere.
    pub left: Vec<Rect>,
}

/// The boxes of the outputs in `laid` but `on` that start left of `x`.
pub fn left_of(laid: &[Laid], on: &Screen, x: i32) -> Vec<Rect> {
    (laid.iter())
        .filter(|l| l.screen != *on && l.b.x < x)
        .map(|l| l.b)
        .collect()
}

impl Bounds {
    /// Whether an output in `left` lies at `r`'s rows.
    pub fn left_at(&self, r: Rect) -> bool {
        at_rows(&self.left, r)
    }

    /// Whether spacing may put frame `r`, stepped from `from`, with its caption buttons at
    /// `buttons`: they lie in the room and on `screens`, its centre on the output (on an axis
    /// where `from`'s is off it, no further off), and further past the left edge than `from` it
    /// goes only at rows no output in `left` holds, unless one holds `from`'s rows.
    pub fn takes(&self, r: Rect, from: Rect, (bx, by): (i32, i32)) -> bool {
        let further_left = r.x < from.x.min(self.room.x);
        let off = |v: i32, lo: i32, len: i32| (lo - v).max(v - (lo + len - 1)).max(0);
        let o = self.output;
        let centred = off(r.x + r.width / 2, o.x, o.width)
            <= off(from.x + from.width / 2, o.x, o.width)
            && off(r.y + r.height / 2, o.y, o.height)
                <= off(from.y + from.height / 2, o.y, o.height);
        self.room.contains(bx, by)
            && (self.screens.is_empty() || self.screens.iter().any(|s| s.contains(bx, by)))
            && centred
            && !(further_left && self.left_at(r) && !self.left_at(from))
    }
}

/// Whether one of `boxes` lies at `r`'s rows.
pub fn at_rows(boxes: &[Rect], r: Rect) -> bool {
    boxes.iter().any(|b| b.y < r.bottom() && b.bottom() > r.y)
}

/// `frame` stepped by cascade `step` along `axes` until its caption-button point (`buttons`)
/// lies a step or more from each of `held`, in runs of ten that start a step further on; `frame`
/// itself when no spot is free. The frame moves whole, right or down while it stays in the room,
/// else left or up, to spots `bounds` takes. A spot inside the room comes first. A frame that fits
/// in the room then takes one a step straight down or up inside it, and never leaves it. A larger
/// one takes one further past the room's bottom or its left edge; then one a step straight down or
/// up; then, when an output in `left` holds the frame's rows, one past the left edge onto it. A
/// step never takes the frame past the room's right or top edge.
pub fn spaced(
    frame: Rect,
    axes: (bool, bool),
    bounds: &Bounds,
    step: i32,
    held: &[(i32, i32)],
    buttons: impl Fn(Rect) -> (i32, i32),
) -> Rect {
    let free = |r: Rect| {
        let (bx, by) = buttons(r);
        held.iter()
            .all(|&(x, y)| (x - bx).abs() >= step || (y - by).abs() >= step)
    };
    if step <= 0 || axes == (false, false) || free(frame) {
        return frame;
    }
    let room = bounds.room;
    let left_taken = bounds.left_at(frame);
    let fits = frame.width <= room.width && frame.height <= room.height;
    // (axes, may it go further past the room's left edge, past its bottom edge)
    let mut runs = vec![(axes, false, false)];
    if fits {
        if axes.0 {
            runs.push(((false, true), false, false));
        }
    } else {
        runs.push((axes, !left_taken, true));
        if axes.0 {
            runs.push(((false, true), false, true));
            if left_taken {
                runs.push((axes, true, true));
            }
        }
    }
    for (axes, past_left, past_bottom) in runs {
        for k in 1..60 {
            let (dx, dy) = match axes {
                (true, true) => (k % 10 + k / 10, k % 10),
                (true, false) => (k, 0),
                _ => (0, k),
            };
            let x = step_x(frame.x, frame.width, room, dx * step);
            let y = step_y(frame.y, frame.height, room, dy * step);
            let r = Rect::new(x, y, frame.width, frame.height);
            if (!past_left && x < frame.x.min(room.x))
                || (!past_bottom && r.bottom() > frame.bottom().max(room.bottom()))
            {
                continue;
            }
            if bounds.takes(r, frame, buttons(r)) && free(r) {
                return r;
            }
        }
    }
    frame
}

/// The span `x..x + w` moved `d`: right while it stays in the room, else left.
fn step_x(x: i32, w: i32, room: Rect, d: i32) -> i32 {
    match x + w + d <= room.right() {
        true => x + d,
        false => x - d,
    }
}

/// The span `y..y + h` moved `d`: down while it stays in the room, else up while it does, else
/// down.
fn step_y(y: i32, h: i32, room: Rect, d: i32) -> i32 {
    if y + h + d > room.bottom() && y - d >= room.y {
        y - d
    } else {
        y + d
    }
}
