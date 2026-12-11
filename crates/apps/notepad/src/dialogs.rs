//! Go To, About, the message boxes and what their answers do, and the event loop the form
//! dialogs share.

use super::*;

/// What a box in `Notepad::asks` asks, and what its answer acts on.
pub(crate) enum Ask {
    /// Save changes over the text as the box opened on it; the action waiting on it is
    /// `Notepad::pending`.
    SaveChanges(crate::pending::Discard),
    /// The file changed on disk since it was opened or saved; Yes writes over it.
    Changed,
    /// The file did not decode; Yes shows this lossy copy, of the recovery file when one is named,
    /// and asks nothing more while the No answered before the open stands.
    Lossy(String, Option<Claim>, Option<crate::pending::Discard>),
    /// The claim on a recovery file and the name its prompt gave it; Yes opens its text.
    Recovered(reprisefs::recovery::Claim, String),
    /// The encoding picked cannot hold the text; Yes saves in UTF-8 to Save As's pick, or with
    /// `None` over the document's file.
    Unheld(Option<PathBuf>),
    /// Save As picked a name another file has; Yes writes over it.
    Overwrite(PathBuf),
    /// The file takes no writes; OK opens Save As on its name, and the action waiting on the save
    /// waits on that.
    ReadOnly,
    /// The file came out of a zip; Yes writes the document into it, No opens Save As on its
    /// name, and the action waiting on the save waits on either.
    Update,
    NotFound,
    Error,
    /// A walk across the pages of a large file; its Cancel stops it.
    Walk,
    /// An open whose read has not answered; its Cancel drops it.
    Opening,
    /// A save whose job has not answered; its Cancel drops the action waiting on it.
    Saving,
}

const GOTO_LINE: &str = "line";
const GOTO_OK: &str = "ok";
const GOTO_CANCEL: &str = "cancel";

pub(crate) fn goto_form(value: &str) -> Form {
    Form::new(vec![
        Item::new(
            "linelabel",
            Rect::new(8, 12, 72, 20),
            Control::Label {
                text: tr!("go-to-line-number"),
                enabled: true,
                align: reprisekit::text::Align::Left,
            },
        ),
        Item::new(
            GOTO_LINE,
            Rect::new(80, 12, 86, 20),
            Control::Edit {
                edit: TextEdit::new(value, true),
                first: std::cell::Cell::new(0),
                enabled: true,
            },
        ),
        Item::new(
            GOTO_OK,
            Rect::new(8, 56, widgets::BUTTON_W, widgets::BUTTON_H),
            Control::Button {
                label: reprisekit::kit_tr!("ok"),
                enabled: true,
                default: true,
            },
        ),
        Item::new(
            GOTO_CANCEL,
            Rect::new(114, 56, widgets::BUTTON_W, widgets::BUTTON_H),
            Control::Button {
                label: reprisekit::kit_tr!("cancel"),
                enabled: true,
                default: false,
            },
        ),
    ])
}

pub(crate) type FormStep = oneshot::Step;

