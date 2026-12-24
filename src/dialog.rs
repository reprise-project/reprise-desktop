//! Compositor dialogs (Run, confirmations, Properties, Open With, Welcome panels, forms): model,
//! layout, drawing. `dialogview.rs` puts them on the scene.

use self::Kind as FormKind;
use crate::config::Action;
use crate::raster::Rect;
use crate::text::{DialogFont, TextRenderer};
use crate::textedit::TextEdit;
use crate::theme::Theme;
use reprisekit::controls::combo::Combo;
use reprisekit::controls::dlgtemplate::Template;
use reprisekit::controls::endsession::Goal;
use reprisekit::controls::pathcomplete::PathComplete;
use reprisekit::controls::traycustomize::{self, TrayCustomize};
use reprisekit::frame::CaptionButton;
use reprisekit::pointer::Pointer;
use reprisekit::powerpanel::{Choice, First, Leave, Panel};

mod build;
pub use build::shown_program;
mod draw;
mod form;
mod input;
mod layout;
#[cfg(test)]
mod tests;
mod welcome;

pub use self::draw::{access, draw_at, draw_drop};
pub use self::form::{FormDialog, Kind, Measured, TemplateBox, TemplateField};
pub(crate) use self::input::tray_part;
pub(crate) use self::layout::FORM_CLIENT;
use self::layout::{CAPTION_H, DIALOG_FRAME, client_shift};
pub use self::layout::{DialogHit, DialogLayout, ICON_PX, caption_button};
use self::welcome::{IconButton, draw_icon_button, draw_welcome};

/// What pressing a button (or Enter for the default one) does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogAction {
    Cancel,
    /// Run this `[power]` standby command, reporting a refusal (`sessionend::sleep`).
    StandBy(String),
    /// Run this `[power]` hibernate command, as `StandBy` does.
    Hibernate(String),
    /// End the session toward `Goal`, then run this command (`sessionend`).
    EndSession(Goal, String),
    /// Turn Off or Restart from the Turn Off Computer panel while an offline update is prepared:
    /// [`DialogAction::EndSession`] doing as the Install updates check box says (`offlineupdate`).
    EndSessionUpdates {
        goal: Goal,
        cmd: String,
        updates: reprisekit::powerpanel::Updates,
    },
    /// The Turn Off Computer panel's Install updates check box.
    ToggleUpdates,
    /// Lock and hand the screen to the login screen (`loginlink::switch_user`).
    SwitchUser,
    /// Lock the console and let every remote client go (`console::disconnect`).
    Disconnect,
    /// Ask reprise-login to turn the machine off or restart it (`greeterview::power`).
    GreeterPower(repriselogin::greeter::PowerAction),
    /// Open the boot entries to restart into under the button (`restartinto`).
    RestartInto,
    Act(Action),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogButton {
    /// Label with an optional `&` access key.
    pub label: String,
    pub action: DialogAction,
    /// Drawn with the black default ring; Enter presses it.
    pub default: bool,
    /// A Welcome panel's big button: what it offers, drawn as its tile above the label.
    pub choice: Option<Choice>,
    /// Greyed out and inert (Stand By without power support).
    pub enabled: bool,
    /// Welcome balloon tip shown while the pointer rests on the button.
    pub tip: Option<String>,
}

pub const HISTORY_MAX: usize = 26;

/// The most rows Run's drop list shows.
pub const LIST_ROWS: usize = 8;

/// Add `cmd` to the front of `history` without the password of an address in it, dropping an
/// earlier copy and anything past `HISTORY_MAX`.
pub fn remember(history: &mut Vec<String>, cmd: &str) {
    let cmd = reprisefs::netshare::without_password(cmd);
    history.retain(|h| *h != cmd);
    history.insert(0, cmd);
    history.truncate(HISTORY_MAX);
}

/// How the dialog is drawn, with the state only that kind has.
#[derive(Clone, Debug, PartialEq)]
pub enum Style {
    /// Log Off or Turn Off Computer: the Blue `powerpanel`; under Classic the `powerbox` form, and
    /// under glass or a High Contrast scheme a framed dialog with push buttons, unless the panel
    /// is to be Blue there too.
    Welcome(Box<Welcome>),
    /// A form: the message boxes, Run, Rename Desktop, End Program, and the forms laid out
    /// around their measured text (the session-end prompt, the location prompt).
    Form(Box<FormDialog>),
    /// The `traycustomize` control in a fixed frame.
    TrayCustomize(Box<TrayCustomize>),
}

