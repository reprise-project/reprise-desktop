//! A wizard: one page of controls over a row of Back, Next and Cancel, with
//! Next reading Finish on the last page. First and last pages are exterior (a
//! dithered navy/black panel at the left, a white body with a large bold title);
//! the pages between are interior (a white band with a bold title and an
//! indented subtitle, an etched line under it).
//!
//! The host builds each page's controls inside [`EXTERIOR_BODY`] or
//! [`INTERIOR_BODY`], keeps one [`Wizard`] per page it shows, feeds the form its
//! input and hands the form's event to [`Wizard::event`]. The buttons are items
//! on the page's [`Form`], so Tab order and access keys work as in any dialog.
//!
//! In a look with the round Back button (Glass, Onyx) a page has no panel and no band: Back is
//! that button at the client's top left, the title beside it in the look's larger heading ink on
//! the window colour, an interior page's subtitle under it, and Next and Cancel alone in the
//! button band. An exterior page's body moves left into the panel's room. A page is laid out for
//! its look when fitted ([`FormScroll::fit`]) or [`Wizard::arrange`]d.
//!
//! Everything is laid out for 100% text and grows with [`Paint::text`]: the
//! window is `CLIENT` grown ([`crate::theme::TextUnits::size`]). In a client
//! cut shorter than that, the host fits [`Wizard::fit`]: the rule, band and
//! buttons keep to the client's bottom, the header or the exterior title stays
//! at the top, and the body scrolls between them.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{self, Control, Form, Item};
use crate::controls::formscroll::{FormScroll, Lay};
use crate::controls::navbuttons;
use crate::look::Paint;
use crate::look::widgets::{dialog_banded, draw_dialog_band, page};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::Color;
use accesskit::NodeId;

pub const BACK: &str = "back";
pub const NEXT: &str = "next";
pub const CANCEL: &str = "cancel";

// Client coordinates. Text rects are placed so TextRenderer::draw's
// baseline centring puts the ink where each constant's comment says.
pub const CLIENT: (i32, i32) = (497, 360);
const PANEL_W: i32 = 164; // the exterior panel's width
/// The exterior panel's dither: a picture, not a themed surface, so a literal
/// colour pair.
const PANEL_NAVY: Color = Color::rgb(0, 0, 128);
const PANEL_BLACK: Color = Color::rgb(0, 0, 0);
const HEADER_H: i32 = 58; // the interior band; its etched line starts here
const TITLE_AT: (i32, i32) = (23, 10); // the interior title's rect top-left
/// One line under the title, indented 15 px past it.
const SUBTITLE_AT: (i32, i32) = (TITLE_AT.0 + 15, TITLE_AT.1 + 16);
const ICON_AT: (i32, i32) = (443, 5); // the header icon's top-left
const EXT_TITLE_AT: (i32, i32) = (171, 13); // the exterior title's rect top-left
const EXT_TITLE_PX: u32 = 16; // 16 px bold gives the title a 12 px cap height
const RULE_Y: i32 = 313; // the etched line over the buttons
const BUTTON_Y: i32 = 327;
const BACK_X: i32 = 252;
const CANCEL_GAP: i32 = 10; // Next's right edge to Cancel's left
pub const EXTERIOR_BODY: Rect = Rect::new(172, 67, 300, RULE_Y - 67);
pub const INTERIOR_BODY: Rect = Rect::new(44, 84, 376, RULE_Y - 84);
/// The round Back button at the client's top left, in a look that has it.
const ORB_AT: Rect = Rect::new(6, 5, navbuttons::ORB, navbuttons::ORB);
/// The top row the round Back button sits in, and the title beside it from `HEAD_X`.
const HEAD_ROW_H: i32 = 36;
const HEAD_X: i32 = 38;
/// The most lines an exterior page's title beside the round Back button wraps to above the body,
/// as many as end above it, the last ending in an ellipsis.
const TITLE_LINES: usize = 3;
/// An interior page's subtitle under the top row.
const HEAD_SUBTITLE_Y: i32 = 40;
/// How far an exterior page's body moves left without the panel: to the interior body's column.
const PANEL_SHIFT: i32 = INTERIOR_BODY.x - EXTERIOR_BODY.x;
const BUTTONS: [&str; 3] = [BACK, NEXT, CANCEL];

pub enum Style {
    Exterior {
        title: String,
    },
    Interior {
        title: String,
        subtitle: String,
        icon: Option<Canvas>,
    },
}

pub struct Wizard {
    pub style: Style,
    pub form: Form,
    pub last: bool,
    pub fit: FormScroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Back,
    Next,
    Finish,
    Cancel,
    Page(form::Event),
}

impl Wizard {
    /// A page of `items` with the three buttons appended: Back greyed on the
    /// `first` page, Next reading "Finish" on the `last` (the default button).
    pub fn new(style: Style, items: Vec<Item>, first: bool, last: bool) -> Wizard {
        let mut items = items;
        let at = |x| Rect::new(x, BUTTON_Y, BUTTON_W, BUTTON_H);
        items.push(Item::button(
            BACK,
            at(BACK_X),
            &tr!("wizard-back"),
            !first,
            false,
        ));
        let next = if last {
            &tr!("wizard-finish")
        } else {
            &tr!("wizard-next")
        };
        items.push(Item::button(NEXT, at(BACK_X + BUTTON_W), next, true, true));
        items.push(Item::button(
            CANCEL,
            at(BACK_X + 2 * BUTTON_W + CANCEL_GAP),
            &tr!("cancel"),
            true,
            false,
        ));
        let mut form = Form::new(items);
        if form.focus().is_none() || !first {
            form.focus_id(NEXT);
        }
        // The round Back button's looks wrap the subtitle down to the body, so the view starts there.
        let (top, orb_top, lay): (i32, i32, Lay) = match style {
            Style::Exterior { .. } => (EXTERIOR_BODY.y, EXTERIOR_BODY.y, |form, _| {
                arrange(form, true);
                CLIENT
            }),
            Style::Interior { .. } => (HEADER_H + 2, INTERIOR_BODY.y, |form, _| {
                arrange(form, false);
                CLIENT
            }),
        };
        let fit = (FormScroll::new(&BUTTONS, lay))
            .inset(top, BUTTON_Y - RULE_Y)
            .orb_inset(orb_top);
        Wizard {
            style,
            form,
            last,
            fit,
        }
    }

