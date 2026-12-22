use crate::classic::widgets::{ScrollHit, ScrollParts, scrollbar_hit, scrollbar_parts};
use crate::controls::columns::Strip;
use crate::controls::combo;
use crate::controls::peakmeter;
use crate::flyout;
use crate::metrics::ControlMetrics;
use crate::raster::Rect;
use crate::room;
use crate::taskbar::Edge;
use crate::text::{DialogFont, TextRenderer};
use crate::theme::{TextUnits, Theme};
use crate::trackbar;

use super::{
    BAR_GAP, COL_GAP, COL_H, COL_W, COMBO_GAP, COMBO_H, Column, DEVICE_GAP, DEVICE_INSET,
    DIVIDER_GAP, Dir, FIELD_CHROME, FIELD_MIN_W, FIELD_W, ICON, LABEL_GAP, LABEL_W, LEVEL_Y,
    LINK_GAP, MARGIN, MAX_SHOWN, MEDIA_GAP, MEDIA_H, MEDIA_W, METER_GAP, MUTE_H, MUTE_W, MUTE_Y,
    NAME_Y, NowPlaying, Pick, ROW_H, SEP_GAP, SEP_H, STRIP_H, STRIP_MIN_W, THUMB_H, THUMB_WIDER,
    TRACK_H, TRACK_LEAST, TRACK_Y, Transport, VolumePopup, input, output, settings,
};

#[derive(Clone, Debug)]
pub struct ColumnLayout {
    pub rect: Rect,
    /// The column's icon; `None` on a column without one.
    pub icon: Option<Rect>,
    pub label: Rect,
    /// The level in percent, under the name.
    pub level: Rect,
    pub track: trackbar::Layout,
    /// The peak meter right of the trackbar, as tall as its channel, while the host meters.
    pub meter: Option<Rect>,
    /// The speaker button that mutes.
    pub mute: Rect,
    /// A program's output combo, its list above it.
    pub output: Option<combo::Layout>,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub panel: Rect,
    pub output_label: Rect,
    pub output: combo::Layout,
    pub input_label: Rect,
    pub input: combo::Layout,
    pub separator: Rect,
    /// The etched line between master and the programs; `None` with no program.
    pub divider: Option<Rect>,
    /// One per `columns` entry; `None` for a program scrolled out of view.
    pub columns: Vec<Option<ColumnLayout>>,
    /// How many programs fit side by side, [`MAX_SHOWN`] at most.
    pub fits: usize,
    /// The first program shown: [`VolumePopup::first`], or fewer on where the row would end short.
    pub first: usize,
    pub bar: Option<Rect>,
    /// The look's shortest scrollbar thumb, for the bar's parts.
    pub bar_thumb_min: i32,
    pub strip: Option<StripLayout>,
    /// The [`SETTINGS`] link, as wide as its text, at the panel's foot on the right.
    pub settings: Rect,
}

/// Where the now-playing strip's parts go.
#[derive(Clone, Debug)]
pub struct StripLayout {
    pub separator: Rect,
    pub rect: Rect,
    pub title: Rect,
    pub artist: Option<Rect>,
    pub buttons: [Rect; 3],
}

