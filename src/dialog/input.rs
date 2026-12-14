use super::*;
use crate::text::split_mnemonic;
use reprisekit::controls::form::{FocusedEdit, Key};
use reprisekit::pointer::{Lit, Shape};

impl Dialog {
    /// A key: a form, a Welcome panel or the tray's page takes it.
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

    /// What the close box and the Close bind answer: what Escape answers on the box as it opens.
    pub fn dismiss(&self) -> Outcome {
        match &self.style {
            Style::Form(f) => f.outcome(reprisekit::controls::form::Event::Cancel),
            _ => Outcome::Close,
        }
    }

    /// The pointer let go over `over`. A form's held push button acts now (on the release, not
    /// the press), and a held thumb lets go.
    pub fn release(&mut self, over: Option<DialogHit>) -> Outcome {
        if let Some(t) = self.tray_mut() {
            return Self::tray_outcome(t.release(tray_part(over)));
        }
        let Some(f) = self.form_mut() else {
            return Outcome::Nothing;
        };
        let ev = f.form.release();
        f.event(ev)
    }

    /// Whether a held arrow of the tray page repeats: the host sends [`Dialog::tick`] until the
    /// release.
    pub fn ticking(&self) -> bool {
        self.tray().is_some_and(|t| t.ticking())
    }

