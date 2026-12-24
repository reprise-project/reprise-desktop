//! Go To, the message boxes and what their answers do.

use super::*;
use crate::file::MeantFor;

/// What a box in `Notepad::asks` asks, and what its answer acts on.
pub(crate) enum Ask {
    /// Save changes over the text as the box opened on it; the action waiting on it is
    /// `Notepad::pending`.
    SaveChanges(crate::pending::Discard),
    /// The file changed on disk since it was opened or saved; Yes writes over it, and Show Other
    /// Text opens it in a second window. Holds the file as the box is about it, None when removed.
    Changed(Option<Seen>),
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
    /// How many places Replace All changed.
    Replaced,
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
const GOTO_CANCEL_X: i32 = GOTO_CLIENT.0 - 8 - widgets::BUTTON_W;
const GOTO_OK_X: i32 = GOTO_CANCEL_X - widgets::BUTTON_GAP - widgets::BUTTON_W;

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
            Rect::new(GOTO_OK_X, 56, widgets::BUTTON_W, widgets::BUTTON_H),
            Control::Button {
                label: reprisekit::kit_tr!("ok"),
                enabled: true,
                default: true,
            },
        ),
        Item::new(
            GOTO_CANCEL,
            Rect::new(GOTO_CANCEL_X, 56, widgets::BUTTON_W, widgets::BUTTON_H),
            Control::Button {
                label: reprisekit::kit_tr!("cancel"),
                enabled: true,
                default: false,
            },
        ),
    ])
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
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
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
        let Some(form) = self.goto.as_mut() else {
            return Reply::none();
        };
        match ev {
            Event::CloseRequest => {
                self.goto = None;
                Reply::redraw_all()
            }
            Event::Blink => {
                form.blink(ctx.caret_on);
                Reply::redraw()
            }
            ev => match form_input(form, &ev, ctx) {
                Some(out) => self.goto_outcome(out, ctx),
                None => Reply::none(),
            },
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

    /// `ev` for the box up in `win`, or for the text when it goes on typing begun before the box.
    pub(crate) fn ask_event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match self.meant_for(win, &ev, std::time::Instant::now()) {
            MeantFor::Text => return self.main_event(ev, ctx).and(Reply::redraw_all()),
            MeantFor::Nobody => return Reply::none(),
            MeantFor::Box => {}
        }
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
            Ask::Changed(seen) => self.changed_answered(seen, button),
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
            Ask::Overwrite(_) | Ask::NotFound | Ask::Replaced | Ask::Error => Reply::redraw_all(),
        }
    }
}
