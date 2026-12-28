//! Each kind of dialog's constructor.

use super::*;
use crate::config::PowerConfig;
use reprisefs::program::RunButton;
use reprisekit::controls::dlgtemplate::KEY_AID_TEXT_H;
use reprisekit::controls::pathcomplete::Scope;
use reprisekit::{kit_tr, tr};

impl TemplateBox {
    fn new(template: Template, text: String, buttons: Vec<String>, default: usize) -> TemplateBox {
        TemplateBox {
            template,
            text,
            icon: true,
            buttons,
            greyed: Vec::new(),
            default,
            text_h: None,
            badge: false,
            field: None,
        }
    }

    fn confirm_delete(text: String) -> TemplateBox {
        TemplateBox {
            badge: true,
            ..TemplateBox::new(Template::ShellNotice, text, vec![kit_tr!("yes"), kit_tr!("no")], 0)
        }
    }
}

/// The most characters of a program's name a box shows.
const PROGRAM_NAME_MAX: usize = 80;

pub fn shown_program(name: &str) -> String {
    reprisefs::names::shown_line(name, PROGRAM_NAME_MAX)
}

/// `cause`, then the question whether to take `pin` away.
fn remove_question(cause: String, pin: &Pin) -> String {
    let pin = match pin {
        Pin::Button(_) => "button",
        Pin::Icon(_) => "icon",
        Pin::Entry(_) | Pin::Leftovers(_) => "entry",
    };
    format!("{cause}\n\n{}", tr!("dlg-pin-remove-question", pin = pin))
}

/// A message box titled `title` with the theme icon `icon`: `t` with its buttons answering
/// `answers`, left to right.
pub(super) fn message(
    title: impl Into<String>,
    icon: Option<&str>,
    t: TemplateBox,
    answers: Vec<Outcome>,
) -> Dialog {
    let t = TemplateBox { icon: icon.is_some(), ..t };
    Dialog {
        icon: icon.map(Into::into),
        text: t.text.clone(),
        ..Dialog::new(
            title,
            Style::Form(Box::new(FormDialog::unbuilt(
                Measured::Template(t),
                FormKind::Message(answers),
            ))),
            Placement::Center,
        )
    }
}

/// A question whose Allow lasts, on a consent form: `buttons` answer `answers`, left to right, and
/// the last of them, Cancel, is the default.
fn consent_question(text: String, buttons: Vec<String>, answers: Vec<Outcome>) -> Dialog {
    let fields = reprisekit::controls::msgbox::Fields {
        text: text.clone(),
        // The column the dialog's own icon is drawn in.
        icon: Some(crate::raster::Canvas::new(32, 32)),
        default: buttons.len() - 1,
        buttons,
        ..Default::default()
    };
    Dialog {
        icon: Some("dialog-warning".into()),
        text,
        ..Dialog::new(
            reprisefs::program::ask_title(),
            Style::Form(Box::new(FormDialog::unbuilt(
                Measured::Consent(fields),
                FormKind::Message(answers),
            ))),
            Placement::Center,
        )
    }
}

/// A box on Run's template titled `title` with the theme icon `icon`: `text` over the field
/// `(label, combo, scope)` and `buttons`, the first the default.
fn field_box(
    title: String,
    icon: &str,
    text: String,
    (label, combo, scope): (String, Combo, Option<Scope>),
    buttons: Vec<String>,
    kind: FormKind,
    placement: Placement,
) -> Dialog {
    let t = TemplateBox {
        field: Some(Box::new(TemplateField {
            field: reprisekit::controls::dlgtemplate::Field { label, combo },
            complete: scope.map(PathComplete::new),
        })),
        ..TemplateBox::new(Template::Run, text.clone(), buttons, 0)
    };
    Dialog {
        icon: Some(icon.into()),
        text,
        ..Dialog::new(
            title,
            Style::Form(Box::new(FormDialog::unbuilt(Measured::Template(t), kind))),
            placement,
        )
    }
}

pub(super) fn button(label: &str, action: Outcome, default: bool) -> DialogButton {
    DialogButton { label: label.into(), action, default, choice: None, enabled: true, tip: None }
}

