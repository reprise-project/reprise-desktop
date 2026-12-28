use super::*;
use crate::text::split_mnemonic;
use reprisekit::controls::form::{FocusedEdit, Form, Key};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::pointer::Shape;

impl Dialog {
    pub fn key(&mut self, key: Key) -> Outcome {
        if let Some(f) = self.form_mut() {
            return match f.key(key) {
                Outcome::RestartInto { .. } => Outcome::RestartInto { keys: true },
                out => out,
            };
        }
        // Ctrl+Enter is its own key only in a form's memo.
        let key = match key {
            Key::NewLine => Key::Enter,
            k => k,
        };
        if matches!(self.style, Style::Welcome(_)) {
            return self.welcome_key(&key);
        }
        if let Some(t) = self.tray_mut() {
            // Nothing in it edits text: a space is Space.
            let key = match key {
                Key::Edit(k) => match reprisekit::controls::form::flat_key(&k) {
                    Some(k) => k,
                    None => return Outcome::Nothing,
                },
                k => k,
            };
            return Self::tray_outcome(t.key(key));
        }
        Outcome::Nothing
    }

    /// `f` on the scroll of a box taller than its output ([`FormDialog::fit`]); None on another.
    fn scroll<T>(&mut self, f: impl FnOnce(&mut FormScroll, &mut Form) -> T) -> Option<T> {
        self.form_mut()?.form.with_fit(f)
    }

    /// Whether a scroll bar of the box took a left press at dialog point (`x`, `y`).
    pub fn press_bar(&mut self, x: i32, y: i32) -> bool {
        self.scroll(|fit, form| fit.press(form, x, y)) == Some(true)
    }

    /// The box follows its held thumb to (`x`, `y`): whether it moved, None with none held.
    pub fn drag_bar(&mut self, x: i32, y: i32) -> Option<bool> {
        self.scroll(|fit, form| fit.holding().then(|| fit.motion(form, x, y))).flatten()
    }

    /// A reader's ScrollIntoView on what lies at `r`, in dialog px.
    pub fn show(&mut self, r: Rect) -> Outcome {
        redraw_if(self.scroll(|fit, form| fit.show(form, r)) == Some(true))
    }

    /// What the close box and the Close bind answer: what Escape answers on the box as it opens.
    pub fn dismiss(&self) -> Outcome {
        match &self.style {
            Style::Form(f) => f.outcome(reprisekit::controls::form::Event::Cancel),
            _ => Outcome::Close,
        }
    }

    /// The pointer let go over `over`. What it held acts now, and only when that is under it; a
    /// held thumb lets go.
    pub fn release(&mut self, over: Option<DialogHit>) -> Outcome {
        if self.pointer.holding() {
            self.pointer.motion(over);
            return match self.pointer.release() {
                Some(DialogHit::Button(i)) => self.press(i),
                Some(DialogHit::Close) => self.dismiss(),
                _ => Outcome::Redraw,
            };
        }
        if self.scroll(|fit, _| fit.release()) == Some(true) {
            return Outcome::Redraw;
        }
        if let Some(t) = self.tray_mut() {
            return Self::tray_outcome(t.release(tray_part(over)));
        }
        let Some(f) = self.form_mut() else {
            return Outcome::Nothing;
        };
        let ev = f.form.release();
        f.event(ev)
    }

    /// Whether a scroll bar's arrow is held: the host sends [`Dialog::tick`] until the release.
    pub fn ticking(&self) -> bool {
        self.tray().is_some_and(|t| t.ticking())
            || self.form().is_some_and(|f| {
                f.form.ticking() || f.form.fit.as_ref().is_some_and(|fit| fit.ticking())
            })
    }