impl StripLayout {
    pub fn button(&self, t: Transport) -> Rect {
        self.buttons[t as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Combo(Pick, combo::Hit),
    Track(usize, trackbar::Hit),
    Mute(usize),
    Column(usize),
    Bar(ScrollHit),
    Media(Transport),
    Settings,
    Panel,
    Outside,
}

/// A column's height, its trackbar `given` shorter: taller by the output combo's row when any
/// column has one.
fn column_h(vp: &VolumePopup, u: TextUnits, given: i32) -> i32 {
    let devices = vp.columns.iter().any(|c| c.output.is_some());
    u.len(COL_H) - given + i32::from(devices) * (u.len(DEVICE_GAP) + u.len(COMBO_H))
}

/// A column's parts with its top-left at (`x`, `y`), `w` wide, its lengths grown by `u` and its
/// trackbar `given` shorter. A program's output list opens above its combo, as wide as its widest row
/// inside `bounds`, the screen.
pub(super) fn column_layout(
    col: &Column,
    cm: &ControlMetrics,
    u: TextUnits,
    (x, y, w, h, given): (i32, i32, i32, i32, i32),
    bounds: Rect,
    text: &TextRenderer,
    px: u32,
) -> ColumnLayout {
    let l = |v| u.len(v);
    let mute_y = l(MUTE_Y) - given;
    let thumb = (cm.vtrack_thumb + THUMB_WIDER, THUMB_H);
    let (meter_w, gap) = match col.meter {
        Some(_) => (peakmeter::WIDTH, METER_GAP),
        None => (0, 0),
    };
    let k = (w / (trackbar::vertical_width(thumb.0) + gap + meter_w)).clamp(1, u.small());
    let (meter_w, gap) = (k * meter_w, k * gap);
    let track_w = k * trackbar::vertical_width(thumb.0);
    let track_x = x + (w - (track_w + gap + meter_w)) / 2;
    let track_h = l(TRACK_H) - given;
    let track =
        trackbar::layout_vertical_sized(&col.volume, track_x, y + l(TRACK_Y), track_h, thumb, k);
    let meter = col.meter.map(|_| {
        let c = track.channel;
        Rect::new(track_x + track_w + gap, c.y, meter_w, c.height)
    });
    let (mw, mh) = (l(MUTE_W), l(MUTE_H));
    let output = col.output.as_ref().map(|c| {
        let inset = l(DEVICE_INSET);
        let field = Rect::new(
            x + inset,
            y + mute_y + mh + l(DEVICE_GAP),
            w - 2 * inset,
            l(COMBO_H),
        );
        let mut cl = combo::layout_rows(c, field, cm, cm.list_row);
        combo::list_above(c, &mut cl, bounds, text, px);
        cl
    });
    ColumnLayout {
        rect: Rect::new(x, y, w, h),
        icon: col.icon.as_ref().map(|_| {
            let side = super::icon_px(u);
            Rect::new(x + (w - side) / 2, y + (l(ICON) - side) / 2, side, side)
        }),
        label: Rect::new(x, y + l(NAME_Y), w, l(ROW_H)),
        level: Rect::new(x, y + l(LEVEL_Y), w, l(ROW_H)),
        track,
        meter,
        mute: Rect::new(x + (w - mw) / 2, y + mute_y, mw, mh),
        output,
    }
}

/// Lay the panel out with its edge nearest the taskbar centred on `anchor`, kept inside `bounds`.
/// Lengths grow by `theme.text`; where the room between the anchor and the far edge of `bounds`
/// is shorter than the panel, the trackbars give up height, down to half. Where `bounds` is
/// narrower than the panel, fewer programs show side by side, then the columns, the combos and
/// the strip narrow.
pub fn layout(
    vp: &VolumePopup,
    theme: &Theme,
    text: &TextRenderer,
    anchor: (i32, i32),
    edge: Edge,
    bounds: Rect,
) -> Layout {
    let text = text.dialog(DialogFont::ShellDlg);
    let px = theme.fonts.size_px;
    let cm = theme.controls();
    let u = theme.text;
    let l = |v| u.len(v);
    let apps = vp.columns.len() - 1;
    // A flyout border wider than Classic's edge moves everything in.
    let e = cm.flyout_border - flyout::EDGE;
    let margin = l(MARGIN) + e;
    let avail = bounds.width - 2 * margin;
    let (gap, beside) = (l(COL_GAP), 2 * l(DIVIDER_GAP) + SEP_H);
    let col_w = l(COL_W).min((avail - beside) / 2).max(l(MUTE_W));
    let fits = (avail - beside - col_w + gap) / (col_w + gap);
    let fits = fits.clamp(1, MAX_SHOWN as i32) as usize;
    let shown = apps.min(fits) as i32;
    let scrolls = apps > fits;
    let first = vp.first.min(apps.saturating_sub(fits));
    let programs_w = shown * col_w + (shown - 1).max(0) * gap;
    let divider_w = if shown > 0 { beside } else { 0 };
    let field_least = FIELD_CHROME + cm.combo_drop;
    let label_w = text
        .measure(&output(), false, px)
        .max(text.measure(&input(), false, px))
        .max(l(LABEL_W).min(avail - l(LABEL_GAP) - field_least));
    let widest = (vp.output.items.iter())
        .chain(&vp.input.items)
        .map(|it| text.measure(&it.text, false, px))
        .max()
        .unwrap_or(0);
    let field_w = (widest + field_least).clamp(l(FIELD_MIN_W), l(FIELD_W));
    let field_w = (field_w.min(avail - label_w - l(LABEL_GAP))).max(field_least);
    let rows_w = label_w + l(LABEL_GAP) + field_w;
    let strip_w = col_w + divider_w + programs_w;
    let player_w = if vp.playing.is_some() {
        l(STRIP_MIN_W).min(avail)
    } else {
        0
    };
    let inner_w = strip_w.max(rows_w).max(player_w);
    let w = 2 * margin + inner_w;
    let bar_h = if scrolls { l(BAR_GAP) + cm.scroll } else { 0 };
    let strip_h = if vp.playing.is_some() {
        l(SEP_GAP) + SEP_H + l(SEP_GAP) + l(STRIP_H)
    } else {
        0
    };
    let link_h = l(LINK_GAP) + l(ROW_H);
    let rest = margin
        + l(COMBO_H)
        + l(COMBO_GAP)
        + l(COMBO_H)
        + l(SEP_GAP)
        + SEP_H
        + l(SEP_GAP)
        + bar_h
        + strip_h
        + link_h
        + margin;
    let space = match edge {
        Edge::Bottom => anchor.1 - bounds.y,
        Edge::Top => bounds.bottom() - anchor.1,
        Edge::Left | Edge::Right => bounds.height,
    };
    let given = room::give(
        rest + column_h(vp, u, 0) - space,
        l(TRACK_H),
        l(TRACK_LEAST),
    );
    let col_h = column_h(vp, u, given);
    let h = rest + col_h;
    // Across the bar the near edge is on the anchor; along it the panel is
    // centred on the anchor, kept inside `bounds`.
    let centred_x = (anchor.0 - w / 2).min(bounds.right() - w).max(bounds.x);
    let centred_y = (anchor.1 - h / 2).min(bounds.bottom() - h).max(bounds.y);
    let (x, y) = match edge {
        Edge::Bottom => (centred_x, (anchor.1 - h).max(bounds.y)),
        Edge::Top => (centred_x, anchor.1.min(bounds.bottom() - h).max(bounds.y)),
        Edge::Left => (anchor.0.min(bounds.right() - w).max(bounds.x), centred_y),
        Edge::Right => ((anchor.0 - w).max(bounds.x), centred_y),
    };
    let combo_h = l(COMBO_H);
    let fx = x + margin + label_w + l(LABEL_GAP);
    let oy = y + margin;
    let iy = oy + combo_h + l(COMBO_GAP);
    let row_h = l(ROW_H);
    let row = |ry: i32| Rect::new(x + margin, ry + (combo_h - row_h) / 2, label_w, row_h);
    let sy = iy + combo_h + l(SEP_GAP);
    let cy = sy + SEP_H + l(SEP_GAP);
    // The master column and the programs centre in a panel wider than they are.
    let cx = x + margin + (inner_w - strip_w) / 2;
    let px0 = cx + col_w + divider_w;
    let columns = vp
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let at = match i.checked_sub(1) {
                None => Some(cx),
                Some(a) => (a >= first && a < first + fits)
                    .then(|| px0 + (a - first) as i32 * (col_w + gap)),
            };
            at.map(|ax| column_layout(c, &cm, u, (ax, cy, col_w, col_h, given), bounds, text, px))
        })
        .collect();
    let field = |fy: i32| Rect::new(fx, fy, field_w, combo_h);
    let device = |c: &combo::Combo, fy: i32| {
        let mut cl = combo::layout_rows(c, field(fy), &cm, cm.list_row);
        combo::widen_within(c, &mut cl, bounds, text, px);
        cl
    };
    let foot = cy + col_h + bar_h;
    let lw = text.measure(&settings(), false, px).min(w - 2 * margin);
    let ly = foot + strip_h + l(LINK_GAP);
    let settings = Rect::new(x + w - margin - lw, ly, lw, l(ROW_H));
    Layout {
        panel: Rect::new(x, y, w, h),
        output_label: row(oy),
        output: device(&vp.output, oy),
        input_label: row(iy),
        input: device(&vp.input, iy),
        separator: Rect::new(x + margin, sy, w - 2 * margin, SEP_H),
        divider: (shown > 0).then(|| Rect::new(cx + col_w + l(DIVIDER_GAP), cy, SEP_H, col_h)),
        columns,
        fits,
        first,
        bar: scrolls.then(|| Rect::new(px0, cy + col_h + l(BAR_GAP), programs_w, cm.scroll)),
        bar_thumb_min: cm.thumb_min,
        strip: vp
            .playing
            .as_ref()
            .map(|np| strip_layout(np, u, x + margin, foot + l(SEP_GAP), w - 2 * margin)),
        settings,
    }
}

