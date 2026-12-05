//! The host side of a fixed form window that scrolls when its client is cut short
//! ([`FormScroll`]): the bars take their input before the form, and the scroll follows the
//! pointer, the wheel, a held arrow and the keyboard's focus after it.

use reprisekit::controls::form::{self, Form};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::treeview::Path;
use reprisekit::look::Paint;

use crate::{BTN_LEFT, Ctx, Event, PointerInput, Reader, Reply};

/// Where a form's keyboard is: the focused control and, in a tree, its selected row. Neither
/// moves when only the scroll does.
pub type Focus = (Option<usize>, Option<Path>);

pub fn focus(form: &Form) -> Focus {
    let at = form.focus();
    let row = at.and_then(|i| match &form.items[i].control {
        form::Control::Tree(tv) => tv.selected.clone(),
        _ => None,
    });
    (at, row)
}

/// Lays `form` out for the window's client in `ctx` at its text size and look.
pub fn refit(fit: &mut FormScroll, form: &mut Form, ctx: &Ctx) {
    let forms = ctx.forms();
    form.drawn_with(&Paint {
        s: 1,
        ..forms.paint()
    });
    fit.fit(form, ctx.size, &ctx.text, forms.fonts.size_px);
    if !fit.scrolls(form) {
        form.follow_trees();
    }
}

/// [`refit`] when the form was last fitted to another client, text size or look, or never was:
/// a host calls it before each event and draw, so a new page fits on its first. True when it
/// refit.
pub fn follow(fit: &mut FormScroll, form: &mut Form, ctx: &Ctx) -> bool {
    let stale = !fit.fitted_for(ctx.size, &ctx.forms().paint());
    if stale {
        refit(fit, form, ctx);
    }
    stale
}

/// What the scrolling form's bars take before the form: a press on one and the pointer while
/// one holds it.
pub fn bar_input(fit: &mut FormScroll, form: &mut Form, ev: &Event) -> Option<Reply> {
    if !fit.scrolls(form) {
        return None;
    }
    let moved = match *ev {
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            ..
        }) if fit.press(form, x, y) => true,
        Event::Pointer(PointerInput::Motion { x, y }) if fit.holding() => fit.motion(form, x, y),
        Event::Pointer(PointerInput::Release {
            button: BTN_LEFT, ..
        }) if fit.holding() => fit.release(),
        _ => return None,
    };
    Some(Reply {
        redraw: moved,
        tick: fit.ticking(),
        ..Default::default()
    })
}

/// The scrolling form after the form took `ev`, its focus `before` at ([`focus`]): a bar lights
/// under the pointer, the wheel the form's controls left scrolls it, a held arrow steps on the
/// tick, and a key that moved the focus scrolls it into view, as a click does once released.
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
    reply.redraw |= match *ev {
        Event::Pointer(PointerInput::Motion { x, y }) => fit.motion(form, x, y),
        Event::Pointer(PointerInput::Leave) => fit.leave(),
        Event::Pointer(PointerInput::Scroll { rows, .. }) if !reply.redraw => fit.wheel(form, rows),
        Event::Tick if fit.ticking() => fit.tick(form, std::time::Instant::now()),
        Event::Key(_) if focus(form) != before => fit.reveal_focus(form),
        Event::Pointer(PointerInput::Press {
            button: BTN_LEFT, ..
        }) => {
            fit.pressed(focus(form) != before);
            false
        }
        Event::Pointer(PointerInput::Release {
            button: BTN_LEFT, ..
        }) => fit.released(form),
        _ => false,
    };
    reply.tick |= fit.ticking();
    reply
}

/// A reader's Focus moves the keyboard as Tab would and scrolls it into view; its
/// ScrollIntoView scrolls a list's row in, or the form to the control the view hides.
pub fn reader(fit: Option<&mut FormScroll>, form: &mut Form, act: Reader, ctx: &Ctx) -> bool {
    let (px, text) = (form.units().px(ctx.base_px()), &ctx.text);
    match act {
        Reader::Reveal {
            at: (x, y),
            row,
            node,
            view,
        } => {
            (!view && form.reveal(x, y, row, text, px) != form::Event::None)
                || fit.is_some_and(|f| f.show(form, node))
        }
        Reader::Focus((x, y)) => {
            let moved = form.focus_at(x, y, text, px) != form::Event::None;
            let shown = fit.is_some_and(|f| f.reveal_focus(form));
            moved || shown
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BTN_RIGHT, Mods};
    use reprisekit::controls::form::Item;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::Theme;

    const IDS: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "h"];

    /// Eight check boxes in a client a third their height, scrolled to the end.
    fn scrolled() -> (Form, FormScroll) {
        let items = (IDS.into_iter().zip(0..)).map(|(id, i)| Item::check(id, 9, 9 + 28 * i, id));
        let mut form = Form::new(items.collect());
        let theme = Theme::default();
        form.drawn_with(&theme.paint());
        let mut fit = FormScroll::new(&[], |_, _| (200, 241));
        let text = TextRenderer::load(&theme.fonts);
        fit.fit(&mut form, (200, 80), &text, theme.fonts.size_px);
        fit.wheel(&mut form, 100);
        (form, fit)
    }

    fn button(button: u32, press: bool) -> Event {
        Event::Pointer(match press {
            true => PointerInput::Press {
                x: 50,
                y: 40,
                button,
                time: 0,
                mods: Mods::default(),
            },
            false => PointerInput::Release {
                x: 50,
                y: 40,
                button,
                mods: Mods::default(),
            },
        })
    }

    /// Runs `ev` through [`after_input`] with the focus moved to `to` as the form took it.
    fn take(fit: &mut FormScroll, form: &mut Form, ev: Event, to: Option<&str>) -> bool {
        let before = focus(form);
        if let Some(id) = to {
            form.focus_id(id);
        }
        after_input(fit, form, &ev, before, Reply::default()).redraw
    }

    #[test]
    fn a_key_that_kept_the_focus_leaves_the_scroll_where_the_form_put_it() {
        let (mut form, mut fit) = scrolled();
        form.focus_id("a");
        let key = Event::Key(crate::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        });
        let before = focus(&form);
        fit.wheel(&mut form, -1);
        let at = fit.offset();
        assert!(!after_input(&mut fit, &mut form, &key, before, Reply::default()).redraw);
        assert_eq!(
            fit.offset(),
            at,
            "the key's own scroll stays, the focus out of view"
        );
        assert!(take(&mut fit, &mut form, key, Some("b")));
        assert_ne!(fit.offset(), at, "a key that moved the focus shows it");
    }

    #[test]
    fn only_a_left_click_that_moved_the_focus_scrolls_it_in_on_release() {
        let (mut form, mut fit) = scrolled();
        form.focus_id("h");
        let end = fit.offset();
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, true), None));
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, false), None));
        assert!(!take(
            &mut fit,
            &mut form,
            button(BTN_RIGHT, true),
            Some("a")
        ));
        assert!(!take(&mut fit, &mut form, button(BTN_LEFT, false), None));
        assert_eq!(
            fit.offset(),
            end,
            "a press that kept the focus, and a right press"
        );
        form.focus_id("h");
        assert!(!take(
            &mut fit,
            &mut form,
            button(BTN_LEFT, true),
            Some("a")
        ));
        assert_eq!(fit.offset(), end, "the press itself scrolls nothing");
        assert!(take(&mut fit, &mut form, button(BTN_LEFT, false), None));
        let (clip, part) = (fit.clip(&form), form.focus_part_px().unwrap());
        assert_eq!(
            clip.intersect(&part),
            part,
            "the release shows the control it focused"
        );
    }
}
