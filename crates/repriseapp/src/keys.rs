//! Keyboard state a host keeps that is not a control's (Alt alone activating
//! the menu bar), and the one reading of a key press every form-driven window
//! shares.

use reprisekit::controls::form::{self, Form};
use reprisekit::controls::hotkey;
use reprisekit::controls::propsheet::{self, PropSheet, RowPointer};
use reprisekit::pointer::Shape;
use reprisekit::textedit::{EditKey, TextEdit, keysym};

use crate::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Ctx, Event, KeyInput, Mods, PointerInput, Reply};

/// Alt-release menu-bar activation: Alt down arms it, Alt up fires it, anything
/// in between cancels it.
///
/// Hosts call [`AltArm::interrupt`] on a pointer press, any child-window
/// event, focus loss and any non-Alt key release (a compositor grab like
/// Alt+Space eats the press but not the release); otherwise a stale arm
/// opens the menu bar, which then swallows letters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AltArm {
    armed: bool,
}

impl AltArm {
    /// An Alt key went down with `mods` held. Under Shift or Ctrl it is a chord (Shift+Alt
    /// switches the layout), which arms nothing.
    pub fn press_alt(&mut self, mods: Mods) {
        self.armed = !mods.shift && !mods.ctrl;
    }

    /// Something else took the keyboard: another key, a click, a popup, a child
    /// window, focus loss.
    pub fn interrupt(&mut self) {
        self.armed = false;
    }

    /// An Alt key came up. `true` when it is still the bare Alt press this one
    /// answers, which activates the menu bar.
    pub fn release_alt(&mut self) -> bool {
        let fire = self.armed;
        self.armed = false;
        fire
    }
}

/// The dialog key a press stands for: Tab and Shift+Tab, Enter, Escape, Up and
/// Down (Alt+Down or F4 drops a combo), Page Up and Down, otherwise the editing
/// key. Alt with a printable character is the access key whatever has the focus.
pub fn dialog_key(k: &KeyInput) -> Option<form::Key> {
    if let Some(special) = form::special_key(k.sym, k.mods.shift, k.mods.alt) {
        return Some(special);
    }
    if k.mods.alt {
        return match k.edit.as_ref() {
            Some(EditKey::Insert(s)) => {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_whitespace() => Some(form::Key::Access(c)),
                    _ => None,
                }
            }
            _ => None,
        };
    }
    k.edit.clone().map(form::Key::Edit)
}

/// [`dialog_key`] for a form, read with Ctrl through [`form::ctrl_key`]:
/// Ctrl+Enter breaks a line in a memo, Ctrl+Home and Ctrl+End move its caret.
fn form_key(k: &KeyInput) -> Option<form::Key> {
    let key = dialog_key(k)?;
    Some(if k.mods.ctrl {
        form::ctrl_key(key)
    } else {
        key
    })
}

/// The clipboard half of an event for a window of forms, given its focused edit
/// field: Ctrl+C and Ctrl+X put the selection on the clipboard (a secret
/// field's never), read before the key reaches the form so a cut still has it;
/// Ctrl+V asks for the clipboard text (`Event::Pasted`), which the form puts in the field
/// Ctrl+V was pressed in ([`Form::paste`]). Empty otherwise.
pub fn form_clipboard(focused: Option<form::FocusedEdit>, ev: &Event) -> Reply {
    let Event::Key(KeyInput { edit: Some(k), .. }) = ev else {
        return Reply::none();
    };
    match k {
        EditKey::Copy | EditKey::Cut => Reply {
            copy: focused
                .and_then(|e| e.copy_text())
                .filter(|s| !s.is_empty()),
            ..Reply::none()
        },
        EditKey::Paste if focused.is_some() => Reply {
            paste: true,
            ..Reply::none()
        },
        _ => Reply::none(),
    }
}

/// Where the clipboard's or primary selection's text goes for a list's rename box: the box that
/// was open when Ctrl+V or a middle press asked for it. An answer that finds that box closed, or
/// another opened since, is dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxPaste {
    opened: u32,
    asked: Option<u32>,
}

impl BoxPaste {
    /// A rename box opened.
    pub fn opened(&mut self) {
        self.opened += 1;
        self.asked = None;
    }

    /// The clipboard half of a key in the open box `ed` ([`form_clipboard`]): Ctrl+C and Ctrl+X
    /// copy its selection, Ctrl+V asks for the clipboard's text.
    pub fn key(&mut self, ed: &TextEdit, k: &KeyInput) -> Reply {
        let clip = form_clipboard(Some(form::FocusedEdit::Line(ed)), &Event::Key(k.clone()));
        if clip.paste {
            self.asked = Some(self.opened);
        }
        clip
    }

    /// A middle press at byte `at` of the open box `ed`: the caret moves there and the primary
    /// selection's text is asked for. False on a read-only box.
    pub fn middle_press(&mut self, ed: &mut TextEdit, at: usize) -> bool {
        if !ed.press_middle(at) {
            return false;
        }
        self.asked = Some(self.opened);
        note_paste_primary();
        true
    }

    /// The answer's `text` for the box that asked: into `ed`, the box open now, when it is that
    /// box (its first line, without `banned`). `None` when no open box asked, so the answer is
    /// another field's; an ask whose box has closed ends here. `Some(true)` when the box changed.
    pub fn put(&mut self, ed: Option<&mut TextEdit>, text: &str, banned: &[char]) -> Option<bool> {
        let n = self.asked.take()?;
        let ed = ed?;
        Some(n == self.opened && ed.paste(text, banned))
    }
}

/// Offers `ed`'s settled pick as the primary selection, for a rename box on the left release or
/// Shift's key-up.
pub fn note_box_pick(ed: Option<&mut TextEdit>) {
    note_pick(ed.and_then(TextEdit::settle_pick));
}