    /// Lays a page that is never fitted out for `p`'s look. A fitted page is left to its next fit,
    /// which [`FormScroll::fitted_for`] asks for once the look changes.
    pub fn arrange(&mut self, p: &Paint) {
        if self.fit.fitted() {
            return;
        }
        self.form.drawn_with(p);
        let exterior = matches!(self.style, Style::Exterior { .. });
        arrange(&mut self.form, exterior);
    }

    /// Whether Back is the round Back button, as the page is laid out.
    pub fn back_orb(&self) -> bool {
        self.form.item(BACK).is_some_and(|it| it.nav_back)
    }

    fn enabled(&self, id: &str) -> bool {
        matches!(
            self.form.item(id).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    pub fn set_next_enabled(&mut self, on: bool) {
        self.form.set_enabled(NEXT, on);
    }
    pub fn set_back_enabled(&mut self, on: bool) {
        self.form.set_enabled(BACK, on);
    }
    pub fn set_cancel_enabled(&mut self, on: bool) {
        self.form.set_enabled(CANCEL, on);
    }

    /// The rule's row at 100%: over the buttons, wherever [`Wizard::fit`] put them.
    fn rule_y(&self) -> i32 {
        let next = self.form.item(NEXT).map_or(BUTTON_Y, |it| it.rect.y);
        next - (BUTTON_Y - RULE_Y)
    }

    /// The form's event as the wizard's: Enter stands for a live Next, Escape for
    /// Cancel.
    pub fn event(&self, ev: form::Event) -> Event {
        let next = || {
            if self.last {
                Event::Finish
            } else {
                Event::Next
            }
        };
        match ev {
            form::Event::Pressed(BACK) => Event::Back,
            form::Event::Pressed(NEXT) => next(),
            form::Event::Default if self.enabled(NEXT) => next(),
            form::Event::Default => Event::None,
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Event::Cancel,
            form::Event::None => Event::None,
            form::Event::Redraw => Event::Redraw,
            ev => Event::Page(ev),
        }
    }
}

/// Lays `form`, a page built for the button row, out for the look it was last drawn with
/// ([`Form::back_orbs`]): Back as the round button at the client's top left and first in Tab
/// order, an `exterior` page's body moved into the panel's room, or both back.
fn arrange(form: &mut Form, exterior: bool) {
    let orb = form.back_orbs();
    let Some(i) = form.items.iter().position(|it| it.id == BACK) else {
        return;
    };
    if form.items[i].nav_back == orb {
        return;
    }
    let dx = match (exterior, orb) {
        (false, _) => 0,
        (true, true) => PANEL_SHIFT,
        (true, false) => -PANEL_SHIFT,
    };
    for it in (form.items.iter_mut()).filter(|it| !BUTTONS.contains(&it.id)) {
        it.rect.x += dx;
    }
    let back = &mut form.items[i];
    back.nav_back = orb;
    back.rect = match orb {
        true => ORB_AT,
        false => Rect::new(BACK_X, BUTTON_Y, BUTTON_W, BUTTON_H),
    };
    back.name = orb.then(|| tr!("wizard-back-orb"));
    let to = match orb {
        true => 0,
        false => form
            .index_of(NEXT)
            .map_or(i, |next| next - usize::from(i < next)),
    };
    form.move_item(BACK, to);
}

/// The page, its header or panel and the buttons; returns the paint a host draws more of the
/// page with, whose backdrop is the content under a look with a button band.
pub fn draw<'a>(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint<'a>,
    w: &Wizard,
    cues: bool,
    px: u32,
) -> Paint<'a> {
    let Paint { cs, s, text: u, .. } = *p;
    let len = |v: i32| u.len(v) * s;
    let head_icon = |c: &mut Canvas, icon: &Canvas| {
        let at = (len(ICON_AT.0), len(ICON_AT.1));
        let icon = crate::icon::on_canvas(icon, c, at, cs.window_text, s);
        c.blit_over(at.0, at.1, &icon);
    };
    let cw = len(CLIENT.0);
    let rule_y = len(w.rule_y());
    c.fill_rect(c.bounds(), cs.button_face);
    let banded = draw_dialog_band(c, p, Rect::new(0, 0, cw, len(CLIENT.1)), rule_y);
    match &w.style {
        _ if w.back_orb() => {
            if !dialog_banded(p) {
                c.fill_rect(Rect::new(0, 0, cw, rule_y), cs.window);
            }
            let (title, subtitle, icon) = match &w.style {
                Style::Exterior { title } => (title, None, None),
                Style::Interior {
                    title,
                    subtitle,
                    icon,
                } => (title, Some(subtitle), icon.as_ref()),
            };
            let (title_r, subtitle_r) = head_text(u, subtitle.is_none());
            let hp = page::heading_px(px);
            let tr = text.line_box(title_r.scaled(s), false, hp);
            let line_h = hp as i32 + len(4);
            let heading = text.lang_of(title);
            let lines = match subtitle {
                Some(_) => vec![title.clone()],
                None => {
                    // Each line centres in a head-row-tall rect: only those whose line box ends
                    // above the body fit.
                    let ink_h = text.line_box(Rect::new(0, 0, 1, 1), false, hp).height;
                    let bottom = |i: i32| tr.y + i * line_h + (tr.height + ink_h) / 2;
                    let fit = (1..TITLE_LINES as i32)
                        .take_while(|&i| bottom(i) <= len(EXTERIOR_BODY.y))
                        .count();
                    let lines =
                        crate::text::wrap_capped(heading, title, tr.width, hp, false, fit + 1);
                    lines.into_iter().map(String::from).collect()
                }
            };
            for (i, line) in lines.iter().enumerate() {
                let lr = Rect::new(tr.x, tr.y + i as i32 * line_h, tr.width, tr.height);
                let shown = heading.ellipsize(line, tr.width, false, hp).text;
                match page::inks(p) {
                    Some(inks) => page::draw_heading(c, heading, &inks, lr, &shown, px),
                    None => heading.draw(c, lr, &shown, false, cs.window_text, Align::Left, hp),
                }
            }
            if let Some(subtitle) = subtitle {
                let end = len(INTERIOR_BODY.y);
                for (r, line) in subtitle_lines(text, subtitle, subtitle_r.scaled(s), end, px) {
                    text.draw(c, r, &line, false, cs.window_text, Align::Left, px);
                }
            }
            if let Some(icon) = icon {
                head_icon(c, icon);
            }
        }
        Style::Exterior { title } => {
            let panel_w = len(PANEL_W);
            c.fill_rect(Rect::new(panel_w, 0, cw - panel_w, rule_y), cs.window);
            c.dither_rect_t(Rect::new(0, 0, panel_w, rule_y), PANEL_NAVY, PANEL_BLACK, s);
            let title_px = u.px(EXT_TITLE_PX) * s as u32;
            let line_h = title_px as i32 + len(4);
            let x = len(EXT_TITLE_AT.0);
            let tr = Rect::new(x, len(EXT_TITLE_AT.1), cw - x - len(8), line_h);
            let text = text.lang_of(title);
            for (i, line) in crate::text::wrap_bold(text, title, tr.width, title_px, true)
                .iter()
                .enumerate()
            {
                let lr = Rect::new(tr.x, tr.y + i as i32 * line_h, tr.width, line_h);
                let lr = text.ink_box(lr, &line.text, true, title_px, 1);
                text.draw(
                    c,
                    lr,
                    &line.text,
                    true,
                    cs.window_text,
                    Align::Left,
                    title_px,
                );
            }
        }
        Style::Interior {
            title,
            subtitle,
            icon,
        } => {
            let header_h = len(HEADER_H);
            c.fill_rect(Rect::new(0, 0, cw, header_h), cs.window);
            let (title_r, subtitle_r) = interior_text(u);
            let r = text.line_box(title_r.scaled(s), true, px);
            text.draw(c, r, title, true, cs.window_text, Align::Left, px);
            for (r, line) in subtitle_lines(text, subtitle, subtitle_r.scaled(s), header_h, px) {
                text.draw(c, r, &line, false, cs.window_text, Align::Left, px);
            }
            if let Some(icon) = icon {
                head_icon(c, icon);
            }
            c.etched_hline_t(0, cw, header_h, cs, s);
        }
    }
    if !dialog_banded(p) {
        c.etched_hline_t(0, cw, rule_y, cs, s);
    }
    form::draw(c, text, &banded, &w.form, cues, px);
    w.fit.draw(c, &banded, &w.form);
    banded
}

