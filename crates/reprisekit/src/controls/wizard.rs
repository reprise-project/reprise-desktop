//! A wizard: one page of controls over a row of Back, Next and Cancel, with
//! Next reading Finish on the last page. In Classic and Blue every page has a
//! white band with a bold title and an indented subtitle, an etched line under
//! it.
//!
//! The host builds each page's controls inside [`INTERIOR_BODY`], keeps one
//! [`Wizard`] per page it shows, feeds the form its input and hands the form's
//! event to [`Wizard::event`]. The buttons are items on the page's [`Form`], so
//! Tab order and access keys work as in any dialog.
//!
//! In a look with the round Back button (Glass, Onyx) a page has no band: Back is that button at
//! the client's top left, the title beside it in the look's larger heading ink on the window
//! colour, the subtitle under it, and Next and Cancel alone in the button band. A page is laid
//! out for its look when fitted ([`FormScroll::fit`]) or [`Wizard::arrange`]d.
//!
//! Everything is laid out for 100% text and grows with [`Paint::text`]: the
//! window is `CLIENT` grown ([`crate::theme::TextUnits::size`]). In a client
//! cut shorter than that, the host fits [`Wizard::fit`]: the rule, band and
//! buttons keep to the client's bottom, the header stays at the top, and the
//! body scrolls between them.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{self, Control, Form, Item};
use crate::controls::formscroll::{FormScroll, Lay};
use crate::controls::navbuttons;
use crate::look::Paint;
use crate::look::widgets::{dialog_banded, draw_dialog_band, page};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use accesskit::NodeId;

pub const BACK: &str = "back";
pub const NEXT: &str = "next";
pub const CANCEL: &str = "cancel";

// Client coordinates. Text rects are placed so TextRenderer::draw's
// baseline centring puts the ink where each constant's comment says.
pub const CLIENT: (i32, i32) = (497, 360);
const HEADER_H: i32 = 58; // the interior band; its etched line starts here
const TITLE_AT: (i32, i32) = (23, 10); // the interior title's rect top-left
/// One line under the title, indented 15 px past it.
const SUBTITLE_AT: (i32, i32) = (TITLE_AT.0 + 15, TITLE_AT.1 + 16);
const ICON_AT: (i32, i32) = (443, 5); // the header icon's top-left
const RULE_Y: i32 = 313; // the etched line over the buttons
const BUTTON_Y: i32 = 327;
const BACK_X: i32 = 252;
const CANCEL_GAP: i32 = 10; // Next's right edge to Cancel's left
pub const INTERIOR_BODY: Rect = Rect::new(44, 84, 376, RULE_Y - 84);
/// The round Back button at the client's top left, in a look that has it.
const ORB_AT: Rect = Rect::new(6, 5, navbuttons::ORB, navbuttons::ORB);
/// The top row the round Back button sits in, and the title beside it from `HEAD_X`.
const HEAD_ROW_H: i32 = 36;
const HEAD_X: i32 = 38;
/// An interior page's subtitle under the top row.
const HEAD_SUBTITLE_Y: i32 = 40;
const BUTTONS: [&str; 3] = [BACK, NEXT, CANCEL];

/// A page's band: its title, the subtitle under it and a picture at its right.
#[derive(Default)]
pub struct Header {
    pub title: String,
    /// None on a page whose band shows only its title.
    pub subtitle: Option<String>,
    pub icon: Option<Canvas>,
}