thread_local! {
    /// The clipboard half [`form_input`] and [`sheet_input`] read off the event being handled;
    /// the runtime adds it to the program's reply ([`take_clipboard`]).
    static CLIP: std::cell::RefCell<Reply> = std::cell::RefCell::new(Reply::none());
    /// A form or sheet fed the event being handled waits to show a label tip
    /// ([`Form::tip_waiting`]): its window keeps getting blinks.
    static TIP_WAITS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pointer's shape a form or sheet fed a motion asks for; the runtime adds it to the
    /// program's reply ([`take_pointer`]).
    static POINTER: std::cell::Cell<Shape> = const { std::cell::Cell::new(Shape::Default) };
    /// The client size a sheet fed the event being handled asks its window for
    /// ([`PropSheet::fit_bar_room`]).
    static SHEET_SIZE: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn note_pointer(shape: Shape) {
    POINTER.set(POINTER.get().or(shape));
}

pub(crate) fn take_pointer() -> Shape {
    POINTER.take()
}

/// The client size a sheet asked its window for while the program handled an event, taken.
pub(crate) fn take_sheet_size() -> Option<(i32, i32)> {
    SHEET_SIZE.take()
}

/// The window being handled waits to show a form's label tip ([`Form::tip_waiting`]), for a
/// program that feeds its form or sheet without [`form_input`] or [`sheet_input`].
pub fn note_tip(waits: bool) {
    TIP_WAITS.set(TIP_WAITS.get() || waits);
}

pub(crate) fn take_tip_waits() -> bool {
    TIP_WAITS.take()
}

/// Notes `ev`'s clipboard half for the focused edit `focused`, read before the key edits it.
fn note_clipboard(focused: Option<form::FocusedEdit>, ev: &Event) {
    let clip = form_clipboard(focused, ev);
    if clip.copy.is_some() || clip.paste {
        note_clip(clip);
    }
}

fn note_clip(clip: Reply) {
    CLIP.with_borrow_mut(|c| *c = std::mem::replace(c, Reply::none()).with_clipboard(clip));
}

/// Offers a settled pick ([`Form::settle_pick`]) as the primary selection, for a program that
/// feeds its form without [`form_input`] or [`sheet_input`].
pub fn note_pick(text: Option<String>) {
    if text.is_some() {
        note_clip(Reply {
            copy_primary: text,
            ..Reply::none()
        });
    }
}

/// Asks for the primary selection's text (`Event::PastedPrimary`) after a field took a middle
/// press ([`Form::middle_press`]), for a program that feeds its form itself.
pub fn note_paste_primary() {
    note_clip(Reply {
        paste_primary: true,
        ..Reply::none()
    });
}

/// A middle press at (`x`, `y`) on a property sheet, its nav row's fields included: true when a
/// field took it and the primary selection's text is asked for, which `Event::PastedPrimary`
/// puts there through [`PropSheet::paste`].
pub fn sheet_middle_press(sheet: &mut PropSheet, x: i32, y: i32, ctx: &Ctx, px: u32) -> bool {
    let hit = sheet.hit(x, y, &ctx.text, px);
    if !(sheet.row_middle_press(x, y, &ctx.text, px) || sheet.middle_press(hit)) {
        return false;
    }
    note_paste_primary();
    true
}

/// The clipboard half the forms read while the program handled an event, taken. The runtime
/// adds it to the program's reply.
pub(crate) fn take_clipboard() -> Reply {
    CLIP.take()
}

/// [`take_clipboard`] for a program's tests, which read what its forms asked of the clipboard.
#[doc(hidden)]
pub fn take_clipboard_for_tests() -> Reply {
    take_clipboard()
}

/// One event fed to a property sheet: a key through [`form_key`] with Ctrl+Tab
/// and Ctrl+Page Down turning the page ([`propsheet::page_step`]), a left press
/// hit-tested and clicked, a right press on a field readying it for the edit menu, motion tracked, a release released, Leave clearing
/// what the pointer lit, a drop on a field ([`crate::fielddrop`]) heard as the
/// open page's, a tick stepping a held scrollbar arrow, a blink timing the tip of an ellipsized
/// label ([`Form::tip_tick`]), clipboard keys for the focused field ([`form_clipboard`]) and
/// `Event::Pasted` for the field Ctrl+V was pressed in. A middle press on a field asks for the
/// primary selection, which `Event::PastedPrimary` puts in there; a pick in a field settles on the
/// left release or Shift's and is offered as the primary selection. `None` is an event the host answers
/// itself. A list sheet's nav row ([`PropSheet::row_pointer`], [`PropSheet::row_key`]) takes its
/// presses, keys and the mouse's side buttons first. First the sheet fits the window ([`PropSheet::fit`], [`PropSheet::fit_tabs`]): a
/// window cut short or narrow scrolls the page, and one cut narrow wraps the tabs to it. A
/// window at its program's pick that the compositor cut short grows by the page's scrollbar
/// ([`PropSheet::fit_bar_room`]). While an arrow is held the host keeps ticking (`Ctx::want_tick`).
pub fn sheet_input(sheet: &mut PropSheet, ev: &Event, ctx: &Ctx) -> Option<propsheet::Event> {
    let out = sheet_event(sheet, ev, ctx);
    if sheet.ticking() {
        ctx.want_tick.set(true);
    }
    note_tip(sheet.open().tip_waiting());
    out
}

fn sheet_event(sheet: &mut PropSheet, ev: &Event, ctx: &Ctx) -> Option<propsheet::Event> {
    let u = ctx.form_units();
    let (ox, oy) = sheet.origin();
    let h = u.within(ctx.size.1 - oy);
    if ctx.at_pick && sheet.fit_bar_room(h) {
        let (w, full) = u.size(sheet.size);
        SHEET_SIZE.set(Some((ox + w, oy + full)));
    }
    sheet.fit((u.within(ctx.size.0 - ox), h));
    let px = sheet.open().units().px(ctx.base_px());
    sheet.fit_tabs(&ctx.text, px);
    Some(match ev {
        Event::Tick if sheet.ticking() => sheet.tick(std::time::Instant::now()),
        Event::Blink => sheet
            .open_mut()
            .tip_tick()
            .then_some(propsheet::Event::Redraw)?,
        Event::Key(k) => {
            if let Some(ev) = sheet.row_key(k.sym, k.mods.ctrl, k.mods.alt, k.mods.shift) {
                return Some(ev);
            }
            note_clipboard(sheet.focused_edit(), ev);
            let ctrl_tab = propsheet::page_step(k.sym, k.mods.ctrl, k.mods.shift);
            sheet.key(form_key(k)?, ctrl_tab)
        }
        Event::KeyUp(k) if keysym::is_shift(k.sym) => {
            note_pick(sheet.settle_pick());
            return None;
        }
        Event::Pasted(text) | Event::PastedPrimary(text) => sheet.paste(text.clone()),
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_MIDDLE,
            ..
        }) => sheet_middle_press(sheet, *x, *y, ctx, px).then_some(propsheet::Event::Redraw)?,
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time,
            mods,
        }) => {
            let row = sheet.row_pointer(RowPointer::Press(*x, *y, mods.shift), &ctx.text, px);
            if let (Some(ev), _) = row {
                return Some(ev);
            }
            let hit = sheet.hit(*x, *y, &ctx.text, px);
            let at = ctx.theme.metrics.click(*x, *y, *time);
            sheet.press(hit, at, mods.shift)
        }
        Event::Pointer(PointerInput::Press {
            button: button @ (BTN_SIDE | BTN_EXTRA),
            ..
        }) => sheet.history_step(if *button == BTN_SIDE { -1 } else { 1 }),
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_RIGHT,
            ..
        }) => {
            let hit = sheet.hit(*x, *y, &ctx.text, px);
            match sheet.right_press(hit) {
                propsheet::Event::None => return None,
                e => e,
            }
        }
        Event::Pointer(PointerInput::Motion { x, y }) => {
            let (_, lit) = sheet.row_pointer(RowPointer::Motion(*x, *y), &ctx.text, px);
            let hit = sheet.hit(*x, *y, &ctx.text, px);
            let row = sheet.row_shape(*x, *y, &ctx.text, px);
            note_pointer(row.unwrap_or_else(|| sheet.shape(hit)));
            relit(sheet.motion(*x, *y, hit), lit)
        }
        Event::Pointer(PointerInput::Scroll { x, y, rows }) => {
            let hit = sheet.hit(*x, *y, &ctx.text, px);
            sheet.wheel(hit, *rows)
        }
        Event::Pointer(PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            ..
        }) => match sheet.row_pointer(RowPointer::Release(*x, *y), &ctx.text, px) {
            (Some(ev), _) => ev,
            _ => {
                let ev = sheet.release();
                note_pick(sheet.settle_pick());
                ev
            }
        },
        Event::Pointer(PointerInput::Leave) => {
            let (_, lit) = sheet.row_pointer(RowPointer::Leave, &ctx.text, px);
            relit(sheet.leave(), lit)
        }
        Event::FieldDropped(e) => sheet.dropped(*e),
        _ => return None,
    })
}