/// A Welcome panel's model and what each of its choices does; `d.buttons` are drawn from them
/// ([`Dialog::sync_welcome`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Welcome {
    pub panel: Panel,
    pub actions: Vec<(Choice, DialogAction)>,
    /// Drawn Blue under glass too, as the Blue Start menu opens it.
    pub always_blue: bool,
    /// Offers the Install updates check box while an offline update is prepared.
    pub updates: bool,
    /// The panel as a Classic box, which takes its keys and pointer; built by [`Dialog::fit`]
    /// under Classic.
    pub classic: Option<Box<FormDialog>>,
}

/// Where the dialog lands on the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Centred on the owner dialog for a child ([`over_owner`]), else on the usable area.
    Center,
    /// Centered across the usable area, top where a dialog this tall would have it.
    CenterAs(i32),
    /// Centered across the whole output, a third of the way down, for Welcome panels.
    UpperThird,
    /// Flush with the usable area's corner by the Start button
    /// ([`by_start`]), for Run.
    ByStart,
    /// Centred on a window's frame ([`over_owner`]), on the output under the frame's centre.
    Over(Rect),
    /// Centred on the usable area, or beside a window's box where that would cover it
    /// ([`clear_of`]), on the output under the box's centre.
    ClearOf(Rect),
}

/// Between a dialog and the window's box it stands beside.
const GAP: i32 = 12;

/// Top-left of a dialog `size` in `area` that leaves `other` in sight: centred, else above,
/// below, right or left of it, else where it covers the least of `other`'s buttons, then of the
/// rest.
pub fn clear_of(other: Rect, area: Rect, size: (i32, i32)) -> (i32, i32) {
    /// The bottom of a box that holds its buttons.
    const BUTTONS: i32 = 56;
    let across = other.x + (other.width - size.0) / 2;
    let down = other.y + (other.height - size.1) / 2;
    let places = [
        (
            area.x + (area.width - size.0) / 2,
            area.y + (area.height - size.1) / 2,
        ),
        (across, other.y - GAP - size.1),
        (across, other.bottom() + GAP),
        (other.right() + GAP, down),
        (other.x - GAP - size.0, down),
    ];
    let buttons = BUTTONS.min(other.height);
    let buttons = Rect::new(other.x, other.bottom() - buttons, other.width, buttons);
    let covered = |&(x, y): &(i32, i32)| {
        [buttons, other].map(|r| {
            let c = Rect::new(x, y, size.0, size.1).intersect(&r);
            i64::from(c.width.max(0)) * i64::from(c.height.max(0))
        })
    };
    let kept = places.map(|p| crate::window::keep_inside(p, size, area));
    kept.into_iter().min_by_key(covered).unwrap_or(places[0])
}

/// Top-left of a dialog `size` and of `other` that show both whole in `area`, for one [`clear_of`]
/// finds no room beside where it stands: the dialog above `other`, else left of it. None where
/// `area` is too small for the two.
pub fn share(other: Rect, area: Rect, size: (i32, i32)) -> Option<((i32, i32), (i32, i32))> {
    let kept = |x, y, size| crate::window::keep_inside((x, y), size, area);
    let across = other.x + (other.width - size.0) / 2;
    let down = other.y + (other.height - size.1) / 2;
    let (wide, high) = (size.0 + GAP + other.width, size.1 + GAP + other.height);
    let whole = (other.width, other.height);
    if high <= area.height && size.0.max(other.width) <= area.width {
        let y = area.y + (area.height - high) / 2;
        let below = y + size.1 + GAP;
        return Some((kept(across, y, size), kept(other.x, below, whole)));
    }
    (wide <= area.width && size.1.max(other.height) <= area.height).then(|| {
        let x = area.x + (area.width - wide) / 2;
        let right = x + size.0 + GAP;
        (kept(x, down, size), kept(right, other.y, whole))
    })
}

/// Top-left of a dialog `size` in the corner of `area` nearest the Start button of a bar along
/// `edge`, kept inside `area` (`window::keep_inside`).
pub fn by_start(area: Rect, edge: reprisekit::taskbar::Edge, size: (i32, i32)) -> (i32, i32) {
    use reprisekit::taskbar::Edge;
    let corner = match edge {
        Edge::Bottom => (area.x, area.bottom() - size.1),
        Edge::Top | Edge::Left => (area.x, area.y),
        Edge::Right => (area.right() - size.0, area.y),
    };
    crate::window::keep_inside(corner, size, area)
}