impl Dialog {
    /// The session-end prompt: programs Log Off, Turn Off or Restart waits for, with End Now and
    /// Cancel.
    pub fn end_session(fields: &reprisekit::controls::endsession::Fields) -> Dialog {
        let icon = match fields.goal {
            Goal::LogOff => "system-log-out",
            Goal::TurnOff | Goal::Restart => "system-shutdown",
        };
        let measured = Measured::EndSession(fields.clone());
        let style = Style::Form(Box::new(FormDialog::unbuilt(measured, FormKind::EndSession)));
        Dialog { icon: Some(icon.into()), ..Dialog::new(fields.title(), style, Placement::Center) }
    }

    pub fn location_prompt(fields: &reprisekit::controls::locationprompt::Fields) -> Dialog {
        use reprisekit::controls::locationprompt;
        Dialog::new(
            locationprompt::title(),
            Style::Form(Box::new(FormDialog::unbuilt(
                Measured::Location(fields.clone()),
                FormKind::Location(fields.app.id.clone()),
            ))),
            Placement::Center,
        )
    }

    /// Have the session-end prompt say what became of the programs that closed; true when that is
    /// new, and the prompt is to be fitted again.
    pub(crate) fn set_closed(&mut self, closed: reprisekit::controls::endsession::Closed) -> bool {
        let Style::Form(f) = &mut self.style else {
            return false;
        };
        match &mut f.measured {
            Some(Measured::EndSession(fields)) if fields.closed != closed => {
                fields.closed = closed;
                true
            }
            _ => false,
        }
    }

    pub fn end_session_form(&mut self) -> Option<&mut reprisekit::controls::form::Form> {
        match &mut self.style {
            Style::Form(f) if f.kind == FormKind::EndSession => Some(f.open_page_mut()),
            _ => None,
        }
    }

    /// It opens on the last command in `history` (newest first), selected.
    pub fn run(history: &[String]) -> Dialog {
        let items: Vec<&str> = history.iter().map(String::as_str).collect();
        let mut combo = Combo::new(&items, 0, LIST_ROWS);
        combo.edit =
            Some(TextEdit::new(history.first().cloned().unwrap_or_default(), !history.is_empty()));
        let buttons = vec![kit_tr!("ok"), kit_tr!("cancel"), tr!("dlg-run-browse")];
        let field = (tr!("dlg-run-open"), combo, Some(Scope::Shell));
        Dialog {
            art: Some(reprisekit::art::icons::RUN),
            help: true,
            ..field_box(
                tr!("dlg-run-title"),
                reprisekit::icontheme::RUN_ICON,
                tr!("dlg-run-text"),
                field,
                buttons,
                FormKind::Run,
                Placement::ByStart,
            )
        }
    }

    /// Task Manager's Create New Task: the Run box under its own title, over Task Manager's
    /// frame `over`.
    pub fn new_task(history: &[String], over: Rect) -> Dialog {
        Dialog {
            title: tr!("dlg-new-task-title"),
            placement: Placement::Over(over),
            ..Dialog::run(history)
        }
    }

    /// Rename Desktop for desktop `n`: Run's box with its `name` (if any) in the field, selected.
    pub fn rename_desktop(n: usize, name: Option<&String>) -> Dialog {
        let name = name.map_or("", |s| s.trim());
        let mut combo = Combo::new(&[], 0, LIST_ROWS);
        combo.edit = Some(TextEdit::new(name.to_string(), !name.is_empty()));
        field_box(
            tr!("dlg-rename-desktop-title"),
            "preferences-desktop",
            tr!("dlg-rename-desktop-text", number = (n + 1).to_string()),
            (tr!("dlg-rename-desktop-name"), combo, None),
            vec![kit_tr!("ok"), kit_tr!("cancel")],
            FormKind::Rename(n),
            Placement::Center,
        )
    }

    /// The Start menu's program `names` Run's completion lists for a line with no path.
    pub fn set_run_names(&mut self, names: Vec<String>) {
        if let Some(f) = self.form_mut() {
            if let Some((pc, _)) = f.form.completion_mut() {
                pc.set_names(names.clone());
            }
            if let Some(Measured::Template(TemplateBox { field: Some(field), .. })) =
                &mut f.measured
                && let Some(pc) = &mut field.complete
            {
                pc.set_names(names);
            }
        }
    }

