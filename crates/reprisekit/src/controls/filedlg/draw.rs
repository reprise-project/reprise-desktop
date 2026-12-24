use super::{CLIENT, FileDlg, Focus, MARGIN, cancel_label, lookin_icon};
use crate::classic::widgets::edit_first_visible;
use crate::controls::combo;
use crate::controls::form;
use crate::controls::pathcomplete;
use crate::controls::placesbar;
use crate::controls::shellview;
use crate::controls::toolbar;
use crate::look::Paint;
use crate::look::widgets::item;
use crate::look::widgets::{
    draw_button, draw_edit_field, draw_edit_text, draw_edit_text_dropping, draw_label,
};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::text::{Align, TextRenderer};
use crate::textedit::Caret;
use crate::theme::Theme;

/// The narrowest a field reads at 100% text, for [`FileDlg::overflows`].
const FIELD_LEAST: i32 = 60;

impl FileDlg {
    /// Draws the client area into `r`; the title bar is the host's chrome.
    pub fn draw(&self, c: &mut Canvas, text: &TextRenderer, p: &Paint, r: Rect, px: u32) {
        self.drawn_with(p);
        self.drawn.6.set(c.scale() * p.s.max(1));
        let lay = self.layout(text, px, r, &self.drawn.0.get());
        match lay.chrome {
            Some(_) => self.draw_chrome(c, text, p, r, &lay, px),
            None => self.draw_places_and_view(c, text, p, &lay, r, px),
        }
        self.draw_band_rows(c, text, p, &lay, r, px);
    }

    /// Look in, the toolbar, the places bar and the view, over the dialog's face.
    fn draw_places_and_view(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        p: &Paint,
        lay: &super::Layout,
        r: Rect,
        px: u32,
    ) {
        let Paint { cs, s, .. } = *p;
        let labels = self.labels();
        c.fill_rect(r.scaled(s), cs.button_face);
        draw_label(
            c,
            text,
            p,
            lay.lookin_label.scaled(s),
            &labels.lookin,
            cs.button_text,
            Align::Left,
            px,
        );
        combo::draw(
            c,
            text,
            p,
            &self.lookin,
            &lay.lookin,
            self.focus == Focus::LookIn,
            true,
            Caret::Unfocused,
            combo::ComboLit::IDLE,
            px,
        );
        if let Some(icon) = self.crumb_icon() {
            let slot = lookin_icon(lay.lookin.field, self.drawn.0.get().text).scaled(s);
            c.blit_over(
                slot.x + (slot.width - icon.width as i32).max(0) / 2,
                slot.y + (slot.height - icon.height as i32).max(0) / 2,
                icon,
            );
        }

        toolbar::draw(
            c,
            text,
            p,
            &self.toolbar,
            lay.toolbar,
            &lay.toolbar_rects,
            px,
        );
        if self.focus == Focus::ToolBar
            && let Some(r) = self.toolbar_stop().and_then(|i| lay.toolbar_rects.get(i))
        {
            toolbar::draw_focus(c, p, *r);
        }

        let ring = self.focus == Focus::Places;
        if !lay.places.is_empty() {
            placesbar::draw_focused(c, text, p, &self.places, lay.places, ring, px);
        }

        let shell = item::pane(p, self.focus == Focus::Shell);
        shellview::draw(c, text, &shell, &self.shell, &lay.shell, None, px);
    }

