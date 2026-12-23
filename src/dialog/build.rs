//! Each kind of dialog's constructor.

use super::*;
use crate::config::PowerConfig;
use crate::theme::TextUnits;
use reprisefs::program::RunButton;
use reprisekit::controls::dlgtemplate::KEY_AID_TEXT_H;
use reprisekit::controls::pathcomplete::Scope;
use reprisekit::{kit_tr, tr};

impl TemplateBox {
    /// A box on `template` with the icon's room, `text` and `buttons`, the `default`-th focused.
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
            max_w: 0,
        }
    }

    /// A Confirm Delete box: the badge over the icon, Yes and No, Yes the default.
    fn confirm_delete(text: String) -> TemplateBox {
        TemplateBox {
            badge: true,
            ..TemplateBox::new(
                Template::ShellNotice,
                text,
                vec![kit_tr!("yes"), kit_tr!("no")],
                0,
            )
        }
    }
}

/// The most characters of a program's name a box shows.
const PROGRAM_NAME_MAX: usize = 80;

/// A program's `name`, its entry's `Name=`, as a box shows it.
pub fn shown_program(name: &str) -> String {
    reprisefs::names::shown_line(name, PROGRAM_NAME_MAX)
}

/// What the `dlg-pin-*` messages call `pin`.
fn pinned(pin: &Pin) -> &'static str {
    match pin {
        Pin::Button(_) => "button",
        Pin::Icon(_) => "icon",
        Pin::Entry(_) | Pin::Leftovers(_) => "entry",
    }
}