pub(crate) fn form_event(
    form: &mut Option<Form>,
    ev: &Event,
    text: &TextRenderer,
    px: u32,
    caret_on: bool,
) -> FormStep {
    match ev {
        Event::CloseRequest => FormStep::Closed,
        Event::Blink => {
            if let Some(f) = form {
                f.blink(caret_on);
            }
            FormStep::Redraw
        }
        Event::Key(k) => {
            let Some(key) = dialog_key(k) else {
                return FormStep::None;
            };
            let Some(f) = form else {
                return FormStep::None;
            };
            FormStep::Out(f.key(key))
        }
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            ..
        }) => {
            let Some(f) = form else {
                return FormStep::None;
            };
            let hit = f.hit(*x, *y, text, px);
            FormStep::Out(f.click(hit))
        }
        Event::Pointer(PointerInput::Release {
            button: BTN_LEFT, ..
        }) => {
            let Some(f) = form else {
                return FormStep::None;
            };
            let out = f.release();
            repriseapp::keys::note_pick(f.settle_pick());
            FormStep::Out(out)
        }
        Event::KeyUp(k) if keysym::is_shift(k.sym) => {
            if let Some(f) = form {
                repriseapp::keys::note_pick(f.settle_pick());
            }
            FormStep::None
        }
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_MIDDLE,
            ..
        }) => {
            let Some(f) = form else {
                return FormStep::None;
            };
            let hit = f.hit(*x, *y, text, px);
            if !f.middle_press(hit) {
                return FormStep::None;
            }
            repriseapp::keys::note_paste_primary();
            FormStep::Redraw
        }
        Event::Pointer(PointerInput::Motion { x, y }) => {
            let Some(f) = form else {
                return FormStep::None;
            };
            let hit = f.hit(*x, *y, text, px);
            FormStep::Out(f.motion(*x, *y, hit))
        }
        Event::Pointer(PointerInput::Leave) => match form {
            Some(f) => FormStep::Out(f.leave()),
            None => FormStep::None,
        },
        Event::FieldDropped(e) => FormStep::Out(*e),
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_RIGHT,
            ..
        }) => match form {
            Some(f) => {
                let hit = f.hit(*x, *y, text, px);
                FormStep::Out(f.right_press(hit))
            }
            None => FormStep::None,
        },
        Event::Pasted(t) | Event::PastedPrimary(t) => match form {
            Some(f) => FormStep::Out(f.paste(t.clone())),
            None => FormStep::None,
        },
        _ => FormStep::None,
    }
}

/// A Notepad box with one OK button.
pub(crate) fn ok_box(text: String, icon: Option<Canvas>) -> MsgBox {
    MsgBox::new(
        tr!("name"),
        msgbox::Fields {
            text,
            icon,
            buttons: vec![reprisekit::kit_tr!("ok")],
            default: 0,
            min_text_h: None,
            min_w: 0,
            max_w: repriseapp::dialog_max_w(),
        },
    )
}

impl Notepad {
    pub(crate) fn go_to_line(&mut self, value: &str) -> bool {
        let digits = value.trim();
        if !digits.bytes().all(|b| b.is_ascii_digit()) || digits.trim_start_matches('0').is_empty()
        {
            self.fail(&tr!("go-to-not-a-line"));
            return false;
        }
        let n = digits.parse::<usize>().unwrap_or(usize::MAX);
        if let Some(gone) = self.go_to_paged(n as u64) {
            return gone;
        }
        if n > self.edit.lines().len() {
            self.line_past_end();
            return false;
        }
        self.edit.place(
            multiedit::Pos {
                line: n - 1,
                col: 0,
            },
            false,
        );
        true
    }

    pub(crate) fn line_past_end(&mut self) {
        self.fail(&tr!("go-to-past-end"));
    }

    pub(crate) fn field(form: &Form, id: &str) -> String {
        match &form.item(id).expect("the field exists").control {
            Control::Edit { edit, .. } => edit.text().to_string(),
            other => panic!("{id} is {other:?}, not an edit"),
        }
    }