/// Top-left of a child dialog `size` centred on its owner's frame `owner`, kept inside `area`.
pub fn over_owner(owner: Rect, area: Rect, size: (i32, i32)) -> (i32, i32) {
    let centred = (
        owner.x + (owner.width - size.0) / 2,
        owner.y + (owner.height - size.1) / 2,
    );
    crate::window::keep_inside(centred, size, area)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub title: String,
    pub style: Style,
    pub placement: Placement,
    /// Icon theme name, drawn at 32 px left of the text or at a form's "icon" picture.
    pub icon: Option<String>,
    /// Reprise's own picture (its drawings, smallest first), drawn in the 32 px slot in place of
    /// `icon`, which still names the caption's and the switcher's icon.
    pub art: Option<&'static [&'static reprisekit::art::icons::Icon]>,
    pub text: String,
    /// A Welcome panel's buttons, drawn from its model ([`Dialog::sync_welcome`]).
    pub buttons: Vec<DialogButton>,
    /// ? button in the caption (Run).
    pub help: bool,
    /// The Welcome panel's button the pointer rests on or holds; a held one draws pushed while
    /// the pointer is on it and acts on release there.
    pub pointer: Pointer<usize>,
    /// The caption button a styled look lights under the pointer.
    pub caption_hot: Option<CaptionButton>,
    /// The caption button (close, or a windowed dialog's minimize) held by the pointer; it draws
    /// pushed while the pointer is on it and acts on release there.
    pub caption_box: Pointer<CaptionButton>,
    /// Pointer on the ? box; it does nothing when clicked.
    pub help_box: Pointer<()>,
}

impl Dialog {
    pub fn new(title: impl Into<String>, style: Style, placement: Placement) -> Dialog {
        Dialog {
            title: title.into(),
            style,
            placement,
            icon: None,
            art: None,
            text: String::new(),
            buttons: Vec::new(),
            help: false,
            pointer: Pointer::new(),
            caption_hot: None,
            caption_box: Pointer::new(),
            help_box: Pointer::new(),
        }
    }

    /// [`Dialog::fit`] on an output whose usable area is `area` big: the tray's Customize page
    /// lays itself out in the client a frame that size leaves, the session end's list gives up
    /// rows to fit its height, and a template box narrows to fit its width.
    pub fn fit_in(&mut self, theme: &Theme, text: &TextRenderer, area: (i32, i32), scale: i32) {
        let pad = DialogLayout::compute_client((0, 0))
            .framed(theme, self.help)
            .size;
        match &mut self.style {
            Style::TrayCustomize(t) => t.room = Some((area.0 - pad.0, area.1 - pad.1)),
            Style::Form(f) => match &mut f.measured {
                Some(Measured::EndSession(fields)) => {
                    fields.room = Some(theme.text.within(area.1 - pad.1));
                }
                Some(Measured::Template(t)) => t.max_w = area.0 - pad.0,
                _ => {}
            },
            _ => {}
        }
        self.fit(theme, text, scale);
    }

    /// Fit a form dialog to `theme` on an output at `scale`: a form laid out around measured
    /// text is built again, and a larger frame grows it.
    pub fn fit(&mut self, theme: &Theme, text: &TextRenderer, scale: i32) {
        match &mut self.style {
            Style::Form(f) => {
                f.remeasure(text, theme.fonts.size_px, theme.text, scale.max(1));
                let p = theme.paint();
                f.form.drawn_with(&p);
                f.fit_frame(client_shift(theme));
            }
            Style::TrayCustomize(t) => {
                t.metrics = theme.controls();
                t.set_wording(traycustomize::Wording::of(theme));
                t.fit(text, theme.fonts.size_px);
                self.title = t.words().title();
            }
            Style::Welcome(w) => {
                self.title = w.fit(theme, text, scale.max(1));
                self.sync_welcome();
            }
        }
    }

    /// What makes this dialog "the same window" as one already open: its title, its text and,
    /// for a message box, what its first button other than Cancel answers. Two questions about
    /// hiding different place icons both stay up, as do two errors with one title and different
    /// text, while Run stays single.
    pub fn identity(&self) -> (&str, &str, Option<&Outcome>) {
        let answer = self.answers().iter().find(|a| **a != Outcome::Close);
        (self.title.as_str(), self.text.as_str(), answer)
    }

    /// What a message box's buttons answer, left to right; none for any other dialog.
    pub fn answers(&self) -> &[Outcome] {
        match self.form().map(|f| &f.kind) {
            Some(FormKind::Message(answers)) => answers,
            _ => &[],
        }
    }

