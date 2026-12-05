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
//! Everything is laid out for 100% text and grows with [`Paint::text`]: the
//! window is `CLIENT` grown ([`crate::theme::TextUnits::size`]). In a client
//! cut shorter than that, the host fits [`Wizard::fit`]: the rule, band and
//! buttons keep to the client's bottom, the header or the exterior title stays
//! at the top, and the body scrolls between them.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{self, Control, Form, Item};
use crate::controls::formscroll::FormScroll;
use crate::look::Paint;
use crate::look::widgets::{dialog_banded, draw_dialog_band};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::Color;
use accesskit::{NodeId, Role};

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
        let top = match style {
            Style::Exterior { .. } => EXTERIOR_BODY.y,
            Style::Interior { .. } => HEADER_H + 2,
        };
        let fit =
            FormScroll::new(&[BACK, NEXT, CANCEL], |_, _| CLIENT).inset(top, BUTTON_Y - RULE_Y);
        Wizard {
            style,
            form,
            last,
            fit,
        }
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
        let back = self.form.item(BACK).map_or(BUTTON_Y, |it| it.rect.y);
        back - (BUTTON_Y - RULE_Y)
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
    let cw = len(CLIENT.0);
    let rule_y = len(w.rule_y());
    c.fill_rect(c.bounds(), cs.button_face);
    let banded = draw_dialog_band(c, p, Rect::new(0, 0, cw, len(CLIENT.1)), rule_y);
    match &w.style {
        Style::Exterior { title } => {
            let panel_w = len(PANEL_W);
            c.fill_rect(Rect::new(panel_w, 0, cw - panel_w, rule_y), cs.window);
            c.dither_rect_t(Rect::new(0, 0, panel_w, rule_y), PANEL_NAVY, PANEL_BLACK, s);
            let title_px = u.px(EXT_TITLE_PX) * s as u32;
            let line_h = title_px as i32 + len(4);
            let x = len(EXT_TITLE_AT.0);
            let tr = Rect::new(x, len(EXT_TITLE_AT.1), cw - x - len(8), line_h);
            for (i, line) in crate::text::wrap_bold(text, title, tr.width, title_px, true)
                .iter()
                .enumerate()
            {
                let lr = Rect::new(tr.x, tr.y + i as i32 * line_h, tr.width, line_h);
                let lr = text.ink_box(lr, line, true, title_px, 1);
                text.draw(c, lr, line, true, cs.window_text, Align::Left, title_px);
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
            for (r, line, bold) in [(title_r, title, true), (subtitle_r, subtitle, false)] {
                let r = text.line_box(r.scaled(s), bold, px);
                text.draw(c, r, line, bold, cs.window_text, Align::Left, px);
            }
            if let Some(icon) = icon {
                c.blit_over(len(ICON_AT.0), len(ICON_AT.1), icon);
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
            Style::Exterior { title } => {
                let r = u.rect(Rect::new(
                    EXT_TITLE_AT.0,
                    EXT_TITLE_AT.1,
                    cw - EXT_TITLE_AT.0 - 8,
                    EXTERIOR_BODY.y - EXT_TITLE_AT.1,
                ));
                let mut n = access::label(r, title, true);
                n.set_role(Role::Heading);
                tree.push(parent, "title", n);
            }
            Style::Interior {
                title, subtitle, ..
            } => {
                let (title_r, subtitle_r) = interior_text(u);
                let mut n = access::label(title_r, title, true);
                n.set_role(Role::Heading);
                tree.push(parent, "title", n);
                tree.push(
                    parent,
                    "subtitle",
                    access::label(subtitle_r, subtitle, true),
                );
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
    use crate::theme::{FontConfig, Theme};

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

    #[test]
    #[ignore]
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
}