    pub fn tray_customize(t: TrayCustomize) -> Dialog {
        Dialog {
            help: true,
            ..Dialog::new(t.words().title(), Style::TrayCustomize(Box::new(t)), Placement::Center)
        }
    }

    pub(super) fn tray_outcome(ev: traycustomize::Event) -> Outcome {
        match ev {
            traycustomize::Event::None => Outcome::Nothing,
            traycustomize::Event::Redraw => Outcome::Redraw,
            traycustomize::Event::Cancel => Outcome::Close,
            traycustomize::Event::Accept(c) => Outcome::TrayChoices(c),
            traycustomize::Event::System => Outcome::TraySystemIcons,
        }
    }

    /// Yes only takes the icon off the desktop: the folder behind Documents or Home is left alone.
    pub fn confirm_hide(place: crate::desktop::Place, label: &str) -> Dialog {
        let restore = match place {
            crate::desktop::Place::Documents | crate::desktop::Place::Home => {
                tr!("dlg-hide-restore-folder")
            }
            _ => tr!("dlg-hide-restore"),
        };
        let text = tr!("dlg-hide-text", label = label, restore = restore);
        Dialog {
            art: {
                use reprisekit::art::icons::{FOLDER_PAGE, Icon};
                static ART: &[&Icon] = &[&FOLDER_PAGE];
                Some(ART)
            },
            ..message(
                tr!("dlg-confirm-delete-title"),
                Some("folder-documents"),
                TemplateBox::confirm_delete(text),
                vec![Outcome::HideSystemIcon(place.name().into()), Outcome::Close],
            )
        }
    }

    /// Yes makes `edit`, its Delete or Hide; No and Escape keep the row.
    pub fn confirm_delete_start_row(label: &str, edit: repriseconf::startmenu::RowEdit) -> Dialog {
        message(
            tr!("dlg-confirm-delete-title"),
            Some("user-trash-full"),
            TemplateBox::confirm_delete(tr!("dlg-start-row-delete-text", label = label)),
            vec![Outcome::DeleteStartRow(edit), Outcome::Close],
        )
    }

    /// `hide` names system icons as `system_icons` does. Yes takes them off the desktop and deletes
    /// `files` as Delete on them would, which asks only when it is set to; No deletes nothing.
    pub fn confirm_delete_icons(hide: Vec<String>, files: Vec<std::path::PathBuf>) -> Dialog {
        let restore = if files.is_empty() {
            tr!("dlg-icons-restore")
        } else {
            tr!("dlg-icons-restore-files")
        };
        message(
            tr!("dlg-confirm-delete-title"),
            Some("folder"),
            TemplateBox::confirm_delete(tr!("dlg-icons-text", restore = restore)),
            vec![Outcome::DeleteIcons { hide, files }, Outcome::Close],
        )
    }

    /// Settings... opens where the shortcut itself can be turned off; without `settings` (the login
    /// screen) it is greyed and the text leaves it out.
    pub fn key_aid_prompt(aid: crate::keyfilter::Aid, settings: bool) -> Dialog {
        use crate::keyfilter::Aid;
        let title = match aid {
            Aid::StickyKeys => tr!("dlg-key-aid-sticky-title"),
            Aid::SlowKeys => tr!("dlg-key-aid-slow-title"),
            Aid::MouseKeys => tr!("dlg-key-aid-mouse-title"),
        };
        let text = match aid {
            Aid::StickyKeys => tr!("dlg-key-aid-sticky-text"),
            Aid::SlowKeys => tr!("dlg-key-aid-slow-text"),
            Aid::MouseKeys => tr!("dlg-key-aid-mouse-text"),
        };
        let argv = aid.settings_argv().join(" ");
        shortcut_prompt(title, text, Outcome::TurnOn(aid), argv, settings)
    }

    /// As [`Dialog::key_aid_prompt`]: Yes switches High Contrast on (`on`) or off.
    pub fn high_contrast_prompt(on: bool, settings: bool) -> Dialog {
        let text = match on {
            true => tr!("dlg-high-contrast-on-text"),
            false => tr!("dlg-high-contrast-off-text"),
        };
        let argv = crate::highcontrast::SETTINGS_ARGV.join(" ");
        shortcut_prompt(
            tr!("dlg-high-contrast-title"),
            text,
            Outcome::HighContrast(on),
            argv,
            settings,
        )
    }