    /// Whether this is [`Dialog::power_anyway`]'s box.
    pub fn asks_anyway(&self) -> bool {
        (self.answers().iter()).any(|a| matches!(a, Outcome::PowerAnyway(_)))
    }

    /// The process End Program's End Now would end; None for any other dialog.
    pub fn end_program_proc(&self) -> Option<crate::hang::Proc> {
        self.answers().iter().find_map(|a| match a {
            Outcome::EndProgram(p) => Some(*p),
            _ => None,
        })
    }

    /// The pid of [`Dialog::end_program_proc`].
    #[cfg(test)]
    pub fn end_program_pid(&self) -> Option<i32> {
        self.end_program_proc().map(|p| p.pid)
    }

    /// Whether the dialog has a taskbar button: End Program, which stands for an unresponsive
    /// program, and a box among the windows ([`Dialog::among_windows`]).
    pub fn on_taskbar(&self) -> bool {
        let ends_session = matches!(&self.style, Style::Form(f) if f.kind == Kind::EndSession);
        ends_session || self.end_program_proc().is_some()
    }

    pub fn tray(&self) -> Option<&TrayCustomize> {
        match &self.style {
            Style::TrayCustomize(t) => Some(t),
            _ => None,
        }
    }

    pub(crate) fn tray_mut(&mut self) -> Option<&mut TrayCustomize> {
        match &mut self.style {
            Style::TrayCustomize(t) => Some(t),
            _ => None,
        }
    }

    /// A message box, whose window is an alert. A dialog with a field, a Welcome panel and the
    /// tray's page are not; an urgent prompt whose list only names what it waits on is.
    pub fn is_box(&self) -> bool {
        match &self.style {
            Style::Form(f) => match f.kind {
                FormKind::EndSession
                | FormKind::Location(_)
                | FormKind::Launcher(..)
                | FormKind::Message(_) => true,
                FormKind::Run | FormKind::Rename(_) | FormKind::Power(_) => false,
            },
            Style::Welcome(_) | Style::TrayCustomize(_) => false,
        }
    }

    /// A form dialog's form, or the Classic box of a Welcome panel.
    pub fn form(&self) -> Option<&FormDialog> {
        match &self.style {
            Style::Form(f) => Some(f),
            Style::Welcome(w) => w.classic.as_deref(),
            Style::TrayCustomize(_) => None,
        }
    }

    pub fn form_mut(&mut self) -> Option<&mut FormDialog> {
        match &mut self.style {
            Style::Form(f) => Some(f),
            Style::Welcome(w) => w.classic.as_deref_mut(),
            Style::TrayCustomize(_) => None,
        }
    }
}

#[cfg(test)]
impl Dialog {
    /// Run's or Rename Desktop's line, once fitted.
    pub(crate) fn field_edit(&self) -> Option<&crate::textedit::TextEdit> {
        use reprisekit::controls::form::Control;
        match &self.form()?.form.item(form::FIELD)?.control {
            Control::Combo(c) => c.edit.as_ref(),
            _ => None,
        }
    }

    /// Where Run's or Rename Desktop's field draws, once fitted.
    pub(crate) fn field_rect(&self) -> Option<Rect> {
        self.form()?.form.rect(form::FIELD)
    }

    /// The field's path completion and its line, once fitted.
    pub(crate) fn completion(
        &mut self,
    ) -> Option<(
        &mut reprisekit::controls::pathcomplete::PathComplete,
        &mut crate::textedit::TextEdit,
    )> {
        self.form_mut()?.form.completion_mut()
    }

    /// A built form's push buttons in order: each label, whether it is live and whether it is
    /// the default.
    pub(crate) fn message_buttons(&self) -> Vec<(String, bool, bool)> {
        use reprisekit::controls::form::Control;
        let Some(form) = self.form().map(|f| &f.form) else {
            return Vec::new();
        };
        let default = form.default_button();
        (form.items.iter().enumerate())
            .filter_map(|(i, it)| match &it.control {
                Control::Button { label, enabled, .. } => {
                    Some((label.clone(), *enabled, default == Some(i)))
                }
                _ => None,
            })
            .collect()
    }
}

/// A file of its own that starts a program, which may be gone while the file stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pin {
    /// The Quick Launch button or pinned task button of this file.
    Button(String),
    /// The desktop icon of the launcher at this path.
    Icon(std::path::PathBuf),
    /// The user's own Start menu entry in this file.
    Entry(std::path::PathBuf),
    /// The Start menu entries a program uninstalled under Wine left, two or more.
    Leftovers(Vec<reprisefs::wine::Leftover>),
}