    /// A host tick at `now`: a held page arrow steps once it repeats. True when the page moved.
    pub fn tick(&mut self, now: std::time::Instant) -> bool {
        self.tray_mut()
            .is_some_and(|t| t.tick(now) != traycustomize::Event::None)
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
    /// `Form::wheel` does. Not the tray dialog's.
    pub fn wheel(&mut self, hit: Option<DialogHit>, rows: i32) -> Outcome {
        if let Some(f) = self.form_mut() {
            let h = match hit {
                Some(DialogHit::Control(h)) => Some(h),
                _ => None,
            };
            let ev = f.form.wheel(h, rows);
            return f.event(ev);
        }
        Outcome::Nothing
    }

    /// A right press, ahead of the edit menu: a form's field under it takes the keyboard, its
    /// caret moving to the press unless the press is inside its selection. `false` when no
    /// field is there.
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
            Some(DialogHit::Control(h)) => self
                .form_mut()
                .is_some_and(|f| f.form.middle_press(Some(h))),
            _ => false,
        }
    }

    /// The focused field's pick, once it settles ([`TextEdit::settle_pick`]).
    pub fn settle_pick(&mut self) -> Option<String> {
        self.form_mut()?.form.settle_pick()
    }

    /// Puts `text` in Run's field, selected.
    pub fn set_field(&mut self, text: &str) -> Outcome {
        redraw_if(self.form_mut().is_some_and(|f| f.set_field(text)))
    }

    pub fn paste(&mut self, text: &str) -> Outcome {
        let Some(f) = self.form_mut() else {
            return Outcome::Nothing;
        };
        let ev = f.form.paste(text.to_string());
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

    /// A Welcome panel's button `i` takes the keyboard, as Tab gives it.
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
        self.form_mut()
            .is_some_and(|f| f.form.drag_over(x, y, text, px))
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

    /// The edit control that has the keyboard: a form's focused field or memo.
    pub fn focused_edit(&self) -> Option<FocusedEdit<'_>> {
        self.form()?.form.focused_edit()
    }

    /// The balloon tip for button `i`: its label (access key stripped) over
    /// its description. None on a plain button or a greyed one, which
    /// shows nothing.
    pub fn tip(&self, i: usize) -> Option<(String, String)> {
        let b = self.buttons.get(i).filter(|b| b.enabled)?;
        let tip = b.tip.clone()?;
        Some((split_mnemonic(&b.label).0, tip))
    }

    fn live_button(&self, hit: Option<DialogHit>) -> Option<usize> {
        match hit {
            Some(DialogHit::Button(i)) if self.buttons.get(i).is_some_and(|b| b.enabled) => Some(i),
            _ => None,
        }
    }

    /// The pointer went down on a Welcome panel's button `i`: it takes the focus and draws
    /// pushed until the release. False (and nothing held) for a disabled button.
    pub fn press_button(&mut self, i: usize) -> bool {
        if !self.buttons.get(i).is_some_and(|b| b.enabled) {
            return false;
        }
        self.focus_button(i);
        self.pointer.press(Some(i), false);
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
                (self.buttons.get(i)).is_some_and(|b| b.action == DialogAction::Cancel)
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

    pub fn holding_button(&self) -> bool {
        self.pointer.holding()
    }

    /// The pointer is taken away mid-press (the Start menu or another
    /// overlay opened over it): whatever it held lets go without acting.
    pub fn cancel_press(&mut self) -> Outcome {
        self.pointer.clear();
        self.caption_box.clear();
        self.help_box.clear();
        if let Some(f) = self.form_mut() {
            f.form.cancel_pointer();
        }
        Outcome::Redraw
    }

    /// The held box draws pushed, not hot, so dragged off it draws plain.
    pub fn press_caption(&mut self, b: CaptionButton) {
        self.caption_hot = None;
        self.caption_box.press(Some(b), false);
    }

    pub fn drag_caption(&mut self, over: Option<DialogHit>) -> bool {
        self.caption_box.holding() && self.caption_box.motion(caption_button(over))
    }

    /// The pointer let go of the held caption button: the button when it was over it, which acts.
    pub fn release_caption(&mut self) -> Option<CaptionButton> {
        self.caption_box.release()
    }

    /// The pointer went down on the caption's ? box: it draws pressed
    /// while the pointer stays on it, and its release does nothing.
    pub fn press_help(&mut self) {
        self.help_box.press(Some(()), false);
    }

    pub fn drag_help(&mut self, on: bool) -> bool {
        self.help_box.holding() && self.help_box.motion(on.then_some(()))
    }

    pub fn release_help(&mut self) -> bool {
        let before = self.help_box.lit();
        self.help_box.release();
        self.help_box.lit() != before
    }

    pub fn drag_button(&mut self, over: Option<usize>) -> bool {
        self.pointer.holding() && self.pointer.motion(over)
    }

    /// The pointer let go: the held button acts only if the release lands
    /// on it. `None` when no button was held.
    pub fn release_button(&mut self, over: Option<usize>) -> Option<Outcome> {
        if !self.pointer.holding() {
            return None;
        }
        self.pointer.motion(over);
        Some(match self.pointer.release() {
            Some(b) => self.press(b),
            None => Outcome::Redraw,
        })
    }

    pub fn lit(&self) -> Lit<usize> {
        self.pointer.lit()
    }

    /// The pointer rests on `over` at dialog point (`x`, `y`) with nothing
    /// held: a Welcome panel's button or the page's control under it lights, and the one it
    /// left goes cold. True when a look that is `styled` has something to redraw; Classic draws
    /// no hot state, except a Welcome panel's hot icon.
    pub fn hover(&mut self, over: Option<DialogHit>, (x, y): (i32, i32), styled: bool) -> bool {
        let button = self.live_button(over);
        let mut redraw = self.pointer.motion(button) && (styled || self.lights_icons());
        let help = matches!(over, Some(DialogHit::Help)).then_some(());
        redraw |= self.help_box.motion(help) && styled;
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

    /// The pointer over `over`: the form's own
    /// ([`Form::shape`](reprisekit::controls::form::Form::shape)).
    pub fn shape(&self, over: Option<DialogHit>) -> Shape {
        let h = match over {
            Some(DialogHit::Control(h)) => Some(h),
            _ => None,
        };
        self.form().map_or(Shape::Default, |f| f.form.shape(h))
    }

    pub fn leave(&mut self, styled: bool) -> bool {
        let mut redraw = self.pointer.leave() && (styled || self.lights_icons());
        redraw |= self.help_box.leave() && styled;
        if let Some(t) = self.tray_mut() {
            redraw |= t.leave() != traycustomize::Event::None && styled;
        }
        if let Some(f) = self.form_mut() {
            redraw |= f.form.leave() != reprisekit::controls::form::Event::None;
        }
        redraw
    }

    /// Whether the pointer lights buttons in every look: a Welcome
    /// panel's icon buttons draw hot under it.
    fn lights_icons(&self) -> bool {
        matches!(self.style, Style::Welcome(_))
    }

    /// Press a Welcome panel's button `i`; a disabled one does nothing.
    pub fn press(&mut self, i: usize) -> Outcome {
        let Some(b) = self.buttons.get(i).filter(|b| b.enabled) else {
            return Outcome::Nothing;
        };
        if matches!(b.action, DialogAction::ToggleUpdates) {
            return self.welcome_toggle_updates();
        }
        outcome_of(&self.buttons[i].action)
    }
}

/// What a button doing `action` answers when pressed.
pub(super) fn outcome_of(action: &DialogAction) -> Outcome {
    match action {
        DialogAction::Cancel => Outcome::Close,
        DialogAction::StandBy(cmd) => Outcome::StandBy(cmd.clone()),
        DialogAction::Hibernate(cmd) => Outcome::Hibernate(cmd.clone()),
        DialogAction::EndSession(goal, cmd) => Outcome::EndSession(*goal, cmd.clone()),
        DialogAction::EndSessionUpdates { goal, cmd, updates } => Outcome::EndSessionUpdates {
            goal: *goal,
            cmd: cmd.clone(),
            updates: *updates,
        },
        DialogAction::ToggleUpdates => Outcome::Nothing,
        DialogAction::SwitchUser => Outcome::SwitchUser,
        DialogAction::Disconnect => Outcome::Disconnect,
        DialogAction::GreeterPower(a) => Outcome::GreeterPower(*a),
        DialogAction::RestartInto => Outcome::RestartInto { keys: false },
        DialogAction::Act(a) => Outcome::Act(a.clone()),
    }
}

/// The tray dialog's part under the pointer, when it is on it.
pub(crate) fn tray_part(over: Option<DialogHit>) -> Option<traycustomize::Hit> {
    match over {
        Some(DialogHit::Tray(h)) => Some(h),
        _ => None,
    }
}

pub(super) fn redraw_if(changed: bool) -> Outcome {
    if changed {
        Outcome::Redraw
    } else {
        Outcome::Nothing
    }
}