    pub fn ease_of_access(fields: &reprisekit::controls::easeofaccess::Fields) -> Dialog {
        use reprisekit::controls::easeofaccess;
        let (form, client) = easeofaccess::form(fields);
        let form = FormDialog::from_client(client, form, FormKind::EaseOfAccess);
        Dialog::new(easeofaccess::title(), Style::Form(Box::new(form)), Placement::Center)
    }

    /// For a window whose client did not answer a ping after it was asked to close. End Now ends
    /// `proc`, Cancel (the default) leaves it running.
    pub fn end_program(program: &str, proc: crate::hang::Proc) -> Dialog {
        let text = tr!("dlg-end-program-text");
        let m = Measured::EndProgram {
            text: text.clone(),
            buttons: vec![tr!("dlg-end-program-end"), kit_tr!("cancel")],
        };
        let answers = vec![Outcome::EndProgram(proc), Outcome::Close];
        Dialog {
            icon: Some("application-x-executable".into()),
            text,
            ..Dialog::new(
                tr!("dlg-end-program-title", program = program),
                Style::Form(Box::new(FormDialog::unbuilt(m, FormKind::Message(answers)))),
                Placement::Center,
            )
        }
    }

    /// The question `q` before the `program` file at `path` runs (`confirm_scripts`); a script's
    /// first button runs it as `open` says, the next the other way. Cancel is the default.
    pub fn ask_run(
        path: std::path::PathBuf,
        open: reprisefs::program::ScriptOpen,
        program: reprisefs::program::Program,
        q: &reprisefs::program::Question,
    ) -> Dialog {
        Dialog::run_question(&path, q, open, |run| Outcome::Script {
            path: path.clone(),
            run,
            program,
            how: q.answered(),
        })
    }

    /// The question `q` before `path`, which its type's program runs, opens in `with` (a desktop
    /// entry id) or its default program; Run remembers the pick, Cancel is the default.
    pub fn ask_open(
        path: std::path::PathBuf,
        with: Option<reprisefs::apps::DesktopId>,
        recent: bool,
        q: &reprisefs::program::Question,
    ) -> Dialog {
        Dialog::run_question(&path, q, Default::default(), |_| Outcome::OpenRunnable {
            path: path.clone(),
            with: with.clone(),
            recent,
            how: q.answered(),
        })
    }

    /// The question `q` before the program at `path` gets the execute bit it lacks and runs, a
    /// script as `open` says, on a consent form, as the permission lasts; Cancel is the default.
    pub fn ask_allow(
        path: std::path::PathBuf,
        open: reprisefs::program::ScriptOpen,
        q: &reprisefs::program::Question,
    ) -> Dialog {
        let (text, shown) = (q.text(&path), q.shown());
        consent_question(
            text,
            RunButton::labels(&q.asked.buttons(open)),
            vec![Outcome::AllowRun { path, open, shown }, Outcome::Close],
        )
    }

    /// The question `q` before the AppImage of `documents` opens them: [`Dialog::ask_run`]'s, or
    /// [`Dialog::ask_allow`]'s for one that lacks the execute bit.
    pub fn ask_open_in(documents: super::InImage, q: &reprisefs::program::Question) -> Dialog {
        use reprisefs::program::Asked;
        let run = |allow| Outcome::OpenIn { open: documents.clone(), allow, how: q.answered() };
        let (image, open) = (&documents.image, Default::default());
        match q.asked {
            Asked::CannotRun { .. } => {
                Dialog::error(&reprisefs::program::ask_title(), q.text(image))
            }
            Asked::Allow => consent_question(
                q.text(image),
                RunButton::labels(&q.asked.buttons(open)),
                vec![run(Some(q.shown())), Outcome::Close],
            ),
            _ => Dialog::run_question(image, q, open, |_| run(None)),
        }
    }

    /// Before a `.desktop` file not allowed to launch yet opens: Allow Launching only when the
    /// whole command line shows.
    pub fn ask_launcher(path: std::path::PathBuf, ask: &reprisefs::program::LauncherAsk) -> Dialog {
        use reprisefs::program::LauncherButton;
        let (buttons, answers) = (ask.buttons().iter())
            .map(|b| {
                let path = path.clone();
                let answer = match b {
                    LauncherButton::Allow => {
                        Outcome::Launcher { path, allow: Some(Box::new(ask.clone())) }
                    }
                    LauncherButton::AsText => Outcome::Launcher { path, allow: None },
                    LauncherButton::Cancel => Outcome::Close,
                };
                (b.label(), answer)
            })
            .unzip();
        consent_question(ask.text.clone(), buttons, answers)
    }

