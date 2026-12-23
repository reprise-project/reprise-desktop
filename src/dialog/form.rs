use super::*;
use crate::textedit::EditKey;
use crate::theme::TextUnits;
use reprisekit::controls::form::{Form, Key};
use reprisekit::controls::pathcomplete::PathComplete;

/// Which dialog a `FormDialog` is, so its events reach the right code.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Programs Log Off, Turn Off or Restart waits for; `session_end_event`.
    EndSession,
    /// Location prompt for this desktop id; `location_event`.
    Location(String),
    /// The box `LauncherAsk` before the untrusted launcher at this path opens; `launcher_event`.
    Launcher(std::path::PathBuf, Box<reprisefs::program::LauncherAsk>),
    /// A message box: what each button answers, left to right; Escape and the close box close it.
    Message(Vec<Outcome>),
    /// Run (or New Task): OK runs the field's line, Browse... picks a program for it.
    Run,
    /// Rename Desktop for desktop n: OK names it the field's text.
    Rename(usize),
    /// A Welcome panel's Classic box; [`PowerBox::event`].
    Power(Box<super::welcome::PowerBox>),
}

/// A form dialog: its size at 100% text, its form, and which dialog it is. The client sits
/// at `FORM_CLIENT` plus `frame_d`, which is the form's origin.
#[derive(Clone, Debug, PartialEq)]
pub struct FormDialog {
    pub size: (i32, i32),
    pub form: Box<Form>,
    pub kind: FormKind,
    /// Offset of the look's frame from the built client area (`client_shift`); set by
    /// [`FormDialog::fit_frame`].
    pub frame_d: (i32, i32),
    /// What a plain form laid out around measured text is built from; [`Dialog::fit`] builds
    /// it again for the text size and font it is laid out in.
    pub measured: Option<Measured>,
}

/// A plain form whose rows and size come from its text as measured and wrapped.
#[derive(Clone, Debug, PartialEq)]
pub enum Measured {
    EndSession(reprisekit::controls::endsession::Fields),
    Location(reprisekit::controls::locationprompt::Fields),
    /// A message box that grants something, a consent form ([`Form::set_consent`]).
    Consent(reprisekit::controls::msgbox::Fields),
    /// A shell prompt on a fixed template.
    Template(TemplateBox),
    /// End Program: `text`'s paragraphs and End Now and Cancel on its fixed client.
    EndProgram {
        text: String,
        buttons: Vec<String>,
    },
}

/// What a box on a [`Template`] shows.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateBox {
    pub template: Template,
    pub text: String,
    /// Leaves the 32 px icon's room beside the text.
    pub icon: bool,
    pub buttons: Vec<String>,
    /// The buttons drawn greyed and inert.
    pub greyed: Vec<usize>,
    pub default: usize,
    /// The text's room at least, as `dlgtemplate::Fields::text_h` says.
    pub text_h: Option<i32>,
    /// The red exclamation badge over the icon (Confirm Delete).
    pub badge: bool,
    /// The labelled field under the text (Run, Rename Desktop).
    pub field: Option<Box<TemplateField>>,
    /// The client width as drawn that the output leaves, 0 until the box is fitted to one
    /// ([`super::Dialog::fit_in`]).
    pub max_w: i32,
}

/// A box's field and the completion of a path typed into it, if it takes one.
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateField {
    pub field: reprisekit::controls::dlgtemplate::Field,
    pub complete: Option<PathComplete>,
}

/// The id of a template box's field ([`dlgtemplate::field_form`]).
pub(crate) const FIELD: &str = reprisekit::controls::dlgtemplate::FIELD_IDS[1];