/// The mouse's side buttons, which go back and forward.
pub const BTN_SIDE: u32 = 0x113;
pub const BTN_EXTRA: u32 = 0x114;

/// `ev`, or a redraw for nothing when the nav row relit.
fn relit(ev: propsheet::Event, lit: bool) -> propsheet::Event {
    match ev {
        propsheet::Event::None if lit => propsheet::Event::Redraw,
        ev => ev,
    }
}

/// A press or release for a focused hot-key field, which reads raw keys ahead
/// of `dialog_key`; `None` when no field has the focus or it passes the key on.
/// `logo` is whether Super is held: true for an [`Event::SuperKey`], never for an
/// [`Event::Key`].
pub fn hotkey_input(form: &mut Form, k: &KeyInput, logo: bool, down: bool) -> Option<form::Event> {
    let name = repriseconf::keybind::key_name(k.sym).unwrap_or_default();
    let held = hotkey::Mods {
        logo,
        ctrl: k.mods.ctrl,
        alt: k.mods.alt,
        shift: k.mods.shift,
    };
    form.hotkey_key(k.sym, &name, held, down)
}

/// A wheel turn or a button press on it for a focused hot-key field, which reads them ahead of
/// the form ([`hotkey::HotKey::mouse`]); `None` when no field has the focus or it passes the
/// event on. `logo` is [`Ctx::logo_held`].
pub fn hotkey_pointer(form: &mut Form, ev: &Event, logo: bool) -> Option<form::Event> {
    let (input, mods, at) = match ev {
        Event::Pointer(PointerInput::Wheel {
            x, y, v120, mods, ..
        }) => (hotkey::MouseInput::Wheel(v120.0, v120.1), mods, (*x, *y)),
        Event::Pointer(PointerInput::Press {
            x, y, button, mods, ..
        }) => (hotkey::MouseInput::Press(*button), mods, (*x, *y)),
        _ => return None,
    };
    let held = hotkey::Mods {
        logo,
        ctrl: mods.ctrl,
        alt: mods.alt,
        shift: mods.shift,
    };
    form.hotkey_mouse(input, held, at)
}

/// Whether `ev`, at `now`, may reach a prompt `arm` holds back: getting the keyboard starts the
/// wait again, and keys, presses and pastes count only once it has passed ([`form::Arm`]),
/// except the click that gave it the keyboard ([`Event::FocusClick`]). A drop is a press where
/// it lands.
pub fn armed(arm: &mut form::Arm, ev: &Event, now: std::time::Instant) -> bool {
    match ev {
        Event::Focus(true) => {
            arm.focused(now);
            true
        }
        Event::FocusClick => {
            arm.clicked_in(now);
            true
        }
        Event::Key(k) | Event::SuperKey(k) if is_modifier(k.sym) => arm.modifier(k.sym, now),
        Event::Key(k) | Event::SuperKey(k) => arm.key(k.sym, now),
        Event::KeyUp(k) => {
            arm.key_up(k.sym);
            true
        }
        Event::Pointer(PointerInput::Press { .. }) => arm.press(now),
        Event::Pasted(_) | Event::PastedPrimary(_) => arm.is_open(now),
        _ => true,
    }
}

/// Shift_L to Hyper_R, and the ISO level and group shifts and locks.
fn is_modifier(sym: u32) -> bool {
    matches!(sym, 0xffe1..=0xffee | 0xfe01..=0xfe0f)
}

/// [`armed`] for an armed form's window ([`Form::set_armed`]), for
/// [`Extended::holds_back`](crate::Extended::holds_back); false on any other form.
pub fn form_holds_back(form: &mut Form, ev: &Event) -> bool {
    let now = std::time::Instant::now();
    form.arm_mut().is_some_and(|a| !armed(a, ev, now))
}

/// [`sheet_input`] for a one-form window: a dialog. A focused hot-key field gets
/// the keys, the wheel and the buttons pressed on it but a plain left or right click first ([`hotkey_input`],
/// [`hotkey_pointer`]) and is the only control a [`Event::SuperKey`] reaches. It is blurred when
/// the window loses the keyboard or the compositor takes its shortcuts back. Alt+Left presses
/// its round Back button ([`form::Key::GoBack`]).
pub fn form_input(form: &mut Form, ev: &Event, ctx: &Ctx) -> Option<form::Event> {
    let out = form_event(form, ev, ctx);
    note_tip(form.tip_waiting());
    // An armed form greys until its wait passes, which a tick notes.
    if form.arm_waits() {
        ctx.want_tick.set(true);
    }
    out
}

/// What `form` shows before its window takes `ev`, for [`name_fields`] after it; `None` when the
/// answer to `ev` stays as it is.
pub fn fields_before(form: &Form, ev: &Event, ctx: &Ctx) -> Option<form::Shown> {
    let edits = match ev {
        Event::Key(_) | Event::KeyUp(_) | Event::Pasted(_) | Event::PastedPrimary(_) => true,
        Event::Pointer(PointerInput::Motion { .. }) => form.drag.is_some(),
        Event::Pointer(p) => {
            matches!(p, PointerInput::Press { .. } | PointerInput::Release { .. })
        }
        _ => false,
    };
    edits.then(|| form.shown(&ctx.text)).flatten()
}

/// Has `reply`, from a window that draws `form` and nothing else, name the fields that show
/// otherwise since `was` in place of the whole window, or say that the form shows as it did.
pub fn name_fields(reply: &mut Reply, form: &Form, was: Option<form::Shown>, ctx: &Ctx) {
    let (Some(was), Some(now)) = (was, form.shown(&ctx.text)) else {
        return;
    };
    if reply.redraw_all {
        return;
    }
    if !reply.redraw {
        reply.unchanged = now == was;
        return;
    }
    let rects = now.changed(&was, &ctx.text).unwrap_or_default();
    if !rects.is_empty() {
        reply.redraw = false;
        reply.changed.extend(rects);
    }
}

