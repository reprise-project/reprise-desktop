use super::{
    CANCEL_DY, CLIENT, FIELD_BUTTON_GAP, FIELD_BUTTON_LEAST, FIELD_X, FILENAME_H, FILENAME_Y,
    FILETYPE_H, FILETYPE_Y, FileDlg, GAP_COL, GRIP, LABEL_DY, LOOKIN_H, LOOKIN_ICON_GAP,
    LOOKIN_ICON_PX, LOOKIN_ICON_X, LOOKIN_LABEL_X, LOOKIN_X, LOOKIN_Y, Labels, Layout, MARGIN,
    PLACES_H, ROW_LABEL_X, SAVEIN_LABEL_X, SHELL_H, SHELL_LEAST_W, SHELL_X, SHELL_Y, TOOLBAR_GAP,
    TOOLBAR_MARGIN, TOOLBAR_VIEWS, TOOLBAR_Y, cancel_label, filename_label, filetype_label,
    key_around, lookin_label, rows, views_items,
};
use crate::classic::widgets::{self, BUTTON_H, BUTTON_W};
use crate::controls::combo;
use crate::controls::form;
use crate::controls::menu::{ContextBitmaps, MenuItem, MenuLayout, MenuStyle};
use crate::controls::metrics::ControlMetrics;
use crate::controls::placesbar;
use crate::controls::shellview;
use crate::controls::toolbar;
use crate::raster::Rect;
use crate::text::{TextRenderer, access_key, split_mnemonic};
use crate::theme::{TextUnits, line_growth};
use std::borrow::Cow;
use std::rc::Rc;

/// Moves `lay`'s open list and its scroll bar so the list's corner is at `to`.
fn move_list(lay: &mut combo::Layout, to: (i32, i32)) {
    let (dx, dy) = (to.0 - lay.list.x, to.1 - lay.list.y);
    lay.list.x += dx;
    lay.list.y += dy;
    if let Some(sb) = &mut lay.scrollbar {
        sb.x += dx;
        sb.y += dy;
    }
}

impl FileDlg {
    /// File name's text area in `r`, in logical px.
    pub(super) fn name_inner(&self, text: &TextRenderer, px: u32, r: Rect) -> Rect {
        let lay = self.layout(text, px, r, &self.drawn.0.get());
        lay.filename.inset(widgets::FIELD_PAD)
    }

    /// The places bar's rect when the dialog lays out in client `r`: wider by its scrollbar while
    /// it scrolls, and empty in a client too narrow for it beside a view of [`SHELL_LEAST_W`].
    pub(super) fn places_rect(&self, r: Rect, cm: &ControlMetrics) -> Rect {
        let dy = self.grow(r, cm);
        let client_w = r.width;
        let r = rows(r, cm);
        let u = |v: i32| cm.text.len(v);
        let h = u(SHELL_Y + PLACES_H) - u(SHELL_Y) + dy;
        let w = u(MARGIN + placesbar::WIDTH) - u(MARGIN)
            + match placesbar::scrolls(&self.places, h, cm) {
                true => cm.scroll,
                false => 0,
            };
        let least = u(MARGIN) + w + u(GAP_COL + SHELL_LEAST_W + MARGIN);
        match client_w < least {
            true => Rect::new(r.x, r.y + u(SHELL_Y), 0, 0),
            false => Rect::new(r.x + u(MARGIN), r.y + u(SHELL_Y), w, h),
        }
    }

    /// How far right of their places at 100% the view and the rows sit: by the places bar's
    /// scrollbar, or back over the room of a bar that is not shown.
    pub(super) fn places_shift(&self, r: Rect, cm: &ControlMetrics) -> i32 {
        let u = |v: i32| cm.text.len(v);
        match self.places_rect(r, cm).width {
            0 => u(MARGIN) - u(SHELL_X),
            w => w - (u(MARGIN + placesbar::WIDTH) - u(MARGIN)),
        }
    }