    /// For a file whose name ended in `ending`; No, the default, goes back to what was `typed`.
    pub fn ask_new_ending(
        path: std::path::PathBuf,
        name: String,
        typed: String,
        ending: &str,
    ) -> Dialog {
        let t = TemplateBox::new(
            Template::MessageBox,
            reprisefs::names::new_ending_text(&name, ending),
            vec![kit_tr!("yes"), kit_tr!("no")],
            1,
        );
        let no = Outcome::RetypeName { path: path.clone(), typed };
        let answers = vec![Outcome::RenameFile { path, name }, no];
        message(tr!("dlg-edit-rename"), Some("dialog-warning"), t, answers)
    }

    /// For more `icons` than open unasked ([`reprisefs::program::OPEN_UNASKED`]).
    pub fn ask_open_many(
        icons: Vec<crate::desktop::IconId>,
        open: reprisefs::program::ScriptOpen,
        run: Option<crate::desktop::IconId>,
    ) -> Dialog {
        use reprisefs::program::{open_many_text, open_many_title};
        let buttons = vec![kit_tr!("yes"), kit_tr!("no")];
        let t = TemplateBox::new(Template::MessageBox, open_many_text(icons.len()), buttons, 1);
        let answers = vec![Outcome::OpenIcons { icons, open, run }, Outcome::Close];
        message(open_many_title(), Some("dialog-warning"), t, answers)
    }

    pub fn ask_mount(path: std::path::PathBuf) -> Dialog {
        use reprisefs::udisks::{mount_buttons, mount_text, mount_title};
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let t =
            TemplateBox::new(Template::MessageBox, mount_text(&name), mount_buttons().into(), 1);
        let answers = vec![Outcome::MountImage(path.clone()), Outcome::Close];
        message(mount_title(), Some("dialog-warning"), t, answers)
    }

    pub fn ask_small_background(path: std::path::PathBuf) -> Dialog {
        use repriseconf::wallpaper::{small_buttons, small_text};
        let t = TemplateBox::new(Template::MessageBox, small_text(), small_buttons().into(), 0);
        let set = |centered| Outcome::SetBackground { path: path.clone(), centered };
        let answers = vec![set(true), set(false), Outcome::Close];
        message(tr!("desk-background-small-title"), Some("dialog-warning"), t, answers)
    }

    /// For a Start menu entry whose AppImage is gone: Remove takes the entry out of the menu.
    pub fn ask_remove_from_start(path: std::path::PathBuf) -> Dialog {
        let (text, buttons) = reprisefs::appimage::gone_question(&path);
        let t = TemplateBox::new(Template::MessageBox, text, buttons.into(), 1);
        let answers = vec![Outcome::RemoveFromStart(path), Outcome::Close];
        message(reprisefs::program::ask_title(), Some("dialog-warning"), t, answers)
    }

    pub fn file_gone(path: &std::path::Path) -> Dialog {
        let file = path.file_name().unwrap_or(path.as_os_str());
        let file = reprisefs::names::shown_line(&file.to_string_lossy(), usize::MAX);
        let text = tr!("dlg-file-gone", file = file.as_str());
        Dialog::error(&reprisefs::program::ask_title(), text)
    }

    /// `pin`, shown as `name`, has nothing left to start: Remove takes it away.
    pub fn ask_remove_pin(name: &str, gone: &reprisefs::apps::Gone, pin: Pin) -> Dialog {
        let name = shown_program(name);
        let cause = match gone {
            reprisefs::apps::Gone::Program => {
                tr!("dlg-pin-program-gone", name = name.as_str())
            }
            reprisefs::apps::Gone::File(file) => {
                let file = file.file_name().unwrap_or_default().to_string_lossy();
                let file = reprisefs::names::shown_line(&file, usize::MAX);
                tr!("dlg-pin-file-gone", name = name.as_str(), file = file)
            }
            reprisefs::apps::Gone::Folder(dir) => {
                let dir = reprisefs::names::shown_line(&dir.to_string_lossy(), usize::MAX);
                tr!("dlg-pin-folder-gone", name = name.as_str(), folder = dir)
            }
        };
        Dialog::remove_pin_box(name, remove_question(cause, &pin), pin)
    }