    pub(crate) fn goto_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let px = ctx.forms().fonts.size_px;
        match form_event(&mut self.goto, &ev, &ctx.text, px, ctx.caret_on) {
            FormStep::Closed => {
                self.goto = None;
                Reply::redraw_all()
            }
            FormStep::Redraw => Reply::redraw(),
            FormStep::None => Reply::none(),
            FormStep::Out(out) => self.goto_outcome(out, ctx),
        }
    }

    fn goto_outcome(&mut self, out: form::Event, ctx: &Ctx) -> Reply {
        match out {
            form::Event::Cancel | form::Event::Pressed(GOTO_CANCEL) => {
                self.goto = None;
                Reply::redraw_all()
            }
            form::Event::Default | form::Event::Pressed(GOTO_OK) => {
                let value = self
                    .goto
                    .as_ref()
                    .map(|f| Notepad::field(f, GOTO_LINE))
                    .unwrap_or_default();
                if self.go_to_line(&value) {
                    self.scroll_to_caret(ctx);
                    self.goto = None;
                }
                Reply::redraw_all()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    /// Raises `b` over the window whose event raised it (`event_win`).
    pub(crate) fn ask(&mut self, b: MsgBox, k: Ask) {
        self.asks.ask_over(self.event_win, b, k);
    }

    /// Shows `text` in an error box once the boxes before it are answered. An error equal to one
    /// up or waiting is shown once.
    pub(crate) fn fail(&mut self, text: &str) {
        let shown = |(b, ask): (&MsgBox, &Ask)| matches!(ask, Ask::Error) && b.fields.text == text;
        if !self.asks.iter().any(shown) {
            let b = ok_box(text.into(), self.warn_icon.clone())
                .sounding(repriseapp::sound::Event::Warning);
            self.ask(b, Ask::Error);
        }
    }

    pub(crate) fn ask_event(&mut self, win: WinId, ev: Event) -> Reply {
        match self.asks.event(win, &ev, &self.dialog_text, &self.forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(ask, button) => self.answered(ask, button),
        }
    }

    /// `ask` closed on `button`, `None` for Escape and the close box.
    pub(crate) fn answered(&mut self, ask: Ask, button: Option<usize>) -> Reply {
        match ask {
            Ask::SaveChanges(asked) => self.savechanges_answered(asked, button),
            Ask::Changed => self.changed_answered(button),
            Ask::Lossy(text, recovered, no) if button == Some(0) => {
                let lossy = PendingAction::Lossy(text, recovered);
                if no.is_some_and(|no| no.covers(self.edit.lines())) {
                    self.forget_rescued();
                    return self.run_pending(lossy);
                }
                self.confirm_then(lossy)
            }
            Ask::Lossy(.., no) => {
                self.keep_discarding(no);
                Reply::redraw_all()
            }
            Ask::Recovered(claim, name) => self.recovered_answered(claim, name, button),
            Ask::Unheld(save_as) => self.unheld_answered(save_as, button),
            Ask::Overwrite(path) if button == Some(0) => self.saveas_write(path),
            Ask::ReadOnly => self.read_only_answered(button),
            Ask::Update => self.update_answered(button),
            Ask::Walk => {
                self.walk_cancelled();
                Reply::redraw_all()
            }
            Ask::Opening => {
                self.opening_cancelled();
                Reply::redraw_all()
            }
            Ask::Saving => {
                self.saving_cancelled();
                Reply::redraw_all()
            }
            Ask::Overwrite(_) | Ask::NotFound | Ask::Error => Reply::redraw_all(),
        }
    }

    pub(crate) fn about_fields(&self) -> aboutbox::Fields {
        repriseapp::about::fields(&tr!("name"), self.app_icon.clone())
    }

    /// Laid out for the 100% font; the banner is drawn at the grown size.
    pub(crate) fn about_form(&self) -> Form {
        let (text, px) = (&self.dialog_text, self.dialog_px);
        let mut f = aboutbox::form(&self.about_fields(), text, px);
        let u = self.forms.text;
        let w = u.len(aboutbox::CLIENT.0);
        f.set_picture("banner", aboutbox::banner_wide(text, px, w, u));
        f
    }

    /// About's own loop.
    pub(crate) fn about_event(&mut self, ev: Event) -> Reply {
        let Some(shown) = &self.about else {
            return Reply::none();
        };
        let step = oneshot::event(&ev, &self.dialog_text, &self.forms, shown, || {
            self.about_form()
        });
        match step {
            FormStep::Closed => {
                self.about = None;
                Reply::redraw_all()
            }
            FormStep::Redraw => Reply::redraw(),
            FormStep::None => Reply::none(),
            FormStep::Out(out) => self.about_outcome(out),
        }
    }

    fn about_outcome(&mut self, out: form::Event) -> Reply {
        match out {
            form::Event::Cancel | form::Event::Default | form::Event::Pressed(aboutbox::OK) => {
                self.about = None;
                Reply::redraw_all()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }
}