pub struct Wizard {
    pub header: Header,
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
    pub fn new(header: Header, items: Vec<Item>, first: bool, last: bool) -> Wizard {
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
        let lay: Lay = |form, _| {
            arrange(form);
            CLIENT
        };
        let fit = (FormScroll::new(&BUTTONS, lay))
            .inset(HEADER_H + 2, BUTTON_Y - RULE_Y)
            .orb_inset(INTERIOR_BODY.y);
        Wizard {
            header,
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
        arrange(&mut self.form);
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
/// order, or back in the row.
fn arrange(form: &mut Form) {
    let orb = form.back_orbs();
    let Some(i) = form.items.iter().position(|it| it.id == BACK) else {
        return;
    };
    if form.items[i].nav_back == orb {
        return;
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

/// The page, its header and the buttons; returns the paint a host draws more of the page with,
/// whose backdrop is the content under a look with a button band.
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
    let Header {
        title,
        subtitle,
        icon,
    } = &w.header;
    let cw = len(CLIENT.0);
    let rule_y = len(w.rule_y());
    c.fill_rect(c.bounds(), cs.button_face);
    let banded = draw_dialog_band(c, p, Rect::new(0, 0, cw, len(CLIENT.1)), rule_y);
    let (subtitle_r, subtitle_end) = if w.back_orb() {
        if !dialog_banded(p) {
            c.fill_rect(Rect::new(0, 0, cw, rule_y), cs.window);
        }
        let (title_r, subtitle_r) = head_text(u);
        let hp = page::heading_px(px);
        let tr = text.line_box(title_r.scaled(s), false, hp);
        let heading = text.lang_of(title);
        let shown = heading.ellipsize(title, tr.width, false, hp).text;
        match page::inks(p) {
            Some(inks) => page::draw_heading(c, heading, &inks, tr, &shown, px),
            None => heading.draw(c, tr, &shown, false, cs.window_text, Align::Left, hp),
        }
        (subtitle_r, len(INTERIOR_BODY.y))
    } else {
        let header_h = len(HEADER_H);
        c.fill_rect(Rect::new(0, 0, cw, header_h), cs.window);
        let (title_r, subtitle_r) = interior_text(u);
        let r = text.line_box(title_r.scaled(s), true, px);
        let band = Rect::new(0, 0, cw, header_h);
        text.draw_tall(c, r, band, title, true, cs.window_text, Align::Left, px);
        (subtitle_r, header_h)
    };
    if let Some(subtitle) = subtitle {
        let band = Rect::new(0, 0, cw, subtitle_end);
        for (r, line) in subtitle_lines(text, subtitle, subtitle_r.scaled(s), subtitle_end, px) {
            text.draw_tall(c, r, band, &line, false, cs.window_text, Align::Left, px);
        }
    }
    if let Some(icon) = icon {
        let at = (len(ICON_AT.0), len(ICON_AT.1));
        let icon = crate::icon::on_canvas(icon, c, at, cs.window_text, s);
        c.blit_over(at.0, at.1, &icon);
    }
    if !w.back_orb() {
        c.etched_hline_t(0, cw, len(HEADER_H), cs, s);
    }
    if !dialog_banded(p) {
        c.etched_hline_t(0, cw, rule_y, cs, s);
    }
    form::draw(c, text, &banded, &w.form, cues, px);
    w.fit.draw(c, &banded, &w.form);
    banded
}

/// The title's and subtitle's rects beside the round Back button at the text size `u`, ending
/// before the icon.
fn head_text(u: crate::theme::TextUnits) -> (Rect, Rect) {
    let w = CLIENT.0 - HEAD_X - 60;
    (
        u.rect(Rect::new(HEAD_X, 0, w, HEAD_ROW_H)),
        u.rect(Rect::new(HEAD_X, HEAD_SUBTITLE_Y, w, 13)),
    )
}

/// A page's subtitle wrapped to `first`'s width, `first` its first line's rect: as many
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

/// The rect a page's subtitle's lines take ([`subtitle_lines`]), for its access node.
fn subtitle_span(text: &TextRenderer, subtitle: &str, first: Rect, end: i32, px: u32) -> Rect {
    let lines = subtitle_lines(text, subtitle, first, end, px);
    let bottom = lines.last().map_or(first.bottom(), |(r, _)| r.bottom());
    Rect {
        height: bottom - first.y,
        ..first
    }
}

/// The band's title and subtitle rects at the text size `u`.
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
    /// The page's `access` part: title as a heading and the subtitle, then the form. Returns the
    /// focused node, as [`Form::access`] does.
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
        let u = self.form.units();
        let Header {
            title, subtitle, ..
        } = &self.header;
        let ((title_r, subtitle_r), end) = match self.back_orb() {
            true => (head_text(u), u.len(INTERIOR_BODY.y)),
            false => (interior_text(u), u.len(HEADER_H)),
        };
        tree.push(parent, "title", access::heading(title_r, title));
        if let Some(subtitle) = subtitle {
            let r = subtitle_span(text, subtitle, subtitle_r, end, px);
            tree.push(parent, "subtitle", access::static_text(r, subtitle, true));
        }
        self.fit.access_view(&self.form, tree, parent, text, px)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::pins::{fnv, fnv_in};
    use crate::text::TextRenderer;
    use crate::theme::{FontConfig, TextUnits, Theme};

    fn header() -> Header {
        Header {
            title: "Title".into(),
            subtitle: Some("Subtitle".into()),
            icon: None,
        }
    }

    fn interior() -> Wizard {
        Wizard::new(header(), vec![], false, false)
    }

    #[test]
    fn a_subtitle_too_long_for_its_line_wraps_above_the_body() {
        let theme =
            crate::interfaces::theme_for(crate::interface::Interface::Glass).with_form_text(200);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let long =
            "If it is not listed, make sure it is on and discoverable, then click Search Again.";
        let (_, first) = head_text(theme.text);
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
        let first = Wizard::new(header(), vec![], true, false);
        assert!(matches!(
            first.form.item(BACK).unwrap().control,
            Control::Button { enabled: false, .. }
        ));
        let last = Wizard::new(header(), vec![], false, true);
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

    const CHECKS: [&str; 8] = ["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"];

    /// An interior page with check boxes down its body, fitted under `theme` at 150% text to
    /// `client` px.
    fn fitted(theme: &Theme, client: (i32, i32)) -> Wizard {
        let t = theme.with_form_text(150);
        let body = INTERIOR_BODY;
        let items = (CHECKS.iter().zip(0..))
            .map(|(id, i)| Item::check(id, body.x, body.y + 28 * i, id))
            .collect();
        let mut w = Wizard::new(header(), items, false, false);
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
    fn a_page_cut_short_pins_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let client = short_client();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(i);
            let mut w = fitted(&theme, client);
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
                        "{i:?} {state} x{s}: Next's foot draws inside the client"
                    );
                    got.push((format!("{} {state} {s}", i.as_str()), fnv(&c)));
                }
            }
        }
        crate::pins::check("wizard_cut_short", &got);
    }

