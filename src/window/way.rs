//! Where a window goes when the outputs, their scale, the work areas or the text size change.
//!
//! Each window has at most one [`Way`]: the place the user gave it, kept relative to the output it
//! was on (its home) while the layout keeps that place from it. One pass (`State::place_all`) puts
//! every window from its way after each change; a window that resizes itself is put again on its
//! own (`State::place_one`), moved but never cut. The rule for a window's frame:
//! - On its home: the user's place, translated with the home, each edge sticking out of the work
//!   area no further than it did at the user's place; the right and top edges win when the frame
//!   is too large, and a frame whose caption buttons were on an output keeps them on one.
//! - Home gone: centred on the output the pointer was on when it went (`lodged`), kept there
//!   until the home comes back or that output goes too.
//! - Only a change of the room a frame was laid out in (its work area, or its frame's chrome)
//!   cuts it to the room, and gives the size back once there is room, at the text size it was
//!   taken at. A window displaced onto a spot another's caption buttons hold steps a cascade step
//!   away from the room edges it meets.
//! - A frame lodged or stepped clear keeps that spot while its room stays, so a pass over an
//!   unchanged layout leaves every window as it is.
//!
//! Restore rects (`saved`, `saved_fullscreen`, `snapped`) follow the same rule without spacing.
//! The way goes once the window is back at the user's place and size, or the user moves or
//! sizes it.

use crate::raster::Rect;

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
    /// The output under the frame's centre at the user's place; None when it was on none.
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
    /// The frame the last pass put it at, and the work area it put it in.
    pub put: Option<(Rect, Rect)>,
    /// The work area and the frame chrome (frame size less client size) it was last laid out
    /// under; a pass cuts or regrows it only when these changed.
    pub under: Option<(Rect, (i32, i32))>,
    /// The origin a pass gave it lodged, or stepped clear of another window: later passes start
    /// there while `under` stays.
    pub spot: Option<(i32, i32)>,
    /// A pass asked it for a client size smaller than `client`.
    pub cut: bool,
    /// A pass met it under the user's hand (`State::user_placed` settles it).
    pub spanned: bool,
}

impl Way {
    /// The way of a frame `r` with client `client` at text size `text`, on the outputs `laid`.
    /// `buttons` is the frame's caption-button point.
    pub fn of(r: Rect, client: (i32, i32), text: u32, laid: &[Laid], buttons: (i32, i32)) -> Way {
        let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
        let home = laid.iter().find(|l| l.b.contains(cx, cy));
        let reach = laid.iter().any(|l| l.b.contains(buttons.0, buttons.1));
        let (home_box, over) =
            home.map_or((Rect::default(), [0; 4]), |l| (l.b, overhang(r, l.area)));
        let chrome = (r.width - client.0, r.height - client.1);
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
            put: None,
            under: home.map(|l| (l.area, chrome)),
            spot: None,
            cut: false,
            spanned: false,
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
/// longer than the room, its right or top edge meets the room's.
pub fn held(at: (i32, i32), size: (i32, i32), room: Rect) -> (i32, i32) {
    let axis = |v: i32, len: i32, lo: i32, span: i32, far: bool| {
        if len > span {
            if far { lo + span - len } else { lo }
        } else {
            v.clamp(lo, lo + span - len)
        }
    };
    (
        axis(at.0, size.0, room.x, room.width, true),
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

/// `frame` stepped by cascade `step` along `axes` until its caption-button point (`buttons`)
/// lies a step or more from each of `held`, in runs of ten that start a step further on; `frame`
/// itself when no spot is free. Each axis steps away from the room edge the frame meets, moving
/// it whole while the room allows; a step that has to cut it is taken only when `fits` takes the
/// cut size, and never below half.
pub fn spaced(
    frame: Rect,
    axes: (bool, bool),
    room: Rect,
    step: i32,
    held: &[(i32, i32)],
    buttons: impl Fn(Rect) -> (i32, i32),
    fits: impl Fn((i32, i32)) -> bool,
) -> Rect {
    let free = |r: Rect| {
        let (bx, by) = buttons(r);
        held.iter()
            .all(|&(x, y)| (x - bx).abs() >= step || (y - by).abs() >= step)
    };
    if step <= 0 || free(frame) {
        return frame;
    }
    for k in 1..60 {
        let (dx, dy) = match axes {
            (true, true) => (k % 10 + k / 10, k % 10),
            (true, false) => (k, 0),
            (false, true) => (0, k),
            (false, false) => return frame,
        };
        let x = match dx {
            0 => Some((frame.x, frame.width)),
            d => step_x(frame.x, frame.width, room, d * step),
        };
        let y = match dy {
            0 => Some((frame.y, frame.height)),
            d => step_y(frame.y, frame.height, room, d * step),
        };
        let (Some((x, w)), Some((y, h))) = (x, y) else {
            continue;
        };
        if 2 * w < frame.width || 2 * h < frame.height {
            continue;
        }
        if (w, h) != (frame.width, frame.height) && !fits((w, h)) {
            continue;
        }
        let r = Rect::new(x, y, w, h);
        if free(r) {
            return r;
        }
    }
    frame
}

/// The span `x..x + w` with its right end (the caption buttons) moved `d` away from the room edge
/// it meets: left, cut where it would leave the room, else right while it fits.
fn step_x(x: i32, w: i32, room: Rect, d: i32) -> Option<(i32, i32)> {
    if x + w < room.right() {
        return (x + w + d <= room.right()).then_some((x + d, w));
    }
    let right = x + w - d;
    let left = (x - d).max(room.x);
    Some((left, right - left))
}

/// The span `y..y + h` with its top (the caption buttons) moved `d`: up when it meets the room's
/// bottom with space above, else down, cut at the room's bottom.
fn step_y(y: i32, h: i32, room: Rect, d: i32) -> Option<(i32, i32)> {
    if y + h >= room.bottom() && y > room.y {
        return (y - d >= room.y).then_some((y - d, h));
    }
    let top = y + d;
    Some((top, h.min(room.bottom() - top)))
}