pub(super) fn strip_layout(np: &NowPlaying, u: TextUnits, x: i32, sy: i32, w: i32) -> StripLayout {
    let l = |v| u.len(v);
    let (strip_h, row_h) = (l(STRIP_H), l(ROW_H));
    let bh = l(MEDIA_H);
    // The buttons take three fifths of a narrow strip at most, so the title keeps some room.
    let room = w * 3 / 5;
    let gap = l(MEDIA_GAP).min(room / 26);
    let bw = l(MEDIA_W).min((room - 2 * gap) / 3);
    let y = sy + SEP_H + l(SEP_GAP);
    let bx = x + w - (3 * bw + 2 * gap);
    let by = y + (strip_h - bh) / 2;
    let tw = bx - l(LABEL_GAP) - x;
    let (title, artist) = if np.artist.is_empty() {
        (Rect::new(x, y + (strip_h - row_h) / 2, tw, row_h), None)
    } else {
        let ty = y + (strip_h - 2 * row_h) / 2;
        (
            Rect::new(x, ty, tw, row_h),
            Some(Rect::new(x, ty + row_h, tw, row_h)),
        )
    };
    StripLayout {
        separator: Rect::new(x, sy, w, SEP_H),
        rect: Rect::new(x, y, w, strip_h),
        title,
        artist,
        buttons: [0, 1, 2].map(|i| Rect::new(bx + i * (bw + gap), by, bw, bh)),
    }
}

