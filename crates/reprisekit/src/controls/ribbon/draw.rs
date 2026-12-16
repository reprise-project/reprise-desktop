//! Drawing: the style's ribbon parts where it has them ([`Part::RibbonBar`] and the rest), else
//! Classic's face, toolbar buttons and etched lines. Rects are logical and scale by `p.s`; labels
//! draw at `px`.

use super::layout::{ICON, LABEL_H, LARGE_ICON, LARGE_MAIN_H};
use super::{
    Command, Drawer, GroupLayout, Icon, Kind, Layout, Piece, Ribbon, Size, Slot, Target, Tips,
};
use crate::controls::palette;
use crate::look::Paint;
use crate::look::widgets::{draw_checkbox, draw_small_arrow, toolbar as tb};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State};
use crate::text::{Align, TextRenderer};
use crate::theme::{Color, TextUnits, Theme};

/// A key tip's badge: its padding round the letters, its height, and its least width.
const TIP_PAD: i32 = 4;
const TIP_H: i32 = 15;
const TIP_MIN: i32 = 15;
/// A swatch's lit ring sits this far outside it.
const SWATCH_RING: i32 = 1;
const CHECK_BOX: i32 = 13;
const PAD: i32 = 3;
const ICON_GAP: i32 = 4;

/// `part` over device rect `r` in `state`, when the style has it; false otherwise.
fn styled(c: &mut Canvas, p: &Paint, r: Rect, part: Part, state: State) -> bool {
    match p.look.style() {
        Some(st) if st.part(part).is_some() => {
            st.draw(c, r, part, state, p.s);
            true
        }
        _ => false,
    }
}

fn ink(p: &Paint, part: Part, enabled: bool) -> Color {
    let state = if enabled {
        State::Normal
    } else {
        State::Disabled
    };
    let styled = p.look.style().and_then(|st| st.text_color(part, state));
    styled.unwrap_or(if enabled {
        p.cs.button_text
    } else {
        p.cs.gray_text
    })
}

/// A command's box in `state`: nothing at rest.
fn draw_box(c: &mut Canvas, p: &Paint, r: Rect, state: State) {
    if state == State::Normal || styled(c, p, r, Part::RibbonButton, state) {
        return;
    }
    tb::draw_button(c, p, r, None, state);
}

/// How `t` draws: held, latched down (with the pointer on it or not), lit by the pointer or the
/// keyboard, or at rest. `twin` is the other part of a split command, which lights with it.
fn state_of(rb: &Ribbon, t: Target, latched: bool, twin: Option<Target>) -> State {
    let on = |h: Option<Target>| h.is_some_and(|h| h == t || Some(h) == twin);
    if rb.pressed == Some(t) {
        State::Pressed
    } else if latched {
        match on(rb.hot) || on(rb.pressed) {
            true => State::CheckedHot,
            false => State::Checked,
        }
    } else if on(rb.hot) || on(rb.pressed) || rb.focus == Some(t) {
        State::Hot
    } else {
        State::Normal
    }
}

fn draw_arrow(c: &mut Canvas, p: &Paint, r: Rect, ink: Color) {
    draw_small_arrow(c, p.s, r, ink);
}

