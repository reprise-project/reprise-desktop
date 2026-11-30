//! The toolbar under the menu bar: the sidebar button, Previous and Next with the page number
//! field after them, and the zoom buttons. Each button but the sidebar's runs a menu row, greys
//! with it and names it in its tip and to a screen reader.

use super::*;
use menu::{row, title};
use repriseapp::tip::Rest;
use reprisekit::access::accesskit::NodeId;
use reprisekit::art::viewsicon;
use reprisekit::controls::menubar;
use reprisekit::controls::rebar::{self, Band, Rebar};
use reprisekit::controls::toolbar::{self, Item, ToolBar};
use reprisekit::controls::tooltip;
use reprisekit::controls::updown;
use reprisekit::text::Align;
use std::time::{Duration, Instant};

const TIP_DELAY: Duration = Duration::from_millis(tooltip::SHOW_MS as u64);

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Row(usize, usize),
    /// Opens the sidebar where it was last, or closes it.
    Sidebar,
}

/// A button: its id, what it does, and the icon names it tries in turn.
type Button = (&'static str, Action, &'static [&'static str]);

/// The buttons left to right; `None` is a separator.
const BUTTONS: [Option<Button>; 10] = [
    Some((
        "sidebar",
        Action::Sidebar,
        &["sidebar-show", "view-sidebar", "view-list"],
    )),
    None,
    Some((
        "previous",
        Action::Row(title::VIEW, row::PREVIOUS),
        &["go-up", "go-previous"],
    )),
    Some((
        "next",
        Action::Row(title::VIEW, row::NEXT),
        &["go-down", "go-next"],
    )),
    None,
    Some((
        "zoomout",
        Action::Row(title::VIEW, row::ZOOM_OUT),
        &["zoom-out"],
    )),
    Some((
        "zoomin",
        Action::Row(title::VIEW, row::ZOOM_IN),
        &["zoom-in"],
    )),
    Some((
        "fitpage",
        Action::Row(title::VIEW, row::FIT_PAGE),
        &["zoom-fit-best"],
    )),
    Some((
        "fitwidth",
        Action::Row(title::VIEW, row::FIT_WIDTH),
        &["zoom-fit-width", "panel-fit-width", "zoom-fit-best"],
    )),
    Some((
        "actual",
        Action::Row(title::VIEW, row::ACTUAL),
        &["zoom-original"],
    )),
];

/// The button the page field follows.
const FIELD_AFTER: usize = 3;
const SIDEBAR: usize = 0;
/// Logical px round the page field and its label.
const FIELD_PAD: i32 = 6;

/// The toolbar with the button a left press holds and the pointer's rest for a tip.
pub(crate) struct Tools {
    pub(crate) bar: ToolBar,
    pub(crate) held: Option<usize>,
    pub(crate) rest: Option<Rest<usize>>,
    pub(crate) tip_up: bool,
}

impl Tools {
    pub(crate) fn new() -> Tools {
        Tools {
            bar: ToolBar {
                items: Vec::new(),
                hot: None,
                pressed: None,
                latched: None,
                big: true,
            },
            held: None,
            rest: None,
            tip_up: false,
        }
    }
}

pub(crate) struct Chrome {
    pub(crate) rebar: Rect,
    pub(crate) band: Rect,
    pub(crate) buttons: Vec<Rect>,
    /// The page field, and the "of N" label right of it.
    pub(crate) field: updown::Layout,
    pub(crate) count: Rect,
    pub(crate) etch_y: i32,
    /// The first row under the chrome.
    pub(crate) bottom: i32,
}

fn rebar_of(cm: &reprisekit::metrics::ControlMetrics) -> Rebar {
    Rebar {
        bands: vec![Band {
            height: toolbar::height(true, cm),
        }],
    }
}

impl Viewer {
    /// The buttons with their icons from `ctx.icons`, greyed as their rows are.
    pub(crate) fn build_toolbar(&mut self, ctx: &mut Ctx) {
        let px = toolbar::big_icon(ctx.theme.text);
        self.tools.bar.items = BUTTONS
            .iter()
            .map(|b| match b {
                Some((id, action, icons)) => Item::Button {
                    id,
                    icon: (ctx.icons.rank(icons).into_iter())
                        .find_map(|n| ctx.icons.get(n, px))
                        .or_else(|| {
                            let sidebar = *action == Action::Sidebar;
                            sidebar.then(|| viewsicon::draw24_grown(px, self.scale))
                        }),
                    label: None,
                    enabled: self.action_live(*action),
                },
                None => Item::Separator,
            })
            .collect();
        self.sync_toolbar();
    }

    fn action_live(&self, a: Action) -> bool {
        match a {
            Action::Row(t, r) => self.row_live(t, r),
            Action::Sidebar => self.doc.is_some(),
        }
    }

    /// Grey the buttons whose rows are greyed, hold the sidebar's down while it is open, and
    /// grey the page field without a document.
    pub(crate) fn sync_toolbar(&mut self) {
        let live: Vec<bool> = BUTTONS
            .iter()
            .map(|b| b.is_some_and(|(_, a, _)| self.action_live(a)))
            .collect();
        for (item, on) in self.tools.bar.items.iter_mut().zip(live) {
            if let Item::Button { enabled, .. } = item {
                *enabled = on;
            }
        }
        let open = self.side.is_some() && self.doc.is_some();
        self.tools.bar.latched = open.then_some(SIDEBAR);
        self.field.enabled = self.doc.is_some();
    }

    /// The "of N" text right of the page field.
    fn count_text(&self) -> String {
        tr!("page-count", count = self.page_count().max(1).to_string())
    }

    /// The toolbar's place under the menu bar, the page field among its buttons.
    pub(crate) fn chrome(&self, ctx: &Ctx) -> Chrome {
        let cm = ctx.theme.controls();
        let rb = rebar_of(&cm);
        let top = menubar::bar_h(&cm);
        let r = Rect::new(0, top, ctx.size.0, rebar::height(&rb, &cm.rebar));
        let band = rebar::layout(&rb, r, &cm.rebar)[0];
        let px = ctx.theme.fonts.size_px;
        let mut buttons = toolbar::layout(&self.tools.bar, &ctx.text, px, band, &cm);
        let x = buttons.get(FIELD_AFTER).map_or(band.x, |b| b.right()) + FIELD_PAD;
        let size = cm.text.len(updown::HEIGHT);
        let fy = band.y + (band.height - size) / 2;
        let field = updown::layout_for(
            &self.field,
            Rect::new(x, fy, cm.text.len(updown::WIDTH), size),
            &cm,
            cm.text,
        );
        let count_w = ctx.text.measure(&self.count_text(), false, px);
        let count = Rect::new(
            field.field.right() + FIELD_PAD,
            band.y,
            count_w,
            band.height,
        );
        let shift = count.right() + FIELD_PAD - x + FIELD_PAD;
        for b in buttons.iter_mut().skip(FIELD_AFTER + 1) {
            b.x += shift;
        }
        Chrome {
            rebar: r,
            band,
            buttons,
            field,
            count,
            etch_y: r.bottom(),
            bottom: r.bottom() + cm.rebar.closing,
        }
    }

    pub(crate) fn draw_toolbar(&self, c: &mut Canvas, ctx: &Ctx, paint: &Paint) {
        let ch = self.chrome(ctx);
        let (bar, px, band) = (&self.tools.bar, ctx.theme.fonts.size_px, ch.band);
        rebar::draw(c, paint, &rebar_of(&ctx.theme.controls()), ch.rebar);
        toolbar::draw(c, &ctx.text, paint, bar, band, &ch.buttons, px);
        let caret = self.focus == Focus::Field;
        updown::draw(c, &ctx.text, paint, &self.field, &ch.field, caret, None, px);
        let ink = match self.doc.is_some() {
            true => paint.cs.button_text,
            false => paint.cs.gray_text,
        };
        let line = Rect::new(ch.count.x, ch.count.y, ch.count.width, ch.count.height);
        ctx.text
            .draw(c, line, &self.count_text(), false, ink, Align::Left, px);
        rebar::draw_closing_line(c, paint, 0, ctx.size.0, ch.etch_y);
    }

    /// Button `i`'s name and key: its row's, or the sidebar's.
    fn button_name(&self, i: usize) -> Option<(String, Option<String>)> {
        let (_, action, _) = BUTTONS.get(i).copied().flatten()?;
        match action {
            Action::Sidebar => Some((tr!("button-sidebar"), None)),
            Action::Row(t, r) => match &self.bar.menus[t][r] {
                MenuItem::Entry {
                    label, shortcut, ..
                } => Some((label.clone(), shortcut.clone())),
                _ => None,
            },
        }
    }

    fn tip_text(&self, i: usize) -> Option<String> {
        let (name, key) = self.button_name(i)?;
        Some(match key {
            Some(key) => tr!("button-tip", name = name, key = key),
            None => name,
        })
    }

    pub(crate) fn draw_tip(&self, c: &mut Canvas, ctx: &Ctx) {
        let Some(rest) = self.tools.rest.filter(|_| self.tools.tip_up) else {
            return;
        };
        let Some(text) = self.tip_text(rest.on) else {
            return;
        };
        let tc = tooltip::draw_tip_at(&ctx.theme, &ctx.text, &text, c.scale());
        let size = (tc.width as i32, tc.height as i32);
        let (x, y) = tooltip::place(rest.at, size, self.client(ctx), true);
        c.blit_over(x, y, &tc);
    }

    /// The toolbar's buttons and the page field; returns the field's node.
    pub(crate) fn access_toolbar(&self, tree: &mut Tree, ctx: &Ctx) -> NodeId {
        let ch = self.chrome(ctx);
        let names: Vec<String> = (0..BUTTONS.len())
            .map(|i| self.button_name(i).map(|(n, _)| n).unwrap_or_default())
            .collect();
        let bar = toolbar::access(
            &self.tools.bar,
            ch.rebar,
            &ch.buttons,
            &names,
            tree,
            reprisekit::access::ROOT,
            "toolbar",
        );
        let px = ctx.theme.fonts.size_px;
        updown::access(&self.field, &ch.field, &ctx.text, px, tree, bar, "page")
    }

    /// The pointer moved to `(x, y)`: the hot button and the tip's rest follow it. Whether the
    /// toolbar changed and whether a tip waits on ticks.
    pub(crate) fn toolbar_motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> (bool, bool) {
        let ch = self.chrome(ctx);
        let on = toolbar::hit(&self.tools.bar, &ch.buttons, x, y);
        let t = &mut self.tools;
        let lit = std::mem::replace(&mut t.bar.hot, on) != on;
        let (was, up) = (t.rest, t.tip_up);
        t.rest = Rest::moved(
            was,
            on.filter(|_| t.held.is_none()),
            (x, y),
            up,
            Instant::now(),
        );
        t.tip_up = up && t.rest == was;
        (lit || (up && !t.tip_up), t.rest.is_some() && !t.tip_up)
    }

    /// A left press on the toolbar: a button held until its release, or the page field. `None`
    /// when the press is not on the chrome.
    pub(crate) fn toolbar_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let ch = self.chrome(ctx);
        if !(y >= ch.rebar.y && y < ch.bottom) {
            return None;
        }
        let up = self.hide_tip();
        if self.field.enabled {
            let px = ctx.theme.fonts.size_px;
            match updown::hit(&self.field, &ch.field, x, y, &ctx.text, px) {
                Some(updown::Hit::Up) => return Some(self.field_step(1, ctx)),
                Some(updown::Hit::Down) => return Some(self.field_step(-1, ctx)),
                Some(updown::Hit::Edit(at)) => {
                    self.focus = Focus::Field;
                    self.field.place(at);
                    return Some(Reply::redraw());
                }
                None => {}
            }
        }
        let hit = toolbar::hit(&self.tools.bar, &ch.buttons, x, y);
        if hit.is_none() {
            return Some(if up { Reply::redraw() } else { Reply::none() });
        }
        self.tools.held = hit;
        self.tools.bar.pressed = hit;
        Some(Reply::redraw())
    }

    /// The left button let go: a held button acts when the pointer is still on it.
    pub(crate) fn toolbar_release(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let held = self.tools.held.take()?;
        self.tools.bar.pressed = None;
        let ch = self.chrome(ctx);
        let on = toolbar::hit(&self.tools.bar, &ch.buttons, x, y);
        let action = BUTTONS.get(held).copied().flatten().map(|(_, a, _)| a);
        Some(match (on == Some(held), action) {
            (true, Some(Action::Row(t, r))) => Reply {
                redraw: true,
                ..self.command(t, r, ctx)
            },
            (true, Some(Action::Sidebar)) => {
                self.toggle_side(match self.side {
                    Some(side) => side,
                    None => self.last_side,
                });
                Reply::redraw()
            }
            _ => Reply::redraw(),
        })
    }

    /// The page field's arrows: the next or the previous page, at once.
    fn field_step(&mut self, delta: i32, ctx: &Ctx) -> Reply {
        self.field.step(delta);
        let page = self.field.value().max(1) as usize - 1;
        self.go_to(page, ctx);
        Reply::redraw()
    }

    /// View > Go to Page: the field takes the keyboard with its number selected.
    pub(crate) fn focus_field(&mut self) {
        self.focus = Focus::Field;
        self.field.enter();
    }

    /// A key while the page field has the keyboard: digits edit it, Enter goes to the page,
    /// Escape puts the current page back, Up and Down step. `None` for a key it leaves to the
    /// window.
    pub(crate) fn field_key(&mut self, k: &repriseapp::KeyInput, ctx: &Ctx) -> Option<Reply> {
        use reprisekit::textedit::keysym;
        match k.sym {
            keysym::RETURN | keysym::KP_ENTER => {
                let page = self.field.value().max(1) as usize - 1;
                self.field.leave();
                self.focus = Focus::Pages;
                self.go_to(page, ctx);
                return Some(Reply::redraw());
            }
            keysym::ESCAPE => {
                self.field.leave();
                self.field
                    .set(i32::try_from(self.current + 1).unwrap_or(i32::MAX));
                self.focus = Focus::Pages;
                return Some(Reply::redraw());
            }
            keysym::UP | keysym::KP_UP => return Some(self.field_step(1, ctx)),
            keysym::DOWN | keysym::KP_DOWN => return Some(self.field_step(-1, ctx)),
            _ => {}
        }
        if k.mods.ctrl || k.mods.alt {
            return None;
        }
        let edit = k.edit.as_ref()?;
        self.field.key(edit).map(|_| Reply::redraw())
    }

    /// The pointer left the window or the window lost focus: no hot button and no tip.
    pub(crate) fn toolbar_leave(&mut self) -> bool {
        let hot = self.tools.bar.hot.take().is_some();
        self.hide_tip() || hot
    }

    /// Drops the tip and its rest; `true` when it was up.
    pub(crate) fn hide_tip(&mut self) -> bool {
        self.tools.rest = None;
        std::mem::take(&mut self.tools.tip_up)
    }

    /// A tick while the pointer rests on a button: the tip comes up once the rest is long enough.
    pub(crate) fn toolbar_tick(&mut self) -> Reply {
        let t = &mut self.tools;
        let Some(rest) = t.rest.filter(|_| !t.tip_up) else {
            return Reply::none();
        };
        if rest.due(Instant::now(), TIP_DELAY) {
            t.tip_up = true;
            return Reply::redraw();
        }
        Reply {
            tick: true,
            ..Reply::none()
        }
    }
}