impl Measured {
    /// The client size at 100% and the form, for text set at `px` that grows by `u`, measured as
    /// an output at `scale` draws it.
    fn build(
        &self,
        text: &TextRenderer,
        px: u32,
        u: TextUnits,
        scale: i32,
    ) -> ((i32, i32), reprisekit::controls::form::Form) {
        use reprisekit::controls::{dlgtemplate, endsession, locationprompt, msgbox};
        match self {
            Measured::Template(t) => {
                let fields = dlgtemplate::Fields {
                    text: &t.text,
                    icon: t.icon,
                    field: t.field.is_some(),
                    buttons: &t.buttons,
                    text_h: t.text_h,
                    max_w: t.max_w,
                    max_h: 0,
                };
                let lay = dlgtemplate::layout_at(
                    t.template,
                    text.for_output(scale),
                    px,
                    &fields,
                    u,
                    scale,
                )
                .client();
                let mut form = match &t.field {
                    Some(f) => {
                        let mut form = dlgtemplate::field_form(
                            &lay,
                            None,
                            f.field.clone(),
                            &t.buttons,
                            t.default,
                        );
                        if let Some(pc) = &f.complete {
                            form.set_completion(FIELD, pc.clone());
                        }
                        // Its drop list shows on a node of its own, past the dialog's edges.
                        reprisekit::controls::hosted::Hosted::host(&mut form);
                        form
                    }
                    None => dlgtemplate::form(&lay, None, &t.buttons, t.default),
                };
                for &i in &t.greyed {
                    form.set_enabled(dlgtemplate::BUTTON_IDS[i], false);
                }
                (lay.size, form)
            }
            Measured::EndProgram { text: t, buttons } => {
                let text = text.for_output(scale).dialog(DialogFont::ShellDlg);
                super::layout::end_program(t, buttons, text, px, u, scale)
            }
            Measured::EndSession(f) => (
                endsession::client(f, text, px, u),
                endsession::form(f, text, px, u),
            ),
            Measured::Location(f) => (
                locationprompt::client(f, text, px, u),
                locationprompt::form(f, text, px, u),
            ),
            Measured::Consent(f) => {
                let mut form = msgbox::form(f, text, px, u);
                form.set_consent();
                (msgbox::client(f, text, px, u), form)
            }
        }
    }
}

impl FormDialog {
    /// The form `m` builds for text set at `px` that grows by `u`.
    pub fn measured(
        m: Measured,
        kind: FormKind,
        text: &TextRenderer,
        px: u32,
        u: TextUnits,
    ) -> FormDialog {
        let (size, form) = m.build(text, px, u, 1);
        FormDialog {
            measured: Some(m),
            ..FormDialog::from_client(size, form, kind)
        }
    }

    /// A form `m` builds once the dialog is fitted ([`Dialog::fit`]), for a constructor that has
    /// no text renderer.
    pub fn unbuilt(m: Measured, kind: FormKind) -> FormDialog {
        FormDialog {
            measured: Some(m),
            ..FormDialog::plain((0, 0), Form::new(Vec::new()), kind)
        }
    }

    /// Build a measured form again for text set at `px` that grows by `u` on an output at
    /// `scale`, keeping what its controls hold; the frame is fitted again after.
    pub(super) fn remeasure(&mut self, text: &TextRenderer, px: u32, u: TextUnits, scale: i32) {
        let Some(m) = &self.measured else {
            return;
        };
        let ((w, h), mut form) = m.build(text, px, u, scale);
        // An unbuilt form (`FormDialog::unbuilt`) has nothing to carry, its focus least of all.
        if !self.form.items.is_empty() {
            form.carry(&self.form);
        }
        if let Measured::EndSession(_) = m {
            reprisekit::controls::endsession::clamp_top(&mut form);
        }
        let (x, y) = FORM_CLIENT;
        form.origin = FORM_CLIENT;
        self.size = (w + 2 * x, h + x + y);
        *self.form = form;
        self.frame_d = (0, 0);
    }

    pub fn from_client(
        (w, h): (i32, i32),
        mut form: reprisekit::controls::form::Form,
        kind: FormKind,
    ) -> FormDialog {
        let (x, y) = FORM_CLIENT;
        form.origin = FORM_CLIENT;
        FormDialog::plain((w + 2 * x, h + x + y), form, kind)
    }

    /// A form dialog of outer `size`, the form's origin at its client's corner.
    pub fn plain(
        size: (i32, i32),
        form: reprisekit::controls::form::Form,
        kind: FormKind,
    ) -> FormDialog {
        FormDialog {
            size,
            form: Box::new(form),
            kind,
            frame_d: (0, 0),
            measured: None,
        }
    }

    /// The outer size at the text size `u`: the client grows, the frame and caption keep theirs.
    pub fn grown_size(&self, u: TextUnits) -> (i32, i32) {
        let pad = self.pad();
        let (w, h) = u.size((self.size.0 - pad.0, self.size.1 - pad.1));
        (w + pad.0, h + pad.1)
    }

    /// The frame and caption around the client, at every text size.
    fn pad(&self) -> (i32, i32) {
        let (x, y) = FORM_CLIENT;
        let (dx, dy) = self.frame_d;
        (2 * (x + dx), x + y + dx + dy)
    }