/// The title's and subtitle's rects beside the round Back button at the text size `u`; an
/// `exterior` page's title runs on to the client's edge, an interior one's ends before the icon.
fn head_text(u: crate::theme::TextUnits, exterior: bool) -> (Rect, Rect) {
    let cw = CLIENT.0;
    let end = if exterior { 8 } else { 60 };
    (
        u.rect(Rect::new(HEAD_X, 0, cw - HEAD_X - end, HEAD_ROW_H)),
        u.rect(Rect::new(HEAD_X, HEAD_SUBTITLE_Y, cw - HEAD_X - end, 13)),
    )
}

/// An interior page's subtitle wrapped to `first`'s width, `first` its first line's rect: as many
/// lines as end by `end`, the last ending in "..." when the text runs on.
fn subtitle_lines(
    text: &TextRenderer,
    subtitle: &str,
    first: Rect,
    end: i32,
    px: u32,
) -> Vec<(Rect, String)> {
    let pitch = text.line_box(first, false, px).height.max(first.height);
    let fit = (1..)
        .take_while(|&k| first.y + k * pitch <= end)
        .count()
        .max(1);
    let lines = crate::text::wrap_capped(text, subtitle, first.width, px, false, fit);
    (lines.into_iter().enumerate())
        .map(|(k, line)| {
            let r = Rect {
                y: first.y + k as i32 * pitch,
                ..first
            };
            (text.line_box(r, false, px), line.text.into_owned())
        })
        .collect()
}

/// The rect an interior page's subtitle's lines take ([`subtitle_lines`]), for its access node.
fn subtitle_span(text: &TextRenderer, subtitle: &str, first: Rect, end: i32, px: u32) -> Rect {
    let lines = subtitle_lines(text, subtitle, first, end, px);
    let bottom = lines.last().map_or(first.bottom(), |(r, _)| r.bottom());
    Rect {
        height: bottom - first.y,
        ..first
    }
}

/// An interior page's title and subtitle rects at the text size `u`.
fn interior_text(u: crate::theme::TextUnits) -> (Rect, Rect) {
    let cw = CLIENT.0;
    (
        u.rect(Rect::new(TITLE_AT.0, TITLE_AT.1, cw - TITLE_AT.0 - 60, 13)),
        u.rect(Rect::new(
            SUBTITLE_AT.0,
            SUBTITLE_AT.1,
            cw - SUBTITLE_AT.0 - 60,
            13,
        )),
    )
}