    /// How far the rows run short of their opening width in a client `client_w` wide with
    /// everything beside the places bar moved by `shift`.
    fn tight(client_w: i32, shift: i32, cm: &ControlMetrics) -> i32 {
        (cm.text.len(CLIENT.0) + shift - client_w).max(0)
    }

    /// The gap before the buttons: it gives way before the fields do.
    fn field_gap(tight: i32, cm: &ControlMetrics) -> i32 {
        let u = |v: i32| cm.text.len(v);
        (u(FIELD_BUTTON_GAP) - tight).max(u(FIELD_BUTTON_LEAST))
    }

    /// Lays the extra rows, which a host set out for the opening width, out for the client as it
    /// is: in a narrower one an item ends with the fields, or at the margin if it ran past them.
    pub(super) fn fit_extra(&mut self) {
        let cm = (self.drawn.3.borrow().controls_at_100()).grown(self.text);
        let u = |v: i32| cm.text.len(v);
        let r = Rect::new(0, 0, self.size.0, self.size.1);
        let fields = FIELD_X + super::field_w(CLIENT.0);
        let (fields_end, end) = match self.glass() {
            true => (None, Some(self.chrome_extra_end(r, &cm))),
            false => {
                let tight = Self::tight(r.width, self.places_shift(r, &cm), &cm);
                let given = u(FIELD_BUTTON_GAP) - Self::field_gap(tight, &cm);
                (
                    (tight > given).then(|| u(fields) - (tight - given)),
                    (tight > 0).then(|| u(CLIENT.0 - MARGIN) - tight),
                )
            }
        };
        let Some((form, _)) = &mut self.extra else {
            return;
        };
        for (it, &full) in form.items.iter_mut().zip(&self.extra_widths) {
            let x = it.rect.x;
            let end = if x + full <= fields { fields_end } else { None }.or(end);
            it.rect.width = match end {
                Some(end) => (0..=full).rev().find(|w| u(x + w) <= end).unwrap_or(0),
                None => full,
            };
        }
    }