    /// Fit the dialog to a frame whose client area sits `d` from where it was built; idempotent.
    pub fn fit_frame(&mut self, d: (i32, i32)) {
        let (dx, dy) = (d.0 - self.frame_d.0, d.1 - self.frame_d.1);
        if (dx, dy) == (0, 0) {
            return;
        }
        self.size.0 += 2 * dx;
        self.size.1 += dx + dy;
        self.frame_d = d;
        let f = &mut self.form;
        f.origin = (f.origin.0 + dx, f.origin.1 + dy);
    }

    pub fn open_page(&self) -> &Form {
        &self.form
    }

    pub fn open_page_mut(&mut self) -> &mut Form {
        &mut self.form
    }

    /// The form's "icon" picture.
    pub fn icon(&self) -> Option<&crate::raster::Canvas> {
        use reprisekit::controls::form::Control;
        match self.form.item("icon").map(|i| &i.control) {
            Some(Control::Picture { canvas, .. }) => canvas.as_ref(),
            _ => None,
        }
    }

    /// Puts `icon` in the form's "icon" picture, for an icon that landed after the form was
    /// built. True when the picture changed.
    pub fn set_icon(&mut self, icon: crate::raster::Canvas) -> bool {
        use reprisekit::controls::form::Control;
        let form = &mut self.form;
        match form.item("icon").map(|i| &i.control) {
            Some(Control::Picture { canvas, .. }) if canvas.as_ref() != Some(&icon) => {}
            _ => return false,
        }
        form.set_picture("icon", icon);
        true
    }

    /// What `ev` answers; Browse... hands the focus back to the field, where the picked path
    /// lands.
    pub(crate) fn event(&mut self, ev: reprisekit::controls::form::Event) -> Outcome {
        if let FormKind::Power(b) = &mut self.kind {
            return b.event(&mut self.form, ev);
        }
        let out = self.outcome(ev);
        if out == Outcome::BrowseRun {
            self.form.focus_id(FIELD);
        }
        out
    }

    pub(crate) fn outcome(&self, ev: reprisekit::controls::form::Event) -> Outcome {
        match self.kind {
            FormKind::EndSession => session_end_event(ev),
            FormKind::Location(ref id) => location_event(self, id.clone(), ev),
            FormKind::Launcher(ref path, ref ask) => launcher_event(path, ask, ev),
            FormKind::Message(ref answers) => message_event(&self.form, answers, ev),
            FormKind::Run | FormKind::Rename(_) => self.field_event(ev),
            FormKind::Power(ref b) => b.outcome(&self.form, ev),
        }
    }

    /// The field's text, trimmed.
    pub fn field_text(&self) -> Option<String> {
        use reprisekit::controls::form::Control;
        match &self.form.item(FIELD)?.control {
            Control::Combo(c) => Some(c.text().trim().to_string()),
            _ => None,
        }
    }

    /// Run's and Rename Desktop's events: OK (and Enter in the field) answers with the field's
    /// text, a Run line only when there is one; Browse... asks for a program.
    fn field_event(&self, ev: reprisekit::controls::form::Event) -> Outcome {
        use reprisekit::controls::dlgtemplate::BUTTON_IDS;
        use reprisekit::controls::form::Event;
        let ok = || {
            let text = self.field_text().unwrap_or_default();
            match self.kind {
                FormKind::Rename(n) => Outcome::RenameDesktop(n, text),
                _ if text.is_empty() => Outcome::Nothing,
                _ => Outcome::Run(text),
            }
        };
        match ev {
            Event::Default => ok(),
            Event::Pressed(id) if id == BUTTON_IDS[0] => ok(),
            Event::Pressed(id) if id == BUTTON_IDS[2] => Outcome::BrowseRun,
            Event::Pressed(_) | Event::Cancel => Outcome::Close,
            Event::None => Outcome::Nothing,
            _ => Outcome::Redraw,
        }
    }

    /// Puts `text` in the field, selected, its drop list closed.
    pub fn set_field(&mut self, text: &str) -> bool {
        use reprisekit::controls::form::Control;
        let Some(Control::Combo(c)) = self.form.item_mut(FIELD).map(|i| &mut i.control) else {
            return false;
        };
        c.open = None;
        c.edit.as_mut().is_some_and(|e| {
            e.set_selected(text);
            true
        })
    }

    /// Whether the form draws the red exclamation badge over its icon.
    pub fn badge(&self) -> bool {
        matches!(&self.measured, Some(Measured::Template(t)) if t.badge)
    }