/// `icon` centred in rect `r` (in `c`'s units), `side` design px square; greyed when `enabled` is
/// false. A picture or mask is at `c`'s device scale; a picture goes through
/// [`crate::icon::on_canvas`].
fn draw_icon(
    c: &mut Canvas,
    p: &Paint,
    icon: &Icon,
    r: Rect,
    side: i32,
    ink: Color,
    enabled: bool,
) {
    let cs = c.scale().max(1);
    let at = |w: i32, h: i32| (r.x + (r.width - w) / 2, r.y + (r.height - h) / 2);
    let size = |pic: &Canvas| {
        let (w, h) = pic.device_size();
        (w as i32 / cs, h as i32 / cs)
    };
    match icon {
        Icon::None => {}
        Icon::Picture(pic) => {
            let (w, h) = size(pic);
            let (x, y) = at(w, h);
            // A greyed picture is greyed after grounding, so it takes the live ink first.
            let live = if enabled {
                ink
            } else {
                self::ink(p, Part::RibbonButton, true)
            };
            let pic = crate::icon::on_canvas(pic, c, (x, y), live, p.s * cs);
            match enabled {
                true => c.blit_over(x, y, &pic),
                false => c.blit_over_greyed(x, y, &pic, 1, 2),
            }
        }
        Icon::Mask(mask) => {
            let (w, h) = size(mask);
            let (x, y) = at(w, h);
            c.blit_alpha(x * cs, y * cs, mask, ink);
        }
        Icon::Swatch(color) => {
            let (x, y) = at(side * p.s, side * p.s);
            let s = p.s.max(1);
            palette::draw_swatch(c, p, Rect::new(x / s, y / s, side, side), *color);
        }
    }
}

/// Paints `rb` over `l`: the rows, the tabs, the current tab's groups and the key tips. The
/// drawer and an open menu are [`Ribbon::draw_popups`]'s.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, rb: &Ribbon, l: &Layout, px: u32) {
    let s = p.s;
    let rows = Rect::new(
        l.bounds.x,
        l.bounds.y,
        l.bounds.width,
        l.tab_row.bottom() - l.bounds.y,
    );
    if !styled(c, p, rows.scaled(s), Part::RibbonBar, State::Normal) {
        c.fill_rect(rows.scaled(s), p.cs.button_face);
    }
    for (i, (cmd, r)) in rb.quick.iter().zip(&l.quick).enumerate() {
        let slot = Slot {
            main: *r,
            ..Slot::default()
        };
        let size = match cmd.icon {
            Icon::None => Size::Small,
            _ => Size::Bare,
        };
        let bare = Command {
            size,
            ..cmd.clone()
        };
        draw_command(c, text, p, rb, &bare, &slot, Target::Quick(i), px);
    }
    if let Some(panel) = l.panel {
        draw_panel(c, p, panel);
        for (g, gl) in l.groups.iter().enumerate() {
            draw_group(c, text, p, rb, g, gl, px);
        }
    }
    draw_app(c, text, p, rb, l.app, px);
    let shown = |i: usize| {
        let drawer = rb.drawer.as_ref().is_some_and(|d| d.group.is_none());
        i == rb.current && (l.panel.is_some() || drawer)
    };
    for (i, (tab, r)) in rb.tabs.iter().zip(&l.tabs).enumerate() {
        let t = Target::Tab(i);
        let lit = rb.hot == Some(t) || rb.focus == Some(t);
        let state = match (shown(i), lit) {
            (true, _) => State::Checked,
            (false, true) => State::Hot,
            (false, false) => State::Normal,
        };
        // The open tab reaches one row down over the panel's top line.
        let reach = i32::from(shown(i) && l.panel.is_some());
        let box_ = Rect::new(r.x, r.y, r.width, r.height + reach).scaled(s);
        draw_tab(c, p, box_, state);
        let ink = ink(p, Part::RibbonTab, true);
        text.draw(c, r.scaled(s), &tab.label, false, ink, Align::Center, px);
    }
    if matches!(rb.tips, Tips::Top | Tips::Tab) {
        draw_badges(c, text, p, rb, l, (0, 0), px);
    }
}

fn draw_panel(c: &mut Canvas, p: &Paint, panel: Rect) {
    let r = panel.scaled(p.s);
    if styled(c, p, r, Part::RibbonPanel, State::Normal) {
        return;
    }
    c.fill_rect(r, p.cs.button_face);
    c.etched_hline_t(r.x, r.right(), r.y, p.cs, p.s);
    c.etched_hline_t(r.x, r.right(), r.bottom() - 2 * p.s, p.cs, p.s);
}