    /// [`Dialog::ask_remove_pin`] where the program was uninstalled under Wine
    /// ([`reprisefs::wine::lacks_shortcut`]), naming the entries [`Pin::Leftovers`] takes.
    pub fn ask_remove_uninstalled(name: &str, pin: Pin) -> Dialog {
        const NAMED: usize = 10;
        let name = shown_program(name);
        let text = match &pin {
            Pin::Leftovers(left) => {
                let names: Vec<String> =
                    (left.iter().take(NAMED)).map(|l| shown_program(&l.name)).collect();
                let more = left.len() - names.len();
                let names = reprisekit::controls::msgbox::Message::list(&names, more).text;
                tr!("dlg-pin-wine-left", name = name.as_str(), count = left.len(), names = names)
            }
            Pin::Button(_) | Pin::Icon(_) | Pin::Entry(_) => {
                remove_question(tr!("dlg-pin-wine-gone", name = name.as_str()), &pin)
            }
        };
        Dialog::remove_pin_box(name, text, pin)
    }

    fn remove_pin_box(name: String, text: String, pin: Pin) -> Dialog {
        let buttons = vec![tr!("desk-widget-remove"), kit_tr!("cancel")];
        let t = TemplateBox::new(Template::MessageBox, text, buttons, 1);
        let answers = vec![Outcome::RemovePin(pin), Outcome::Close];
        message(name, Some("dialog-warning"), t, answers)
    }

    /// The run question `q` about `path`: a Run button answers `run` with how a script runs, Open in
    /// Notepad `run` with None; the last, Cancel, is the default.
    fn run_question(
        path: &std::path::Path,
        q: &reprisefs::program::Question,
        open: reprisefs::program::ScriptOpen,
        run: impl Fn(Option<reprisefs::program::ScriptOpen>) -> Outcome,
    ) -> Dialog {
        let buttons = q.asked.buttons(open);
        let answers: Vec<Outcome> = (buttons.iter())
            .map(|b| match b {
                RunButton::Run(open) => run(Some(*open)),
                RunButton::Notepad => run(None),
                RunButton::Allow | RunButton::Cancel | RunButton::Ok => Outcome::Close,
            })
            .collect();
        let t = TemplateBox::new(
            Template::MessageBox,
            q.text(path),
            RunButton::labels(&buttons),
            answers.len() - 1,
        );
        message(reprisefs::program::ask_title(), Some("dialog-warning"), t, answers)
    }

    pub fn error(title: &str, text: String) -> Dialog {
        let t = TemplateBox::new(Template::MessageBox, text, vec![kit_tr!("ok")], 0);
        message(title, Some("dialog-error"), t, vec![Outcome::Close])
    }

    pub fn notice(title: &str, text: String) -> Dialog {
        let t = TemplateBox::new(Template::MessageBox, text, vec![kit_tr!("ok")], 0);
        message(title, Some("dialog-information"), t, vec![Outcome::Close])
    }

    /// The Run box stays open under it.
    pub fn run_not_found(word: &str) -> Dialog {
        Dialog::error(word, tr!("dlg-run-not-found", word = word))
    }

    /// Over the Run box, whose line may still open.
    pub fn run_waits() -> Dialog {
        Dialog::notice(&tr!("dlg-run-title"), tr!("dlg-run-waits"))
    }

    /// `share` is the SMB address to type instead; the Run box stays open under it.
    pub fn run_other_computer(address: &str, share: &str) -> Dialog {
        let text = tr!("dlg-run-other-computer", address = address, share = share);
        Dialog::error(address, text)
    }

    /// The Run box stays open under it.
    pub fn run_no_opener(address: &str) -> Dialog {
        Dialog::error(address, tr!("dlg-run-no-opener", address = address))
    }

    /// A command line and a desktop entry's `Exec` hold text only, so a program whose name is not
    /// UTF-8 cannot be run from one.
    pub fn not_utf8_program(title: &str, path: &std::path::Path) -> Dialog {
        Dialog::error(title, tr!("dlg-not-utf8", path = path.display().to_string()))
    }