impl Wizard {
    /// The page's `access` part: title (and an interior page's subtitle) as a
    /// heading, then the form. Returns the focused node, as [`Form::access`] does.
    pub fn access(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> Option<NodeId> {
        self.access_view(tree, parent, text, px).0
    }

    /// [`Wizard::access`], also returning the body's scroll view node while it scrolls
    /// ([`FormScroll::access_view`]).
    pub fn access_view(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> (Option<NodeId>, Option<NodeId>) {
        let (cw, _) = CLIENT;
        let u = self.form.units();
        match &self.style {
            Style::Exterior { title } if self.back_orb() => {
                let wraps_to = u.rect(Rect::new(HEAD_X, 0, 1, EXTERIOR_BODY.y));
                let r = Rect {
                    height: wraps_to.height,
                    ..head_text(u, true).0
                };
                tree.push(parent, "title", access::heading(r, title));
            }
            Style::Interior {
                title, subtitle, ..
            } if self.back_orb() => {
                let (title_r, subtitle_r) = head_text(u, false);
                tree.push(parent, "title", access::heading(title_r, title));
                let end = u.len(INTERIOR_BODY.y);
                let r = subtitle_span(text, subtitle, subtitle_r, end, px);
                tree.push(parent, "subtitle", access::static_text(r, subtitle, true));
            }
            Style::Exterior { title } => {
                let r = u.rect(Rect::new(
                    EXT_TITLE_AT.0,
                    EXT_TITLE_AT.1,
                    cw - EXT_TITLE_AT.0 - 8,
                    EXTERIOR_BODY.y - EXT_TITLE_AT.1,
                ));
                tree.push(parent, "title", access::heading(r, title));
            }
            Style::Interior {
                title, subtitle, ..
            } => {
                let (title_r, subtitle_r) = interior_text(u);
                tree.push(parent, "title", access::heading(title_r, title));
                let r = subtitle_span(text, subtitle, subtitle_r, u.len(HEADER_H), px);
                tree.push(parent, "subtitle", access::static_text(r, subtitle, true));
            }
        }
        self.fit.access_view(&self.form, tree, parent, text, px)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::pins::fnv;
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, TextUnits, Theme};

    fn interior() -> Wizard {
        Wizard::new(
            Style::Interior {
                title: "Title".into(),
                subtitle: "Subtitle".into(),
                icon: None,
            },
            vec![],
            false,
            false,
        )
    }

    #[test]
    fn a_subtitle_too_long_for_its_line_wraps_above_the_body() {
        let theme =
            crate::interfaces::theme_for(crate::interface::Interface::Glass).with_form_text(200);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let long =
            "If it is not listed, make sure it is on and discoverable, then click Search Again.";
        let (_, first) = head_text(theme.text, false);
        let end = theme.text.len(INTERIOR_BODY.y);
        let lines = subtitle_lines(&text, long, first, end, px);
        assert!(lines.len() > 1, "{lines:?}");
        let joined: Vec<&str> = lines.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(joined.join(" "), long, "every word shows");
        for (r, line) in &lines {
            assert!(
                text.measure(line, false, px) <= first.width,
                "{line:?} fits its line"
            );
            assert!(r.bottom() <= end, "{r:?} ends above the body at {end}");
        }
        let short = subtitle_lines(&text, "Subtitle", first, end, px);
        assert_eq!(short.len(), 1);
        assert_eq!(
            short[0].0,
            text.line_box(first, false, px),
            "one line stays where it was"
        );
    }

    #[test]
    fn buttons_sit_where_the_frame_puts_them() {
        let w = interior();
        let rect = |id| w.form.item(id).expect(id).rect;
        assert_eq!(rect(BACK), Rect::new(BACK_X, BUTTON_Y, BUTTON_W, BUTTON_H));
        assert_eq!(rect(NEXT).x, BACK_X + BUTTON_W, "Back and Next touch");
        assert_eq!(rect(CANCEL).x, BACK_X + 2 * BUTTON_W + CANCEL_GAP);
    }

    #[test]
    fn the_first_page_greys_back_and_the_last_says_finish() {
        let first = Wizard::new(Style::Exterior { title: "W".into() }, vec![], true, false);
        assert!(matches!(
            first.form.item(BACK).unwrap().control,
            Control::Button { enabled: false, .. }
        ));
        let last = Wizard::new(Style::Exterior { title: "C".into() }, vec![], false, true);
        assert!(matches!(
            &last.form.item(NEXT).unwrap().control,
            Control::Button { label, .. } if label == "Finish"
        ));
        assert_eq!(last.event(form::Event::Pressed(NEXT)), Event::Finish);
        assert_eq!(last.event(form::Event::Default), Event::Finish);
    }

    #[test]
    fn next_is_the_default_and_escape_cancels() {
        let mut w = interior();
        assert_eq!(w.event(form::Event::Default), Event::Next);
        assert_eq!(w.event(form::Event::Cancel), Event::Cancel);
        assert_eq!(w.event(form::Event::Pressed(BACK)), Event::Back);
        w.set_next_enabled(false);
        assert_eq!(
            w.event(form::Event::Default),
            Event::None,
            "a greyed Next ignores Enter"
        );
    }

    #[test]
    fn interior_draws_the_white_band_and_its_etched_rule() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &interior(),
            false,
            theme.fonts.size_px,
        );
        assert_eq!(
            c.get(CLIENT.0 - 2, 2),
            cs.window.argb(),
            "the band is window white"
        );
        assert_eq!(
            c.get(4, HEADER_H),
            cs.button_shadow.argb(),
            "the rule's dark line"
        );
        assert_eq!(
            c.get(4, HEADER_H + 1),
            cs.button_hilight.argb(),
            "and its light line"
        );
        assert_eq!(
            c.get(4, HEADER_H + 4),
            cs.button_face.argb(),
            "the body is face"
        );
        assert_eq!(
            c.get(4, RULE_Y),
            cs.button_shadow.argb(),
            "the rule over the buttons"
        );
    }