    pub(super) fn key(&mut self, key: Key) -> Outcome {
        // Backspace goes in as an edit key; the form turns it back into
        // `Key::Backspace` (and an insert into `Char` or `Space`) when no
        // edit field has the focus.
        let k = match key {
            Key::Backspace => Key::Edit(EditKey::Backspace { word: false }),
            k => k,
        };
        if self.kind == FormKind::EndSession
            && let Some(c) = reprisekit::controls::endsession::key(&mut self.form, k.clone())
        {
            return Outcome::SessionEnd(c);
        }
        let ev = self.form.key(k);
        self.event(ev)
    }

    /// The second press of a double click on `h`.
    pub(super) fn double_click(&mut self, h: Option<reprisekit::controls::form::Hit>) -> Outcome {
        use reprisekit::controls::endsession;
        if self.kind == FormKind::EndSession
            && let Some(c) = endsession::double_click(&mut self.form, h)
        {
            return Outcome::SessionEnd(c);
        }
        let ev = self.form.double_click(h);
        self.event(ev)
    }

    pub(super) fn click(&mut self, hit: Option<DialogHit>, extend: bool) -> Outcome {
        let h = match hit {
            Some(DialogHit::Control(h)) => Some(h),
            _ => None,
        };
        let ev = match extend {
            true => self.form.shift_click(h),
            false => self.form.click(h),
        };
        self.event(ev)
    }
}

/// The session-end prompt's events: End Now and Cancel go to the host.
fn session_end_event(ev: reprisekit::controls::form::Event) -> Outcome {
    use reprisekit::controls::endsession::choice;
    use reprisekit::controls::form::Event;
    match choice(&ev) {
        Some(c) => Outcome::SessionEnd(c),
        None if ev == Event::None => Outcome::Nothing,
        None => Outcome::Redraw,
    }
}

/// A message box's events: a button gives its answer from `answers`, Enter the ringed button's.
fn message_event(
    form: &Form,
    answers: &[Outcome],
    ev: reprisekit::controls::form::Event,
) -> Outcome {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    let answer = |id: &str| {
        let i = BUTTON_IDS.iter().position(|b| *b == id)?;
        answers.get(i).cloned()
    };
    match ev {
        Event::Pressed(id) => answer(id).unwrap_or(Outcome::Nothing),
        Event::Default => (form.default_button())
            .and_then(|i| answer(form.items[i].id))
            .unwrap_or(Outcome::Nothing),
        Event::Cancel => (answers.iter())
            .find(|a| matches!(a, Outcome::RetypeName { .. }))
            .cloned()
            .unwrap_or(Outcome::Close),
        Event::None => Outcome::Nothing,
        _ => Outcome::Redraw,
    }
}

/// The untrusted launcher box `ask`'s events ([`reprisefs::program::LauncherAsk::buttons`]):
/// Allow Launching (while the file holds the bytes it showed) and Open as Text answer for the file
/// at `path`; Enter presses Cancel.
fn launcher_event(
    path: &std::path::Path,
    ask: &reprisefs::program::LauncherAsk,
    ev: reprisekit::controls::form::Event,
) -> Outcome {
    use reprisefs::program::LauncherButton;
    use reprisekit::controls::{form::Event, msgbox};
    let path = path.to_path_buf();
    let pick = |id| {
        (0..)
            .zip(ask.buttons())
            .find_map(|(i, &b)| (msgbox::button_id(i) == id).then_some(b))
    };
    match ev {
        Event::Pressed(id) => match pick(id) {
            Some(LauncherButton::Allow) => Outcome::Launcher {
                path,
                allow: Some(Box::new(ask.clone())),
            },
            Some(LauncherButton::AsText) => Outcome::Launcher { path, allow: None },
            Some(LauncherButton::Cancel) | None => Outcome::Close,
        },
        Event::Default | Event::Cancel => Outcome::Close,
        Event::None => Outcome::Nothing,
        _ => Outcome::Redraw,
    }
}

/// The location prompt's events: Allow, Deny and closing it answer for
/// the program `desktop_id`.
fn location_event(
    fd: &FormDialog,
    desktop_id: String,
    ev: reprisekit::controls::form::Event,
) -> Outcome {
    use reprisekit::controls::form::Event;
    use reprisekit::controls::locationprompt;
    let answer = locationprompt::answer(&fd.form, &ev);
    match answer {
        Some(answer) => Outcome::Location { desktop_id, answer },
        None if ev == Event::None => Outcome::Nothing,
        None => Outcome::Redraw,
    }
}