    /// File name, the type filter, the buttons and the extra rows, then whatever lies open over
    /// the dialog: lists, File name's completion, the menus.
    fn draw_band_rows(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        p: &Paint,
        lay: &super::Layout,
        r: Rect,
        px: u32,
    ) {
        let Paint { cs, s, .. } = *p;
        let labels = self.labels();
        // Under the buttons: Cancel's right end overlaps the grip's square.
        crate::look::widgets::draw_size_grip(c, p, lay.grip.scaled(s));
        draw_label(
            c,
            text,
            p,
            lay.filename_label.scaled(s),
            &labels.filename,
            cs.button_text,
            Align::Left,
            px,
        );
        // Its frame shows the focus; the field tracks no pointer.
        let focused = self.focus == Focus::FileName;
        let inner = draw_edit_field(
            c,
            p,
            lay.filename.scaled(s),
            cs.window,
            focused,
            Interaction::Idle,
        );
        let first = match self.name_drop {
            Some((_, first)) => first.min(self.filename.text().len()),
            None if focused => {
                edit_first_visible(text, &self.filename, inner.width, px, self.name_first())
            }
            None => 0,
        };
        self.drawn.8.set(first);
        let caret = Caret::new(self.focus == Focus::FileName, c.caret_on());
        match self.name_drop {
            Some((x, _)) => {
                let at = self.name_index_at(text, px, first, x * s - inner.x);
                let name = &self.filename;
                draw_edit_text_dropping(c, text, name, inner, px, p, caret, first, at);
            }
            None => draw_edit_text(c, text, &self.filename, inner, px, p, caret, first),
        }
        draw_button(
            c,
            text,
            p,
            lay.accept.scaled(s),
            &labels.accept,
            true,
            Interaction::Idle,
            true,
            self.focus == Focus::Accept,
            px,
        );

        if self.has_types() && lay.chrome.is_none() {
            draw_label(
                c,
                text,
                p,
                lay.filetype_label.scaled(s),
                &labels.filetype,
                cs.button_text,
                Align::Left,
                px,
            );
        }
        if self.has_types() {
            combo::draw(
                c,
                text,
                p,
                &self.filetype,
                &lay.filetype,
                self.focus == Focus::FileType,
                true,
                Caret::Unfocused,
                combo::ComboLit::IDLE,
                px,
            );
        }
        draw_button(
            c,
            text,
            p,
            lay.cancel.scaled(s),
            &cancel_label(),
            false,
            Interaction::Idle,
            true,
            self.focus == Focus::Cancel,
            px,
        );

        if let Some((f, _)) = &self.extra {
            let mut shifted = f.placed_at(self.extra_origin(r));
            shifted.caret = c.caret_on();
            if self.focus != Focus::Extra {
                shifted.set_focus(None);
            }
            form::draw(c, text, p, &shifted, true, px);
            f.note_draw(&shifted);
        }
        if self.lookin.open.is_some() && !self.hosted && lay.chrome.is_none() {
            combo::draw_list(
                c,
                text,
                p,
                &self.lookin.items,
                self.lookin.open,
                self.lookin.top,
                self.lookin.rows,
                lay.lookin.list,
                lay.lookin.scrollbar,
                None,
                px,
            );
        }
        if self.filetype.open.is_some() && !self.hosted {
            combo::draw_list(
                c,
                text,
                p,
                &self.filetype.items,
                self.filetype.open,
                self.filetype.top,
                self.filetype.rows,
                lay.filetype.list,
                lay.filetype.scrollbar,
                None,
                px,
            );
        }

        if let Some(ch) = &lay.chrome {
            self.draw_chrome_lists(c, text, p, ch, px);
        }
        let complete = self.completion_layout(lay, Some(r));
        pathcomplete::draw_owned(&self.complete, c, text, p, &complete, px);

        let underline = p.access_keys || self.context.as_ref().is_some_and(|m| m.keys);
        for l in self.context_levels(text, px, r, self.drawn.0.get().text) {
            if self.hosted {
                break;
            }
            crate::controls::menu::draw_menu_at(
                c,
                (l.rect.x * s, l.rect.y * s),
                &Theme::for_draw(p, px),
                text,
                &l.layout.scaled(s),
                &l.items,
                l.hot,
                "",
                underline,
            );
        }
        if let Some((at, menu)) = lay.views.as_ref().filter(|_| !self.hosted) {
            crate::controls::menu::draw_menu_at(
                c,
                (at.x * s, at.y * s),
                &Theme::for_draw(p, px),
                text,
                &menu.scaled(s),
                &self.views_menu_items(),
                None,
                "",
                false,
            );
        }
    }