/// A message box titled `title` with the theme icon `icon`: `t` with its buttons answering
/// `answers`, left to right.
pub(super) fn message(
    title: impl Into<String>,
    icon: Option<&str>,
    t: TemplateBox,
    answers: Vec<Outcome>,
) -> Dialog {
    let t = TemplateBox {
        icon: icon.is_some(),
        ..t
    };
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

pub(super) fn button(label: &str, action: DialogAction, default: bool) -> DialogButton {
    DialogButton {
        label: label.into(),
        action,
        default,
        choice: None,
        enabled: true,
        tip: None,
    }
}

impl Dialog {
    /// The session-end prompt: programs Log Off, Turn Off or Restart waits for, with End Now and
    /// Cancel.
    pub fn end_session(
        fields: &reprisekit::controls::endsession::Fields,
        text: &TextRenderer,
        px: u32,
        u: TextUnits,
    ) -> Dialog {
        let icon = match fields.goal {
            Goal::LogOff => "system-log-out",
            Goal::TurnOff | Goal::Restart => "system-shutdown",
        };
        let measured = Measured::EndSession(fields.clone());
        let mut form = FormDialog::measured(measured, FormKind::EndSession, text, px, u);
        // It opens beside the question that has the keyboard, so the click that takes it over counts.
        form.form.set_armed();
        let style = Style::Form(Box::new(form));
        Dialog {
            icon: Some(icon.into()),
            ..Dialog::new(fields.title(), style, Placement::Center)
        }
    }

    /// The location prompt: may program `desktop_id` have the location.
    pub fn location_prompt(
        fields: &reprisekit::controls::locationprompt::Fields,
        desktop_id: String,
        text: &TextRenderer,
        px: u32,
        u: TextUnits,
    ) -> Dialog {
        use reprisekit::controls::locationprompt;
        Dialog::new(
            locationprompt::title(),
            Style::Form(Box::new(FormDialog::measured(
                Measured::Location(fields.clone()),
                FormKind::Location(desktop_id),
                text,
                px,
                u,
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

    /// The Run dialog: a command line, OK / Cancel / Browse. It opens on
    /// the last command in `history` (newest first), selected.
    pub fn run(history: &[String]) -> Dialog {
        let items: Vec<&str> = history.iter().map(String::as_str).collect();
        let mut combo = Combo::new(&items, 0, LIST_ROWS);
        combo.edit = Some(TextEdit::new(
            history.first().cloned().unwrap_or_default(),
            !history.is_empty(),
        ));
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
            if let Some(Measured::Template(TemplateBox {
                field: Some(field), ..
            })) = &mut f.measured
                && let Some(pc) = &mut field.complete
            {
                pc.set_names(names);
            }
        }
    }

    pub fn tray_customize(t: TrayCustomize) -> Dialog {
        Dialog {
            help: true,
            ..Dialog::new(
                t.words().title(),
                Style::TrayCustomize(Box::new(t)),
                Placement::Center,
            )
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

    /// "Confirm Delete" on a system icon: Yes only takes the icon off
    /// the desktop (the folder behind Documents or Home is left alone), No
    /// and Escape keep it. Listing it in `system_icons` again brings it
    /// back.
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
                vec![
                    Outcome::HideSystemIcon(place.config_name().into()),
                    Outcome::Close,
                ],
            )
        }
    }

    /// "Confirm Delete" on the Start menu's row `label`: Yes makes `edit`, its Delete or Hide, No
    /// and Escape keep the row.
    pub fn confirm_delete_start_row(label: &str, edit: repriseconf::startmenu::RowEdit) -> Dialog {
        message(
            tr!("dlg-confirm-delete-title"),
            Some("user-trash-full"),
            TemplateBox::confirm_delete(tr!("dlg-start-row-delete-text", label = label)),
            vec![Outcome::DeleteStartRow(edit), Outcome::Close],
        )
    }

    /// "Confirm Delete" on a multi-selection holding system icons, `hide`
    /// by their `system_icons` names, and the files `files`: Yes takes
    /// the icons off the desktop, and either answer goes on to ask about
    /// the files as Delete on them would; Escape does neither. With no
    /// files, the second line only says where the icons come back.
    pub fn confirm_delete_icons(hide: Vec<String>, files: Vec<std::path::PathBuf>) -> Dialog {
        let restore = if files.is_empty() {
            tr!("dlg-icons-restore")
        } else {
            tr!("dlg-icons-restore-files")
        };
        let no = Outcome::DeleteIcons {
            hide: Vec::new(),
            files: files.clone(),
        };
        message(
            tr!("dlg-confirm-delete-title"),
            Some("folder"),
            TemplateBox::confirm_delete(tr!("dlg-icons-text", restore = restore)),
            vec![Outcome::DeleteIcons { hide, files }, no],
        )
    }

    /// What a key aid's shortcut asks: turn the aid on (Yes), leave it
    /// off (No), or open its settings, where the shortcut itself can be
    /// turned off. Without `settings` (the login screen) Settings... is greyed and the text
    /// leaves it out.
    pub fn key_aid_prompt(aid: crate::keyfilter::Aid, settings: bool) -> Dialog {
        use crate::keyfilter::Aid;
        let title = match aid {
            Aid::StickyKeys => tr!("dlg-key-aid-sticky-title"),
            Aid::SlowKeys => tr!("dlg-key-aid-slow-title"),
            Aid::MouseKeys => tr!("dlg-key-aid-mouse-title"),
        };
        let text = match (aid, settings) {
            (Aid::StickyKeys, true) => tr!("dlg-key-aid-sticky-text"),
            (Aid::SlowKeys, true) => tr!("dlg-key-aid-slow-text"),
            (Aid::MouseKeys, true) => tr!("dlg-key-aid-mouse-text"),
            (Aid::StickyKeys, false) => tr!("dlg-key-aid-sticky-login-text"),
            (Aid::SlowKeys, false) => tr!("dlg-key-aid-slow-login-text"),
            (Aid::MouseKeys, false) => tr!("dlg-key-aid-mouse-login-text"),
        };
        let argv = aid.settings_argv().join(" ");
        shortcut_prompt(title, text, Outcome::TurnOn(aid), argv, settings)
    }

    /// What the High Contrast shortcut asks, on the key aids' box: switch High Contrast on (`on`)
    /// or off (Yes), leave it (No), or open the shortcut's check box in Settings. Without
    /// `settings` (the login screen) Settings... is greyed and the text leaves it out.
    pub fn high_contrast_prompt(on: bool, settings: bool) -> Dialog {
        let text = match (on, settings) {
            (true, true) => tr!("dlg-high-contrast-on-text"),
            (false, true) => tr!("dlg-high-contrast-off-text"),
            (true, false) => tr!("dlg-high-contrast-login-on-text"),
            (false, false) => tr!("dlg-high-contrast-login-off-text"),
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

    /// End Program, over a window whose client did not answer a ping
    /// after it was asked to close. `program` names the program in the
    /// caption; End Now ends `proc`, Cancel (the default) leaves it running.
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

    /// Name `program` in End Program's caption, once its process name is read.
    pub fn name_end_program(&mut self, program: &str) {
        self.title = tr!("dlg-end-program-title", program = program);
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
        let shown = q.shown();
        Dialog::allow_question(
            &path,
            open,
            q,
            Outcome::AllowRun {
                path: path.clone(),
                open,
                shown,
            },
        )
    }

    /// The question `q` before the AppImage of `documents` opens them: [`Dialog::ask_run`]'s, or
    /// [`Dialog::ask_allow`]'s for one that lacks the execute bit.
    pub fn ask_open_in(documents: super::InImage, q: &reprisefs::program::Question) -> Dialog {
        use reprisefs::program::Asked;
        let run = |allow| Outcome::OpenIn {
            open: documents.clone(),
            allow,
            how: q.answered(),
        };
        let (image, open) = (&documents.image, Default::default());
        match q.asked {
            Asked::CannotRun { .. } => {
                Dialog::error(&reprisefs::program::ask_title(), q.text(image))
            }
            Asked::Allow => Dialog::allow_question(image, open, q, run(Some(q.shown()))),
            _ => Dialog::run_question(image, q, open, |_| run(None)),
        }
    }

    fn allow_question(
        path: &std::path::Path,
        open: reprisefs::program::ScriptOpen,
        q: &reprisefs::program::Question,
        allow: Outcome,
    ) -> Dialog {
        let text = q.text(path);
        let fields = reprisekit::controls::msgbox::Fields {
            text: text.clone(),
            // The column the dialog's own icon is drawn in.
            icon: Some(crate::raster::Canvas::new(32, 32)),
            buttons: RunButton::labels(&q.asked.buttons(open)),
            default: 1,
            ..Default::default()
        };
        let answers = vec![allow, Outcome::Close];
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

    /// The box `ask` before the `.desktop` file at `path`, which is not allowed to launch yet,
    /// opens: the program and command line it runs, Allow Launching (only when the whole line
    /// shows), Open as Text and Cancel, the default, on a consent form.
    pub fn ask_launcher(
        path: std::path::PathBuf,
        ask: &reprisefs::program::LauncherAsk,
        text: &TextRenderer,
        px: u32,
        u: TextUnits,
    ) -> Dialog {
        use reprisekit::controls::msgbox;
        let buttons: Vec<String> = ask.buttons().iter().map(|b| b.label()).collect();
        let fields = msgbox::Fields {
            text: ask.text.clone(),
            // The column the dialog's own icon is drawn in.
            icon: Some(crate::raster::Canvas::new(32, 32)),
            default: buttons.len() - 1,
            buttons,
            ..Default::default()
        };
        Dialog {
            icon: Some("dialog-warning".into()),
            ..Dialog::new(
                reprisefs::program::ask_title(),
                Style::Form(Box::new(FormDialog::measured(
                    Measured::Consent(fields),
                    FormKind::Launcher(path, Box::new(ask.clone())),
                    text,
                    px,
                    u,
                ))),
                Placement::Center,
            )
        }
    }

    /// The question when desktop Undo would bin an item and its Recycle Bin refuses (`text`,
    /// [`reprisefs::undo::NoBin::question`]): Yes undoes `entry` again and deletes the item for
    /// good, No leaves the entry for a later Undo.
    pub fn ask_undo_erase(text: String, entry: reprisefs::undo::EntryId) -> Dialog {
        message(
            tr!("dlg-confirm-file-delete-title"),
            Some("text-x-generic"),
            TemplateBox::confirm_delete(text),
            vec![Outcome::UndoErase(entry), Outcome::Close],
        )
    }

    /// The question before the desktop file at `path`, whose name ended in `ending`, takes `name`:
    /// No, the default, goes back to what was `typed`.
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
        let no = Outcome::RetypeName {
            path: path.clone(),
            typed,
        };
        let answers = vec![Outcome::RenameFile { path, name }, no];
        message(tr!("dlg-edit-rename"), Some("dialog-warning"), t, answers)
    }

    /// The question before the disk image at `path` is mounted: Mount mounts it read-only,
    /// Cancel, the default, leaves it.
    pub fn ask_mount(path: std::path::PathBuf) -> Dialog {
        use reprisefs::udisks::{mount_buttons, mount_text, mount_title};
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let t = TemplateBox::new(
            Template::MessageBox,
            mount_text(&name),
            mount_buttons().into(),
            1,
        );
        let answers = vec![Outcome::MountImage(path.clone()), Outcome::Close];
        message(mount_title(), Some("dialog-warning"), t, answers)
    }

    /// The question on opening the Start menu entry of the AppImage at `path`, which is gone:
    /// Remove takes the entry out of the menu, Cancel, the default, leaves it.
    pub fn ask_remove_from_start(path: std::path::PathBuf) -> Dialog {
        let (text, buttons) = reprisefs::appimage::gone_question(&path);
        let t = TemplateBox::new(Template::MessageBox, text, buttons.into(), 1);
        let answers = vec![Outcome::RemoveFromStart(path), Outcome::Close];
        message(
            reprisefs::program::ask_title(),
            Some("dialog-warning"),
            t,
            answers,
        )
    }

    /// The error for the file at `path`, which was to be opened and is gone.
    pub fn file_gone(path: &std::path::Path) -> Dialog {
        let file = path.file_name().unwrap_or(path.as_os_str());
        let file = reprisefs::names::shown_line(&file.to_string_lossy(), usize::MAX);
        let text = tr!("dlg-file-gone", file = file.as_str());
        Dialog::error(&reprisefs::program::ask_title(), text)
    }

    /// The question on a click on `pin`, shown as `name`, which has nothing left to start: Remove
    /// takes it away, Cancel, the default, leaves it.
    pub fn ask_remove_pin(name: &str, gone: &reprisefs::apps::Gone, pin: Pin) -> Dialog {
        let name = shown_program(name);
        let pinned = pinned(&pin);
        let text = match gone {
            reprisefs::apps::Gone::Program => {
                tr!("dlg-pin-program-gone", name = name.as_str(), pin = pinned)
            }
            reprisefs::apps::Gone::File(file) => {
                let file = file.file_name().unwrap_or_default().to_string_lossy();
                let file = reprisefs::names::shown_line(&file, usize::MAX);
                tr!(
                    "dlg-pin-file-gone",
                    name = name.as_str(),
                    file = file,
                    pin = pinned
                )
            }
            reprisefs::apps::Gone::Folder(dir) => {
                let dir = reprisefs::names::shown_line(&dir.to_string_lossy(), usize::MAX);
                tr!(
                    "dlg-pin-folder-gone",
                    name = name.as_str(),
                    folder = dir,
                    pin = pinned
                )
            }
        };
        Dialog::remove_pin_box(name, text, pin)
    }

    /// [`Dialog::ask_remove_pin`] where the program was uninstalled under Wine
    /// ([`reprisefs::wine::lacks_shortcut`]), naming the entries [`Pin::Leftovers`] takes.
    pub fn ask_remove_uninstalled(name: &str, pin: Pin) -> Dialog {
        const NAMED: usize = 10;
        let name = shown_program(name);
        let text = match &pin {
            Pin::Leftovers(left) => {
                let names: Vec<String> = (left.iter().take(NAMED))
                    .map(|l| shown_program(&l.name))
                    .collect();
                let more = left.len() - names.len();
                let names = reprisekit::controls::msgbox::Message::list(&names, more).text;
                tr!(
                    "dlg-pin-wine-left",
                    name = name.as_str(),
                    count = left.len(),
                    names = names
                )
            }
            Pin::Button(_) | Pin::Icon(_) | Pin::Entry(_) => {
                tr!(
                    "dlg-pin-wine-gone",
                    name = name.as_str(),
                    pin = pinned(&pin)
                )
            }
        };
        Dialog::remove_pin_box(name, text, pin)
    }

    /// The box titled `name` that asks `text`: Remove for `pin`, and Cancel, the default.
    fn remove_pin_box(name: String, text: String, pin: Pin) -> Dialog {
        let buttons = vec![tr!("dlg-pin-remove"), kit_tr!("cancel")];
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
        message(
            reprisefs::program::ask_title(),
            Some("dialog-warning"),
            t,
            answers,
        )
    }

    /// The question when a restart target held a power action back (`text`): `go` goes ahead with
    /// `again` anyway, Cancel, the default, stays.
    pub fn power_anyway(
        title: &str,
        text: String,
        go: &str,
        again: crate::sessionend::Again,
    ) -> Dialog {
        let buttons = vec![go.to_string(), kit_tr!("cancel")];
        let t = TemplateBox::new(Template::MessageBox, text, buttons, 1);
        let answers = vec![Outcome::PowerAnyway(again), Outcome::Close];
        message(title, Some("dialog-warning"), t, answers)
    }

    /// Message box with the error icon and OK.
    pub fn error(title: &str, text: String) -> Dialog {
        let t = TemplateBox::new(Template::MessageBox, text, vec![kit_tr!("ok")], 0);
        message(title, Some("dialog-error"), t, vec![Outcome::Close])
    }

    /// Message box with the information icon and OK.
    pub fn notice(title: &str, text: String) -> Dialog {
        let t = TemplateBox::new(Template::MessageBox, text, vec![kit_tr!("ok")], 0);
        message(title, Some("dialog-information"), t, vec![Outcome::Close])
    }

    /// Run's answer to a line whose program `word` is not there; the Run box stays open under it.
    pub fn run_not_found(word: &str) -> Dialog {
        Dialog::error(word, tr!("dlg-run-not-found", word = word))
    }

    /// Run's answer to file `address` on another computer, `share` being the SMB address to type
    /// instead; the Run box stays open under it.
    pub fn run_other_computer(address: &str, share: &str) -> Dialog {
        let text = tr!("dlg-run-other-computer", address = address, share = share);
        Dialog::error(address, text)
    }

    /// The error for a picked program at `path` whose name is not
    /// UTF-8: a command line and a desktop entry's `Exec` hold text only,
    /// so it cannot be run from one.
    pub fn not_utf8_program(title: &str, path: &std::path::Path) -> Dialog {
        Dialog::error(
            title,
            tr!("dlg-not-utf8", path = path.display().to_string()),
        )
    }

    /// The Log Off panel: `leave` (Switch User or Disconnect), Lock, and Log Off, which runs the
    /// `exit` action and holds the focus.
    pub fn log_off(leave: Leave) -> Dialog {
        Dialog::welcome(
            Welcome {
                panel: Panel::log_off(leave),
                actions: vec![
                    (Choice::SwitchUser, DialogAction::SwitchUser),
                    (Choice::Disconnect, DialogAction::Disconnect),
                    (Choice::Lock, DialogAction::Act(Action::Lock)),
                    (Choice::LogOff, DialogAction::Act(Action::Exit)),
                ],
                always_blue: false,
                updates: false,
                classic: None,
            },
            "system-log-out",
        )
    }

    /// The Turn Off Computer panel running the `[power]` commands, Disconnect in Stand By's place
    /// with `disconnect`; Stand By and Hibernate are greyed or left out while their command is unset.
    pub fn turn_off(power: &PowerConfig, disconnect: bool) -> Dialog {
        let set = |cmd: &str| !cmd.trim().is_empty();
        let first = if disconnect {
            First::Disconnect
        } else {
            First::StandBy {
                live: set(&power.standby),
                hibernate: set(&power.hibernate),
            }
        };
        Dialog::welcome(
            Welcome {
                panel: Panel::turn_off(first),
                actions: vec![
                    (Choice::Disconnect, DialogAction::Disconnect),
                    (
                        Choice::StandBy,
                        DialogAction::StandBy(power.standby.clone()),
                    ),
                    (
                        Choice::Hibernate,
                        DialogAction::Hibernate(power.hibernate.clone()),
                    ),
                    (
                        Choice::TurnOff,
                        DialogAction::EndSession(Goal::TurnOff, power.poweroff.clone()),
                    ),
                    (
                        Choice::Restart,
                        DialogAction::EndSession(Goal::Restart, power.reboot.clone()),
                    ),
                ],
                always_blue: false,
                updates: true,
                classic: None,
            },
            "system-shutdown",
        )
    }

    /// The login screen's Turn Off Computer panel: Stand By and Hibernate greyed, Turn Off and
    /// Restart asked of reprise-login.
    pub fn greeter_turn_off() -> Dialog {
        use repriselogin::greeter::PowerAction;
        Dialog::welcome(
            Welcome {
                panel: Panel::turn_off(First::StandBy {
                    live: false,
                    hibernate: false,
                }),
                actions: vec![
                    (
                        Choice::TurnOff,
                        DialogAction::GreeterPower(PowerAction::PowerOff),
                    ),
                    (
                        Choice::Restart,
                        DialogAction::GreeterPower(PowerAction::Reboot),
                    ),
                ],
                always_blue: false,
                updates: false,
                classic: None,
            },
            "system-shutdown",
        )
    }

    /// A Welcome panel, its caption and task button wearing the theme icon `icon`.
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

    /// A Welcome panel drawn Blue under glass too.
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
    let buttons = vec![kit_tr!("yes"), kit_tr!("no"), tr!("dlg-key-aid-settings")];
    let t = TemplateBox {
        greyed: if settings { Vec::new() } else { vec![2] },
        text_h: Some(KEY_AID_TEXT_H),
        ..TemplateBox::new(Template::KeyAid, text, buttons, 0)
    };
    let answers = vec![yes, Outcome::Close, Outcome::Spawn(argv)];
    Dialog {
        placement: Placement::CenterAs(180),
        ..message(title, None, t, answers)
    }
}
