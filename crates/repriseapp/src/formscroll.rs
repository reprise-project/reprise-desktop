//! The host side of a fixed form window that scrolls when its client is cut short ([`FormScroll`]):
//! the bars take their input before the form, and the scroll follows after it.

use reprisekit::controls::form::{self, Form};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::treeview::Path;

use crate::{
    App, BTN_LEFT, Ctx, DropForm, Event, Extended, PointerInput, Reader, ReaderForm, Reply, WinId,
};

/// The focused control and, in a tree, its selected row. Neither moves when only the scroll does.
pub type Focus = (Option<usize>, Option<Path>);

pub fn focus(form: &Form) -> Focus {
    let at = form.focus();
    let row = at.and_then(|i| match &form.items[i].control {
        form::Control::Tree(tv) => tv.selected.clone(),
        _ => None,
    });
    (at, row)
}

pub fn refit(fit: &mut FormScroll, form: &mut Form, ctx: &Ctx) {
    let forms = ctx.forms();
    form.drawn_with(&forms.paint());
    fit.fit(form, ctx.size, &ctx.text, forms.fonts.size_px);
    if !fit.scrolls(form) {
        form.follow_trees();
    }
}

/// [`refit`] when the client, text size or look changed. A host calls it before each event and
/// draw, so a new page fits on its first. True when it refit.
pub fn follow(fit: &mut FormScroll, form: &mut Form, ctx: &Ctx) -> bool {
    let stale = !fit.fitted_for(ctx.size, &ctx.forms().paint());
    if stale {
        refit(fit, form, ctx);
    }
    stale
}

/// A press on a bar, and the pointer while one holds it.
pub fn bar_input(fit: &mut FormScroll, form: &mut Form, ev: &Event) -> Option<Reply> {
    if !fit.scrolls(form) {
        return None;
    }
    let moved = match *ev {
        Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, .. })
            if fit.press(form, x, y) =>
        {
            true
        }
        Event::Pointer(PointerInput::Motion { x, y }) if fit.holding() => fit.motion(form, x, y),
        Event::Pointer(PointerInput::Release { button: BTN_LEFT, .. }) if fit.holding() => {
            fit.release()
        }
        _ => return None,
    };
    Some(Reply { redraw: moved, tick: fit.ticking(), ..Default::default() })
}

/// After the form took `ev`, [`focus`] having given `before`. A wheel the form left scrolls it. A
/// focus that moved (by a press: once released) and a key to a control scroll that into view.
pub fn after_input(
    fit: &mut FormScroll,
    form: &mut Form,
    ev: &Event,
    before: Focus,
    mut reply: Reply,
) -> Reply {
    if !fit.scrolls(form) {
        return reply;
    }
    let refocused = focus(form) != before;
    let whole = form.focus_part_px().is_some_and(|r| r.height <= fit.clip(form).height);
    reply.redraw |= match ev {
        Event::Pointer(PointerInput::Press { button, .. }) => {
            if *button == BTN_LEFT {
                fit.pressed(refocused);
            }
            false
        }
        // `Form::key` scrolled it.
        Event::Key(_) if fit.scrolls_buttons() => false,
        _ if refocused => fit.reveal_focus(form),
        // Enter and an access key answer the form, which may show an error elsewhere for it.
        Event::Key(k) if whole && !(k.is_enter() || k.mods.alt) => fit.reveal_focus(form),
        &Event::Pointer(PointerInput::Motion { x, y }) => fit.motion(form, x, y),
        Event::Pointer(PointerInput::Leave) => fit.leave(),
        &Event::Pointer(PointerInput::Scroll { rows, .. }) if !reply.draws() => {
            fit.wheel(form, rows)
        }
        Event::Tick if fit.ticking() => fit.tick(form, std::time::Instant::now()),
        Event::Pointer(PointerInput::Release { button: BTN_LEFT, .. }) => fit.released(form),
        _ => false,
    };
    reply.tick |= fit.ticking();
    reply
}