    pub(super) fn layout(
        &self,
        text: &TextRenderer,
        px: u32,
        r: Rect,
        cm: &ControlMetrics,
    ) -> Layout {
        self.drawn.2.measure(&self.shell, text, px);
        if self.glass() {
            return self.chrome_layout(text, px, r, cm);
        }
        let client = r;
        let dy = self.grow(r, cm);
        let places = self.places_rect(client, cm);
        let shift = self.places_shift(client, cm);
        let tight = Self::tight(r.width, shift, cm);
        let r = rows(r, cm);
        // 100% lengths at the text size.
        let u = |v: i32| cm.text.len(v);
        // A label's box grows with its line and stays centred where it sat at 100%.
        let grow = line_growth(px) - line_growth(cm.text.base_px(px));
        let label_h = px as i32 + 2 + grow;
        let label_dy = u(LABEL_DY) - grow / 2;
        let lookin_label_w =
            text.measure(&split_mnemonic(&lookin_label(self.saves())).0, false, px);
        let lookin_label_x = match self.saves() {
            true => SAVEIN_LABEL_X,
            false => LOOKIN_LABEL_X,
        };
        let lookin_label = Rect::new(
            r.x + (u(lookin_label_x) + shift).max(u(MARGIN)),
            r.y + u(LOOKIN_Y) + label_dy - 1,
            lookin_label_w,
            label_h,
        );
        let lookin_h = u(LOOKIN_H);
        let toolbar_h = toolbar::height(false, cm);
        let toolbar_y = r.y + u(TOOLBAR_Y) + (lookin_h - toolbar_h) / 2;

        // An item's width does not depend on the rect, so one pass at x 0
        // gives the natural width, and the rects shift into place after it.
        let mut toolbar_rects = toolbar::layout(
            &self.toolbar,
            text,
            px,
            Rect::new(0, toolbar_y, 0, toolbar_h),
            cm,
        );
        let toolbar_w = toolbar_rects.last().map_or(0, |b| b.right());
        let toolbar_margin = (u(TOOLBAR_MARGIN) - tight).max(u(MARGIN));
        let toolbar_x = r.right() - toolbar_margin - toolbar_w;
        for b in &mut toolbar_rects {
            b.x += toolbar_x;
        }
        let toolbar = Rect::new(toolbar_x, toolbar_y, toolbar_w, toolbar_h);

        let lookin_x = match places.width {
            0 => lookin_label.right() + u(GAP_COL),
            _ => r.x + u(LOOKIN_X) + shift,
        };
        let lookin_w = (toolbar_x - u(TOOLBAR_GAP) - lookin_x).max(0);
        let lookin_field = Rect::new(lookin_x, r.y + u(LOOKIN_Y), lookin_w, lookin_h);
        let list_right = client.right() - u(MARGIN);
        let mut lookin = combo::layout(&self.lookin, lookin_field, cm);
        move_list(&mut lookin, (lookin_field.x, lookin_field.bottom()));
        combo::widen_list(&self.lookin, &mut lookin, text, px, list_right);
        if let Some(at) = self.lookin.list_at {
            move_list(&mut lookin, at);
        }
        if self.crumb_icon().is_some() {
            let shift = u(LOOKIN_ICON_X + LOOKIN_ICON_PX + LOOKIN_ICON_GAP) - 2;
            lookin.text.x += shift;
            lookin.text.width -= shift;
            lookin.highlight.x += shift;
            lookin.highlight.width -= shift;
        }

        let places_rects = placesbar::layout(&self.places, places, cm);

        let label_w = text
            .measure(
                &split_mnemonic(&filename_label(self.fields.mode)).0,
                false,
                px,
            )
            .max(text.measure(&split_mnemonic(&filetype_label()).0, false, px));
        let field_x = r.x + u(FIELD_X) + shift;
        // Accept and Cancel share a width, grown past 75 px for a label that needs it.
        let label_need = [&*self.accept_label(), &*cancel_label()]
            .map(|l| text.measure(&split_mnemonic(l).0, false, px) + u(6));
        let button_w = label_need.into_iter().fold(u(BUTTON_W), i32::max);
        let button_h = u(BUTTON_H);
        let accept_x = r.right() - u(MARGIN) - button_w;
        let field_w = (accept_x - Self::field_gap(tight, cm) - field_x).max(0);

        let filename_y = r.y + dy + u(FILENAME_Y);
        let filename_label = Rect::new(
            r.x + u(ROW_LABEL_X) + shift,
            filename_y + label_dy,
            label_w,
            label_h,
        );
        let filename = Rect::new(field_x, filename_y, field_w, u(FILENAME_H));
        let accept = Rect::new(accept_x, filename_y, button_w, button_h);

        // This label sits 2 px higher against its field than the other
        // two (its baseline 13 px below the field's top).
        let filetype_y = r.y + dy + u(FILETYPE_Y);
        let filetype_label = Rect::new(
            r.x + u(ROW_LABEL_X) + shift,
            filetype_y + label_dy - 2,
            label_w,
            label_h,
        );
        let filetype_field = Rect::new(field_x, filetype_y, field_w, u(FILETYPE_H));
        let filetype = self.filetype_layout(filetype_field, client, text, px, cm);
        let cancel = Rect::new(accept_x, filetype_y + CANCEL_DY, button_w, button_h);

        let views = self.views_open.then(|| {
            let anchor = toolbar_rects[TOOLBAR_VIEWS];
            let menu = self.views_menu(text, px, r.width, cm.text);
            let (x, y) = self.views_at.unwrap_or((anchor.x, anchor.bottom()));
            (Rect::new(x, y, menu.width, menu.height), menu)
        });

        let shell = self.shell_layout(client, cm);

        Layout {
            lookin_label,
            lookin,
            toolbar,
            toolbar_rects,
            places,
            places_rects,
            filename_label,
            filename,
            accept,
            filetype_label,
            filetype,
            cancel,
            views,
            shell,
            grip: grip(client),
            chrome: None,
        }
    }