pub(super) fn bar_parts(vp: &VolumePopup, lay: &Layout, bar: Rect) -> ScrollParts {
    let apps = vp.columns.len() - 1;
    scrollbar_parts(bar, 1, lay.first, lay.fits, apps, true, lay.bar_thumb_min)
}

pub fn hit(vp: &VolumePopup, lay: &Layout, x: i32, y: i32) -> Hit {
    // An open list lies over the columns and may run past the panel.
    if let Some(p) = vp.open_list()
        && let (Some(c), Some(cl)) = (vp.pick(p), lay.pick(p))
        && let Some(h) = combo::hit(c, cl, x, y)
    {
        return Hit::Combo(p, h);
    }
    if !lay.panel.contains(x, y) {
        return Hit::Outside;
    }
    for dir in [Dir::Output, Dir::Input] {
        if let Some(h) = combo::hit(vp.combo(dir), lay.combo(dir), x, y) {
            return Hit::Combo(Pick::Device(dir), h);
        }
    }
    if let Some(bar) = lay.bar
        && bar.contains(x, y)
        && let Some(h) = scrollbar_hit(&bar_parts(vp, lay, bar), x, y, true)
    {
        return Hit::Bar(h);
    }
    if let Some(st) = &lay.strip
        && let Some(t) = Transport::ALL
            .into_iter()
            .find(|&t| st.button(t).contains(x, y))
    {
        return Hit::Media(t);
    }
    if lay.settings.contains(x, y) {
        return Hit::Settings;
    }
    for (i, cl) in lay.columns.iter().enumerate() {
        let Some(cl) = cl else { continue };
        if let Some(h) = trackbar::hit(&cl.track, x, y) {
            return Hit::Track(i, h);
        }
        if cl.mute.contains(x, y) {
            return Hit::Mute(i);
        }
        if let (Some(c), Some(ol)) = (&vp.columns[i].output, &cl.output)
            && let Some(h) = combo::hit(c, ol, x, y)
        {
            return Hit::Combo(Pick::App(i), h);
        }
        if cl.rect.contains(x, y) {
            return Hit::Column(i);
        }
    }
    Hit::Panel
}

impl Layout {
    pub(super) fn combo(&self, dir: Dir) -> &combo::Layout {
        match dir {
            Dir::Output => &self.output,
            Dir::Input => &self.input,
        }
    }

    /// Combo `p`'s layout; `None` for a program scrolled out of view or without one.
    pub(super) fn pick(&self, p: Pick) -> Option<&combo::Layout> {
        match p {
            Pick::Device(dir) => Some(self.combo(dir)),
            Pick::App(i) => self.columns.get(i)?.as_ref()?.output.as_ref(),
        }
    }
}