fn draw_tab(c: &mut Canvas, p: &Paint, r: Rect, state: State) {
    if state == State::Normal {
        return;
    }
    if styled(c, p, r, Part::RibbonTab, state) {
        return;
    }
    match state {
        State::Hot => tb::draw_button(c, p, r, None, State::Hot),
        _ => {
            let (s, cs) = (p.s, p.cs);
            c.fill_rect(r, cs.button_face);
            c.fill_rect(Rect::new(r.x, r.y, r.width - s, s), cs.button_hilight);
            c.fill_rect(Rect::new(r.x, r.y, s, r.height), cs.button_hilight);
            c.fill_rect(
                Rect::new(r.right() - s, r.y, s, r.height),
                cs.button_dk_shadow,
            );
            c.fill_rect(
                Rect::new(r.right() - 2 * s, r.y + s, s, r.height - s),
                cs.button_shadow,
            );
        }
    }
}

fn draw_app(c: &mut Canvas, text: &TextRenderer, p: &Paint, rb: &Ribbon, r: Rect, px: u32) {
    let state = state_of(rb, Target::App, false, None);
    let d = r.scaled(p.s);
    if !styled(c, p, d, Part::RibbonApp, state) {
        let edge = match state {
            State::Pressed => crate::raster::EdgeStyle::ButtonPushed,
            _ => crate::raster::EdgeStyle::ButtonRaised,
        };
        c.fill_rect(d, p.cs.button_face);
        c.edge_t(d, edge, p.cs, p.s);
    }
    let ink = ink(p, Part::RibbonApp, true);
    text.draw(c, d, &rb.app_label, true, ink, Align::Center, px);
}

/// The group's separator and label, or its folded button, then its commands.
fn draw_group(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    rb: &Ribbon,
    g: usize,
    gl: &GroupLayout,
    px: u32,
) {
    let s = p.s;
    let Some(group) = rb.tabs.get(rb.current).and_then(|t| t.groups.get(g)) else {
        return;
    };
    let b = gl.bounds.scaled(s);
    let lit = rb.hot.is_some_and(|h| in_group(h, g));
    let ink = ink(p, Part::RibbonGroup, true);
    if gl.folded {
        let t = Target::Group(g);
        draw_box(c, p, b, state_of(rb, t, false, None));
        let icon_r = Rect::new(b.x, b.y + 3 * s, b.width, LARGE_ICON * s);
        draw_icon(c, p, &group.icon, icon_r, LARGE_ICON, ink, true);
        let label = Rect::new(b.x, icon_r.bottom() + s, b.width, p.text.len(LABEL_H) * s);
        text.draw(c, label, &group.label, false, ink, Align::Center, px);
        let arrow = Rect::new(b.x, label.bottom(), b.width, 6 * s);
        draw_arrow(c, p, arrow, ink);
        return;
    }
    let state = if lit { State::Hot } else { State::Normal };
    if !styled(c, p, b, Part::RibbonGroup, state) {
        c.etched_vline_t(b.right() - 2 * s, b.y + 2 * s, b.bottom() - 2 * s, p.cs, s);
    }
    let label_ink = p
        .look
        .style()
        .and_then(|st| st.text_color(Part::RibbonGroup, State::Normal))
        .unwrap_or(p.cs.gray_text);
    text.draw(
        c,
        gl.label.scaled(s),
        &group.label,
        false,
        label_ink,
        Align::Center,
        px,
    );
    for (i, (cmd, slot)) in group.commands.iter().zip(&gl.slots).enumerate() {
        draw_command(c, text, p, rb, cmd, slot, Target::command(g, i), px);
    }
}