/// Documents to open in an AppImage, which go into the recent files with `recent` once it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InImage {
    pub image: std::path::PathBuf,
    pub docs: Vec<std::path::PathBuf>,
    pub recent: bool,
}

/// What the view does after a key or click.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Spawn(String),
    StandBy(String),
    Hibernate(String),
    EndSession(Goal, String),
    /// [`DialogAction::EndSessionUpdates`].
    EndSessionUpdates {
        goal: Goal,
        cmd: String,
        updates: reprisekit::powerpanel::Updates,
    },
    /// The session-end prompt's answer: End Now or Cancel.
    SessionEnd(reprisekit::controls::endsession::Choice),
    /// The location prompt's answer for the program `desktop_id`.
    Location {
        desktop_id: String,
        answer: reprisekit::controls::locationprompt::Answer,
    },
    SwitchUser,
    Disconnect,
    GreeterPower(repriselogin::greeter::PowerAction),
    /// [`DialogAction::RestartInto`], pressed from the keyboard with `keys`.
    RestartInto {
        keys: bool,
    },
    /// Go ahead with a power action a restart target held back (`sessionend::anyway`).
    PowerAnyway(crate::sessionend::Again),
    Notice(Box<Dialog>),
    /// The run question's answer for the `program` file at `path`: run it (a script as `run`
    /// says) while `how` holds, or (None) open it in Notepad.
    Script {
        path: std::path::PathBuf,
        run: Option<reprisefs::program::ScriptOpen>,
        program: reprisefs::program::Program,
        how: reprisefs::program::Confirm,
    },
    /// The run question's Run for a file its type's program runs: open it, while `how` holds, in
    /// `with` (a desktop entry id), else its default program, into the recent files with `recent`.
    OpenRunnable {
        path: std::path::PathBuf,
        with: Option<reprisefs::apps::DesktopId>,
        recent: bool,
        how: reprisefs::program::Confirm,
    },
    /// Run on an AppImage that opens documents, while `how` holds, or Allow and Run while it is the
    /// file `allow`.
    OpenIn {
        open: InImage,
        allow: Option<reprisefs::program::Shown>,
        how: reprisefs::program::Confirm,
    },
    /// Allow and Run on the program at `path`, which lacks the execute bit: set it and run the
    /// file, a script as `open` says, while it is the file `shown`.
    AllowRun {
        path: std::path::PathBuf,
        open: reprisefs::program::ScriptOpen,
        shown: reprisefs::program::Shown,
    },
    /// Yes to a new name of another type ([`Dialog::ask_new_ending`]): the desktop file at `path`
    /// takes `name`.
    RenameFile {
        path: std::path::PathBuf,
        name: String,
    },
    /// No to that question: the rename box of the desktop file at `path` opens again on `typed`.
    RetypeName {
        path: std::path::PathBuf,
        typed: String,
    },
    /// The Mount Disk Image question's Mount for the disk image at this path.
    MountImage(std::path::PathBuf),
    /// Remove, for the Start menu entry of the AppImage at this path, which is gone.
    RemoveFromStart(std::path::PathBuf),
    /// Remove, for a pin whose program is gone.
    RemovePin(Pin),
    /// The untrusted launcher box's answer for the `.desktop` file at `path`: Allow Launching
    /// while it holds the bytes the box showed and run the plan it showed, or (None) open it in
    /// Notepad.
    Launcher {
        path: std::path::PathBuf,
        allow: Option<Box<reprisefs::program::LauncherAsk>>,
    },
    /// The desktop Undo question's Yes: undo this entry again, deleting its item for good.
    UndoErase(reprisefs::undo::EntryId),
    /// Run what the user typed in the field: spawned like `Spawn`, and
    /// remembered in the Run history.
    Run(String),
    /// Rename Desktop's OK: desktop n's new name, the field's trimmed text.
    RenameDesktop(usize, String),
    Act(Action),
    BrowseRun,
    HideSystemIcon(String),
    /// Delete (or hide) a row of the Start menu.
    DeleteStartRow(repriseconf::startmenu::RowEdit),
    /// Take these `system_icons` off the desktop (none for No), then ask about deleting `files`.
    DeleteIcons {
        hide: Vec<String>,
        files: Vec<std::path::PathBuf>,
    },
    EndProgram(crate::hang::Proc),
    TurnOn(crate::keyfilter::Aid),
    /// Switch High Contrast on (true) or off.
    HighContrast(bool),
    TrayChoices(traycustomize::Choices),
    /// The tray's Customize asked for the system icons' list.
    TraySystemIcons,
}