/// A reader's Focus or caret moves the keyboard as Tab would and scrolls it into view; its
/// ScrollIntoView scrolls a list's row in, or the form to the control the view hides.
pub fn reader(fit: Option<&mut FormScroll>, form: &mut Form, act: Reader, ctx: &Ctx) -> bool {
    let (px, text) = (form.units().px(ctx.base_px()), &ctx.text);
    match act {
        Reader::Reveal { at: (x, y), row, node, view } => {
            (!view && form.reveal(x, y, row, text, px) != form::Event::None)
                || fit.is_some_and(|f| f.show(form, node))
        }
        Reader::Focus((x, y)) => {
            let moved = form.focus_at(x, y, text, px) != form::Event::None;
            let shown = fit.is_some_and(|f| f.reveal_focus(form));
            moved || shown
        }
        Reader::Select { at, anchor, caret } => {
            let moved = form.select_at(at, (anchor, caret), text, px) != form::Event::None;
            let shown = fit.is_some_and(|f| f.reveal_focus(form));
            moved || shown
        }
    }
}

/// `f` on window `win`'s form with a scroll of its own ([`Form::fits`]), fitted to the client.
/// None for any other window.
fn fitted<A: Extended + ?Sized, T>(
    app: &mut A,
    win: WinId,
    ctx: &Ctx,
    f: impl FnOnce(&mut FormScroll, &mut Form) -> T,
) -> Option<T> {
    let Some(ReaderForm::Form(DropForm { form, .. })) = app.reader_form(win) else {
        return None;
    };
    form.with_fit(|fit, form| {
        follow(fit, form, ctx);
        f(fit, form)
    })
}

/// Fits window `win`'s form before it is drawn or read.
pub(crate) fn fit_window<A: Extended + ?Sized>(app: &mut A, win: WinId, ctx: &Ctx) {
    fitted(app, win, ctx, |_, _| ());
}

/// How much wider than it asks window `win` has to be for the bar down its form.
pub(crate) fn bar_room(app: &mut dyn App, win: WinId, ctx: &Ctx) -> i32 {
    fitted(app, win, ctx, |fit, form| fit.bar_room(form)).unwrap_or(0)
}

/// [`App::event`] with the scroll of the window's form around it.
pub(crate) fn event(app: &mut dyn App, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
    let bars =
        fitted(app, win, ctx, |fit, form| bar_input(fit, form, &ev).ok_or_else(|| focus(form)));
    let before = match bars {
        None => return app.event(win, ev, ctx),
        Some(Ok(reply)) => return reply,
        Some(Err(before)) => before,
    };
    let mut reply = app.event(win, ev.clone(), ctx);
    fitted(app, win, ctx, |fit, form| {
        reply = after_input(fit, form, &ev, before, std::mem::take(&mut reply));
    });
    reply
}