fn in_group(t: Target, g: usize) -> bool {
    match t {
        Target::Group(h) => h == g,
        Target::Command { group, .. } => group == g,
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_command(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    rb: &Ribbon,
    cmd: &Command,
    slot: &Slot,
    t: Target,
    px: u32,
) {
    let s = p.s;
    let u = p.text;
    let live = cmd.live(Piece::Main);
    let arrow_ink = ink(p, Part::RibbonButton, cmd.enabled);
    let ink = ink(p, Part::RibbonButton, live);
    let main = slot.main.scaled(s);
    let piece = |piece| match t {
        Target::Command { group, command, .. } => Target::Command {
            group,
            command,
            piece,
        },
        t => t,
    };
    if let Kind::Swatches { colors, .. } = &cmd.kind {
        for (k, ((color, _), r)) in colors.iter().zip(&slot.swatches).enumerate() {
            let at = piece(Piece::Swatch(k));
            let state = state_of(rb, at, false, None);
            if state != State::Normal {
                draw_box(c, p, r.inset(-SWATCH_RING).scaled(s), State::Hot);
            }
            palette::draw_swatch(c, p, *r, *color);
        }
        return;
    }
    let latched = cmd.latched || matches!(cmd.kind, Kind::Toggle(true));
    let drop_t = slot.drop.map(|_| piece(Piece::Drop));
    if live {
        draw_box(c, p, main, state_of(rb, t, latched, drop_t));
    }
    if let (Some(d), Some(dt), true) = (slot.drop, drop_t, cmd.enabled) {
        draw_box(
            c,
            p,
            d.scaled(s),
            state_of(rb, dt, false, live.then_some(t)),
        );
    }
    let pad = PAD * s;
    match (cmd.size, &cmd.kind) {
        (_, Kind::Check(on)) => {
            let b = Rect::new(
                main.x + pad,
                main.y + (main.height - CHECK_BOX * s) / 2,
                CHECK_BOX * s,
                CHECK_BOX * s,
            );
            let ptr = match state_of(rb, t, false, None) {
                State::Pressed => Interaction::Pressed,
                State::Hot => Interaction::Hot,
                _ => Interaction::Idle,
            };
            let look = Paint { s, ..*p };
            draw_checkbox(c, &look, b, *on, ptr);
            let x = b.right() + ICON_GAP * s;
            let label = Rect::new(x, main.y, main.right() - x, main.height);
            text.draw(c, label, &cmd.label, false, ink, Align::Left, px);
        }
        (Size::Large, _) => {
            let icon_r = Rect::new(main.x, main.y + 3 * s, main.width, LARGE_ICON * s);
            draw_icon(c, p, &cmd.icon, icon_r, LARGE_ICON, ink, live);
            let below = Rect::new(
                main.x,
                (u.len(LARGE_MAIN_H) - 1) * s + main.y,
                main.width,
                u.len(LABEL_H) * s,
            );
            text.draw(c, below, &cmd.label, false, ink, Align::Center, px);
            if matches!(cmd.kind, Kind::Menu(_) | Kind::Split(_)) {
                let arrow = Rect::new(main.x, below.bottom(), main.width, 6 * s);
                draw_arrow(c, p, arrow, arrow_ink);
            }
        }
        (size, _) => {
            let mut x = main.x + pad;
            if !matches!(cmd.icon, Icon::None) {
                let icon_r = Rect::new(x, main.y, ICON * s, main.height);
                draw_icon(c, p, &cmd.icon, icon_r, ICON, ink, live);
                x = icon_r.right() + ICON_GAP * s;
            }
            let arrow_w = super::layout::ARROW_W * s;
            if size == Size::Small {
                let end = match cmd.kind {
                    Kind::Menu(_) => main.right() - arrow_w,
                    _ => main.right(),
                };
                let label = Rect::new(x, main.y, end - x, main.height);
                text.draw(c, label, &cmd.label, false, ink, Align::Left, px);
            }
            let arrow = match (&cmd.kind, slot.drop) {
                (Kind::Split(_), Some(d)) => Some(d.scaled(s)),
                (Kind::Menu(_), _) => Some(Rect::new(
                    main.right() - arrow_w,
                    main.y,
                    arrow_w,
                    main.height,
                )),
                _ => None,
            };
            if let Some(a) = arrow {
                draw_arrow(c, p, a, arrow_ink);
            }
        }
    }
}

/// Where `t`'s badge hangs, logical: its centre column and top row, from the part's rect `r`.
fn badge_at(rb: &Ribbon, t: Target, r: Rect, u: TextUnits) -> (i32, i32) {
    let mid = r.x + r.width / 2;
    let tip_h = u.len(TIP_H);
    match t {
        Target::App | Target::Quick(_) | Target::Tab(_) => (mid, r.bottom() - tip_h / 2),
        Target::Group(_) => (mid, r.bottom() - u.len(LABEL_H) - tip_h / 2),
        Target::Command { group, command, .. } => {
            match rb.command(group, command).map(|c| c.size) {
                Some(Size::Large) => (mid, r.bottom() - tip_h + 2),
                _ => (r.x + PAD + ICON / 2, r.bottom() - tip_h / 2),
            }
        }
    }
}

/// The badges of the level showing whose tips start with what was typed, moved `by` logical px
/// as a drawer is.
fn draw_badges(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    rb: &Ribbon,
    l: &Layout,
    by: (i32, i32),
    px: u32,
) {
    let s = p.s;
    let tip_px = px * 9 / 10;
    for (t, tip) in rb.badges(l) {
        let Some(r) = rb.target_rect(l, t).filter(|_| rb.badge_shown(tip)) else {
            continue;
        };
        let r = Rect::new(r.x + by.0, r.y + by.1, r.width, r.height);
        let (mid, top) = badge_at(rb, t, r, p.text);
        let w =
            (text.measure(tip, false, tip_px) / s.max(1) + 2 * TIP_PAD).max(p.text.len(TIP_MIN));
        let b = Rect::new(mid - w / 2, top, w, p.text.len(TIP_H)).scaled(s);
        let enabled = rb.target_command(t).is_none_or(|c| c.live(t.piece()));
        let state = if enabled {
            State::Normal
        } else {
            State::Disabled
        };
        if !styled(c, p, b, Part::RibbonKeyTip, state) {
            c.fill_rect(b, p.cs.info_text);
            c.fill_rect(b.inset(s), p.cs.info_bk);
        }
        let ink = p
            .look
            .style()
            .and_then(|st| st.text_color(Part::RibbonKeyTip, state))
            .unwrap_or(if enabled {
                p.cs.info_text
            } else {
                p.cs.gray_text
            });
        text.draw(c, b, tip, false, ink, Align::Center, tip_px);
    }
}

/// The drawer `d` moved `by` logical px: the panel's face, its groups and their key tips.
pub(super) fn draw_drawer(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    rb: &Ribbon,
    d: &Drawer,
    by: (i32, i32),
    px: u32,
) {
    let (x, y) = (d.rect.x + by.0, d.rect.y + by.1);
    draw_panel(c, p, Rect::new(x, y, d.rect.width, d.rect.height));
    for (g, gl) in &d.groups {
        draw_group(c, text, p, rb, *g, &gl.moved(x, y), px);
    }
    if rb.tips == Tips::Drawer {
        draw_badges(c, text, p, rb, &Layout::default(), by, px);
    }
}

impl Ribbon {
    /// The drawer and the open menu over the window, for a host that shows no popups.
    pub fn draw_popups(&self, c: &mut Canvas, theme: &Theme, text: &TextRenderer) {
        if self.hosted {
            return;
        }
        if let Some(d) = &self.drawer {
            draw_drawer(
                c,
                text,
                &theme.paint(),
                self,
                d,
                (0, 0),
                theme.fonts.size_px,
            );
        }
        if let Some(m) = &self.menu {
            m.chain.draw(c, theme, text, true);
        }
    }
}