    /// Log Off runs the `exit` action and holds the focus.
    pub fn log_off(leave: Leave) -> Dialog {
        Dialog::welcome(
            Welcome {
                panel: Panel::log_off(leave),
                actions: vec![
                    (Choice::SwitchUser, Outcome::SwitchUser),
                    (Choice::Disconnect, Outcome::Disconnect),
                    (Choice::Lock, Outcome::Act(Action::Lock)),
                    (Choice::LogOff, Outcome::Act(Action::Exit)),
                ],
                always_blue: false,
                updates: false,
                restart_into_need: 0,
                classic: None,
            },
            "system-log-out",
        )
    }

    /// Disconnect stands in Stand By's place with `disconnect`; Stand By and Hibernate are greyed
    /// or left out while their command is unset.
    pub fn turn_off(power: &PowerConfig, disconnect: bool) -> Dialog {
        let set = |cmd: &str| !cmd.trim().is_empty();
        let first = if disconnect {
            First::Disconnect
        } else {
            First::StandBy { live: set(&power.standby), hibernate: set(&power.hibernate) }
        };
        Dialog::welcome(
            Welcome {
                panel: Panel::turn_off(first),
                actions: vec![
                    (Choice::Disconnect, Outcome::Disconnect),
                    (Choice::StandBy, Outcome::StandBy(power.standby.clone())),
                    (Choice::Hibernate, Outcome::Hibernate(power.hibernate.clone())),
                    (Choice::TurnOff, Outcome::EndSession(Goal::TurnOff, power.poweroff.clone())),
                    (Choice::Restart, Outcome::EndSession(Goal::Restart, power.reboot.clone())),
                ],
                always_blue: false,
                updates: true,
                restart_into_need: 0,
                classic: None,
            },
            "system-shutdown",
        )
    }

    /// Stand By and Hibernate are greyed; reprise-login is asked for Turn Off and Restart.
    pub fn greeter_turn_off() -> Dialog {
        use repriselogin::greeter::PowerAction;
        Dialog::welcome(
            Welcome {
                panel: Panel::turn_off(First::StandBy { live: false, hibernate: false }),
                actions: vec![
                    (Choice::TurnOff, Outcome::GreeterPower(PowerAction::PowerOff)),
                    (Choice::Restart, Outcome::GreeterPower(PowerAction::Reboot)),
                ],
                always_blue: false,
                updates: false,
                restart_into_need: 0,
                classic: None,
            },
            "system-shutdown",
        )
    }

    fn welcome(w: Welcome, icon: &str) -> Dialog {
        let title = w.panel.title.clone();
        let mut d = Dialog::new(title, Style::Welcome(Box::new(w)), Placement::UpperThird);
        d.icon = Some(icon.into());
        d.sync_welcome();
        d
    }

    /// A Welcome panel opening with the focus on `choice`, when that is live.
    pub fn picking(mut self, choice: Choice) -> Dialog {
        if let Style::Welcome(w) = &mut self.style
            && let Some(i) = w.panel.bigs.iter().position(|b| b.choice == choice)
        {
            w.panel.focus_on(reprisekit::powerpanel::Part::Big(i));
        }
        self.sync_welcome();
        self
    }

    pub fn always_blue(mut self) -> Dialog {
        if let Style::Welcome(w) = &mut self.style {
            w.always_blue = true;
        }
        self
    }
}

/// A shortcut's question on the key aid template: Yes answers `yes`, No closes, Settings...
/// spawns `argv` (greyed without `settings`).
fn shortcut_prompt(
    title: String,
    text: String,
    yes: Outcome,
    argv: String,
    settings: bool,
) -> Dialog {
    let text = match settings {
        true => format!("{text}\n{}", tr!("dlg-shortcut-settings-hint")),
        false => text,
    };
    let buttons = vec![kit_tr!("yes"), kit_tr!("no"), tr!("layout-menu-settings")];
    let t = TemplateBox {
        greyed: if settings { Vec::new() } else { vec![2] },
        text_h: Some(KEY_AID_TEXT_H),
        ..TemplateBox::new(Template::KeyAid, text, buttons, 0)
    };
    let answers = vec![yes, Outcome::Close, Outcome::Spawn(argv)];
    Dialog { placement: Placement::CenterAs(180), ..message(title, None, t, answers) }
}