/// [`reader`] for window `win`'s form with a scroll of its own.
pub(crate) fn reader_fitted<A: Extended + ?Sized>(
    app: &mut A,
    win: WinId,
    act: Reader,
    ctx: &Ctx,
) -> Option<bool> {
    fitted(app, win, ctx, |fit, form| reader(Some(fit), form, act, ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BTN_RIGHT, Mods};
    use reprisekit::access::{Tree, accesskit};
    use reprisekit::controls::form::{Control, Item};
    use reprisekit::controls::listbox::ListBox;
    use reprisekit::raster::{Canvas, Rect, Scrolled};
    use reprisekit::text::TextRenderer;
    use reprisekit::textedit::keysym;
    use reprisekit::theme::Theme;

    const IDS: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "h"];

    /// Eight check boxes in a client a third their height, scrolled to the end.
    fn scrolled() -> (Form, FormScroll) {
        let items = (IDS.into_iter().zip(0..)).map(|(id, i)| Item::check(id, 9, 9 + 28 * i, id));
        cut_short(items.collect())
    }

    /// In a client 80 px high, scrolled to the end.
    fn cut_short(items: Vec<Item>) -> (Form, FormScroll) {
        let mut form = Form::new(items);
        let theme = Theme::default();
        form.drawn_with(&theme.paint());
        let mut fit = FormScroll::new(&[form::CLOSE], |_, _| (200, 241));
        let text = TextRenderer::load(&theme.fonts);
        fit.fit(&mut form, (200, 80), &text, theme.fonts.size_px);
        fit.wheel(&mut form, 100);
        (form, fit)
    }

    fn button(button: u32, press: bool) -> Event {
        Event::Pointer(match press {
            true => PointerInput::Press { x: 50, y: 40, button, time: 0, mods: Mods::default() },
            false => PointerInput::Release { x: 50, y: 40, button, mods: Mods::default() },
        })
    }

    /// The focus moves to `to` as the form takes `ev`.
    fn take(fit: &mut FormScroll, form: &mut Form, ev: Event, to: Option<&str>) -> bool {
        let before = focus(form);
        if let Some(id) = to {
            form.focus_id(id);
        }
        after_input(fit, form, &ev, before, Reply::default()).redraw
    }

    struct Sheet(Form);

    impl App for Sheet {
        fn title(&self) -> String {
            String::new()
        }
        fn app_id(&self) -> String {
            String::new()
        }
        fn initial_size(&self, _: &Ctx) -> (i32, i32) {
            (200, 241)
        }
        fn event(&mut self, _: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
            crate::keys::dialog_input(&mut self.0, &ev, ctx);
            Reply::none()
        }
        fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
            crate::draw_form_of(self, win, c, ctx);
        }
    }

    impl Extended for Sheet {
        fn reader_form(&mut self, _: WinId) -> Option<ReaderForm<'_>> {
            Some(ReaderForm::Form(DropForm { form: &mut self.0, px: None }))
        }
        fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
            crate::access_form_of(self, win, tree, ctx);
        }
    }

    #[test]
    fn the_host_scrolls_a_form_that_is_all_of_a_window_cut_short() {
        let rows = (IDS.into_iter().zip(0..)).map(|(id, i)| Item::check(id, 9, 9 + 22 * i, id));
        let close = Item::push_button(form::CLOSE, 116, 209, "Close");
        let form = Form::new(rows.chain([close]).collect());
        let mut app = Sheet(form.fits(FormScroll::new(&[form::CLOSE], |_, _| (200, 241))));
        let mut ctx = crate::tests::test_ctx(Theme::default()).with_size((200, 241));
        assert_eq!(bar_room(&mut app, crate::MAIN, &ctx), 0, "the client holds it whole");
        ctx.size = (200, 120);
        let bar = bar_room(&mut app, crate::MAIN, &ctx);
        ctx.size.0 += bar;
        let (win, y) = (crate::MAIN, |app: &Sheet, id: &str| app.0.rect(id).unwrap().y);
        assert!(bar > 0 && app.0.rect(form::CLOSE).unwrap().bottom() <= 120);
        let wheel = PointerInput::Scroll { x: 50, y: 40, rows: 1 };
        assert!(event(&mut app, win, Event::Pointer(wheel), &mut ctx).redraw);
        assert!(y(&app, "a") < 9);
        let press =
            |x, y| PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods: Mods::default() };
        let b = app.0.rect("b").unwrap();
        let (x, on_b) = (b.x + 3, b.y + b.height / 2);
        event(&mut app, win, Event::Pointer(press(x, on_b)), &mut ctx);
        event(&mut app, win, Event::Pointer(wheel), &mut ctx);
        let (button, mods) = (BTN_LEFT, Mods::default());
        let up = PointerInput::Release { x, y: on_b, button, mods };
        event(&mut app, win, Event::Pointer(up), &mut ctx);
        assert_eq!(app.0.checked("b"), Some(false), "the wheel took it from under the pointer");
        let (at, focused) = (y(&app, "a"), app.0.focus());
        event(&mut app, win, Event::Pointer(press(200 + bar / 2, 2)), &mut ctx);
        assert!(y(&app, "a") > at, "the bar's arrow scrolls back");
        assert_eq!(app.0.focus(), focused, "and the form hears nothing of it");
        let mut tree = Tree::window("", ctx.size);
        crate::access_window(&mut app, win, &mut tree, &ctx);
        assert!(tree.nodes().any(|(_, n)| n.role() == accesskit::Role::ScrollView));
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        crate::draw_window(&mut app, win, &mut c, &ctx);
        let face = ctx.theme.colors.button_face.argb();
        assert!((200..200 + bar).any(|x| c.get(x, 40) != face), "the bar is drawn");
    }

    #[test]
    fn a_turn_that_scrolled_a_list_leaves_the_form() {
        let by = Scrolled { area: Rect::new(9, 9, 90, 60), dx: 0, dy: 17 };
        let list = Reply::scrolled(Some((by, vec![Rect::new(9, 9, 90, 34)])));
        for (reply, scrolls) in [(list, false), (Reply::none(), true)] {
            let (mut form, mut fit) = scrolled();
            let (at, before) = (fit.offset(), focus(&form));
            let turn = Event::Pointer(PointerInput::Scroll { x: 50, y: 40, rows: -1 });
            after_input(&mut fit, &mut form, &turn, before, reply);
            assert_eq!(fit.offset() != at, scrolls);
        }
    }

    #[test]
    fn a_key_shows_the_focus_unless_it_answered_the_form() {
        let key = |sym, utf8, mods| Event::Key(crate::KeyInput::pressed(sym, utf8, mods));
        let enter = key(keysym::RETURN, None, Mods::default());
        for (ev, to, shown) in [
            (enter.clone(), None, false),
            (key(u32::from(b'n'), Some("n"), Mods::ALT), None, false),
            (key(u32::from(b'n'), Some("n"), Mods::default()), None, true),
            (key(keysym::DOWN, None, Mods::default()), None, true),
            (enter, Some("b"), true),
            (Event::Wake, Some("b"), true),
        ] {
            let (mut form, mut fit) = scrolled();
            form.focus_id("a");
            let at = fit.offset();
            let case = format!("{ev:?} to {to:?}");
            assert_eq!(take(&mut fit, &mut form, ev, to), shown, "{case}");
            assert_eq!(fit.offset() != at, shown, "{case}");
        }
    }

    #[test]
    fn a_key_in_a_list_taller_than_the_view_leaves_the_scroll() {
        let list = Control::ListBox { list: ListBox::default(), icons: Vec::new() };
        let item = Item::new("list", Rect::new(9, 9, 150, 150), list);
        let (mut form, mut fit) = cut_short(vec![item]);
        form.focus_id("list");
        let key = crate::KeyInput::pressed(keysym::DOWN, None, Mods::default());
        assert!(!take(&mut fit, &mut form, Event::Key(key), None));
    }

    #[test]
    fn only_a_left_click_that_moved_the_focus_scrolls_it_in_on_release() {
        let (mut form, mut fit) = scrolled();
        form.focus_id("h");
        let end = fit.offset();
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, true), None));
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, false), None));
        assert!(!take(&mut fit, &mut form, button(BTN_RIGHT, true), Some("a")));
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, false), None));
        assert_eq!(fit.offset(), end, "a press that kept the focus, and a right press");
        form.focus_id("h");
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, true), Some("a")));
        assert_eq!(fit.offset(), end, "the press itself scrolls nothing");
        assert!(take(&mut fit, &mut form, button(BTN_LEFT, false), None));
        let (clip, part) = (fit.clip(&form), form.focus_part_px().unwrap());
        assert_eq!(clip.intersect(&part), part, "the release shows the control it focused");
        form.focus_id("h");
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, true), None));
        assert!(take(&mut fit, &mut form, button(BTN_LEFT, false), Some("d")), "a refused OK");
    }
}