    /// A host tick at `now`: a held arrow steps once it repeats. True when something moved.
    pub fn tick(&mut self, now: std::time::Instant, text: &TextRenderer, px: u32) -> bool {
        if self.scroll(|fit, form| fit.tick(form, now)) == Some(true) {
            return true;
        }
        if let Some(f) = self.form_mut() {
            return f.form.tick(now, text, px) != reprisekit::controls::form::Event::None;
        }
        self.tray_mut().is_some_and(|t| t.tick(now) != traycustomize::Event::None)
    }

    /// A left press other than on a Welcome panel's button: a form or the tray's page takes it.
    /// With Shift held (`extend`) a press in a form's field extends its selection.
    pub fn click(&mut self, hit: Option<DialogHit>, extend: bool) -> Outcome {
        if let Some(f) = self.form_mut() {
            return f.click(hit, extend);
        }
        if let Some(t) = self.tray_mut() {
            return Self::tray_outcome(t.click(tray_part(hit)));
        }
        Outcome::Nothing
    }

    /// The second press of a double click. In a form's edit field it selects the word there, on
    /// the session-end prompt's list it shows the row's window; anywhere else it is a plain press.
    pub fn double_click(&mut self, hit: Option<DialogHit>) -> Outcome {
        if let Some(f) = self.form_mut() {
            let h = match hit {
                Some(DialogHit::Control(h)) => Some(h),
                _ => None,
            };
            return f.double_click(h);
        }
        self.click(hit, false)
    }

    /// The wheel turned `rows` rows (down is positive) over `hit`: a form takes it as
    /// `Form::wheel` does, else a box that scrolls does. Not the tray dialog's.
    pub fn wheel(&mut self, hit: Option<DialogHit>, rows: i32) -> Outcome {
        if let Some(f) = self.form_mut() {
            let h = match hit {
                Some(DialogHit::Control(h)) => Some(h),
                _ => None,
            };
            let ev = f.form.wheel(h, rows);
            if ev != reprisekit::controls::form::Event::None {
                return f.event(ev);
            }
        }
        redraw_if(self.scroll(|fit, form| fit.wheel(form, rows)) == Some(true))
    }

    /// Ahead of the edit menu: a field under the press takes the keyboard, its caret moving there
    /// unless that is inside its selection. `false` when no field is there.
    pub fn right_press(&mut self, hit: Option<DialogHit>) -> bool {
        match hit {
            Some(DialogHit::Control(h)) => self.form_mut().is_some_and(|f| {
                f.form.right_press(Some(h)) != reprisekit::controls::form::Event::None
            }),
            _ => false,
        }
    }

    /// A middle press: a form's writable field under it takes the keyboard and the caret there,
    /// for the primary selection's text ([`Dialog::paste`]). `false` when no such field is there.
    pub fn middle_press(&mut self, hit: Option<DialogHit>) -> bool {
        match hit {
            Some(DialogHit::Control(h)) => {
                self.form_mut().is_some_and(|f| f.form.middle_press(Some(h)))
            }
            _ => false,
        }
    }

    /// The focused field's pick, once it settles ([`TextEdit::settle_pick`]).
    pub fn settle_pick(&mut self) -> Option<String> {
        self.form_mut()?.form.settle_pick()
    }

    pub fn set_field(&mut self, text: &str) -> Outcome {
        redraw_if(self.form_mut().is_some_and(|f| f.set_field(text)))
    }

    pub fn paste(&mut self, text: &str) -> Outcome {
        let Some(f) = self.form_mut() else {
            return Outcome::Nothing;
        };
        let ev = f.form.paste(text);
        f.event(ev)
    }