fn form_event(form: &mut Form, ev: &Event, ctx: &Ctx) -> Option<form::Event> {
    let px = form.units().px(ctx.base_px());
    let now = std::time::Instant::now();
    if form.arm_mut().is_some_and(|a| !armed(a, ev, now)) {
        return None;
    }
    if let Some(e) = hotkey_pointer(form, ev, ctx.logo_held) {
        return Some(e);
    }
    Some(match ev {
        Event::Focus(true) => return None,
        Event::Pointer(PointerInput::Scroll { .. }) if form.hotkey_focused() => return None,
        Event::Tick if form.consent_settle(now) => form::Event::Redraw,
        Event::Focus(false) | Event::ShortcutsInactive => {
            form.blur_hotkey().then_some(form::Event::Redraw)?
        }
        Event::Key(k)
            if k.mods.alt
                && !k.mods.ctrl
                && matches!(k.sym, keysym::LEFT | keysym::KP_LEFT)
                && form.nav_back().is_some() =>
        {
            form.key(form::Key::GoBack)
        }
        Event::Key(k) => match hotkey_input(form, k, false, true) {
            Some(e) => e,
            None => {
                note_clipboard(form.focused_edit(), ev);
                form.key(form_key(k)?)
            }
        },
        Event::SuperKey(k) => hotkey_input(form, k, true, true)?,
        Event::Pasted(text) | Event::PastedPrimary(text) => form.paste(text.clone()),
        Event::KeyUp(k) => {
            if keysym::is_shift(k.sym) {
                note_pick(form.settle_pick());
            }
            hotkey_input(form, k, ctx.logo_held, false)?
        }
        Event::Blink => form.tip_tick().then_some(form::Event::Redraw)?,
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time,
            mods,
        }) => {
            let hit = form.hit(*x, *y, &ctx.text, px);
            let at = ctx.theme.metrics.click(*x, *y, *time);
            form.press(hit, at, mods.shift)
        }
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_MIDDLE,
            ..
        }) => {
            let hit = form.hit(*x, *y, &ctx.text, px);
            if !form.middle_press(hit) {
                return None;
            }
            note_paste_primary();
            form::Event::Redraw
        }
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_RIGHT,
            ..
        }) => {
            // Off a field the press stays the program's.
            let hit = form.hit(*x, *y, &ctx.text, px);
            match form.right_press(hit) {
                form::Event::None => return None,
                e => e,
            }
        }
        Event::Pointer(PointerInput::Motion { x, y }) => {
            let hit = form.hit(*x, *y, &ctx.text, px);
            note_pointer(form.shape(hit));
            form.motion(*x, *y, hit)
        }
        Event::Pointer(PointerInput::Scroll { x, y, rows }) => {
            let hit = form.hit(*x, *y, &ctx.text, px);
            form.wheel(hit, *rows)
        }
        Event::Pointer(PointerInput::Release {
            button: BTN_LEFT, ..
        }) => {
            let ev = form.release();
            note_pick(form.settle_pick());
            ev
        }
        Event::Pointer(PointerInput::Leave) => form.leave(),
        Event::FieldDropped(e) => *e,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_alt_fires_and_an_interrupted_one_does_not() {
        let mut a = AltArm::default();
        a.press_alt(Mods::default());
        assert!(a.release_alt(), "Alt down, Alt up: the bar activates");
        // The release consumes the arm: a second one fires nothing.
        assert!(!a.release_alt());

        // Alt+D: the letter interrupts, so the Alt release means nothing.
        a.press_alt(Mods::default());
        a.interrupt();
        assert!(!a.release_alt());

        // A release with nothing armed at all.
        assert!(!AltArm::default().release_alt());
    }

    #[test]
    fn alt_pressed_under_shift_or_ctrl_arms_nothing() {
        for mods in [
            Mods {
                shift: true,
                ..Mods::default()
            },
            Mods {
                ctrl: true,
                ..Mods::default()
            },
        ] {
            let mut a = AltArm::default();
            a.press_alt(Mods::default());
            a.press_alt(mods);
            assert!(!a.release_alt(), "{mods:?} then Alt is a chord");
        }
    }

    /// A held page arrow asks the host for ticks, and a tick steps it once it repeats.
    #[test]
    fn a_held_page_arrow_keeps_the_window_ticking() {
        use reprisekit::controls::form::Item;
        use reprisekit::controls::propsheet::{self, PropSheet};
        use reprisekit::raster::Rect;
        let ctx = Ctx::new(
            reprisekit::theme::Theme::default(),
            std::rc::Rc::new(reprisekit::text::TextRenderer::load(
                &reprisekit::theme::FontConfig::default(),
            )),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((398, 300));
        let page = Form::new(vec![
            Item::label("l", Rect::new(20, 50, 100, 13), "Label"),
            Item::label("low", Rect::new(20, 370, 100, 13), "Low"),
        ]);
        let mut sheet = PropSheet::new(&["General"], vec![page], (398, 424));
        let _ = sheet_input(&mut sheet, &Event::Pointer(PointerInput::Leave), &ctx);
        assert!(!ctx.want_tick.take());
        let bar = sheet.layout(&ctx.text, 11).bar.expect("the page scrolls");
        let (x, y) = (bar.x + 2, bar.bottom() - 3);
        let press = Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: crate::Mods::default(),
        });
        let _ = sheet_input(
            &mut sheet,
            &Event::Pointer(PointerInput::Motion { x, y }),
            &ctx,
        );
        assert_eq!(
            sheet_input(&mut sheet, &press, &ctx),
            Some(propsheet::Event::Redraw)
        );
        assert!(ctx.want_tick.take(), "the press asks for a tick");
        let stepped = sheet.page_offset().1;
        let _ = sheet_input(&mut sheet, &Event::Tick, &ctx);
        assert!(ctx.want_tick.take(), "and each tick for the next");
        std::thread::sleep(reprisekit::controls::scrollbar::REPEAT_AFTER);
        assert_eq!(
            sheet_input(&mut sheet, &Event::Tick, &ctx),
            Some(propsheet::Event::Redraw)
        );
        assert!(
            sheet.page_offset().1 < stepped,
            "the held arrow stepped again"
        );
        assert!(ctx.want_tick.take());
        let release = Event::Pointer(PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: crate::Mods::default(),
        });
        let _ = sheet_input(&mut sheet, &release, &ctx);
        assert!(!ctx.want_tick.take(), "the release stops it");
    }

    /// A main window at its pick cut short at 200% asks to grow by the page's scrollbar, and
    /// back once it is tall enough; a window the user sized asks nothing.
    #[test]
    fn a_sheet_cut_short_asks_its_window_for_its_bar() {
        use reprisekit::controls::form::Item;
        use reprisekit::controls::propsheet::PropSheet;
        use reprisekit::raster::Rect;
        let mut ctx = Ctx::new(
            reprisekit::theme::Theme::default(),
            std::rc::Rc::new(reprisekit::text::TextRenderer::load(
                &reprisekit::theme::FontConfig::default(),
            )),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((722, 800))
        .with_text_size(200);
        let page = Form::new(vec![
            Item::group("group", Rect::new(21, 40, 320, 100), "Group"),
            Item::check("low", 20, 420, "Low"),
        ]);
        let mut sheet = PropSheet::new(&["General"], vec![page], (361, 482));
        sheet.drawn_with(&ctx.forms().paint());
        let leave = Event::Pointer(PointerInput::Leave);
        let _ = sheet_input(&mut sheet, &leave, &ctx);
        assert_eq!(take_sheet_size(), None, "not at its pick");

        ctx.at_pick = true;
        let bar = ctx.forms().controls().scroll;
        let _ = sheet_input(&mut sheet, &leave, &ctx);
        assert_eq!(take_sheet_size(), Some((722 + bar, 964)));
        ctx.size = (722 + bar, 800);
        let _ = sheet_input(&mut sheet, &leave, &ctx);
        assert_eq!(take_sheet_size(), None, "asked once");
        let px = sheet.open().units().px(ctx.base_px());
        let l = sheet.layout(&ctx.text, px);
        assert!(l.bar.is_some() && l.hbar.is_none(), "scrolls down only");

        ctx.size = (722 + bar, 964);
        let _ = sheet_input(&mut sheet, &leave, &ctx);
        assert_eq!(take_sheet_size(), Some((722, 964)), "whole again");
    }

    #[test]
    fn alt_left_presses_only_a_round_back_button() {
        use reprisekit::controls::form::Item;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let alt_left = Event::Key(KeyInput {
            sym: keysym::LEFT,
            utf8: None,
            mods: crate::Mods {
                alt: true,
                ..Default::default()
            },
            edit: Some(EditKey::Left {
                select: false,
                word: false,
            }),
        });
        let back = || Item::button("back", Rect::new(6, 5, 25, 25), "< &Back", true, false);
        let mut plain = Form::new(vec![back()]);
        assert_eq!(form_input(&mut plain, &alt_left, &ctx), None);
        let mut orb = Form::new(vec![Item {
            nav_back: true,
            ..back()
        }]);
        assert_eq!(
            form_input(&mut orb, &alt_left, &ctx),
            Some(form::Event::Pressed("back"))
        );
    }

    /// The window losing the keyboard blurs a focused hot-key field: the
    /// modifier held when it went is forgotten, since its release goes
    /// elsewhere, and the next key records without it.
    #[test]
    fn losing_the_keyboard_blurs_a_focused_hot_key_field() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::hotkey::HotKey;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let mut form = Form::new(vec![Item::new(
            "keys",
            Rect::new(10, 10, 150, 20),
            Control::HotKey(HotKey::new(None)),
        )]);
        form.focus_id("keys");
        let key = |sym, ctrl| KeyInput {
            sym,
            utf8: None,
            mods: crate::Mods {
                ctrl,
                ..Default::default()
            },
            edit: None,
        };
        const CONTROL_L: u32 = 0xffe3;
        let _ = form_input(&mut form, &Event::Key(key(CONTROL_L, false)), &ctx);
        let shown = |form: &Form| match &form.items[0].control {
            Control::HotKey(h) => h.shown(true),
            _ => unreachable!(),
        };
        assert_eq!(shown(&form), "Ctrl+");
        assert_eq!(
            form_input(&mut form, &Event::Focus(false), &ctx),
            Some(form::Event::Redraw)
        );
        assert_eq!(shown(&form), "None");
        let _ = form_input(&mut form, &Event::Key(key(u32::from(b't'), false)), &ctx);
        // A bare letter records with Super, as the field reads one.
        assert_eq!(shown(&form), "Super+T", "no Ctrl left over");
    }

    /// Super+Shift+Escape hands the shortcuts back mid-chord and the
    /// compositor keeps the Escape: the field forgets Super and Shift, so
    /// letting them go records nothing.
    #[test]
    fn the_shortcuts_going_back_leaves_the_chord_alone() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::hotkey::HotKey;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let mut form = Form::new(vec![Item::new(
            "keys",
            Rect::new(10, 10, 150, 20),
            Control::HotKey(HotKey::from_keys("Ctrl+t")),
        )]);
        form.focus_id("keys");
        let key = |sym| KeyInput {
            sym,
            utf8: None,
            mods: crate::Mods::default(),
            edit: None,
        };
        const SUPER_L: u32 = 0xffeb;
        const SHIFT_L: u32 = 0xffe1;
        for sym in [SUPER_L, SHIFT_L] {
            let _ = form_input(&mut form, &Event::Key(key(sym)), &ctx);
        }
        assert_eq!(
            form_input(&mut form, &Event::ShortcutsInactive, &ctx),
            Some(form::Event::Redraw)
        );
        for sym in [SHIFT_L, SUPER_L] {
            let _ = form_input(&mut form, &Event::KeyUp(key(sym)), &ctx);
        }
        let Control::HotKey(h) = &form.items[0].control else {
            unreachable!()
        };
        assert_eq!(h.keys(), "Ctrl+t");
    }

    #[test]
    fn a_super_chord_pressed_while_the_arm_is_shut_stays_refused_until_it_comes_up() {
        let mut arm = form::Arm::default();
        let t0 = std::time::Instant::now();
        assert!(armed(&mut arm, &Event::Focus(true), t0));
        let f = KeyInput {
            sym: 'f' as u32,
            utf8: None,
            mods: crate::Mods::default(),
            edit: None,
        };
        let open = t0 + form::CONSENT_ARM;
        assert!(!armed(&mut arm, &Event::SuperKey(f.clone()), t0));
        assert!(
            !armed(&mut arm, &Event::SuperKey(f.clone()), open),
            "its repeat"
        );
        assert!(armed(&mut arm, &Event::KeyUp(f.clone()), open));
        assert!(armed(&mut arm, &Event::SuperKey(f), open));
    }

    #[test]
    fn a_clicked_prompt_that_gets_the_keyboard_afresh_drops_presses_until_its_wait_passes_again() {
        let t0 = std::time::Instant::now();
        let mut arm = form::Arm::prompt(t0);
        let press = Event::Pointer(PointerInput::Press {
            x: 10,
            y: 10,
            button: BTN_LEFT,
            time: 0,
            mods: crate::Mods::default(),
        });
        let up = t0 + form::CONSENT_ARM;
        assert!(armed(&mut arm, &Event::Focus(true), up));
        assert!(armed(&mut arm, &Event::FocusClick, up));
        assert!(
            armed(&mut arm, &press, up),
            "the click that gave it the keyboard"
        );
        let again = up + form::CONSENT_ARM * 4;
        assert!(armed(&mut arm, &Event::Focus(false), again));
        assert!(armed(&mut arm, &Event::Focus(true), again));
        assert!(!armed(&mut arm, &press, again + form::CONSENT_ARM / 2));
        assert!(armed(&mut arm, &press, again + form::CONSENT_ARM));
    }

    /// Super held before the field took the focus never reaches it as a key: the field records
    /// it from a Super key and, for a wheel turn, from the seat's modifiers.
    #[test]
    fn super_held_before_the_focus_records_in_the_chord() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::hotkey::HotKey;
        use reprisekit::raster::Rect;
        let mut ctx = test_ctx();
        ctx.logo_held = true;
        let mut form = Form::new(vec![Item::new(
            "keys",
            Rect::new(10, 10, 150, 20),
            Control::HotKey(HotKey::new(None)),
        )]);
        form.focus_id("keys");
        let keys = |form: &Form| match &form.items[0].control {
            Control::HotKey(h) => h.keys(),
            _ => unreachable!(),
        };
        const F5: u32 = 0xffc2;
        let f5 = KeyInput {
            sym: F5,
            utf8: None,
            mods: crate::Mods::default(),
            edit: None,
        };
        let _ = form_input(&mut form, &Event::SuperKey(f5), &ctx);
        assert_eq!(keys(&form), "Super+F5");
        let wheel = PointerInput::Wheel {
            x: 20,
            y: 20,
            v120: (0, 120),
            lines: (0, 3),
            mods: crate::Mods::default(),
        };
        let _ = form_input(&mut form, &Event::Pointer(wheel), &ctx);
        assert_eq!(keys(&form), "Super+WheelDown");
    }

    fn blue_ctx() -> Ctx {
        Ctx::new(
            reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue),
            std::rc::Rc::new(reprisekit::text::TextRenderer::load(
                &reprisekit::theme::FontConfig::default(),
            )),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((200, 100))
    }

    /// A Blue form window's pointer: a motion over its button lights it,
    /// the pointer leaving the window clears it, and a held button dragged
    /// off asks for a redraw. The sheet does the same through its page.
    #[test]
    fn form_and_sheet_input_light_the_control_and_clear_it_on_leave() {
        use reprisekit::controls::form::{Item, Light};
        use reprisekit::pointer::Interaction;
        use reprisekit::raster::{Canvas, Rect};
        let ctx = blue_ctx();
        let px = ctx.theme.fonts.size_px;
        let mut form = Form::new(vec![Item::button(
            "ok",
            Rect::new(10, 10, 75, 23),
            "OK",
            true,
            true,
        )]);
        let mut c = Canvas::new(200, 100);
        form::draw(&mut c, &ctx.text, &ctx.theme.paint(), &form, false, px);
        let motion = |x, y| Event::Pointer(PointerInput::Motion { x, y });
        let ev = form_input(&mut form, &motion(20, 20), &ctx);
        assert_eq!(ev, Some(form::Event::Redraw));
        assert_eq!(form.lit(0, Light::Body), Interaction::Hot);
        let leave = Event::Pointer(PointerInput::Leave);
        assert_eq!(
            form_input(&mut form, &leave, &ctx),
            Some(form::Event::Redraw)
        );
        assert_eq!(form.lit(0, Light::Body), Interaction::Idle);
        let press = Event::Pointer(PointerInput::Press {
            x: 20,
            y: 20,
            button: crate::BTN_LEFT,
            time: 0,
            mods: crate::Mods::default(),
        });
        form_input(&mut form, &press, &ctx);
        let ev = form_input(&mut form, &motion(150, 80), &ctx);
        assert_eq!(ev, Some(form::Event::Redraw), "dragged off");
        assert_eq!(form.lit(0, Light::Body), Interaction::Idle);

        let page = Form::new(vec![Item::check("check", 20, 50, "Check")]);
        let mut sheet = PropSheet::new(&["General"], vec![page], (398, 424));
        let mut c = Canvas::new(398, 424);
        reprisekit::controls::propsheet::draw(
            &mut c,
            &ctx.text,
            &ctx.theme.paint(),
            &sheet,
            false,
            px,
        );
        let ev = sheet_input(&mut sheet, &motion(25, 55), &ctx);
        assert_eq!(ev, Some(propsheet::Event::Redraw));
        assert_eq!(
            sheet_input(&mut sheet, &leave, &ctx),
            Some(propsheet::Event::Redraw)
        );
        assert_eq!(sheet.open().lit(0, Light::Body), Interaction::Idle);
    }

    fn press(sym: u32, utf8: &str, alt: bool) -> KeyInput {
        let utf8 = (!utf8.is_empty()).then(|| utf8.to_string());
        let edit = reprisekit::textedit::key_for(sym, false, false, utf8.as_deref());
        KeyInput {
            sym,
            utf8,
            mods: crate::Mods {
                ctrl: false,
                shift: false,
                alt,
            },
            edit,
        }
    }

    #[test]
    fn alt_with_a_letter_is_the_access_key_not_an_insert() {
        assert_eq!(
            dialog_key(&press(0x62, "b", false)),
            Some(form::Key::Edit(EditKey::Insert("b".into())))
        );
        assert_eq!(
            dialog_key(&press(0x62, "b", true)),
            Some(form::Key::Access('b'))
        );
        // Alt+Down still drops a combo; a bare Alt is nothing.
        assert_eq!(
            dialog_key(&press(reprisekit::textedit::keysym::DOWN, "", true)),
            Some(form::Key::Drop)
        );
        assert_eq!(dialog_key(&press(0xffe9, "", true)), None);
    }

    /// Ctrl+C and Ctrl+X copy the focused field's selection, a secret
    /// field's never; Ctrl+V asks for the clipboard only for a field.
    #[test]
    fn form_clipboard_copies_the_selection_and_asks_to_paste() {
        use reprisekit::textedit::TextEdit;
        let ctrl = |ch: u8| {
            Event::Key(KeyInput {
                sym: u32::from(ch),
                utf8: None,
                mods: crate::Mods {
                    ctrl: true,
                    ..Default::default()
                },
                edit: reprisekit::textedit::key_for(u32::from(ch), true, false, None),
            })
        };
        let mut e = TextEdit::new("abc", false);
        e.key(EditKey::SelectAll);
        let field = Some(form::FocusedEdit::Line(&e));
        assert_eq!(
            form_clipboard(field, &ctrl(b'c')).copy.as_deref(),
            Some("abc")
        );
        assert_eq!(
            form_clipboard(field, &ctrl(b'x')).copy.as_deref(),
            Some("abc")
        );
        assert!(form_clipboard(field, &ctrl(b'v')).paste);
        assert_eq!(form_clipboard(field, &ctrl(b'a')), Reply::none());
        assert!(!form_clipboard(None, &ctrl(b'v')).paste, "no field");
        let mut pw = TextEdit::secret();
        pw.key(EditKey::Insert("pw".into()));
        pw.key(EditKey::SelectAll);
        let secret = Some(form::FocusedEdit::Line(&pw));
        assert_eq!(form_clipboard(secret, &ctrl(b'c')).copy, None, "a secret");
    }

    /// A dialog that feeds its form through `form_input` alone gets the clipboard: the copy
    /// and the paste request ride on the program's reply, and the pasted text lands.
    fn test_ctx() -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            std::rc::Rc::new(reprisekit::text::TextRenderer::load(
                &reprisekit::theme::FontConfig::default(),
            )),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((200, 100))
    }

    /// A double click on a spinner's number selects all of it, so a digit typed then replaces
    /// it; two presses further apart in time only place the caret.
    #[test]
    fn a_double_click_on_a_spinners_number_selects_it() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::updown::UpDown;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let press = |time| {
            Event::Pointer(PointerInput::Press {
                x: 30,
                y: 10,
                button: BTN_LEFT,
                time,
                mods: Default::default(),
            })
        };
        let release = Event::Pointer(PointerInput::Release {
            x: 30,
            y: 10,
            button: BTN_LEFT,
            mods: Default::default(),
        });
        let two = Event::Key(KeyInput {
            sym: u32::from(b'2'),
            utf8: Some("2".into()),
            mods: Default::default(),
            edit: reprisekit::textedit::key_for(u32::from(b'2'), false, false, Some("2")),
        });
        let typed_after = |gap: u32| {
            let mut form = Form::new(vec![Item::new(
                "copies",
                Rect::new(0, 0, 50, 20),
                Control::UpDown(UpDown::new(1, 1, 99)),
            )]);
            for time in [1000, 1000 + gap] {
                form_input(&mut form, &press(time), &ctx);
                form_input(&mut form, &release, &ctx);
            }
            form_input(&mut form, &two, &ctx);
            match &form.items[0].control {
                Control::UpDown(u) => u.value(),
                _ => unreachable!(),
            }
        };
        assert_eq!(typed_after(100), 2, "a double click selects the number");
        assert_ne!(
            typed_after(2000),
            2,
            "two slow presses only place the caret"
        );
    }

    #[test]
    fn a_shift_press_selects_from_the_caret_in_a_form_and_on_a_sheet() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::propsheet::PropSheet;
        use reprisekit::controls::updown::UpDown;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let press = |x, time, shift| {
            Event::Pointer(PointerInput::Press {
                x,
                y: 60,
                button: BTN_LEFT,
                time,
                mods: Mods {
                    shift,
                    ..Mods::default()
                },
            })
        };
        let picked = |f: &Form| match f.focused_edit() {
            Some(form::FocusedEdit::Line(e)) => e.selected_text().to_string(),
            _ => unreachable!("the field has the keyboard"),
        };
        let r = Rect::new(20, 50, 100, 20);
        let name = || Item::edit("name", r, "one two", true);
        let number = Item::new("copies", r, Control::UpDown(UpDown::new(1234, 1, 9999)));
        for (item, end, all) in [(name(), 90, "one two"), (number, 100, "1234")] {
            let mut f = Form::new(vec![item]);
            form_input(&mut f, &press(23, 1000, false), &ctx);
            assert_eq!(picked(&f), "", "a plain press puts the caret at the start");
            form_input(&mut f, &press(end, 3000, true), &ctx);
            assert_eq!(picked(&f), all, "Shift picks up to the press");
            form_input(&mut f, &press(end, 5000, false), &ctx);
            assert_eq!(picked(&f), "", "a plain press drops the pick");
        }

        let mut sheet = PropSheet::new(&["General"], vec![Form::new(vec![name()])], (200, 100));
        sheet_input(&mut sheet, &press(23, 1000, false), &ctx);
        sheet_input(&mut sheet, &press(90, 3000, true), &ctx);
        assert_eq!(picked(sheet.open()), "one two");
    }

    #[test]
    fn form_input_copies_cuts_and_pastes_for_a_spinner() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::updown::UpDown;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let ctrl = |ch: u8| {
            Event::Key(KeyInput {
                sym: u32::from(ch),
                utf8: None,
                mods: crate::Mods {
                    ctrl: true,
                    ..Default::default()
                },
                edit: reprisekit::textedit::key_for(u32::from(ch), true, false, None),
            })
        };
        let mut form = Form::new(vec![Item::new(
            "spin",
            Rect::new(0, 0, 50, 20),
            Control::UpDown(UpDown::new(15, 0, 99)),
        )]);
        form.focus_id("spin");
        let value = |form: &Form| match &form.items[0].control {
            Control::UpDown(u) => u.value(),
            _ => unreachable!(),
        };

        form_input(&mut form, &ctrl(b'c'), &ctx);
        assert_eq!(take_clipboard().copy.as_deref(), Some("15"));
        assert_eq!(
            form_input(&mut form, &ctrl(b'x'), &ctx),
            Some(form::Event::Changed("spin"))
        );
        assert_eq!(
            take_clipboard().copy.as_deref(),
            Some("15"),
            "read before the cut"
        );
        assert_eq!(value(&form), 0);
        form_input(&mut form, &ctrl(b'v'), &ctx);
        assert!(take_clipboard().paste);
        assert_eq!(
            form_input(&mut form, &Event::Pasted("42".into()), &ctx),
            Some(form::Event::Changed("spin"))
        );
        assert_eq!(value(&form), 42);
        assert_eq!(take_clipboard(), Reply::none(), "taken once");
    }

    /// A double click's word in one field is offered as the primary selection on its release,
    /// and a middle press at the end of the other asks for that text, which lands there.
    #[test]
    fn a_form_field_offers_its_pick_on_release_and_takes_a_middle_click_paste() {
        use reprisekit::controls::form::Item;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let mut form = Form::new(vec![
            Item::edit("from", Rect::new(0, 0, 100, 14), "hello world", true),
            Item::edit("to", Rect::new(0, 20, 100, 14), "ab", true),
        ]);
        let (from, to) = (form.rect("from").unwrap(), form.rect("to").unwrap());
        let press = |x, y, button, time| {
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button,
                time,
                mods: Default::default(),
            })
        };
        let at = (from.x + 4, from.y + from.height / 2);
        let release = Event::Pointer(PointerInput::Release {
            x: at.0,
            y: at.1,
            button: BTN_LEFT,
            mods: Default::default(),
        });
        form_input(&mut form, &press(at.0, at.1, BTN_LEFT, 1000), &ctx);
        form_input(&mut form, &release, &ctx);
        assert_eq!(take_clipboard().copy_primary, None, "a click picks nothing");
        form_input(&mut form, &press(at.0, at.1, BTN_LEFT, 1100), &ctx);
        form_input(&mut form, &release, &ctx);
        assert_eq!(take_clipboard().copy_primary.as_deref(), Some("hello "));
        let end = (to.right() - 3, to.y + to.height / 2);
        form_input(&mut form, &press(end.0, end.1, BTN_MIDDLE, 2000), &ctx);
        assert!(take_clipboard().paste_primary);
        form_input(&mut form, &Event::PastedPrimary("hello ".into()), &ctx);
        assert_eq!(form.edit_text("to"), "abhello ");
        assert_eq!(form.focus(), Some(1), "the middle press focuses the field");
    }

    /// A list sheet's search field holding the keyboard gets the clipboard keys: Copy and Cut
    /// read its selection, Ctrl+V asks for the clipboard and the text lands in the field.
    #[test]
    fn sheet_input_copies_cuts_and_pastes_for_the_search_field() {
        use reprisekit::controls::pagelist;
        use reprisekit::controls::propsheet::Hit;
        let ctx = Ctx::new(
            reprisekit::theme::Theme::default(),
            std::rc::Rc::new(reprisekit::text::TextRenderer::load(
                &reprisekit::theme::FontConfig::default(),
            )),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            crate::Waker::noop(),
        )
        .with_size((544, 424));
        let ctrl = |ch: u8| {
            Event::Key(KeyInput {
                sym: u32::from(ch),
                utf8: None,
                mods: crate::Mods {
                    ctrl: true,
                    ..Default::default()
                },
                edit: reprisekit::textedit::key_for(u32::from(ch), true, false, None),
            })
        };
        let groups: &[(&str, &[pagelist::Item])] = &[("All", &[pagelist::Item::Page("One")])];
        let mut sheet = PropSheet::with_list(groups, vec![Form::new(Vec::new())], (398, 424));
        sheet.click(Some(Hit::Search(0)));
        sheet.key(form::Key::Edit(EditKey::Insert("power".into())), None);
        sheet.key(form::Key::Edit(EditKey::SelectAll), None);

        sheet_input(&mut sheet, &ctrl(b'c'), &ctx);
        assert_eq!(take_clipboard().copy.as_deref(), Some("power"));
        assert_eq!(
            sheet_input(&mut sheet, &ctrl(b'x'), &ctx),
            Some(propsheet::Event::Search)
        );
        assert_eq!(
            take_clipboard().copy.as_deref(),
            Some("power"),
            "read before the cut"
        );
        assert_eq!(sheet.row.search.text(), "");
        sheet_input(&mut sheet, &ctrl(b'v'), &ctx);
        assert!(take_clipboard().paste);
        assert_eq!(
            sheet_input(&mut sheet, &Event::Pasted("mouse".into()), &ctx),
            Some(propsheet::Event::Search)
        );
        assert_eq!(sheet.row.search.text(), "mouse");
    }

    /// Ctrl+Home and Ctrl+End take a memo's caret to its first and last
    /// character, and the next draw scrolls the view there.
    #[test]
    fn ctrl_home_and_ctrl_end_scroll_a_memo_to_its_ends() {
        use reprisekit::controls::form::{Control, Item};
        use reprisekit::controls::multiedit::Pos;
        use reprisekit::raster::{Canvas, Rect};
        use reprisekit::textedit::keysym::{END, HOME};
        let ctx = test_ctx();
        let px = ctx.theme.fonts.size_px;
        let mut form = Form::new(vec![Item::memo("m", Rect::new(0, 0, 200, 80), "", true)]);
        form.focus_id("m");
        form.ask_paste();
        let lines: Vec<String> = (0..20).map(|k| format!("line {k}")).collect();
        form.paste(lines.join("\n"));
        let draw = |form: &Form| {
            let mut c = Canvas::new(200, 80);
            form::draw(&mut c, &ctx.text, &ctx.theme.paint(), form, false, px);
            match &form.items[0].control {
                Control::Memo(m) => (m.edit.caret(), m.view.get().top),
                _ => unreachable!(),
            }
        };
        let (end, bottom) = draw(&form);
        assert_eq!(end, Pos { line: 19, col: 7 }, "the caret ends the paste");
        assert!(bottom > 0, "the view follows the paste down");
        let ctrl = |sym| {
            Event::Key(KeyInput {
                sym,
                utf8: None,
                mods: crate::Mods {
                    ctrl: true,
                    ..Default::default()
                },
                edit: reprisekit::textedit::key_for(sym, true, false, None),
            })
        };
        form_input(&mut form, &ctrl(HOME), &ctx);
        assert_eq!(draw(&form), (Pos::default(), 0), "Ctrl+Home: the top");
        form_input(&mut form, &ctrl(END), &ctx);
        assert_eq!(draw(&form), (end, bottom), "Ctrl+End: the bottom");
    }

    #[test]
    fn a_consent_form_ignores_keys_and_presses_right_after_its_window_gets_the_keyboard() {
        use reprisekit::controls::form::Item;
        use reprisekit::raster::Rect;
        let ctx = test_ctx();
        let build = |consent: bool| {
            let mut f = Form::new(vec![
                Item::button("allow", Rect::new(10, 10, 75, 23), "&Allow", true, false),
                Item::button("deny", Rect::new(90, 10, 75, 23), "&Deny", true, true),
            ]);
            f.focus_id("deny");
            if consent {
                f.set_consent();
            }
            f
        };
        let enter = Event::Key(KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: crate::Mods::default(),
            edit: None,
        });
        let press = Event::Pointer(PointerInput::Press {
            x: 20,
            y: 20,
            button: BTN_LEFT,
            time: 0,
            mods: crate::Mods::default(),
        });
        let mut plain = build(false);
        form_input(&mut plain, &Event::Focus(true), &ctx);
        assert_eq!(
            form_input(&mut plain, &enter, &ctx),
            Some(form::Event::Pressed("deny"))
        );
        let mut f = build(true);
        assert_eq!(form_input(&mut f, &Event::Focus(true), &ctx), None);
        assert_eq!(form_input(&mut f, &enter, &ctx), None, "Enter is ignored");
        assert_eq!(form_input(&mut f, &press, &ctx), None, "a press is ignored");
        let Event::Key(k) = &enter else {
            unreachable!()
        };
        form_input(&mut f, &Event::KeyUp(k.clone()), &ctx);
        f.consent_focused(std::time::Instant::now() - form::CONSENT_ARM);
        assert_eq!(
            form_input(&mut f, &enter, &ctx),
            Some(form::Event::Pressed("deny")),
            "Enter counts once the wait is over"
        );
        form_input(&mut f, &Event::KeyUp(k.clone()), &ctx);
        assert_eq!(form_input(&mut f, &Event::Focus(true), &ctx), None);
        assert_eq!(
            form_input(&mut f, &enter, &ctx),
            None,
            "the keyboard back: Enter is ignored again"
        );
    }
    /// A motion fed to a form or a sheet asks for the shape its control declares, taken once.
    #[test]
    fn form_and_sheet_motion_ask_for_the_shape_of_the_control_under_the_pointer() {
        use reprisekit::controls::form::Item;
        use reprisekit::raster::{Canvas, Rect};
        let ctx = blue_ctx();
        let px = ctx.theme.fonts.size_px;
        let motion = |x, y| Event::Pointer(PointerInput::Motion { x, y });
        let mut form = Form::new(vec![Item::edit("e", Rect::new(10, 10, 100, 21), "x", true)]);
        let mut c = Canvas::new(200, 100);
        form::draw(&mut c, &ctx.text, &ctx.theme.paint(), &form, false, px);
        take_pointer();
        form_input(&mut form, &motion(30, 20), &ctx);
        assert_eq!(take_pointer(), Shape::Text);
        assert_eq!(take_pointer(), Shape::Default, "taken once");
        form_input(&mut form, &motion(150, 80), &ctx);
        assert_eq!(take_pointer(), Shape::Default, "off the field");

        let page = Form::new(vec![Item::edit("e", Rect::new(20, 50, 100, 21), "x", true)]);
        let mut sheet = PropSheet::new(&["General"], vec![page], (398, 424));
        let mut c = Canvas::new(398, 424);
        propsheet::draw(&mut c, &ctx.text, &ctx.theme.paint(), &sheet, false, px);
        let r = sheet.open().rect("e").expect("the page's edit");
        sheet_input(&mut sheet, &motion(r.x + 10, r.y + 8), &ctx);
        assert_eq!(take_pointer(), Shape::Text);
    }
}