    /// Files of type's layout in `field`. Its list hangs under the field, where a host showing it
    /// on a popup puts it ([`super::Popped`]). The row sits near the client's bottom edge, and a
    /// list the dialog draws itself past it could not be clicked: that one opens above the field.
    pub(super) fn filetype_layout(
        &self,
        field: Rect,
        client: Rect,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
    ) -> combo::Layout {
        let list_right = client.right() - cm.text.len(MARGIN);
        let mut filetype = combo::layout(&self.filetype, field, cm);
        move_list(&mut filetype, (field.x, field.bottom()));
        combo::widen_list(&self.filetype, &mut filetype, text, px, list_right);
        if !self.hosted && filetype.list.bottom() > client.bottom() {
            let to = (filetype.list.x, filetype.field.y - filetype.list.height);
            move_list(&mut filetype, to);
        }
        if let Some(at) = self.filetype.list_at {
            move_list(&mut filetype, at);
        }
        filetype
    }

    pub(super) fn shell_layout(&self, r: Rect, cm: &ControlMetrics) -> Rc<shellview::Layout> {
        if self.glass() {
            return self
                .drawn
                .2
                .get(&self.shell, self.chrome_frame(r, cm).view, cm);
        }
        let dy = self.grow(r, cm);
        let shift = self.places_shift(r, cm);
        let r = rows(r, cm);
        let u = |v: i32| cm.text.len(v);
        let shell_x = u(SHELL_X) + shift;
        let shell_w = (r.width - shell_x - u(MARGIN)).max(0);
        let shell_h = u(SHELL_Y + SHELL_H) - u(SHELL_Y) + dy;
        let shell = Rect::new(r.x + shell_x, r.y + u(SHELL_Y), shell_w, shell_h);
        self.drawn.2.get(&self.shell, shell, cm)
    }

    pub(super) fn views_menu_items(&self) -> Vec<MenuItem> {
        views_items()
            .iter()
            .map(|(label, mode)| {
                MenuItem::entry(label)
                    .radio(true)
                    .checked(*mode == self.shell.mode)
            })
            .collect()
    }

    fn views_menu(&self, text: &TextRenderer, px: u32, max_width: i32, u: TextUnits) -> MenuLayout {
        let items = self.views_menu_items();
        let theme = self.menu_theme(u);
        let style =
            MenuStyle::context(&theme, ContextBitmaps::None).fit(text, &items, px, max_width);
        MenuLayout::compute_styled(&style, &items, usize::MAX)
    }

    /// The labels and the accept button with their access keys. The caller's keys (the extra
    /// rows' and the accept button's own) win; each label keeps its letter unless one of those
    /// takes it, then moves to its first free one, and a keyless accept button takes its first
    /// letter left free.
    pub(super) fn labels(&self) -> Labels<'_> {
        let mut taken: Vec<char> = (self.extra.iter())
            .flat_map(|(f, _)| f.items.iter().filter_map(form::Item::mnemonic))
            .collect();
        let accept = &self.fields.accept_label;
        taken.extend(access_key(accept));
        let mut keyed = |label: String| {
            let label = key_around(label, &taken);
            taken.extend(access_key(&label));
            label
        };
        let (lookin, filename, filetype) = (
            keyed(lookin_label(self.saves())),
            keyed(filename_label(self.fields.mode)),
            keyed(filetype_label()),
        );
        Labels {
            lookin,
            filename,
            filetype,
            accept: match access_key(accept) {
                Some(_) => accept.into(),
                None => key_around(accept, &taken),
            },
        }
    }

    pub(super) fn accept_label(&self) -> Cow<'_, str> {
        self.labels().accept
    }
}

/// The size grip's square in client `r`'s lower right corner.
pub(super) fn grip(r: Rect) -> Rect {
    Rect::new(r.right() - GRIP, r.bottom() - GRIP, GRIP, GRIP)
}
