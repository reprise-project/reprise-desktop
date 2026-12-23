use crate::controls::form;
use crate::controls::hosted::{Hosted, Spot};
use crate::controls::{addressbar, navrow, pagelist, searchfield, tabstrip};
use crate::look::Paint;
use crate::look::widgets::{draw_dialog_band, draw_page, group_label_ink, page};
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::textedit::Caret;

use super::{Nav, PropSheet};

/// How far the side pane reaches past the page list, into the gap before the page.
const PANE_PAST: i32 = 3;
/// The heading's indent from the page's edge, where a page's group boxes start.
pub(super) const HEADING_IN: i32 = 14;

/// Draw the sheet onto a canvas already filled with face: the page, the tabs (or
/// the search field, the list and the open page's name, over the band the buttons sit in under a
/// look with one, under the nav row while it is on), then the open page's controls and buttons.
/// While the list's keys rest on a link, its name heads a page that holds a line saying Enter
/// starts it, and the buttons.
pub fn draw(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    sheet: &PropSheet,
    cues: bool,
    px: u32,
) {
    let s = p.s;
    // The list's scrollbar is the look's width, which the layout reads from the
    // open page: keep the look on every page so a page opened next lays the list
    // out as drawn.
    for page in &sheet.pages {
        page.drawn_with(p);
    }
    sheet.open().lay_out_notes(text, s, px);
    let l = sheet.layout(text, px);
    let page = l.page.scaled(s);
    let mut client = Rect::new(0, 0, 0, 0);
    let p = &match sheet.nav {
        Nav::List(_) => {
            let (u, (ox, oy), (w, h)) = (sheet.units(), sheet.origin, sheet.shown());
            client = Rect::new(ox, oy, u.len(w), u.len(h)).scaled(s);
            draw_dialog_band(c, p, client, page.bottom())
        }
        Nav::Tabs => *p,
    };
    // A list sheet under a look with page inks is a settings page: the list stands in a side
    // pane and the page has no frame of its own.
    let inks = page::inks(p).filter(|_| sheet.is_list());
    if inks.is_none() {
        draw_page(c, p, page);
    }
    if let Some(lay) = &l.row {
        draw_row(c, text, p, sheet, lay, px);
    }
    let nav_text = text.dialog(sheet.font);
    let above_the_foot = Rect::new(client.x, client.y, client.width, page.bottom() - client.y);
    match (&sheet.nav, &l.list) {
        (Nav::List(_), Some(_)) if !sheet.search_focused && !c.reaches(above_the_foot) => {}
        (Nav::List(list), Some(lay)) => {
            if inks.is_some() {
                let right = lay.frame.scaled(s).right() + PANE_PAST * s;
                let pane = Rect {
                    width: right - client.x,
                    ..above_the_foot
                };
                page::draw_pane(c, p, pane);
            }
            if let Some(field) = l.search {
                let focused = sheet.search_focused;
                let caret = Caret::new(focused, sheet.open().caret);
                searchfield::draw(c, nav_text, p, &sheet.row.search, field, focused, caret, px);
            }
            pagelist::draw(c, nav_text, p, list, &sheet.tabs, lay, cues, px);
            let resting = (sheet.resting_link()).and_then(|k| list.links.get(k));
            let name = match resting {
                Some(link) => Some(&link.name),
                None => sheet.tabs.labels.get(sheet.tabs.open),
            };
            if let Some(name) = name {
                let title = l.title.scaled(s);
                match &inks {
                    Some(inks) => {
                        // The heading is a third larger than the row it sits on: centred
                        // on it, it reaches as far above as below.
                        let (dx, dy) = (sheet.units().len(HEADING_IN) * s, title.height / 6 + s);
                        let (w, h) = (title.width - dx, title.height + 2 * dy);
                        let r = Rect::new(title.x + dx, title.y - dy, w, h);
                        page::draw_heading(c, nav_text, inks, r, name, px);
                    }
                    None => {
                        let ink = group_label_ink(p);
                        nav_text.draw(c, title, name, true, ink, Align::Left, px);
                    }
                }
            }
        }
        _ => tabstrip::draw(c, nav_text, p, &sheet.tabs, &l.tabs, l.page, cues, px),
    }
    let on = if inks.is_some() { *p } else { p.on_page(page) };
    if sheet.resting_link().is_some() {
        let (r, lines) = sheet.link_hint(nav_text, l.title, s, px);
        let line_h = r.height / lines.len().max(1) as i32;
        for (k, line) in lines.iter().enumerate() {
            let lr = Rect::new(r.x, r.y + k as i32 * line_h, r.width, line_h).scaled(s);
            nav_text.draw(c, lr, line, false, on.cs.button_text, Align::Left, px);
        }
        form::draw_only(c, text, &on, sheet.open(), cues, px, &super::kept_cleared);
        return;
    }
    form::draw(c, text, &on, sheet.open(), cues, px);
    sheet
        .scroll
        .draw(c, p, &sheet.view_frame(), &sheet.page_view(l.page));
}

/// The nav row over the frame's glass; the address's open lists come last
/// ([`draw_popups`]).
fn draw_row(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    sheet: &PropSheet,
    lay: &navrow::Layout,
    px: u32,
) {
    let focus = sheet.row_focus();
    let caret = Caret::new(focus.is_some(), sheet.open().caret);
    let (field, cm) = (sheet.address_field(), sheet.open().controls());
    // The sheet's `px` is at the paint's scale; the row takes it at scale 1.
    let px = px / p.s.max(1) as u32;
    navrow::draw(c, text, p, &sheet.row, lay, field, focus, caret, px, &cm);
}

pub fn draw_popups(c: &mut Canvas, text: &TextRenderer, p: &Paint, sheet: &PropSheet, px: u32) {
    let l = sheet.layout(text, px);
    let page = l.page.scaled(p.s);
    form::draw_popups(c, text, &p.on_page(page), sheet.open(), px);
    if let (Some(lay), Some(edit)) = (&l.row, sheet.address_field()) {
        let al = addressbar::field_layout(edit, lay.address, &sheet.open().controls());
        addressbar::draw_list(c, text, p, edit, &al, px);
    }
}

/// The open page's combo list or colour popup.
impl Hosted for PropSheet {
    fn spots(&self) -> Vec<Spot> {
        self.open().spots()
    }
    fn place(&mut self, level: usize, origin: (i32, i32)) {
        self.open_mut().place(level, origin);
    }
    fn shadow(&self, theme: &crate::theme::Theme) -> i32 {
        self.open().shadow(theme)
    }
    fn draw_level(
        &self,
        level: usize,
        c: &mut Canvas,
        by: (i32, i32),
        theme: &crate::theme::Theme,
        text: &TextRenderer,
    ) {
        self.open().draw_level(level, c, by, theme, text);
    }
    fn host(&mut self) {
        for page in &mut self.pages {
            page.host();
        }
    }
    fn dismiss(&mut self) {
        self.open_mut().dismiss();
    }
}
