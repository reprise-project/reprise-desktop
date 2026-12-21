//! The toolbar under the menu bar: each button runs a menu row, greys with it and names it in
//! its tip and to a screen reader. A look with a picture strip shows the buttons there instead
//! (`strip`), through the same press, release and tip code. Buttons a narrow window has no room
//! for fold into a » menu of their rows at the strip's right end.

use super::*;
use menu::{row, title};
use repriseapp::menutools::{self, rebar_of};
use reprisekit::controls::menubar;
use reprisekit::controls::rebar;
use reprisekit::controls::toolbar::{self, Item};

pub(crate) use repriseapp::menutools::Tools;

/// A button: its id, the menu row it runs, and the icon names it tries in turn.
type Button = (&'static str, (usize, usize), &'static [&'static str]);

/// The buttons left to right; `None` is a separator.
const BUTTONS: [Option<Button>; 14] = [
    Some(("previous", (title::VIEW, row::PREVIOUS), &["go-previous"])),
    Some(("next", (title::VIEW, row::NEXT), &["go-next"])),
    None,
    Some(("zoomin", (title::VIEW, row::ZOOM_IN), &["zoom-in"])),
    Some(("zoomout", (title::VIEW, row::ZOOM_OUT), &["zoom-out"])),
    Some(("fit", (title::VIEW, row::FIT), &["zoom-fit-best"])),
    Some(("actual", (title::VIEW, row::ACTUAL), &["zoom-original"])),
    None,
    Some((
        "rotateccw",
        (title::IMAGE, row::ROTATE_CCW),
        &["object-rotate-left"],
    )),
    Some((
        "rotatecw",
        (title::IMAGE, row::ROTATE_CW),
        &["object-rotate-right"],
    )),
    None,
    Some((
        "slideshow",
        (title::VIEW, row::SLIDESHOW),
        &["view-presentation", "media-playback-start"],
    )),
    None,
    Some((
        "delete",
        (title::EDIT, row::DELETE),
        &["edit-delete", "user-trash"],
    )),
];

pub(crate) struct Chrome {
    /// The rebar behind the toolbar, under the menu bar, and its band.
    pub(crate) rebar: Rect,
    pub(crate) band: Rect,
    /// The buttons shown, left to right, and the » the rest fold into.
    pub(crate) fit: toolbar::Fit,
    /// Where the line closing the rebar off runs.
    pub(crate) etch_y: i32,
    /// The first row under the chrome.
    pub(crate) bottom: i32,
}

impl Viewer {
    /// The buttons with their icons from `ctx.icons`, greyed as their rows are.
    pub(crate) fn build_toolbar(&mut self, ctx: &mut Ctx) {
        let px = toolbar::big_icon(ctx.theme.text);
        self.tools.bar.items = BUTTONS
            .iter()
            .map(|b| match b {
                Some((id, (t, r), icons)) => Item::Button {
                    id,
                    icon: (ctx.icons.rank(icons).into_iter()).find_map(|n| ctx.icons.get(n, px)),
                    label: None,
                    enabled: self.row_live(*t, *r),
                },
                None => Item::Separator,
            })
            .collect();
    }

    pub(crate) fn row_live(&self, t: usize, r: usize) -> bool {
        matches!(self.bar.menus[t][r], MenuItem::Entry { enabled: true, .. })
    }

    /// Grey the buttons whose rows are greyed.
    pub(crate) fn sync_toolbar(&mut self) {
        let live: Vec<bool> = BUTTONS
            .iter()
            .map(|b| b.is_some_and(|(_, (t, r), _)| self.row_live(t, r)))
            .collect();
        for (item, on) in self.tools.bar.items.iter_mut().zip(live) {
            if let Item::Button { enabled, .. } = item {
                *enabled = on;
            }
        }
    }

    /// The toolbar's place under the menu bar; none full screen or where the command bar and the
    /// strip stand in for it.
    pub(crate) fn chrome(&self, ctx: &Ctx) -> Option<Chrome> {
        if self.full || self.glass(ctx) {
            return None;
        }
        let cm = ctx.theme.controls();
        let rb = rebar_of(&cm);
        let top = menubar::bar_h(&cm);
        let r = Rect::new(0, top, ctx.size.0, rebar::height(&rb, &cm.rebar));
        let band = rebar::layout(&rb, r, &cm.rebar)[0];
        let px = ctx.theme.fonts.size_px;
        let fit = toolbar::fit(&self.tools.bar, &ctx.text, px, band, &cm);
        Some(Chrome {
            rebar: r,
            band,
            fit,
            etch_y: r.bottom(),
            bottom: r.bottom() + cm.rebar.closing,
        })
    }

    pub(crate) fn draw_toolbar(&self, c: &mut Canvas, ctx: &Ctx, ch: &Chrome, paint: &Paint) {
        let (bar, px, band) = (&self.tools.bar, ctx.theme.fonts.size_px, ch.band);
        rebar::draw(c, paint, &rebar_of(&ctx.theme.controls()), ch.rebar);
        toolbar::draw_fit(
            c,
            &ctx.text,
            paint,
            bar,
            band,
            &ch.fit,
            bar.more_held,
            None,
            px,
        );
        rebar::draw_closing_line(c, paint, 0, ctx.size.0, ch.etch_y);
    }

    /// Button `i`'s row: its name and key.
    pub(crate) fn row_of(&self, i: usize) -> Option<(&str, Option<&str>)> {
        let (_, (t, r), _) = BUTTONS.get(i).copied().flatten()?;
        match &self.bar.menus[t][r] {
            MenuItem::Entry {
                label, shortcut, ..
            } => Some((label, shortcut.as_deref())),
            _ => None,
        }
    }

    /// The tip of button `i`: its row's name and key.
    pub(crate) fn tip_text(&self, i: usize) -> Option<String> {
        let (name, key) = self.row_of(i)?;
        Some(menutools::tip_text(name, key))
    }

    /// The button whose id is `id`.
    pub(crate) fn button_index(id: &str) -> Option<usize> {
        BUTTONS
            .iter()
            .position(|b| b.is_some_and(|(b, ..)| b == id))
    }

    /// The menu row button `i` runs.
    pub(crate) fn button_row(i: usize) -> Option<(usize, usize)> {
        BUTTONS.get(i).copied().flatten().map(|(_, row, _)| row)
    }

    pub(crate) fn draw_tip(&self, c: &mut Canvas, ctx: &Ctx) {
        (self.tools).draw_tip(c, ctx, self.client(ctx), |i| self.tip_text(i));
    }

    pub(crate) fn access_toolbar(&self, tree: &mut Tree, ctx: &Ctx) {
        let Some(ch) = self.chrome(ctx) else {
            return;
        };
        let names: Vec<String> = (0..BUTTONS.len())
            .map(|i| {
                self.row_of(i)
                    .map_or_else(String::new, |(name, _)| name.to_string())
            })
            .collect();
        let bar = &self.tools.bar;
        toolbar::access_fit(
            bar,
            ch.rebar,
            &ch.fit,
            &names,
            tree,
            reprisekit::access::ROOT,
            "toolbar",
        );
    }

    /// The pointer moved to `(x, y)`: the hot button and the tip's rest follow it. Whether the
    /// toolbar changed and whether a tip waits on ticks.
    pub(crate) fn toolbar_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> (bool, bool) {
        if let Some(l) = self.strip_layout(ctx) {
            let on = self.strip_at(&l, x, y);
            return self.tools.motion(on, (x, y));
        }
        let on = (self.chrome(ctx)).and_then(|ch| ch.fit.hit(&self.tools.bar, x, y));
        self.tools.motion_folded(on, (x, y))
    }

    /// A left press on the toolbar: a button held until its release. `None` when the press is not
    /// on the chrome.
    pub(crate) fn toolbar_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        if !self.tools_area(ctx)?.contains(x, y) {
            return None;
        }
        let up = self.hide_tip();
        if self.strip_layout(ctx).is_none()
            && let Some(ch) = self.chrome(ctx)
            && let Some(more) = ch.fit.more.filter(|m| m.contains(x, y))
        {
            let rows = self.more_rows(&ch.fit);
            self.context = Popup::open(rows, more.x, more.bottom(), ctx, false);
            self.tools.bar.more_held = self.context.is_some();
            return Some(Reply::redraw());
        }
        let hit = self.tool_at(x, y, ctx);
        Some(self.tools.press(hit, up))
    }

    /// The » menu's rows: those of the buttons `fit` folded, greyed as the menu bar's.
    pub(crate) fn more_rows(&self, fit: &toolbar::Fit) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        (fit.folded(&self.tools.bar))
            .filter_map(Viewer::button_row)
            .map(|(t, r)| {
                let item = self.bar.menus[t][r].clone();
                let live = matches!(item, MenuItem::Entry { enabled: true, .. });
                (item, live.then_some((t, r)))
            })
            .collect()
    }

    /// Where the buttons lie: the rebar under the menu bar, or the strip.
    fn tools_area(&self, ctx: &Ctx) -> Option<Rect> {
        if let Some(l) = self.strip_layout(ctx) {
            return Some(l.strip);
        }
        let ch = self.chrome(ctx)?;
        Some(Rect::new(
            0,
            ch.rebar.y,
            ch.rebar.width,
            ch.bottom - ch.rebar.y,
        ))
    }

    /// The button under (`x`, `y`), on the toolbar or the strip.
    fn tool_at(&self, x: i32, y: i32, ctx: &Ctx) -> Option<usize> {
        if let Some(l) = self.strip_layout(ctx) {
            return self.strip_at(&l, x, y);
        }
        (self.chrome(ctx)).and_then(|ch| toolbar::hit(&self.tools.bar, &ch.fit.rects, x, y))
    }

    /// The left button let go: a held button runs its row when the pointer is still on it.
    pub(crate) fn toolbar_release(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let held = self.tools.release()?;
        let on = self.tool_at(x, y, ctx);
        match (on == Some(held), Viewer::button_row(held)) {
            (true, Some((t, r))) => Some(Reply {
                redraw: true,
                ..self.command(t, r, ctx)
            }),
            _ => Some(Reply::redraw()),
        }
    }

    /// The pointer left the window or the window lost focus: no hot button and no tip. Whether the
    /// toolbar changed.
    pub(crate) fn toolbar_leave(&mut self) -> bool {
        self.tools.leave()
    }

    /// Drops the tip and its rest; `true` when it was up.
    pub(crate) fn hide_tip(&mut self) -> bool {
        self.tools.hide_tip()
    }

    /// A tick while the pointer rests on a button: the tip comes up once the rest is long enough.
    pub(crate) fn toolbar_tick(&mut self) -> Reply {
        self.tools.tick()
    }
}