    /// A reader moved the keyboard to what lies at dialog point (`x`, `y`), as Tab would: a form's
    /// control, or one of the dialog's buttons. Nothing is pressed.
    pub fn focus_at(
        &mut self,
        layout: &DialogLayout,
        x: i32,
        y: i32,
        text: &TextRenderer,
        px: u32,
    ) -> Outcome {
        match layout.hit(self, x, y, text, px) {
            Some(DialogHit::Button(i)) => self.focus_button(i),
            Some(DialogHit::Tray(h)) => match self.tray_mut() {
                Some(t) => redraw_if(t.focus_on(Some(h)) != traycustomize::Event::None),
                None => Outcome::Nothing,
            },
            Some(DialogHit::Control(_)) => match self.form_mut() {
                Some(f) => {
                    let ev = f.form.focus_at(x, y, text, px);
                    redraw_if(ev != reprisekit::controls::form::Event::None)
                }
                None => Outcome::Nothing,
            },
            _ => Outcome::Nothing,
        }
    }

    fn focus_button(&mut self, i: usize) -> Outcome {
        if matches!(self.style, Style::Welcome(_)) {
            return self.welcome_focus(i);
        }
        Outcome::Nothing
    }

    /// A reader asked to see row `row` of the list at dialog point (`x`, `y`): the tray's items, or
    /// a form's open drop list, list box or tree, scrolls it in.
    pub fn reveal(
        &mut self,
        layout: &DialogLayout,
        (x, y): (i32, i32),
        row: usize,
        text: &TextRenderer,
        px: u32,
    ) -> Outcome {
        if let (Some(t), Some(client)) = (self.tray_mut(), layout.page) {
            let lay = t.layout(text, px, (client.x, client.y));
            let hit = t.hit(&lay, x, y);
            return redraw_if(t.reveal(hit, row));
        }
        let Some(f) = self.form_mut() else {
            return Outcome::Nothing;
        };
        let form = &mut f.form;
        let ev = form.reveal(x, y, row, text, px);
        f.event(ev)
    }

    /// A drag at dialog point (`x`, `y`): a form's edit field shows a drop caret there and takes
    /// the drag (`true`); anywhere else the drop caret goes.
    pub fn drag_over(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        self.form_mut().is_some_and(|f| f.form.drag_over(x, y, text, px))
    }

    /// The drag left or ended: `true` when a drop caret was showing.
    pub fn drag_leave(&mut self) -> bool {
        self.form_mut().is_some_and(|f| f.form.drag_leave())
    }

    /// A drag resting at a field's edge scrolls it a step; `true` when it moved.
    pub fn drag_tick(&mut self, text: &TextRenderer, px: u32) -> bool {
        self.form_mut().is_some_and(|f| f.form.drag_tick(text, px))
    }

    /// A drag dropped `line` on the field under it: it goes in at the drop caret, selected, and
    /// the field takes the keyboard.
    pub fn drop_text(
        &mut self,
        line: &crate::textedit::DropLine,
        text: &TextRenderer,
        px: u32,
    ) -> Outcome {
        let Some(f) = self.form_mut() else {
            return Outcome::Nothing;
        };
        let ev = f.form.drop_text(line, text, px);
        f.event(ev)
    }

