//! A sheet with a journal's last lines, newest at the bottom, over Refresh and Close. One read of
//! the journal runs at a time.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, CLOSE, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::multiedit::{MultiEdit, Pos};
use reprisekit::raster::Rect;

use crate::keys::dialog_input;
use crate::{Child, Ctx, Event, WinId};

const CLIENT: (i32, i32) = (600, 400);
const MARGIN: i32 = 8;
const GAP: i32 = 6;
const TEXT: &str = "text";
const REFRESH: &str = "refresh";

pub struct LogSheet {
    pub form: Form,
    title: String,
    /// The text while a read runs.
    wait: String,
    reading: bool,
    is_12h: bool,
}

pub enum Outcome {
    None,
    Redraw,
    /// The host reads the journal again and hands it to [`LogSheet::show`].
    Refresh,
    Close,
}

impl LogSheet {
    /// `refresh` is the button's label. The host has a read running.
    pub fn new(title: String, refresh: &str, wait: String, is_12h: bool) -> LogSheet {
        let items = vec![
            Item::memo(TEXT, Rect::default(), "", true).read_only().named(title.clone()),
            Item::push_button(REFRESH, 0, 0, refresh),
            Item::push_button(CLOSE, 0, 0, &reprisekit::kit_tr!("close")).default(),
        ];
        let mut form = Form::new(items).fits(FormScroll::new(&[REFRESH, CLOSE], lay_out));
        lay_out(&mut form, CLIENT);
        let mut l = LogSheet { form, title, wait, reading: false, is_12h };
        l.read();
        l
    }

    pub fn child(&self, id: WinId, ctx: &Ctx) -> Child {
        Child::sheet(id, self.title.clone(), ctx.form_units().size(CLIENT))
    }

    pub fn reading(&self) -> bool {
        self.reading
    }

    fn read(&mut self) {
        self.reading = true;
        self.put(&self.wait.clone());
    }

    /// The journal as `journalctl --output=json` writes it, or a sentence that says why there is
    /// none; `none` stands for a journal without lines.
    pub fn show(&mut self, read: Result<String, String>, none: &str) {
        self.reading = false;
        let text = match read.map(|json| reprisefs::journal::lines(&json, self.is_12h)) {
            Ok(t) if t.trim().is_empty() => none.to_string(),
            Ok(t) => t.trim_end().to_string(),
            Err(why) => why,
        };
        self.put(&text);
    }

    fn put(&mut self, text: &str) {
        if let Some(Control::Memo(m)) = self.form.control_mut(TEXT) {
            m.edit = MultiEdit::new(text);
            m.edit.set_read_only(true);
            m.edit.place(Pos { line: usize::MAX, col: 0 }, false);
        }
    }

    pub fn event(&mut self, ev: &Event, ctx: &Ctx) -> Outcome {
        match dialog_input(&mut self.form, ev, ctx) {
            form::Event::Pressed(REFRESH) if self.reading => Outcome::None,
            form::Event::Pressed(REFRESH) => {
                self.read();
                Outcome::Refresh
            }
            form::Event::Pressed(CLOSE) | form::Event::Default | form::Event::Cancel => {
                Outcome::Close
            }
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

/// The text takes what the buttons leave of the client, which a small screen cuts short.
fn lay_out(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let (w, h) = (CLIENT.0.min(room.0), CLIENT.1.min(room.1));
    let (y, close) = (h - MARGIN - BUTTON_H, w - MARGIN - BUTTON_W);
    let button = |x| Rect::new(x, y, BUTTON_W, BUTTON_H);
    for (id, r) in [
        (TEXT, Rect::new(MARGIN, MARGIN, w - 2 * MARGIN, y - 2 * MARGIN)),
        (REFRESH, button(close - GAP - BUTTON_W)),
        (CLOSE, button(close)),
    ] {
        if let Some(it) = form.item_mut(id) {
            it.rect = r;
        }
    }
    (w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::interface::Interface;
    use reprisekit::interfaces::small_room;
    use reprisekit::theme::Theme;

    #[test]
    fn refresh_and_close_show_under_the_text_in_a_client_cut_short() {
        const ROOM: (i32, i32) = small_room(Interface::Glass);
        for text in [125, 150, 200] {
            let mut ctx = crate::tests::test_ctx(Theme::default()).with_text_size(text);
            let mut l = LogSheet::new("Log".into(), "Refresh", "Reading...".into(), false);
            let (w, h) = l.child(crate::MAIN, &ctx).size;
            ctx.size = (w.min(ROOM.0), h.min(ROOM.1));
            assert_ne!(ctx.size.1, h, "a client cut short at {text}%");
            let mut fit = l.form.fit.take().expect("its scroll");
            crate::formscroll::refit(&mut fit, &mut l.form, &ctx);
            let [memo, refresh, close] = [TEXT, REFRESH, CLOSE].map(|id| l.form.rect(id).unwrap());
            assert!(memo.height > 0 && memo.bottom() <= refresh.y, "{memo:?} at {text}%");
            assert!(refresh.right() <= close.x, "{refresh:?} {close:?} at {text}%");
            assert!(close.right() <= ctx.size.0 && close.bottom() <= ctx.size.1, "{close:?}");
        }
    }
}