    #[test]
    fn first_and_last_pages_draw_the_middle_pages_body_and_pin_at_scale_1_and_2() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let page = |first, last| {
            let items = vec![Item::check("c", INTERIOR_BODY.x, INTERIOR_BODY.y, "&Share")];
            Wizard::new(header(), items, first, last)
        };
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let t = crate::interfaces::theme_for(i).scaled(s);
                let text = TextRenderer::load(&t.fonts);
                let drawn = |mut w: Wizard| {
                    w.arrange(&t.paint());
                    let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
                    draw(&mut c, &text, &t.paint(), &w, true, t.fonts.size_px);
                    c
                };
                let left = Rect::new(0, HEADER_H + 4, INTERIOR_BODY.x - 4, 200).scaled(s);
                let middle = fnv_in(&drawn(page(false, false)), left);
                for (name, first, last) in [("first", true, false), ("last", false, true)] {
                    let c = drawn(page(first, last));
                    assert_eq!(
                        fnv_in(&c, left),
                        middle,
                        "{i:?} {name} x{s}: the body's left is the middle page's, with no panel"
                    );
                    // Glass's first and last pages pin in `wizard_orb`.
                    if i != Interface::Glass {
                        got.push((format!("{} {name} {s}", i.as_str()), fnv(&c)));
                    }
                }
            }
        }
        crate::pins::check("wizard_first_last", &got);
    }

    #[test]
    fn a_page_without_a_subtitle_draws_only_its_title_and_pins_at_scale_1_and_2() {
        use crate::access::accesskit::Role;
        use crate::interface::Interface;
        crate::pins::fonts();
        let page = |subtitle: Option<&str>| {
            let header = Header {
                subtitle: subtitle.map(Into::into),
                ..header()
            };
            Wizard::new(header, vec![], false, true)
        };
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for s in [1, 2] {
                let t = crate::interfaces::theme_for(i).scaled(s);
                let text = TextRenderer::load(&t.fonts);
                let px = t.fonts.size_px;
                let drawn = |mut w: Wizard| {
                    w.arrange(&t.paint());
                    let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
                    draw(&mut c, &text, &t.paint(), &w, true, px);
                    let mut tree = Tree::window("wizard", CLIENT);
                    w.access(&mut tree, access::ROOT, &text, px);
                    let texts = (tree.nodes())
                        .filter(|(_, n)| n.role() == Role::Label)
                        .count();
                    (w.back_orb(), c, texts)
                };
                let (orb, mut bare, bare_texts) = drawn(page(None));
                let (_, mut with, with_texts) = drawn(page(Some("Subtitle")));
                assert_eq!(bare_texts + 1, with_texts, "{i:?} x{s}: no subtitle node");
                let (_, subtitle_r) = if orb {
                    head_text(TextUnits::ONE)
                } else {
                    interior_text(TextUnits::ONE)
                };
                let line = text.line_box(subtitle_r.scaled(s), false, px);
                assert!(
                    fnv_in(&bare, line) != fnv_in(&with, line),
                    "{i:?} x{s}: the subtitle's line is left blank"
                );
                got.push((format!("{} {s}", i.as_str()), fnv(&bare)));
                let blank = crate::theme::Color::rgb(255, 0, 255);
                bare.fill_rect(line, blank);
                with.fill_rect(line, blank);
                assert_eq!(
                    fnv(&bare),
                    fnv(&with),
                    "{i:?} x{s}: the rest of the page is the subtitled page's"
                );
            }
        }
        crate::pins::check("wizard_title_only", &got);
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
        let mut w = Wizard::new(header(), items, false, false);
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
    fn alt_left_and_backspace_outside_an_edit_go_back() {
        use crate::controls::form::Key;
        use crate::textedit::EditKey;
        let paint = orb_theme(false, true);
        let items = vec![Item::edit("name", Rect::new(44, 100, 200, 21), "ab", true)];
        let mut w = Wizard::new(header(), items.clone(), false, false);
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

        let mut first = Wizard::new(header(), items.clone(), true, false);
        first.arrange(&paint.paint());
        assert_eq!(
            back(&mut first, Key::GoBack),
            Event::None,
            "greyed on the first page"
        );
        let mut classic = Wizard::new(header(), items, false, false);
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
        let (title_r, subtitle_r) = head_text(TextUnits::ONE);
        assert_eq!(title_r, Rect::new(38, 0, CLIENT.0 - 38 - 60, 36));
        assert!(title_r.x >= ORB_AT.right() && subtitle_r.bottom() <= HEADER_H + 2);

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
        w.header.subtitle = Some(long.into());
        let t = theme.with_form_text(150);
        let (u, px) = (t.text, t.fonts.size_px);
        let text = TextRenderer::load(&t.fonts);
        let (_, first) = head_text(u);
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
                    "last",
                    Wizard::new(
                        header(),
                        vec![Item::check("c", INTERIOR_BODY.x, INTERIOR_BODY.y, "&Share")],
                        false,
                        true,
                    ),
                ),
                ("first", Wizard::new(header(), vec![], true, false)),
            ];
            for (name, mut w) in pages {
                w.arrange(&theme.paint());
                if name == "last" {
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

        let first = Wizard::new(
            Header {
                title: "Welcome to the Add Bluetooth Device Wizard".into(),
                subtitle: Some("Get the device ready to be found.".into()),
                icon: None,
            },
            vec![],
            true,
            false,
        );
        let mut cf = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        draw(&mut cf, &text, &classic_paint(cs, 1), &first, true, px);
        crate::raster::write_preview(&cf, "wizard-first.png");

        let interior = Wizard::new(
            Header {
                title: "Searching for devices".into(),
                subtitle: Some("This may take a moment.".into()),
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
                    w.header.icon = Some(icon);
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

    #[test]
    fn accented_capitals_keep_their_ink_in_the_title_subtitle_and_body() {
        use crate::interface::Interface;
        let header = || Header {
            title: "Ünnepi Őr".into(),
            subtitle: Some("Őszi Éva".into()),
            icon: None,
        };
        let (x, y) = (INTERIOR_BODY.x, INTERIOR_BODY.y);
        let items = vec![
            Item::label_at("l", x, y, 200, "Őszi Éva"),
            Item::check("c", x, y + 20, "Őszi Ária"),
            Item::radio("r", x, y + 40, "Ünnepi Őr", "g"),
        ];
        let looks = [Interface::Classic, Interface::Blue, Interface::Glass]
            .map(|i| (i, crate::interfaces::theme_for(i)));
        let got = crate::pins::keeps_tall_ink(&looks, |theme, s| {
            let mut w = Wizard::new(header(), items.clone(), false, false);
            w.arrange(&theme.paint());
            let t = theme.scaled(s);
            let text = TextRenderer::load(&t.fonts);
            let (cw, ch) = (theme.text.len(CLIENT.0), theme.text.len(CLIENT.1));
            let mut c = Canvas::new((cw * s) as u32, (ch * s) as u32);
            draw(&mut c, &text, &t.paint(), &w, true, t.fonts.size_px);
            c
        });
        crate::pins::check("controls/wizard_accents", &got);
    }
}