    pub fn focused_edit(&self) -> Option<FocusedEdit<'_>> {
        self.form()?.form.focused_edit()
    }

    /// Button `i`'s label, access key stripped, and its description; None on a plain or a greyed
    /// one.
    pub fn tip(&self, i: usize) -> Option<(String, String)> {
        let b = self.buttons.get(i).filter(|b| b.enabled)?;
        let tip = b.tip.clone()?;
        Some((split_mnemonic(&b.label).0, tip))
    }

    /// `over` when `pointer` takes it: a box of the caption, or a button that is not disabled.
    fn part(&self, over: Option<DialogHit>) -> Option<DialogHit> {
        over.filter(|h| match h {
            DialogHit::Close | DialogHit::Help => true,
            DialogHit::Button(i) => self.buttons.get(*i).is_some_and(|b| b.enabled),
            _ => false,
        })
    }

    /// Holds the box or button under a left press. False (and nothing held) for a disabled button.
    pub fn hold(&mut self, over: Option<DialogHit>) -> bool {
        let Some(part) = self.part(over) else {
            return false;
        };
        if let DialogHit::Button(i) = part {
            self.focus_button(i);
        }
        self.pointer.press(Some(part), false);
        true
    }

    /// Closes a form field's completion until the next edit, so a listing that lands later
    /// opens nothing. True when a list showed.
    pub fn close_completion(&mut self) -> bool {
        self.form_mut().is_some_and(|f| f.form.close_completion())
    }

    /// Whether a press at `hit` lands on a button that closes the dialog unanswered.
    pub fn cancels(&self, hit: Option<DialogHit>) -> bool {
        use reprisekit::controls::form::{Control, Event};
        match hit {
            Some(DialogHit::Button(i)) => {
                (self.buttons.get(i)).is_some_and(|b| b.action == Outcome::Close)
            }
            Some(DialogHit::Control(h)) => self.form().is_some_and(|f| {
                f.form.items.get(h.item).is_some_and(|it| {
                    matches!(it.control, Control::Button { .. })
                        && f.outcome(Event::Pressed(it.id)) == Outcome::Close
                })
            }),
            _ => false,
        }
    }

    /// The pointer is taken away mid-press (an overlay opened): what it held lets go without
    /// acting.
    pub fn cancel_press(&mut self) -> Outcome {
        self.pointer.clear();
        self.scroll(|fit, _| fit.release());
        if let Some(f) = self.form_mut() {
            f.form.cancel_pointer();
        }
        Outcome::Redraw
    }

    /// Nothing is held. True when there is something to redraw: Classic (not `styled`) draws no hot
    /// state, except a Welcome panel's icon.
    pub fn hover(&mut self, over: Option<DialogHit>, (x, y): (i32, i32), styled: bool) -> bool {
        let part = self.part(over);
        let mut redraw = self.pointer.motion(part) && (styled || self.lights_icons());
        redraw |= self.scroll(|fit, form| fit.motion(form, x, y)) == Some(true) && styled;
        if let Some(t) = self.tray_mut() {
            redraw |= t.motion(tray_part(over)) != traycustomize::Event::None && styled;
        }
        if let Some(f) = self.form_mut() {
            let control = match over {
                Some(DialogHit::Control(h)) => Some(h),
                _ => None,
            };
            redraw |= f.form.motion(x, y, control) != reprisekit::controls::form::Event::None;
        }
        redraw
    }

    pub fn shape(&self, over: Option<DialogHit>) -> Shape {
        let h = match over {
            Some(DialogHit::Control(h)) => Some(h),
            _ => None,
        };
        self.form().map_or(Shape::Default, |f| f.form.shape(h))
    }

    pub fn leave(&mut self, styled: bool) -> bool {
        let mut redraw = self.pointer.leave() && (styled || self.lights_icons());
        redraw |= self.scroll(|fit, _| fit.leave()) == Some(true) && styled;
        if let Some(t) = self.tray_mut() {
            redraw |= t.leave() != traycustomize::Event::None && styled;
        }
        if let Some(f) = self.form_mut() {
            redraw |= f.form.leave() != reprisekit::controls::form::Event::None;
        }
        redraw
    }

    /// A Welcome panel's icon buttons draw hot in every look.
    fn lights_icons(&self) -> bool {
        matches!(self.style, Style::Welcome(_))
    }

    pub fn press(&mut self, i: usize) -> Outcome {
        let Some(b) = self.buttons.get(i).filter(|b| b.enabled) else {
            return Outcome::Nothing;
        };
        match &b.action {
            Outcome::ToggleUpdates => self.welcome_toggle_updates(),
            action => action.clone(),
        }
    }
}

pub(crate) fn tray_part(over: Option<DialogHit>) -> Option<traycustomize::Hit> {
    match over {
        Some(DialogHit::Tray(h)) => Some(h),
        _ => None,
    }
}

pub(super) fn redraw_if(changed: bool) -> Outcome {
    if changed { Outcome::Redraw } else { Outcome::Nothing }
}
