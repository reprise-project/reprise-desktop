//! The host side of a fixed form window that scrolls when its client is cut short
//! ([`FormScroll`]): the bars take their input before the form, and the scroll follows the
//! pointer, the wheel, a held arrow and the keyboard's focus after it.

use reprisekit::controls::form::{self, Form};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::look::Paint;
use reprisekit::raster::Rect;

use crate::{BTN_LEFT, Ctx, Event, PointerInput, Reader, Reply};

/// Where a form's keyboard is: the focused control and the part of it the keyboard rests on.
pub type Focus = (Option<usize>, Option<Rect>);

pub fn focus(form: &Form) -> Focus {
    (form.focus(), form.focus_part())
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
    let forms = ctx.forms();
    let p = forms.paint();
    let controls = p.look.controls_at_100().grown(p.text);
    let stale = fit.client() != ctx.size || form.units() != p.text || form.controls() != controls;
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
/// tick, and a key that moved the focus scrolls it into view.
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