    /// The texts that run past their boxes in the client at its size with text at `px`, as the
    /// last [`FileDlg::draw`] or [`FileDlg::drawn_with`] laid it out, by name and how many px
    /// over, for an audit: a label into its field, a button's label to its sides less 3 px
    /// each, a place's lines past its tile, a part outside the client or over the next, a field too
    /// narrow to read, and the extra rows' [`form::Form::overflows`] and any of them past the
    /// client's right margin or its bottom. The combos' values and rows, the places'
    /// lines and the extra check boxes' labels end in an ellipsis where they run out of room.
    pub fn overflows(&self, text: &TextRenderer, px: u32) -> Vec<(&'static str, i32)> {
        let cm = self.drawn.0.get();
        let u = cm.text;
        let client = Rect::new(0, 0, self.size.0, self.size.1);
        let lay = self.layout(text, px, client, &cm);
        let width = |s: &str| text.measure(&crate::text::split_mnemonic(s).0, false, px);
        let mut over = Vec::new();
        let mut put = |name: &'static str, by: i32| {
            if by > 0 {
                over.push((name, by));
            }
        };
        let chrome = lay.chrome.is_some();
        // The view's frame lies under the client's edges under the chrome.
        let view = match &lay.chrome {
            Some(ch) => ch.frame.content,
            None => lay.shell.frame,
        };
        let mut placed = vec![
            ("view in client", view),
            ("file name in client", lay.filename),
            ("accept in client", lay.accept),
            ("cancel in client", lay.cancel),
        ];
        if !chrome {
            placed.extend([
                ("look in in client", lay.lookin.field),
                ("toolbar in client", lay.toolbar),
                ("places in client", lay.places),
            ]);
            put("toolbar", lay.lookin.field.right() - lay.toolbar.x);
            put("view beside places", lay.places.right() - view.x);
            put("look in field", u.len(FIELD_LEAST) - lay.lookin.field.width);
            put(
                "accept over the fields",
                lay.filename.right() - lay.accept.x,
            );
        }
        if self.has_types() {
            placed.push(("files of type in client", lay.filetype.field));
            put(
                "files of type field",
                u.len(FIELD_LEAST) - lay.filetype.field.width,
            );
        }
        for (name, r) in placed {
            put(name, (r.right() - client.right()).max(-r.x));
            put(name, r.bottom() - client.bottom());
        }
        put("file name field", u.len(FIELD_LEAST) - lay.filename.width);
        if !chrome {
            put(
                "look in label",
                lay.lookin_label.right() - lay.lookin.field.x,
            );
        }
        put(
            "file name label",
            lay.filename_label.right() - lay.filename.x,
        );
        if self.has_types() && !chrome {
            put(
                "files of type label",
                lay.filetype_label.right() - lay.filetype.field.x,
            );
        }
        let button = |label: &str, r: Rect| width(label) - (r.width - u.len(6));
        put("accept", button(&self.accept_label(), lay.accept));
        put("cancel", button(&cancel_label(), lay.cancel));
        if !chrome {
            put(
                "places",
                placesbar::overflow(&self.places, text, lay.places, &cm, px),
            );
        }
        if let Some((f, _)) = &self.extra {
            let mut f = f.clone();
            f.origin = (0, 0);
            // The rows are laid out at 100% from the client's opening width.
            let right = match chrome {
                true => lay.cancel.right() - self.extra_origin(client).0,
                false => {
                    u.len(CLIENT.0 - MARGIN) + client.width
                        - u.len(CLIENT.0)
                        - self.places_shift(client, &cm)
                }
            };
            let end = |id: &str| {
                let it = f.item(id)?;
                let r = f.rect(id)?;
                Some(match &it.control {
                    form::Control::Check { label, .. } => {
                        (r.x + cm.check_label + width(label)).min(r.right())
                    }
                    _ => r.right(),
                })
            };
            for (id, by) in f.overflows(text, px) {
                // A combo or check box that fills the room ellipsizes what is still wider.
                let cuts = matches!(
                    f.item(id).map(|it| &it.control),
                    Some(form::Control::Combo(_) | form::Control::Check { .. })
                );
                if !(cuts && f.rect(id).is_some_and(|r| r.right() >= right)) {
                    over.push((id, by));
                }
            }
            let bottom = client.bottom() - self.extra_origin(client).1;
            for it in &f.items {
                let below = f.rect(it.id).map(|r| r.bottom() - bottom);
                for by in [end(it.id).map(|e| e - right), below].into_iter().flatten() {
                    if by > 0 {
                        over.push((it.id, by));
                    }
                }
            }
        }
        over
    }

    /// Lays the dialog out with `p`'s look and text size from here on, as [`FileDlg::draw`]
    /// does: for `hit`, `access` and [`FileDlg::overflows`] before a draw.
    pub fn drawn_with(&self, p: &Paint) {
        self.drawn.0.set(p.look.controls_at_100().grown(p.text));
        self.drawn.1.set(p.look.lights_pointer());
        self.drawn.3.replace(p.look.clone());
        self.drawn.4.set(super::chrome::takes_chrome(p.look));
        if let Some((f, _)) = &self.extra {
            f.drawn_with(p);
        }
    }
}