    #[test]
    fn exterior_draws_the_panel_and_a_white_body() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let w = Wizard::new(Style::Exterior { title: "W".into() }, vec![], true, false);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(
            &mut c,
            &text,
            &classic_paint(cs, 1),
            &w,
            false,
            theme.fonts.size_px,
        );
        assert_eq!(c.get(2, 2), PANEL_NAVY.argb(), "one dither cell");
        assert_eq!(c.get(3, 2), PANEL_BLACK.argb(), "the adjacent cell");
        assert_eq!(
            c.get(PANEL_W + 4, 4),
            cs.window.argb(),
            "the body is window white"
        );
    }

    const CHECKS: [&str; 8] = ["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"];

    /// An interior page with check boxes down its body, fitted under `theme` at 150% text to
    /// `client` px.
    fn fitted(theme: &Theme, client: (i32, i32)) -> Wizard {
        fitted_as(theme, client, false)
    }

    /// [`fitted`], or an `exterior` page.
    fn fitted_as(theme: &Theme, client: (i32, i32), exterior: bool) -> Wizard {
        let t = theme.with_form_text(150);
        let body = if exterior {
            EXTERIOR_BODY
        } else {
            INTERIOR_BODY
        };
        let items = (CHECKS.iter().zip(0..))
            .map(|(id, i)| Item::check(id, body.x, body.y + 28 * i, id))
            .collect();
        let style = match exterior {
            true => Style::Exterior {
                title: "Welcome".into(),
            },
            false => Style::Interior {
                title: "Title".into(),
                subtitle: "Subtitle".into(),
                icon: None,
            },
        };
        let mut w = Wizard::new(style, items, false, false);
        w.form.drawn_with(&Paint { s: 1, ..t.paint() });
        let text = TextRenderer::load(&t.fonts);
        w.fit.fit(&mut w.form, client, &text, t.fonts.size_px);
        w
    }

    /// 464 px tall at 150% text, as on a 540 px screen.
    fn short_client() -> (i32, i32) {
        let t = Theme::default().with_form_text(150);
        (t.text.len(CLIENT.0), 464)
    }

    #[test]
    fn a_client_cut_short_keeps_the_buttons_in_it_and_scrolls_the_body() {
        let unfitted = interior();
        assert!(
            !unfitted.fit.scrolls(&unfitted.form),
            "a page never fitted keeps its design"
        );
        let theme = Theme::default();
        let u = theme.with_form_text(150).text;
        let full = fitted(&theme, u.size(CLIENT));
        assert!(
            !full.fit.scrolls(&full.form),
            "the grown client holds the page"
        );
        assert_eq!(full.rule_y(), RULE_Y);
        assert_eq!(full.form.item(NEXT).unwrap().rect.y, BUTTON_Y);

        let (cw, ch) = short_client();
        let mut w = fitted(&theme, (cw, ch));
        assert!(w.fit.scrolls(&w.form));
        let up = CLIENT.1 - u.within(ch);
        for id in [BACK, NEXT, CANCEL] {
            let r = w.form.item(id).unwrap().rect;
            assert_eq!(r.y, BUTTON_Y - up, "{id} keeps to the client's bottom");
            assert!(u.rect(r).bottom() <= ch, "{id} {r:?} inside {ch}");
        }
        assert_eq!(w.rule_y(), RULE_Y - up);
        let bar = w.fit.bar(&w.form).expect("a bar down the body");
        assert_eq!(
            (bar.y, bar.bottom()),
            (u.len(HEADER_H + 2), u.len(w.rule_y())),
            "the bar runs from under the header to the rule"
        );

        assert!(w.fit.wheel(&mut w.form, 1000));
        let last = w.form.item(CHECKS[7]).unwrap().rect;
        assert_eq!(
            last.bottom(),
            w.rule_y(),
            "the body scrolls to its last control"
        );
        assert_eq!(
            w.form.item(NEXT).unwrap().rect.y,
            BUTTON_Y - up,
            "the buttons stay"
        );
        w.form.focus_id(CHECKS[0]);
        assert!(w.fit.reveal_focus(&mut w.form));
        assert_eq!(
            w.form.item(CHECKS[0]).unwrap().rect.y,
            HEADER_H + 2,
            "a control the keyboard moves to shows under the header"
        );
    }

    #[test]
    fn the_exterior_title_names_the_band_above_the_body() {
        use crate::access::{Tree, accesskit::Role};
        let theme = Theme::default();
        let client = short_client();
        let w = fitted_as(&theme, client, true);
        let t = theme.with_form_text(150);
        let mut tree = Tree::window("wizard", client);
        let text = TextRenderer::load(&t.fonts);
        w.access(&mut tree, crate::access::ROOT, &text, t.fonts.size_px);
        let (_, title) = (tree.nodes())
            .find(|(_, n)| n.role() == Role::Heading)
            .expect("the title");
        let b = title.bounds().unwrap();
        let body = t.text.len(EXTERIOR_BODY.y);
        assert_eq!(
            b.y1,
            f64::from(body),
            "the title ends where the body starts"
        );
    }

    #[test]
    fn a_page_cut_short_pins_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let client = short_client();
        let mut got = Vec::new();
        let pages = [Interface::Classic, Interface::Blue, Interface::Glass]
            .into_iter()
            .flat_map(|i| [(i, false), (i, true)]);
        for (i, exterior) in pages {
            let theme = crate::interfaces::theme_for(i);
            let mut w = fitted_as(&theme, client, exterior);
            let page = if exterior { " exterior" } else { "" };
            for state in ["top", "end"] {
                if state == "end" {
                    w.fit.wheel(&mut w.form, 1000);
                }
                for s in [1, 2] {
                    let t = theme.with_form_text(150).scaled(s);
                    let text = TextRenderer::load(&t.fonts);
                    let mut c = Canvas::new((client.0 * s) as u32, (client.1 * s) as u32);
                    draw(&mut c, &text, &t.paint(), &w, true, t.fonts.size_px);
                    let next = t.text.rect(w.form.item(NEXT).unwrap().rect).scaled(s);
                    let back = c.get(next.x - 2 * s, next.bottom() - s);
                    let foot = (next.bottom() - next.height / 4..next.bottom())
                        .flat_map(|y| (next.x..next.right()).map(move |x| (x, y)));
                    assert!(
                        foot.into_iter().any(|(x, y)| c.get(x, y) != back),
                        "{i:?}{page} {state} x{s}: Next's foot draws inside the client"
                    );
                    got.push((format!("{}{page} {state} {s}", i.as_str()), fnv(&c)));
                }
            }
        }
        crate::pins::check("wizard_cut_short", &got);
    }

    /// Glass, or Onyx, light or `dark`.
    fn orb_theme(onyx: bool, dark: bool) -> Theme {
        let g = crate::glass::Settings {
            style: match onyx {
                true => crate::glass::Style::Onyx,
                false => crate::glass::Style::Glass,
            },
            mode: match dark {
                true => crate::glass::Mode::Dark,
                false => crate::glass::Mode::Light,
            },
            ..crate::glass::Settings::default()
        };
        let i = crate::interface::Interface::Glass;
        crate::interfaces::theme_with(i, Default::default(), false, &g)
    }

    #[test]
    fn with_the_round_back_button_back_leaves_the_row_for_the_top_left() {
        let theme = orb_theme(false, false);
        let mut w = interior();
        w.arrange(&theme.paint());
        let back = w.form.item(BACK).unwrap();
        assert!(back.nav_back, "Back is the round button");
        assert_eq!(
            back.rect,
            Rect::new(6, 5, 25, 25),
            "at the client's top left"
        );
        assert_eq!(back.name.as_deref(), Some("Back"));
        let rect = |id| w.form.item(id).expect(id).rect;
        assert_eq!(
            rect(NEXT),
            Rect::new(BACK_X + BUTTON_W, BUTTON_Y, BUTTON_W, BUTTON_H)
        );
        assert_eq!(rect(CANCEL).x, BACK_X + 2 * BUTTON_W + CANCEL_GAP);

        w.arrange(&classic_paint(&Theme::default().colors, 1));
        let back = w.form.item(BACK).unwrap();
        assert!(!back.nav_back && back.name.is_none());
        assert_eq!(back.rect, Rect::new(BACK_X, BUTTON_Y, BUTTON_W, BUTTON_H));
    }

    #[test]
    fn tab_reaches_the_round_back_button_first_and_the_row_back_in_its_place() {
        use crate::controls::form::Key;
        let items = vec![Item::check("c", INTERIOR_BODY.x, INTERIOR_BODY.y, "&C")];
        let style = Style::Interior {
            title: "T".into(),
            subtitle: "S".into(),
            icon: None,
        };
        let mut w = Wizard::new(style, items, false, false);
        let order = |w: &mut Wizard| {
            let mut ids = Vec::new();
            for _ in 0..4 {
                w.form.key(Key::Tab { back: false });
                ids.push(w.form.focus().map(|i| w.form.items[i].id).unwrap());
            }
            ids
        };
        w.arrange(&orb_theme(false, false).paint());
        assert_eq!(w.form.focus().map(|i| w.form.items[i].id), Some(NEXT));
        assert_eq!(order(&mut w), [CANCEL, BACK, "c", NEXT]);
        w.arrange(&Theme::default().paint());
        assert_eq!(order(&mut w), [CANCEL, "c", BACK, NEXT]);
    }

    #[test]
    fn a_fitted_page_is_left_to_its_fit() {
        let mut w = fitted(&Theme::default(), short_client());
        let back = w.form.item(BACK).unwrap().rect;
        w.arrange(&orb_theme(false, false).paint());
        assert!(!w.back_orb());
        assert_eq!(
            w.form.item(BACK).unwrap().rect,
            back,
            "where the fit put it"
        );
    }

    #[test]
    fn a_long_exterior_title_beside_the_round_back_button_wraps_above_the_body() {
        let theme = orb_theme(false, false);
        let text = TextRenderer::load(&theme.fonts);
        let title = "Welcome to the Add Printer Wizard, which sets up a printer for this computer";
        let mut w = Wizard::new(
            Style::Exterior {
                title: title.into(),
            },
            vec![],
            false,
            false,
        );
        w.arrange(&theme.paint());
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(
            &mut c,
            &text,
            &theme.paint(),
            &w,
            false,
            theme.fonts.size_px,
        );
        let heading = page::inks(&theme.paint()).unwrap().heading;
        let inked = |rows: std::ops::Range<i32>| {
            (HEAD_X..CLIENT.0).any(|x| {
                rows.clone()
                    .any(|y| crate::pins::inks(c.get(x, y), heading))
            })
        };
        assert!(inked(0..HEAD_ROW_H), "the first line beside the button");
        assert!(
            inked(HEAD_ROW_H..EXTERIOR_BODY.y),
            "the rest on a line under it"
        );
    }

    #[test]
    fn a_long_title_beside_the_round_back_button_ends_above_the_body() {
        let theme = orb_theme(false, false);
        let text = TextRenderer::load(&theme.fonts);
        let title = "Welcome to the Add Printer Wizard, which sets up a printer for this computer \
            and shares it with the other computers on the network, finds its driver and prints \
            a test page once it is set up";
        let mut w = Wizard::new(
            Style::Exterior {
                title: title.into(),
            },
            vec![],
            false,
            false,
        );
        w.arrange(&theme.paint());
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        let px = theme.fonts.size_px;
        draw(&mut c, &text, &theme.paint(), &w, false, px);
        let heading = page::inks(&theme.paint()).unwrap().heading;
        let inked = |rows: std::ops::Range<i32>| {
            (HEAD_X..CLIENT.0).any(|x| {
                rows.clone()
                    .any(|y| crate::pins::inks(c.get(x, y), heading))
            })
        };
        let line_h = page::heading_px(px) as i32 + 4;
        assert!(
            inked(line_h + HEAD_ROW_H / 2..EXTERIOR_BODY.y),
            "a second line"
        );
        assert!(
            !inked(EXTERIOR_BODY.y..RULE_Y),
            "the last line ends above the body"
        );
    }

    #[test]
    fn an_exterior_body_moves_into_the_panels_room_and_back() {
        let items = vec![Item::check("c", EXTERIOR_BODY.x, EXTERIOR_BODY.y, "C")];
        let mut w = Wizard::new(Style::Exterior { title: "W".into() }, items, true, false);
        w.arrange(&orb_theme(true, false).paint());
        assert_eq!(w.form.item("c").unwrap().rect.x, INTERIOR_BODY.x);
        w.arrange(&orb_theme(true, false).paint());
        assert_eq!(w.form.item("c").unwrap().rect.x, INTERIOR_BODY.x, "once");
        w.arrange(&Theme::default().paint());
        assert_eq!(w.form.item("c").unwrap().rect.x, EXTERIOR_BODY.x);
    }

    #[test]
    fn alt_left_and_backspace_outside_an_edit_go_back() {
        use crate::controls::form::Key;
        use crate::textedit::EditKey;
        let paint = orb_theme(false, true);
        let items = vec![Item::edit("name", Rect::new(44, 100, 200, 21), "ab", true)];
        let style = || Style::Interior {
            title: "T".into(),
            subtitle: "S".into(),
            icon: None,
        };
        let mut w = Wizard::new(style(), items.clone(), false, false);
        w.arrange(&paint.paint());
        let back = |w: &mut Wizard, key| {
            let ev = w.form.key(key);
            w.event(ev)
        };
        let bs = || Key::Edit(EditKey::Backspace { word: false });
        assert_eq!(back(&mut w, Key::GoBack), Event::Back);
        assert_eq!(back(&mut w, bs()), Event::Back, "Next has the focus");
        for arrow in [Key::Left, Key::Up] {
            back(&mut w, arrow);
            let on = w.form.focus().map(|i| w.form.items[i].nav_back);
            assert_eq!(on, Some(false), "an arrow stays in the button row");
        }
        w.form.focus_id("name");
        assert_eq!(
            back(&mut w, bs()),
            Event::Page(form::Event::Changed("name")),
            "the field takes it"
        );
        assert_eq!(back(&mut w, Key::GoBack), Event::Back, "Alt+Left anywhere");

        let mut first = Wizard::new(style(), items.clone(), true, false);
        first.arrange(&paint.paint());
        assert_eq!(
            back(&mut first, Key::GoBack),
            Event::None,
            "greyed on the first page"
        );
        let mut classic = Wizard::new(style(), items, false, false);
        assert_eq!(
            back(&mut classic, bs()),
            Event::None,
            "the button row keeps Alt+B"
        );
    }

    #[test]
    fn the_title_sits_beside_the_round_back_button_and_names_the_page() {
        use crate::access::{Tree, accesskit::Role};
        let theme = orb_theme(false, false);
        let text = TextRenderer::load(&theme.fonts);
        let mut w = interior();
        w.arrange(&theme.paint());
        let (title_r, subtitle_r) = head_text(TextUnits::ONE, false);
        assert_eq!(title_r, Rect::new(38, 0, CLIENT.0 - 38 - 60, 36));
        assert!(title_r.x >= ORB_AT.right() && subtitle_r.bottom() <= HEADER_H + 2);
        assert_eq!(head_text(TextUnits::ONE, true).0.right(), CLIENT.0 - 8);

        let mut tree = Tree::window("wizard", CLIENT);
        w.access(&mut tree, crate::access::ROOT, &text, theme.fonts.size_px);
        let (_, title) = (tree.nodes())
            .find(|(_, n)| n.role() == Role::Heading)
            .expect("the title");
        let b = title.bounds().unwrap();
        assert_eq!((b.x0, b.y0, b.x1), (38.0, 0.0, f64::from(CLIENT.0 - 60)));
        let back = tree.find(Role::Button, "Back").expect("Back by its name");
        assert!(!tree.get(back).unwrap().is_disabled());

        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        let px = theme.fonts.size_px;
        draw(&mut c, &text, &theme.paint(), &w, false, px);
        let cs = &theme.colors;
        let heading = page::inks(&theme.paint()).unwrap().heading;
        assert!(
            (title_r.x..title_r.right())
                .flat_map(|x| (0..title_r.height).map(move |y| (x, y)))
                .any(|(x, y)| crate::pins::inks(c.get(x, y), heading)),
            "the title in the heading ink"
        );
        assert_eq!(
            c.get(200, HEADER_H),
            cs.window.argb(),
            "no band and no rule"
        );
        assert_eq!(c.get(4, 200), cs.window.argb(), "no panel");
    }

    #[test]
    fn cut_short_the_round_back_button_stays_at_the_top() {
        let theme = orb_theme(false, false);
        let w = fitted(&theme, short_client());
        assert!(w.fit.scrolls(&w.form));
        assert_eq!(w.form.item(BACK).unwrap().rect, ORB_AT);
        assert!(
            w.form.item(NEXT).unwrap().rect.y < BUTTON_Y,
            "Next keeps to the bottom"
        );
        let bar = w.fit.bar(&w.form).expect("a bar down the body");
        let u = theme.with_form_text(150).text;
        assert_eq!(
            bar.y,
            u.len(INTERIOR_BODY.y),
            "the view starts under the subtitle"
        );
    }

    #[test]
    fn scrolled_with_the_round_back_button_the_body_stays_under_a_wrapped_subtitle() {
        let theme = orb_theme(false, false);
        let mut w = fitted(&theme, short_client());
        let long =
            "If it is not listed, make sure it is on and discoverable, then click Search Again.";
        w.style = Style::Interior {
            title: "Title".into(),
            subtitle: long.into(),
            icon: None,
        };
        let t = theme.with_form_text(150);
        let (u, px) = (t.text, t.fonts.size_px);
        let text = TextRenderer::load(&t.fonts);
        let (_, first) = head_text(u, false);
        let lines = subtitle_lines(&text, long, first, u.len(INTERIOR_BODY.y), px);
        assert!(lines.len() > 1, "the subtitle wraps: {lines:?}");
        let under = lines.last().unwrap().0.bottom();

        assert!(w.fit.wheel(&mut w.form, 1000));
        let clip = w.fit.clip(&w.form);
        let tops: Vec<i32> = (CHECKS.iter())
            .map(|id| u.rect(w.form.item(id).unwrap().rect).y)
            .collect();
        assert!(
            tops.iter().any(|&y| y < under),
            "the body scrolls up past the subtitle: {tops:?}"
        );
        assert!(
            clip.y >= under,
            "the scrolled body shows from {} on, under the subtitle's last line at {under}",
            clip.y
        );
    }

    #[test]
    fn cut_short_a_reader_meets_the_round_back_button_before_the_body() {
        use crate::access::{ROOT, Tree, accesskit::Role};
        let theme = orb_theme(false, false);
        let client = short_client();
        let w = fitted(&theme, client);
        assert!(w.fit.scrolls(&w.form));
        let t = theme.with_form_text(150);
        let mut tree = Tree::window("wizard", client);
        let text = TextRenderer::load(&t.fonts);
        w.access(&mut tree, ROOT, &text, t.fonts.size_px);
        let read: Vec<_> = (tree.get(ROOT).unwrap().children().iter())
            .map(|&c| {
                let n = tree.get(c).unwrap();
                (n.role(), tree.name_of(n).unwrap_or_default())
            })
            .filter(|(role, _)| *role != Role::ScrollBar)
            .collect();
        let button = |name: &str| (Role::Button, name.to_string());
        assert_eq!(
            read,
            [
                (Role::Heading, "Title".into()),
                (Role::Label, "Subtitle".into()),
                button("Back"),
                (Role::ScrollView, String::new()),
                (Role::DefaultButton, "Next >".into()),
                button("Cancel"),
            ],
            "title, subtitle, Back, the body, then the row, as Tab goes"
        );
    }

    #[test]
    fn the_round_back_button_pages_pin_per_look_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for (look, onyx, dark) in [
            ("glass", false, false),
            ("glass-dark", false, true),
            ("onyx", true, false),
            ("onyx-dark", true, true),
        ] {
            let theme = orb_theme(onyx, dark);
            let pages = [
                ("interior", interior()),
                (
                    "exterior",
                    Wizard::new(
                        Style::Exterior {
                            title: "Welcome to the Add Printer Wizard".into(),
                        },
                        vec![Item::check("c", EXTERIOR_BODY.x, EXTERIOR_BODY.y, "&Share")],
                        false,
                        true,
                    ),
                ),
                (
                    "first",
                    Wizard::new(Style::Exterior { title: "W".into() }, vec![], true, false),
                ),
            ];
            for (name, mut w) in pages {
                w.arrange(&theme.paint());
                if name == "exterior" {
                    w.form.focus_id(BACK);
                }
                for s in [1, 2] {
                    let t = theme.scaled(s);
                    let text = TextRenderer::load(&t.fonts);
                    let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
                    draw(&mut c, &text, &t.paint(), &w, true, t.fonts.size_px);
                    got.push((format!("{look} {name} @{s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("wizard_orb", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_wizard_pages() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;

        let exterior = Wizard::new(
            Style::Exterior {
                title: "Welcome to the Add Bluetooth Device Wizard".into(),
            },
            vec![],
            true,
            false,
        );
        let mut ce = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(&mut ce, &text, &classic_paint(cs, 1), &exterior, true, px);
        crate::raster::write_preview(&ce, "wizard-exterior.png");

        let interior = Wizard::new(
            Style::Interior {
                title: "Searching for devices".into(),
                subtitle: "This may take a moment.".into(),
                icon: None,
            },
            vec![],
            false,
            false,
        );
        let mut ci = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(&mut ci, &text, &classic_paint(cs, 1), &interior, true, px);
        crate::raster::write_preview(&ci, "wizard-interior.png");
    }

    /// A one-grey header picture on a dark header takes window text, at scale 1 and 2.
    #[test]
    fn a_dark_symbolic_header_icon_takes_window_text() {
        use crate::icon::testing::{dark_glyph_hash, dark_themes};
        crate::pins::fonts();
        let mut got = Vec::new();
        for (name, base) in dark_themes() {
            for s in [1, 2] {
                let theme = base.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let drawn = |icon: Canvas| {
                    let mut w = interior();
                    if let Style::Interior { icon: i, .. } = &mut w.style {
                        *i = Some(icon);
                    }
                    w.arrange(&theme.paint());
                    let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
                    draw(&mut c, &text, &theme.paint(), &w, true, theme.fonts.size_px);
                    c
                };
                let hash = dark_glyph_hash(&format!("{name} @{s}"), 48 * s, 1, drawn);
                got.push((format!("{name} {s}"), hash));
            }
        }
        crate::pins::check("controls/wizard_dark_icon", &got);
    }
}
