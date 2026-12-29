//! Explorer's modal dialogs in a child window.
//!
//! One child at a time: a box raised while another is up waits for it ([`Explorer::raise`]). Two
//! stack instead: the chooser's and the shortcut wizard's Browse... (`PROGRAM_BROWSE`), and the
//! error box of a refused name or a failed Make New Folder in the Move/Copy picker
//! (`browse::Errors`). The message, question, confirm and replace boxes keep only their fields and
//! focused button: their [`Form`] is built again for each draw and key ([`Explorer::box_form`]),
//! and the pointer acts on the form drawn last ([`Explorer::box_shown`]). A box that is read whole
//! ([`Confirm::read_whole`]) keeps its form, and how far it is scrolled with it.

use crate::icons::{IconSlot, land_picture};
use crate::props_dialog::{ADV_CANCEL, ADV_OK, ATTR_CANCEL, ATTR_OK, ATTR_SIZE, AttrConfirm};
use crate::zipkey::Unlocks;
use crate::{BTN_LEFT, Explorer};
use repriseapp::filedlg::Host;
use repriseapp::formscroll;
use repriseapp::oneshot::{self, Step};
use repriseapp::unlock::Unlock;
use repriseapp::{
    Caption, Child, Ctx, Event, HeldKey, KeyInput, PointerInput, Reply, WARNING_ICON, WinId,
};
use reprisefs::program::RunButton;
use reprisekit::controls::aboutbox;
use reprisekit::controls::browsefolder;
use reprisekit::controls::dlgtemplate::{self, FOLDER_TEXT_H, Template};
use reprisekit::controls::favorites;
use reprisekit::controls::filedlg::FileDlg;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::msgbox::{self, Message};
use reprisekit::controls::openwith::{self, OpenWith};
use reprisekit::controls::replacebox;
use reprisekit::raster::Canvas;
use reprisekit::textedit;
use reprisekit::tr;
use std::path::PathBuf;

pub const DIALOG: WinId = WinId::named("dialog");

/// The box window's twin: a box that comes up after another takes the one the last is not in
/// ([`Explorer::dialog_win`]).
pub const NEXT_DIALOG: WinId = DIALOG.named_in("next");

pub(crate) fn is_dialog(win: WinId) -> bool {
    win == DIALOG || win == NEXT_DIALOG
}

pub const PROGRAM_BROWSE: WinId = WinId::named("program browse");

pub use reprisefs::bincap::ConfirmKind;
use reprisefs::bincap::Plan;

/// What a question box asks, with what its answers act on.
pub(crate) enum Asks {
    /// Yes does with each path what its plan says.
    Delete { paths: Vec<PathBuf>, plans: Vec<Plan> },
    /// Yes erases what the Recycle Bin's Empty task counted.
    EmptyBin(reprisefs::trash::Counted),
    /// Yes erases these items of the Recycle Bin, as they were when the box went up.
    EraseFromBin(Vec<crate::fileops::AskedItem>),
    /// Yes deletes `paths`, entries of `zip`; `shown` is the listing the box was about when Undo
    /// cannot take that back.
    InZip {
        zip: PathBuf,
        paths: Vec<PathBuf>,
        shown: Option<std::sync::Arc<Vec<reprisefs::archive::Entry>>>,
    },
    /// Yes erases an item too big for its Recycle Bin, No leaves it; a batch adds Yes to All and
    /// Cancel.
    TooBig(reprisefs::bincap::TooBig),
    /// Yes undoes `entry` while it is the one Undo reverses next, erasing what its Recycle Bin
    /// refuses with `erase`. Asked before an Undo, or once one stopped at such an item.
    Undo { entry: reprisefs::undo::EntryId, erase: bool },
    /// Run runs a script as `open` says, or an AppImage with `docs`; Allow and Run sets its execute
    /// bit first, Open in Notepad opens it there.
    Run {
        path: PathBuf,
        docs: Vec<PathBuf>,
        open: reprisefs::program::ScriptOpen,
        question: reprisefs::program::Question,
    },
    /// Mount mounts this disk image.
    Mount(PathBuf),
    /// Center or Fill makes `picture` the background in `config`.
    SmallBackground { picture: PathBuf, config: PathBuf },
    /// An item of a job failed and the job holds for the answer: Skip, Skip All, Retry or
    /// Cancel ([`reprisefs::progress::Decision`]).
    Failed(reprisefs::progress::Asked),
    /// Allow Launching marks and launches the launcher at `path` while it holds the bytes `ask`
    /// read ([`Explorer::ask_launcher`]).
    Launcher { path: PathBuf, ask: Box<reprisefs::program::LauncherAsk> },
    /// Yes runs a job too large for Undo ([`Explorer::ask_without_undo`]).
    NoUndo(Box<crate::removing::PendingRemoval>),
    /// Yes restores items of the Recycle Bin to where a link leads.
    LinkedRestore(Box<crate::fileops::LinkedRestore>),
}

pub struct Confirm {
    pub title: String,
    pub text: String,
    pub min_text_h: Option<i32>,
    pub template: Template,
    pub icon: IconSlot,
    pub(crate) asks: Asks,
    /// Whether No is the default of a Delete that sends its items to the Recycle Bin too.
    pub(crate) risks: bool,
    /// The button Tab and the arrows moved the focus to, which each
    /// event's new form gets back; `None` ([`Confirm::default_button`]) when the prompt opens.
    pub focus: Option<&'static str>,
    /// A consent box ([`Form::set_consent`]), which waits as [`Explorer::box_holds_back`] says.
    pub consent: bool,
    /// Of a box that is read whole, with what it was laid out as; None until its window hears of
    /// it ([`Explorer::lay_whole_box`]).
    pub(crate) form: Option<(dlgtemplate::Layout, Box<Form>)>,
    held: HeldKey,
}

/// The buttons of the box a failed item raises, in [`Explorer::ask_failed`]'s order.
pub(crate) fn failed_buttons() -> [String; 4] {
    [
        tr!("dialogs-failed-buttons-skip"),
        tr!("dialogs-failed-buttons-skip-all"),
        tr!("dialogs-failed-buttons-retry"),
        reprisekit::kit_tr!("cancel"),
    ]
}

fn in_notepad(path: &std::path::Path) -> Reply {
    Reply {
        spawn: vec![reprisefs::program::notepad_argv(path)],
        spawn_app: Some(reprisefs::apps::AppId::from_static("reprise-notepad")),
        ..Reply::default()
    }
}

/// How long after a drop a box it raises asks to come up with the keyboard: the compositor
/// trusts a drop target's activation for as long.
pub(crate) const DROP_RAISE: std::time::Duration = std::time::Duration::from_secs(3);

pub(crate) use repriseapp::ERROR_ICON;
pub(crate) const TRASH_ICON: &[&str] = &["user-trash-full"];

impl Asks {
    /// Whether Yes erases anything rather than sending it to the Recycle Bin.
    pub(crate) fn erases(&self) -> bool {
        match self {
            Asks::Delete { plans, .. } => plans.iter().any(Plan::erases),
            Asks::Undo { erase, .. } => *erase,
            Asks::EmptyBin(_) | Asks::EraseFromBin(_) | Asks::InZip { .. } | Asks::TooBig(_) => {
                true
            }
            Asks::Run { .. }
            | Asks::Mount(_)
            | Asks::SmallBackground { .. }
            | Asks::Failed(_)
            | Asks::Launcher { .. }
            | Asks::NoUndo(_)
            | Asks::LinkedRestore(_) => false,
        }
    }
}

impl Confirm {
    pub(crate) fn asking(title: String, text: String, icon: IconSlot, asks: Asks) -> Confirm {
        Confirm {
            title,
            text,
            min_text_h: None,
            template: Template::MessageBox,
            icon,
            asks,
            risks: false,
            focus: None,
            consent: false,
            form: None,
            held: HeldKey::default(),
        }
    }

    /// Whether the box shows all of what it starts, however tall that is: it scrolls, buttons too,
    /// where the screen is lower.
    fn read_whole(&self) -> bool {
        self.consent || matches!(self.asks, Asks::Run { .. } | Asks::LinkedRestore(_))
    }

    #[cfg(test)]
    pub(crate) fn paths(&self) -> &[PathBuf] {
        match &self.asks {
            Asks::Delete { paths, .. } | Asks::InZip { paths, .. } => paths,
            Asks::Run { path, .. } | Asks::Mount(path) | Asks::Launcher { path, .. } => {
                std::slice::from_ref(path)
            }
            _ => &[],
        }
    }

    pub(crate) fn buttons(&self) -> Vec<String> {
        match &self.asks {
            Asks::Launcher { ask, .. } => ask.buttons().iter().map(|b| b.label()).collect(),
            Asks::Run { open, question, .. } => RunButton::labels(&question.asked.buttons(*open)),
            Asks::Mount(_) => reprisefs::udisks::mount_buttons().to_vec(),
            Asks::SmallBackground { .. } => repriseconf::wallpaper::small_buttons().to_vec(),
            Asks::Failed(_) => failed_buttons().to_vec(),
            Asks::TooBig(q) if q.many() => vec![
                dlgtemplate::yes(),
                reprisekit::kit_tr!("yes-to-all"),
                dlgtemplate::no(),
                reprisekit::kit_tr!("cancel"),
            ],
            Asks::TooBig(_)
            | Asks::Delete { .. }
            | Asks::EmptyBin(_)
            | Asks::EraseFromBin(_)
            | Asks::InZip { .. }
            | Asks::Undo { .. }
            | Asks::NoUndo(_)
            | Asks::LinkedRestore(_) => vec![dlgtemplate::yes(), dlgtemplate::no()],
        }
    }

    /// The button Enter presses when the box opens: No on a delete that erases, Cancel on the
    /// mount, run and launcher questions.
    pub(crate) fn default_button(&self) -> usize {
        let buttons = self.buttons();
        match &self.asks {
            Asks::Failed(_) | Asks::SmallBackground { .. } => 0,
            Asks::Run { .. }
            | Asks::Mount(_)
            | Asks::Launcher { .. }
            | Asks::NoUndo(_)
            | Asks::LinkedRestore(_) => buttons.len() - 1,
            asks @ (Asks::Delete { .. }
            | Asks::EmptyBin(_)
            | Asks::EraseFromBin(_)
            | Asks::InZip { .. }
            | Asks::TooBig(_)
            | Asks::Undo { .. }) => {
                dlgtemplate::delete_default_index(&buttons, self.risks || asks.erases())
            }
        }
    }

    /// The place among [`Confirm::buttons`] of the button `out` presses.
    fn pressed(&self, out: &form::Event) -> Option<usize> {
        match out {
            form::Event::Default => Some(self.default_button()),
            form::Event::Pressed(id) => {
                (dlgtemplate::BUTTON_IDS.iter().take(self.buttons().len())).position(|b| b == id)
            }
            _ => None,
        }
    }

    /// For text set at `px` that grows by `u`, within the screen. A box that is read whole keeps
    /// its rows where it is taller, and leaves room for a scroll bar `bar` wide.
    pub(crate) fn layout(
        &self,
        text: &reprisekit::text::TextRenderer,
        px: u32,
        u: reprisekit::theme::TextUnits,
        bar: i32,
    ) -> dlgtemplate::Layout {
        let (max_w, max_h) = (repriseapp::dialog_max_w(), repriseapp::dialog_max_h());
        let buttons = self.buttons();
        let lay = |max_w, max_h| {
            let f = dlgtemplate::Fields {
                text: &self.text,
                icon: true,
                field: false,
                buttons: &buttons,
                text_h: self.min_text_h,
                max_w,
                max_h,
            };
            dlgtemplate::layout(self.template, text, px, &f, u, 1)
        };
        if !self.read_whole() {
            return lay(max_w, max_h);
        }
        let whole = lay(max_w, 0);
        match max_h > 0 && u.len(whole.size.1) > max_h {
            true => lay(max_w - bar, 0),
            false => whole,
        }
    }
}

pub struct ChooseProgram {
    pub path: PathBuf,
    pub mime: Option<String>,
    pub ow: OpenWith,
    /// The Properties sheet whose Change... raised it: OK writes the default
    /// and puts the program on that sheet instead of running it.
    pub sheet: Option<SheetId>,
    /// The row listed for the type's `NoDisplay` default: OK on it keeps the default.
    pub stand_in: Option<reprisefs::apps::StandIn>,
    pub icon: Option<Canvas>,
    pub row_icons: Vec<Option<Canvas>>,
    /// The icons `icon` and `row_icons` wear stand-ins for ([`ChooseProgram::wear_icons`]).
    pub waits: repriseapp::iconjobs::IconWaits,
    pub input: repriseapp::openwith::ChooserInput,
    pub browse: Option<ProgramBrowse>,
}

impl ChooseProgram {
    /// Stand-ins while the icons decode off the loop.
    pub fn wear_icons(
        &mut self,
        icons: &mut reprisekit::icontheme::IconCache,
        u: reprisekit::theme::TextUnits,
    ) {
        self.waits = Default::default();
        let px = reprisekit::controls::grouplist::icon_px(u);
        self.row_icons = crate::openwith::chooser_row_icons(&self.ow, icons, px, &mut self.waits);
        self.icon = self.waits.first(icons, &[openwith::ICON], 32);
    }
}

/// The Open With chooser's Browse... picker; Open adds the program to the chooser's list.
pub struct ProgramBrowse {
    pub host: Host,
    pub dlg: FileDlg,
}

pub struct ReplaceAsk {
    pub fields: replacebox::Fields,
    /// The folder's icon and the two files' (of a file's prompt), worn into `fields` as they land.
    pub icons: (IconSlot, Option<[IconSlot; 2]>),
    pub asker: reprisefs::replace::Asker,
    pub pending: crate::fileops::Pending,
    pub focus: Option<&'static str>,
    /// What is still being read of a file prompt's two files.
    pub(crate) look: Option<crate::replacelook::Look>,
    /// The later files being compared before the answer given counts.
    pub(crate) comparing: Option<crate::replacelook::Comparing>,
}

/// One opening of a sheet window: a sheet closed and opened again, or replaced by another
/// file's, is another sheet, so an answer landing late can tell the sheet that asked is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetId {
    pub win: WinId,
    /// The sheet's number among the sheets opened ([`Explorer::next_sheet`]).
    pub opened: u64,
}

pub enum Dialog {
    Message {
        title: String,
        text: Message,
        /// The Properties sheet that raised it ([`Dialog::sheet`]); `None` for the folder window.
        sheet: Option<SheetId>,
        /// Up when another file's sheet was asked for, so read: it leaves with the sheet the new
        /// one replaces, where an error not read yet stays ([`Explorer::note_sheet_error_read`]).
        read: bool,
        /// Wears the warning icon ([`Explorer::warning_over`]) in place of the error icon.
        warning: bool,
        /// Starts once the box is closed ([`Explorer::warning_before`]).
        next: Option<crate::fileops::Next>,
    },
    Confirm(Confirm),
    Replace(Box<ReplaceAsk>),
    // Boxed: the picker it can hold carries a whole file dialog, which would bloat every variant.
    ChooseProgram(Box<ChooseProgram>),
    AttrConfirm(AttrConfirm),
    /// OK hands its boxes to the sheet when they are `live`, else closes like Cancel.
    Advanced {
        form: Form,
        subject: reprisekit::controls::filesheet::Subject,
        live: bool,
        icon: IconSlot,
    },
    /// OK hands the picked icon to the sheet; `name` is the folder's, for the title.
    ChangeIcon {
        form: Form,
        name: String,
        /// The list's icons still decoding ([`crate::props_host::land_change_icons`]).
        waits: repriseapp::iconjobs::IconWaits,
    },
    About(Form, IconSlot),
    Browse(crate::browse::Browse),
    /// Unlock Drive over a locked drive opened from Computer, or the password box of an
    /// encrypted zip.
    Unlock(Box<Unlock>, crate::zipkey::Unlocks),
    BatchRename(Box<crate::rename::BatchRename>),
    SortPhotos(Box<crate::sortphotos::SortPhotos>),
    NewShortcut(Box<crate::newshortcut::ShortcutWizard>),
    AddFavorite(Box<crate::favorites::AddFavorite>),
    ChooseDetails(Box<crate::choosedetails::Pick>),
    Organize(Box<crate::favorites::Organize>),
    /// Connect to Server, typed into or showing a connection under way.
    Connect(Box<crate::shares::ConnectBox>),
    Login(Box<repriseapp::sharelogin::LoginBox>),
    /// A question of `about`, one button per choice.
    Question {
        title: String,
        text: String,
        choices: Vec<String>,
        about: crate::shares::Asking,
        focus: Option<&'static str>,
    },
    /// A paste or restore whose next clash waits its turn; once it is up, [`Explorer::ask_pastes`]
    /// asks it.
    Paste(Box<(crate::fileops::Pending, reprisefs::replace::Asker)>),
    /// A replace prompt whose two files are still being read off the loop. Nothing shows while
    /// it is up, and the boxes behind it wait ([`Explorer::take_asking`]).
    Reading(Box<crate::fileops::ReadingSides>),
}

impl Dialog {
    /// A job, a paste or a server connection holds for the answer, so it comes up before the
    /// other boxes waiting.
    fn held(&self) -> bool {
        match self {
            Dialog::Replace(_) | Dialog::Login(_) | Dialog::Paste(_) | Dialog::Reading(_) => true,
            Dialog::Question { about, .. } => matches!(about, crate::shares::Asking::Connection),
            _ => self.job().is_some(),
        }
    }

    /// The running job that holds for the answer.
    pub(crate) fn job(&self) -> Option<&reprisefs::progress::Asked> {
        match self {
            Dialog::Confirm(Confirm { asks: Asks::Failed(job), .. }) => Some(job),
            Dialog::Unlock(_, crate::zipkey::Unlocks::Extract(asked)) => Some(asked),
            _ => None,
        }
    }

    /// Whether it is a box with a window, not a paste's work.
    pub(crate) fn shows(&self) -> bool {
        !matches!(self, Dialog::Paste(_) | Dialog::Reading(_))
    }

    /// The sheet it covers and leaves with. `None` for a box of the folder window's or a job's.
    pub(crate) fn sheet(&self) -> Option<WinId> {
        match self {
            Dialog::AttrConfirm(_) | Dialog::Advanced { .. } | Dialog::ChangeIcon { .. } => {
                Some(crate::props_dialog::PROPS)
            }
            Dialog::ChooseProgram(cp) => cp.sheet.map(|s| s.win),
            Dialog::Message { sheet, .. } => sheet.map(|s| s.win),
            _ => None,
        }
    }

    /// The button a rebuilt box's keys moved the focus to ([`Explorer::box_form`]); `None` while
    /// it is on the default.
    fn focus_slot(&mut self) -> Option<&mut Option<&'static str>> {
        match self {
            Dialog::Confirm(Confirm { focus, .. }) | Dialog::Question { focus, .. } => Some(focus),
            Dialog::Replace(r) => Some(&mut r.focus),
            _ => None,
        }
    }

    /// None for a box whose form is built again for each draw and key, and for one that is more
    /// than a form.
    fn form_mut(&mut self) -> Option<&mut Form> {
        Some(match self {
            Dialog::Confirm(c) => &mut *c.form.as_mut()?.1,
            Dialog::AttrConfirm(a) => &mut a.form,
            Dialog::Advanced { form, .. } | Dialog::ChangeIcon { form, .. } => form,
            Dialog::About(f, _) => f,
            Dialog::BatchRename(b) => &mut b.form,
            Dialog::SortPhotos(b) => &mut b.form,
            Dialog::NewShortcut(w) => &mut w.wizard.wizard.form,
            Dialog::AddFavorite(a) => &mut a.name.form,
            Dialog::ChooseDetails(p) => &mut p.form,
            Dialog::Organize(o) => &mut o.form,
            Dialog::Connect(b) => &mut b.form,
            Dialog::Login(b) => &mut b.form,
            _ => return None,
        })
    }

    fn focus(&self) -> Option<&'static str> {
        match self {
            Dialog::Confirm(Confirm { focus, .. }) | Dialog::Question { focus, .. } => *focus,
            Dialog::Replace(r) => r.focus,
            _ => None,
        }
    }

    fn title(&self) -> String {
        match self {
            Dialog::Message { title, .. } => title.clone(),
            Dialog::Confirm(c) => c.title.to_string(),
            Dialog::Replace(r) => r.fields.title().to_string(),
            Dialog::ChooseProgram(_) => tr!("dialogs-title-open-with"),
            Dialog::AttrConfirm(_) => tr!("dialogs-title-confirm-attribute-changes"),
            Dialog::Advanced { .. } => tr!("dialogs-title-advanced-attributes"),
            // A launcher's box has no Restore Defaults.
            Dialog::ChangeIcon { form, .. }
                if form.item(reprisekit::controls::filesheet::CHANGE_ICON_RESTORE).is_none() =>
            {
                tr!("dialogs-title-change-icon")
            }
            Dialog::ChangeIcon { name, .. } => {
                tr!("dialogs-title-change-icon-for-name-folder", name = name)
            }
            Dialog::About(..) => tr!("dialogs-title-about-explorer"),
            Dialog::Browse(b) => match b.pick {
                crate::browse::Pick::Move => tr!("dialogs-title-move-items"),
                crate::browse::Pick::Copy => tr!("dialogs-title-copy-items"),
                crate::browse::Pick::Extract => tr!("dialogs-title-extract-all"),
            },
            Dialog::Unlock(u, _) => u.title().to_string(),
            Dialog::BatchRename(_) => tr!("rename-title"),
            Dialog::SortPhotos(_) => tr!("sort-photos-title"),
            Dialog::NewShortcut(_) => reprisekit::controls::newshortcut::title().to_string(),
            Dialog::AddFavorite(_) => favorites::add_title().to_string(),
            Dialog::ChooseDetails(_) => tr!("dialogs-title-choose-details"),
            Dialog::Organize(_) => favorites::organize_title().to_string(),
            Dialog::Connect(_) => reprisekit::controls::netconnect::connect_title().to_string(),
            Dialog::Login(b) => b.title(),
            Dialog::Question { title, .. } => title.clone(),
            Dialog::Paste(_) | Dialog::Reading(_) => String::new(),
        }
    }

    /// True when the dialog changed.
    pub(crate) fn land_icons(&mut self, ctx: &mut Ctx) -> bool {
        let listed = match self {
            Dialog::NewShortcut(w) => Some(&w.waits),
            Dialog::ChooseProgram(cp) => Some(&cp.waits),
            _ => None,
        };
        if let Some(waits) = listed {
            let landed = waits.landed(&mut ctx.icons);
            if landed {
                self.wear_list_icons(ctx);
            }
            return landed;
        }
        let icons = &mut ctx.icons;
        match self {
            Dialog::Confirm(c) => match &mut c.form {
                Some((_, form)) => land_picture(form, "icon", &mut c.icon, icons),
                None => c.icon.land(icons),
            },
            Dialog::Replace(r) => r.land_icons(icons),
            Dialog::Advanced { form, icon, .. } | Dialog::About(form, icon) => {
                land_picture(form, "icon", icon, icons)
            }
            Dialog::ChangeIcon { form, waits, .. } => {
                crate::props_host::land_change_icons(form, waits, icons)
            }
            Dialog::Browse(b) => {
                crate::foldertree::land_icons(&mut b.bf.tree, &mut b.places, icons)
            }
            Dialog::Unlock(u, _) => u.land_icon(ctx),
            Dialog::Connect(b) => land_picture(&mut b.form, "icon", &mut b.icon, icons),
            Dialog::Login(b) => b.land_icon(icons),
            Dialog::Message { .. }
            | Dialog::AttrConfirm(_)
            | Dialog::BatchRename(_)
            | Dialog::SortPhotos(_)
            | Dialog::NewShortcut(_)
            | Dialog::ChooseProgram(_)
            | Dialog::AddFavorite(_)
            | Dialog::ChooseDetails(_)
            | Dialog::Organize(_)
            | Dialog::Question { .. }
            | Dialog::Paste(_)
            | Dialog::Reading(_) => false,
        }
    }

    /// The icons of a list of programs, which grow with the text.
    fn wear_list_icons(&mut self, ctx: &mut Ctx) {
        let cm = ctx.forms().controls();
        match self {
            Dialog::NewShortcut(w) => w.wear_icons(&mut ctx.icons, &cm),
            Dialog::ChooseProgram(cp) => cp.wear_icons(&mut ctx.icons, cm.text),
            _ => {}
        }
    }
}

impl ReplaceAsk {
    fn land_icons(&mut self, icons: &mut reprisekit::icontheme::IconCache) -> bool {
        let (folder, sides) = &mut self.icons;
        let mut landed = folder.land(icons);
        self.fields.icon = folder.icon();
        if let (Some([a, b]), replacebox::Subject::File { existing, incoming }) =
            (sides, &mut self.fields.subject)
        {
            landed |= a.land(icons) | b.land(icons);
            (existing.icon, incoming.icon) = (a.icon(), b.icon());
        }
        landed
    }
}

pub(crate) use repriseapp::keys::dialog_key;

impl Explorer {
    pub(crate) fn follow_forms(&mut self, ctx: &Ctx) {
        self.dialog_text = ctx.text.clone();
        self.forms = ctx.forms();
    }

    /// `f` laid out for the forms theme before its first draw, so it can be hit or read.
    pub(crate) fn built(&self, f: Form) -> Form {
        f.drawn_with(&self.forms.paint());
        f
    }

    /// The one way a box goes up ([`repriseapp::asks::Queue`]): behind the box up, which it never replaces, and
    /// behind the boxes waiting, or ahead of the plain ones when its owner holds for it. A box an
    /// answer raises takes the answered box's place ([`Explorer::take_up`]). Connect to Server
    /// showing a connection under way is the one box a held box replaces: it waits behind every
    /// box raised so far, so a job's question is never stuck behind it.
    pub(crate) fn raise(&mut self, d: Dialog) -> Reply {
        let mut up = self.dialogs.is_empty() || self.answered;
        self.job_box = None;
        if std::mem::take(&mut self.answered) {
            self.dialogs.restore(d);
            // `restore` gives back the window of the box taken; this one is another box.
            if self.answered_in == Some(self.dialog_win()) {
                self.flip = !self.flip;
            }
        } else if d.held() && self.connecting_up() {
            let connect = self.dialogs.close();
            self.dialogs.restore(d);
            // `restore` gives back Connect to Server's window; the held box maps one of its own.
            self.flip = !self.flip;
            if let Some(connect) = connect {
                self.dialogs.raise(connect);
            }
            up = true;
        } else if d.held() {
            self.dialogs.raise_held(d);
        } else {
            self.dialogs.raise(d);
        }
        if !up {
            return Reply::none();
        }
        // Mapping without an activation, a box no window of ours covers maps behind the focused
        // window: the raise focuses it while this program holds the keyboard, else flags its task
        // button. A box a drop raised asks too: the keyboard is on the drag's source.
        let shows = self.dialog().is_some();
        let alone = shows && self.box_stands_alone();
        let dropped = shows && (self.dropped_at.take()).is_some_and(|t| t.elapsed() < DROP_RAISE);
        Reply { raise: (alone || dropped).then(|| self.dialog_win()), ..Reply::redraw_all() }
    }

    /// Connect to Server going busy, taken by its handler ([`Explorer::take_up`]): with a held
    /// box next, that box comes up in its place and Connect to Server waits behind every box, as
    /// when a held box is raised over it. Else it comes back for the handler to put up.
    pub(crate) fn connect_behind_held(&mut self, connect: Dialog) -> Option<Dialog> {
        if !self.dialogs.up().is_some_and(Dialog::held) {
            return Some(connect);
        }
        self.dialogs.raise(connect);
        None
    }

    /// Whether the box up stands over no window but a job's progress: the folder window never shows
    /// ([`Explorer::alone`]) or has closed, and no sheet holds the box.
    fn box_stands_alone(&self) -> bool {
        (self.alone || self.closing) && self.box_sheet().is_none()
    }

    /// The open sheet the box up covers.
    pub(crate) fn box_sheet(&self) -> Option<WinId> {
        self.dialog().and_then(Dialog::sheet).filter(|&sheet| self.sheet_open(sheet))
    }

    /// Puts back a box the event leaves up, in the window it had.
    pub(crate) fn put_back(&mut self, d: Dialog) {
        if std::mem::take(&mut self.answered) {
            self.dialogs.restore(d);
        } else {
            self.raise(d);
        }
    }

    /// The window the box up shows in. The two windows take turns, so the compositor maps a box
    /// that comes up after another afresh instead of retitling the last one's window.
    pub(crate) fn dialog_win(&self) -> WinId {
        [DIALOG, NEXT_DIALOG][self.dialogs.turn() ^ usize::from(self.flip)]
    }

    /// The box up, unless the front of the queue is a paste's work, which shows nothing.
    pub(crate) fn dialog(&self) -> Option<&Dialog> {
        self.dialogs.up().filter(|d| d.shows())
    }

    /// Takes the box up to answer it. Until the handler that took it returns
    /// ([`Explorer::answer_ends`]), the next box raised goes up in its place, ahead of those
    /// waiting, in the other window: the answer's own box. A box that stays up goes back in its
    /// own window ([`Explorer::put_back`]).
    pub(crate) fn take_up(&mut self) -> Option<Dialog> {
        self.take_up_if(|_| true)
    }

    /// The handler that took a box returned: a box raised from here on waits its turn. A box's
    /// own event ends at [`Explorer::raise_waiting`]; a wake runs several handlers, and each one
    /// that can take a box ends its answer itself.
    pub(crate) fn answer_ends(&mut self) {
        self.answered = false;
        self.answered_in = None;
    }

    /// The window `win` covers ([`repriseapp::Extended::parent`]).
    pub(crate) fn parent_of(&self, win: WinId) -> WinId {
        match win {
            PROGRAM_BROWSE => self.dialog_win(),
            w if self.browse_errors.owns(w) => self.dialog_win(),
            crate::props_picture::PICTURE_BROWSE => match self.dialog() {
                Some(Dialog::ChangeIcon { .. }) => self.dialog_win(),
                _ => crate::props_dialog::PROPS,
            },
            w if is_dialog(w) => (self.box_sheet())
                .or_else(|| self.progress_of(self.dialog()?.job()?))
                .unwrap_or(repriseapp::MAIN),
            w => self.sheet_behind(w).unwrap_or(repriseapp::MAIN),
        }
    }

    fn sheet_open(&self, sheet: WinId) -> bool {
        match sheet {
            crate::props_dialog::PROPS => self.props.is_some(),
            crate::bin_props::BIN_PROPS => self.bin_props.is_some(),
            crate::folder_opts::FOLDER_OPTS => self.folder_opts.is_some(),
            _ => false,
        }
    }

    /// Whether the sheet `id` names is still the one up in its window.
    pub(crate) fn sheet_up(&self, id: SheetId) -> bool {
        let up = match id.win {
            crate::props_dialog::PROPS => self.props.as_ref().map(|p| p.id),
            crate::bin_props::BIN_PROPS => self.bin_props.as_ref().map(|b| b.id),
            crate::folder_opts::FOLDER_OPTS => self.folder_opts.as_ref().map(|f| f.id),
            _ => match self.dialogs.up() {
                Some(Dialog::Browse(b)) => Some(b.id),
                _ => None,
            },
        };
        up == Some(id)
    }

    pub(crate) fn next_sheet(&mut self, win: WinId) -> SheetId {
        self.sheets_opened += 1;
        SheetId { win, opened: self.sheets_opened }
    }

    #[cfg(test)]
    pub(crate) fn boxes_waiting(&self) -> usize {
        self.dialogs.len().saturating_sub(1)
    }

    #[cfg(test)]
    pub(crate) fn pastes_waiting(&self) -> usize {
        self.dialogs.iter().filter(|d| matches!(d, Dialog::Paste(_))).count()
    }

    #[cfg(test)]
    pub(crate) fn reading(&self) -> bool {
        self.dialogs.iter().any(|d| matches!(d, Dialog::Reading(_)))
    }

    /// [`Explorer::take_up`] when the box up is one `is` picks.
    pub(crate) fn take_up_if(&mut self, is: impl FnOnce(&Dialog) -> bool) -> Option<Dialog> {
        let win = self.dialog().is_some().then(|| self.dialog_win());
        let d = self.dialogs.close_if(is)?;
        self.answered = true;
        self.answered_in = win.or(self.answered_in);
        Some(d)
    }

    pub fn message_box(&mut self, title: &str, text: impl Into<Message>, ctx: &mut Ctx) -> Reply {
        self.message_over(None, title, text, ctx)
    }

    /// [`Explorer::message_box`] raised by the sheet `sheet`: it covers the sheet while it is
    /// up, and the folder window once it has closed or another sheet took its window.
    pub(crate) fn message_over(
        &mut self,
        sheet: Option<SheetId>,
        title: &str,
        text: impl Into<Message>,
        ctx: &mut Ctx,
    ) -> Reply {
        if sheet.is_some_and(|s| s.win == DIALOG && self.sheet_up(s)) {
            return self.tell_over_picker(title, text, None);
        }
        self.wear_error_icon(ctx);
        repriseapp::sound::event(repriseapp::sound::Event::Error);
        self.raise_message(sheet, title, text.into(), false, None)
    }

    /// [`Explorer::message_over`] with the warning icon, for a request refused as asked.
    pub(crate) fn warning_over(
        &mut self,
        sheet: Option<SheetId>,
        title: &str,
        text: impl Into<Message>,
        ctx: &mut Ctx,
    ) -> Reply {
        self.wear_warning_icon(ctx);
        repriseapp::sound::event(repriseapp::sound::Event::Warning);
        self.raise_message(sheet, title, text.into(), true, None)
    }

    /// [`Explorer::warning_over`] for the folder window, `next` starting only once the box is closed,
    /// so no program's window covers it.
    pub(crate) fn warning_before(
        &mut self,
        next: Option<crate::fileops::Next>,
        title: &str,
        text: impl Into<Message>,
        ctx: &mut Ctx,
    ) -> Reply {
        self.wear_warning_icon(ctx);
        repriseapp::sound::event(repriseapp::sound::Event::Warning);
        self.raise_message(None, title, text.into(), true, next)
    }

    /// The answer goes to `about`.
    pub(crate) fn ask_yes_no(
        &mut self,
        title: String,
        text: String,
        about: crate::shares::Asking,
        ctx: &mut Ctx,
    ) -> Reply {
        self.wear_warning_icon(ctx);
        self.raise(Dialog::Question {
            title,
            text,
            choices: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
            about,
            focus: None,
        })
    }

    fn raise_message(
        &mut self,
        sheet: Option<SheetId>,
        title: &str,
        text: Message,
        warning: bool,
        next: Option<crate::fileops::Next>,
    ) -> Reply {
        self.raise(Dialog::Message {
            title: title.to_string(),
            text,
            sheet: sheet.filter(|&s| self.sheet_up(s)),
            read: false,
            warning,
            next,
        })
    }

    pub(crate) fn wear_error_icon(&mut self, ctx: &mut Ctx) {
        if self.error_icon.is_none() {
            self.error_icon = Some(IconSlot::chrome(&mut ctx.icons, ERROR_ICON, 32));
        }
    }

    pub(crate) fn wear_warning_icon(&mut self, ctx: &mut Ctx) {
        if self.warning_icon.is_none() {
            self.warning_icon = Some(IconSlot::chrome(&mut ctx.icons, WARNING_ICON, 32));
        }
    }

    pub(crate) fn error_icon(&self) -> Option<Canvas> {
        self.error_icon.as_ref().and_then(IconSlot::icon)
    }

    pub(crate) fn warning_icon(&self) -> Option<Canvas> {
        self.warning_icon.as_ref().and_then(IconSlot::icon)
    }

    /// The Address keeps the text selected, so typing again replaces it.
    pub fn not_found(&mut self, typed: &str, ctx: &mut Ctx) -> Reply {
        if let Some(edit) = self.address.combo.edit.as_mut() {
            edit.select_all();
        }
        let text = repriseapp::navrow::panel::not_found(typed);
        self.message_box(&tr!("explorer"), text, ctx)
    }

    pub fn advanced_attributes(
        &mut self,
        subject: reprisekit::controls::filesheet::Subject,
        robots: Option<[reprisekit::classic::widgets::CheckState; 2]>,
        ctx: &mut Ctx,
    ) -> Reply {
        let icon = IconSlot::chrome(&mut ctx.icons, &["document-properties"], 32);
        let form = reprisekit::controls::filesheet::advanced_form(subject, icon.icon(), robots);
        let live = robots.is_some();
        self.raise(Dialog::Advanced { form, subject, live, icon })
    }

    pub fn about_box(&mut self, ctx: &mut Ctx) -> Reply {
        let icon = IconSlot::chrome(&mut ctx.icons, &["system-file-manager"], 32);
        let fields = repriseapp::about::fields(&tr!("explorer"), icon.icon());
        let form = repriseapp::about::form(&fields, &ctx.text, &self.forms);
        self.raise(Dialog::About(form, icon))
    }

    /// `no_bin` leads with the drive having no Recycle Bin for some or all of `paths`
    /// ([`reprisefs::bincap::delete_prompt`]). `empty_bin` is what the Recycle Bin's Empty task
    /// counted; `bin` is the items picked in the Recycle Bin, which Yes deletes for good.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn delete_question(
        &self,
        kind: ConfirmKind,
        name: &str,
        count: usize,
        no_bin: reprisefs::bincap::BinLack,
        icon: IconSlot,
        asks: Asks,
    ) -> Confirm {
        let (title, text) =
            reprisefs::bincap::delete_prompt(kind, name, count, asks.erases(), no_bin);
        Confirm {
            min_text_h: (kind == ConfirmKind::Folder).then_some(FOLDER_TEXT_H),
            template: match kind {
                ConfirmKind::Multiple => Template::MultiDelete,
                ConfirmKind::File | ConfirmKind::Folder => Template::MessageBox,
            },
            ..Confirm::asking(title, text, icon, asks)
        }
    }

    #[cfg(test)]
    pub(crate) fn holds_a_job(&self) -> bool {
        matches!(self.dialogs.up(), Some(Dialog::Confirm(Confirm { asks: Asks::Failed(_), .. })))
    }

    #[cfg(test)]
    pub(crate) fn job_waits_behind(&self) -> bool {
        (self.dialogs.iter().skip(1))
            .any(|d| matches!(d, Dialog::Confirm(Confirm { asks: Asks::Failed(_), .. })))
    }

    /// Asks what the job held on a failed item does next; Skip All also skips its later failures.
    pub(crate) fn ask_failed(
        &mut self,
        asked: reprisefs::progress::Asked,
        title: &str,
        text: String,
        ctx: &mut Ctx,
    ) -> Reply {
        if self.closing {
            return Reply::none();
        }
        repriseapp::sound::event(repriseapp::sound::Event::Error);
        let icon = IconSlot::chrome(&mut ctx.icons, ERROR_ICON, 32);
        let c = Confirm::asking(title.to_string(), text, icon, Asks::Failed(asked));
        self.raise(Dialog::Confirm(c))
    }

    /// `pick` is the button's place in [`failed_buttons`].
    fn failed_answered(
        &mut self,
        asked: reprisefs::progress::Asked,
        pick: usize,
        ctx: &mut Ctx,
    ) -> Reply {
        use reprisefs::progress::Decision;
        let decision = match pick {
            0 => Decision::Skip,
            1 => {
                if let Some(told) = self.told_of(&asked) {
                    told.skipped_all();
                }
                asked.skip_all();
                self.show_progress_dialogs();
                return Reply::none();
            }
            2 => return self.retry(asked, ctx),
            _ => Decision::Abort,
        };
        asked.answer(decision);
        if decision != Decision::Abort {
            self.show_progress_dialogs();
        }
        Reply::none()
    }

    /// What the end of the job `asked` is about tells.
    fn told_of(&mut self, asked: &reprisefs::progress::Asked) -> Option<&mut reprisefs::ops::Told> {
        let put = (self.put.as_mut()).map(|p| (&p.progress.meter, &mut p.left_out));
        let removing = (self.removing.as_mut()).map(|r| (&r.progress.meter, &mut r.left_out));
        let extracting = (self.extracting.as_mut()).map(|e| (e.job.meter(), &mut e.skipped));
        ([put, removing, extracting].into_iter().flatten())
            .find_map(|(meter, told)| asked.is_for(meter).then_some(told))
    }

    /// Allow Launching is offered only when the whole command line shows; Cancel is the default.
    pub(crate) fn ask_launcher(
        &mut self,
        path: &std::path::Path,
        ask: reprisefs::program::LauncherAsk,
        ctx: &mut Ctx,
    ) -> Reply {
        let text = ask.text.clone();
        let icon = IconSlot::chrome(&mut ctx.icons, WARNING_ICON, 32);
        let asks = Asks::Launcher { path: path.to_path_buf(), ask: Box::new(ask) };
        self.raise(Dialog::Confirm(Confirm {
            consent: true,
            ..Confirm::asking(reprisefs::program::ask_title(), text, icon, asks)
        }))
    }

    /// `job` changes permissions that Undo has no room for.
    pub(crate) fn ask_without_undo(
        &mut self,
        job: crate::removing::PendingRemoval,
        ctx: &mut Ctx,
    ) -> Reply {
        self.raise(Dialog::Confirm(Confirm::asking(
            tr!("removing-no-undo-title"),
            tr!("removing-no-undo"),
            IconSlot::chrome(&mut ctx.icons, WARNING_ICON, 32),
            Asks::NoUndo(Box::new(job)),
        )))
    }

    /// `picture` would be enlarged a lot. Enter centers it.
    pub(crate) fn ask_small_background(
        &mut self,
        picture: PathBuf,
        config: PathBuf,
        ctx: &mut Ctx,
    ) -> Reply {
        self.raise(Dialog::Confirm(Confirm::asking(
            tr!("background-small-title"),
            repriseconf::wallpaper::small_text(),
            IconSlot::chrome(&mut ctx.icons, WARNING_ICON, 32),
            Asks::SmallBackground { picture, config },
        )))
    }

    /// `pick` is the button's place in [`reprisefs::program::launcher_buttons`].
    fn launcher_answered(
        &mut self,
        path: &std::path::Path,
        ask: reprisefs::program::LauncherAsk,
        pick: usize,
        ctx: &mut Ctx,
    ) -> Reply {
        use reprisefs::program::LauncherButton;
        match ask.buttons().get(pick) {
            Some(LauncherButton::Allow) => self.allow_shown(path, ask, ctx),
            Some(LauncherButton::AsText) => in_notepad(path),
            _ => Reply::none(),
        }
    }

    /// Asks whether to run the file at `path`, a script as `open` says. One that lacks the execute
    /// bit gets a consent box, as the permission lasts; one that can't run where it is gets a
    /// message. An AppImage asked about opens `docs`.
    pub(crate) fn ask_run(
        &mut self,
        path: &std::path::Path,
        docs: Vec<PathBuf>,
        open: reprisefs::program::ScriptOpen,
        question: reprisefs::program::Question,
        ctx: &mut Ctx,
    ) -> Reply {
        use reprisefs::program::Asked;
        let text = question.text(path);
        if let Asked::CannotRun { .. } = question.asked {
            return self.message_box(&reprisefs::program::ask_title(), text, ctx);
        }
        let consent = question.asked == Asked::Allow;
        let icon = IconSlot::chrome(&mut ctx.icons, WARNING_ICON, 32);
        let asks = Asks::Run { path: path.to_path_buf(), docs, open, question };
        self.raise(Dialog::Confirm(Confirm {
            consent,
            ..Confirm::asking(reprisefs::program::ask_title(), text, icon, asks)
        }))
    }

    /// `pick` is the button's place in [`reprisefs::program::Asked::buttons`].
    fn run_answered(
        &mut self,
        path: PathBuf,
        docs: Vec<PathBuf>,
        open: reprisefs::program::ScriptOpen,
        question: reprisefs::program::Question,
        pick: usize,
        ctx: &mut Ctx,
    ) -> Reply {
        match question.asked.buttons(open).get(pick) {
            Some(RunButton::Allow) if !docs.is_empty() => {
                self.allow_and_open_in(path, docs, question.shown(), ctx)
            }
            Some(RunButton::Run(_)) if !docs.is_empty() => {
                self.open_in_image(path, docs, question.answered(), ctx)
            }
            Some(RunButton::Allow) => self.allow_and_run(path, open, question.shown(), ctx),
            Some(RunButton::Run(open)) => {
                self.open_file(&path, true, *open, question.answered(), crate::Follow::Here, ctx)
            }
            Some(RunButton::Notepad) => in_notepad(&path),
            _ => Reply::none(),
        }
    }

    /// Acts on button `pick` of the question box up.
    fn confirm_answered(&mut self, pick: usize, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Confirm(c)) = self.take_up() else {
            return Reply::none();
        };
        let reply = match (c.asks, pick) {
            (Asks::Failed(asked), _) => self.failed_answered(asked, pick, ctx),
            (Asks::Launcher { path, ask }, _) => self.launcher_answered(&path, *ask, pick, ctx),
            (Asks::Run { path, docs, open, question }, _) => {
                self.run_answered(path, docs, open, question, pick, ctx)
            }
            (Asks::TooBig(mut asker), _) => {
                use reprisefs::bincap::Answer;
                asker.answer(match (asker.many(), pick) {
                    (_, 0) => Answer::Yes,
                    (true, 1) => Answer::YesToAll,
                    (true, 3) => Answer::Cancel,
                    _ => Answer::No,
                });
                self.too_big_step(asker, ctx)
            }
            (Asks::Delete { paths, plans }, 0) => self.delete_answered(&paths, &plans, ctx),
            (Asks::EmptyBin(counted), 0) => self.empty_bin_now(&counted, ctx),
            (Asks::EraseFromBin(items), 0) => self.erase_from_bin(items, ctx),
            (Asks::InZip { zip, paths, shown }, 0) => self.delete_in_zip(zip, paths, shown, ctx),
            (Asks::Undo { entry, erase }, 0) => self.reverse_entry(entry, erase, false, ctx),
            (Asks::Mount(image), 0) => self.mount_image_at(image, ctx),
            (Asks::SmallBackground { picture, config }, 0 | 1) => {
                self.background_on(picture, config, Some(pick == 0), ctx)
            }
            (Asks::NoUndo(job), 0) => {
                self.remove(*job, ctx);
                Reply::none()
            }
            (Asks::LinkedRestore(r), _) => self.restore_items(r.answered(pick == 0), ctx),
            (
                Asks::Delete { .. }
                | Asks::EmptyBin(_)
                | Asks::EraseFromBin(_)
                | Asks::InZip { .. }
                | Asks::Undo { .. }
                | Asks::Mount(_)
                | Asks::SmallBackground { .. }
                | Asks::NoUndo(_),
                _,
            ) => Reply::none(),
        };
        Reply { redraw_all: true, ..reply }
    }

    fn delete_answered(&mut self, paths: &[PathBuf], plans: &[Plan], ctx: &mut Ctx) -> Reply {
        // The folder shown goes, from its Folders node: the keyboard leaves the tree for a view
        // with nothing selected, so a held Delete finds nothing more to take.
        let goes = self.place.on_disk().is_some_and(|dir| paths.iter().any(|p| dir.starts_with(p)));
        if self.focus == crate::Focus::Tree && goes {
            self.focus = crate::Focus::View;
            self.sv.selection.clear();
            self.refresh_chrome(ctx);
        }
        self.delete_now(paths, plans, ctx)
    }

    fn box_fields(&self) -> Option<msgbox::Fields> {
        match self.dialogs.up()? {
            Dialog::Message { title, text, warning, .. } => Some(msgbox::Fields {
                text: text.text.clone(),
                lists: text.lists.clone(),
                icon: match warning {
                    true => self.warning_icon(),
                    false => self.error_icon(),
                },
                buttons: vec![reprisekit::kit_tr!("ok")],
                default: 0,
                min_w: repriseapp::caption_fit(title),
                max_w: repriseapp::dialog_max_w(),
                max_h: repriseapp::dialog_max_h(),
                ..Default::default()
            }),
            Dialog::Question { title, text, choices, about, .. } => Some(msgbox::Fields {
                text: text.clone(),
                icon: match about {
                    crate::shares::Asking::NewEnding(..)
                    | crate::shares::Asking::Discard(_)
                    | crate::shares::Asking::OpenMany(..)
                    | crate::shares::Asking::ReadOnly(_) => self.warning_icon(),
                    _ => self.error_icon(),
                },
                buttons: choices.clone(),
                default: about.default_choice(choices.len()),
                min_w: repriseapp::caption_fit(title),
                max_w: repriseapp::dialog_max_w(),
                max_h: repriseapp::dialog_max_h(),
                ..Default::default()
            }),
            Dialog::Confirm(_)
            | Dialog::ChooseProgram(_)
            | Dialog::Replace(_)
            | Dialog::AttrConfirm(_)
            | Dialog::Advanced { .. }
            | Dialog::ChangeIcon { .. }
            | Dialog::About(..)
            | Dialog::Browse(_)
            | Dialog::Unlock(..)
            | Dialog::BatchRename(_)
            | Dialog::SortPhotos(_)
            | Dialog::NewShortcut(_)
            | Dialog::AddFavorite(_)
            | Dialog::ChooseDetails(_)
            | Dialog::Organize(_)
            | Dialog::Connect(_)
            | Dialog::Login(_)
            | Dialog::Paste(_)
            | Dialog::Reading(_) => None,
        }
    }

    fn confirm_layout(&self, c: &Confirm) -> dlgtemplate::Layout {
        let bar = self.forms.controls().scroll;
        c.layout(&self.dialog_text, self.forms.fonts.size_px, self.forms.text, bar)
    }

    fn confirm_form(&self, c: &Confirm, lay: &dlgtemplate::Layout) -> Form {
        let mut f = dlgtemplate::form(lay, c.icon.icon(), None, &c.buttons(), c.default_button());
        if c.consent {
            f.set_consent();
        }
        if matches!(c.asks, Asks::Mount(_)) && !self.is_admin() {
            f.set_shield(dlgtemplate::BUTTON_IDS[0], true);
        }
        match c.read_whole() {
            true => f.fits(FormScroll::whole_box()),
            false => f,
        }
    }

    /// Builds the form of a box up that is read whole, again once its text or the screen lays it
    /// out otherwise, and fits it to its window, `ctx`'s: a key finds what shows and what does not.
    fn lay_whole_box(&mut self, ctx: &Ctx) {
        let Some(Dialog::Confirm(c)) = self.dialogs.up() else {
            return;
        };
        if !c.read_whole() {
            return;
        }
        let lay = self.confirm_layout(c);
        let fresh = match &c.form {
            Some((was, _)) if *was == lay => None,
            _ => Some(self.built(self.confirm_form(c, &lay))),
        };
        let Some(Dialog::Confirm(c)) = self.dialogs.up_mut() else {
            return;
        };
        if let Some(mut form) = fresh {
            if let Some((_, old)) = &c.form {
                form.carry(old);
            }
            c.form = Some((lay, Box::new(form)));
        }
        if let Some((_, form)) = &mut c.form {
            // One wait for the box, however often its form is built: `box_holds_back`'s.
            if let Some(arm) = form.arm_mut() {
                arm.clone_from(&self.box_arm.1);
            }
            form.with_fit(|fit, form| formscroll::follow(fit, form, ctx));
        }
    }

    /// `client` in px; the focus is on the button its keys left it on.
    pub fn box_form(&self, client: (i32, i32)) -> Option<Form> {
        let d = self.dialogs.up()?;
        let (text, px, u) = (&self.dialog_text, self.forms.fonts.size_px, self.forms.text);
        let mut f = match d {
            Dialog::Confirm(c) => self.confirm_form(c, &self.confirm_layout(c)),
            Dialog::Replace(r) => replacebox::fitted(&r.fields, text, px, u, client),
            _ => msgbox::form(&self.box_fields()?, text, px, u),
        };
        if let Some(id) = d.focus() {
            f.focus_id(id);
        }
        Some(self.built(f))
    }

    /// Whether polkit asks the user for their own password rather than an administrator's.
    fn is_admin(&self) -> bool {
        *self.admin.get_or_init(reprisebus::polkit::is_admin)
    }

    pub fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match (win, self.dialogs.up()) {
            (w, Some(Dialog::Browse(_))) if is_dialog(w) => {
                Some(browsefolder::min(&self.forms.controls()))
            }
            (PROGRAM_BROWSE, Some(d)) => {
                crate::newshortcut::picker_of(d).map(|b| b.dlg.min_client())
            }
            (crate::props_picture::PICTURE_BROWSE, _) => {
                self.picture_browse().map(|b| b.dlg.min_client())
            }
            (repriseapp::MAIN, _) if self.shell_on => {
                Some((self.shell_min_w.max(self.panes_min_w()), repriseapp::MIN_SIZE.1))
            }
            (repriseapp::MAIN, _) => Some((
                crate::window::rebar_min_w(
                    &self.settings,
                    self.menu_min_w,
                    &self.status,
                    self.forms.text,
                ),
                repriseapp::MIN_SIZE.1,
            )),
            _ => None,
        }
    }

    pub(crate) fn takes_password(&self, win: WinId) -> bool {
        win == self.dialog_win()
            && match self.dialog() {
                Some(Dialog::Unlock(u, _)) => u.takes_password(),
                Some(Dialog::Login(b)) => repriseapp::keys::has_password_field(&b.form),
                _ => false,
            }
    }

    /// Runs `answer`, which takes what a job sends: a box that it puts up is the job's.
    pub(crate) fn of_job<T>(&mut self, answer: impl FnOnce(&mut Self) -> T) -> T {
        let up = |ex: &Self| ex.dialog().map(|_| ex.dialog_win());
        let before = up(self);
        let done = answer(self);
        if up(self) != before {
            self.job_box = up(self);
        }
        done
    }

    /// [`repriseapp::Extended::unasked`]: what a job puts up, and what a paste or a Restore asks
    /// first, which can wait on a slow drive.
    pub(crate) fn by_itself(&self, win: WinId) -> bool {
        let asks_first = |d: &Dialog| match d {
            Dialog::Replace(_) => true,
            Dialog::Confirm(c) => matches!(c.asks, Asks::LinkedRestore(_)),
            _ => false,
        };
        crate::copydlg::WINDOWS.contains(&win)
            || self.job_box == Some(win)
            || win == self.dialog_win() && self.dialog().is_some_and(asks_first)
    }

    /// For a consent box and one that came up by itself. A dropped key starts the [`form::Arm`]'s
    /// wait again, as a name or a path takes longer to type.
    pub(crate) fn box_holds_back(
        &mut self,
        win: WinId,
        ev: &Event,
        now: std::time::Instant,
    ) -> bool {
        if !is_dialog(win) || win != self.dialog_win() {
            return false;
        }
        let id = self.dialogs.up_id();
        if self.box_arm.0 != id {
            self.box_arm = (id, form::Arm::prompt(now));
        }
        let arm = &mut self.box_arm.1;
        let held = !repriseapp::keys::armed(arm, ev, now);
        if held && matches!(ev, Event::Key(_)) {
            arm.focused(now);
            // Its repeats answer nothing either.
            repriseapp::keys::armed(arm, ev, now);
        }
        let consent = matches!(self.dialog(), Some(Dialog::Confirm(Confirm { consent: true, .. })));
        held && (consent || self.by_itself(win))
    }

    /// The program Browse is a file dialog and keeps the plain caption, which tags it
    /// `file-dialog`.
    pub fn caption(&self, win: WinId) -> Caption {
        match win {
            w if is_dialog(w) => match self.dialogs.up() {
                Some(
                    Dialog::ChooseProgram(_)
                    | Dialog::Browse(_)
                    | Dialog::Advanced { .. }
                    | Dialog::ChangeIcon { .. },
                ) => Caption::Help,
                // A prompt has no task button, and nothing else of this program would show one;
                // the desktop's Delete asks as a prompt over the desktop, which has none.
                _ if self.box_stands_alone() && !self.for_desktop => Caption::Fixed,
                _ => Caption::Prompt,
            },
            crate::props_dialog::PROPS
            | crate::bin_props::BIN_PROPS
            | crate::folder_opts::FOLDER_OPTS => Caption::Help,
            w if self.browse_errors.owns(w) => Caption::Prompt,
            w if crate::copydlg::WINDOWS.contains(&w) => Caption::Prompt,
            _ => Caption::Window,
        }
    }

    pub fn children(&self) -> Vec<Child> {
        let mut out = Vec::new();
        let (text, px, u) = (&self.dialog_text, self.forms.fonts.size_px, self.forms.text);
        if let Some(d) = self.dialog() {
            let size = match self.box_fields() {
                Some(f) => u.size(msgbox::client(&f, text, px, u)),
                None => match d {
                    Dialog::Replace(r) => u.size(replacebox::client(&r.fields, text, px, u)),
                    Dialog::AttrConfirm(_) => u.size(ATTR_SIZE),
                    Dialog::Advanced { subject, .. } => {
                        u.size(reprisekit::controls::filesheet::advanced_size(*subject))
                    }
                    Dialog::ChangeIcon { .. } => {
                        u.size(reprisekit::controls::filesheet::CHANGE_ICON_SIZE)
                    }
                    Dialog::About(..) => u.size(aboutbox::CLIENT),
                    Dialog::Browse(_) => browsefolder::client(&self.forms.controls()),
                    Dialog::ChooseProgram(_) => openwith::client(&self.forms.controls()),
                    Dialog::Unlock(b, _) => u.size(b.design_size()),
                    Dialog::BatchRename(_) => u.size(reprisekit::controls::batchrename::CLIENT),
                    Dialog::SortPhotos(_) => u.size(reprisekit::controls::sortphotos::CLIENT),
                    Dialog::NewShortcut(_) => u.size(reprisekit::controls::newshortcut::CLIENT),
                    Dialog::AddFavorite(_) => u.size(reprisekit::controls::namebox::CLIENT),
                    Dialog::ChooseDetails(p) => u.size(p.size()),
                    Dialog::Organize(_) => u.size(favorites::CLIENT),
                    Dialog::Connect(b) => {
                        u.size(reprisekit::controls::netconnect::connect_client(&b.form))
                    }
                    Dialog::Login(b) => u.size(b.design_size()),
                    Dialog::Confirm(c) => u.size(self.confirm_layout(c).size),
                    Dialog::Message { .. } | Dialog::Question { .. } => {
                        unreachable!("box_fields answers it")
                    }
                    Dialog::Paste(_) | Dialog::Reading(_) => unreachable!("it shows nothing"),
                },
            };
            out.push(Child {
                id: self.dialog_win(),
                title: d.title(),
                size,
                fixed: !matches!(d, Dialog::Browse(_)),
                modal: true,
            });
        }
        out.extend(
            self.browse_errors
                .win()
                .zip(self.browse_errors.up())
                .map(|(w, (b, _))| b.child(w, text, &self.forms)),
        );
        if let Some(b) = self.dialogs.up().and_then(crate::newshortcut::picker_of) {
            out.push(Child::resizable(PROGRAM_BROWSE, tr!("browse"), b.dlg.client()));
        }
        out.extend(self.props_child());
        out.extend(self.picture_browse_child());
        out.extend(self.bin_props_child());
        out.extend(self.folder_opts_child());
        out.extend(self.preview_child());
        out.extend(self.progress_children());
        out
    }

    pub fn show_caps_lock(&mut self, on: bool) {
        match self.dialogs.up_mut() {
            Some(Dialog::Unlock(u, _)) => u.set_caps_lock(on),
            Some(Dialog::Login(b)) => b.set_caps_lock(on),
            _ => {}
        }
    }

    pub fn draw_dialog(&mut self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        let (text, px, paint) = (&ctx.text, forms.fonts.size_px, forms.paint());
        c.fill_rect(c.bounds(), forms.colors.button_face);
        match self.dialogs.up_mut() {
            None => {}
            Some(Dialog::Unlock(u, _)) => u.draw(c, ctx),
            Some(Dialog::Browse(b)) => {
                let lay = b.bf.layout(text, px, &forms.controls());
                b.bf.draw(c, text, &paint, &lay, px);
            }
            Some(Dialog::ChooseProgram(cp)) => {
                let lay = cp.ow.layout(text, px, (0, 0), &forms.controls());
                let rows: Vec<_> = cp.row_icons.iter().map(Option::as_ref).collect();
                let cues = cp.input.cues();
                cp.ow.draw(c, text, &paint, &lay, cp.icon.as_ref(), &rows, cues, px);
            }
            Some(Dialog::NewShortcut(w)) => {
                reprisekit::controls::wizard::draw(c, text, &paint, &w.wizard.wizard, px);
            }
            Some(Dialog::BatchRename(b)) => {
                oneshot::draw_form(c, &b.form, ctx);
                b.fit.draw(c, &paint, &b.form);
            }
            Some(d) => match d.form_mut() {
                // Not a copy: it keeps the sizes it was drawn in, which its hit test then reads.
                Some(f) => oneshot::draw_form(c, f, ctx),
                None => {
                    if let Some(f) = self.box_form(ctx.size) {
                        self.box_shown().show(f, |f| oneshot::draw_form(c, f, ctx));
                    }
                }
            },
        }
    }

    /// The form the text box up drew last ([`repriseapp::oneshot::Shown`]): the pointer acts on
    /// it. Another box up starts with none, so it never takes a button held on the last.
    fn box_shown(&self) -> std::cell::Ref<'_, repriseapp::oneshot::Shown> {
        let id = self.dialogs.up_id();
        if self.box_shown.borrow().0 != id {
            *self.box_shown.borrow_mut() = (id, Default::default());
        }
        std::cell::Ref::map(self.box_shown.borrow(), |(_, shown)| shown)
    }

    pub fn access_dialog(&mut self, tree: &mut reprisekit::access::Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let (text, px) = (&ctx.text, forms.fonts.size_px);
        match self.dialogs.up_mut() {
            None => {}
            Some(Dialog::Unlock(u, _)) => u.access(tree, ctx),
            Some(Dialog::Browse(b)) => {
                b.bf.access(tree, text, &forms.paint(), px, &forms.controls());
            }
            Some(Dialog::ChooseProgram(cp)) => {
                cp.ow.access(tree, &cp.ow.layout(text, px, (0, 0), &forms.controls()));
            }
            Some(Dialog::NewShortcut(w)) => {
                w.wizard.access(tree, text, px);
            }
            Some(Dialog::BatchRename(b)) => {
                let root = reprisekit::access::ROOT;
                if let Some(focus) = b.fit.access(&b.form, tree, root, text, px) {
                    tree.set_focus(focus);
                }
            }
            Some(Dialog::ChooseDetails(p)) => {
                oneshot::access_form(&p.form, tree, text, px);
                p.access(tree);
            }
            Some(Dialog::Confirm(Confirm { form: Some((_, f)), .. })) => {
                oneshot::access_box(f, tree, text, px);
            }
            Some(d) => match d.form_mut() {
                Some(f) => oneshot::access_form(f, tree, text, px),
                None => {
                    if let Some(f) = self.box_form(ctx.size) {
                        oneshot::access_box(&f, tree, text, px);
                    }
                }
            },
        }
    }

    /// Escape and the frame's close box go through [`Explorer::dismiss`].
    pub fn dialog_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        // Held, a key that scrolled to its button would press it unread.
        let presses = |k: &KeyInput| {
            k.mods.alt || k.is_enter() || matches!(k.edit, Some(textedit::EditKey::Insert(_)))
        };
        if let Some(Dialog::Confirm(c)) = self.dialogs.up_mut()
            && c.held.repeated(&ev).is_some_and(presses)
        {
            return Reply::none();
        }
        let Some((fit, form)) = self.tall_box(ctx) else {
            return self.dialog_input(ev, ctx);
        };
        if let Some(r) = formscroll::bar_input(fit, form, &ev) {
            return r;
        }
        let before = formscroll::focus(form);
        let reply = self.dialog_input(ev.clone(), ctx);
        let Some((fit, form)) = self.tall_box(ctx) else {
            return reply;
        };
        formscroll::after_input(fit, form, &ev, before, reply)
    }

    /// The box up when it is one that scrolls in a client cut short, laid out for its window
    /// ([`formscroll::follow`]). None for one whose form scrolls itself, which the host drives.
    pub(crate) fn tall_box(&mut self, ctx: &Ctx) -> Option<(&mut FormScroll, &mut Form)> {
        self.lay_whole_box(ctx);
        let (fit, form) = match self.dialogs.up_mut()? {
            Dialog::NewShortcut(w) => {
                let page = &mut w.wizard.wizard;
                (&mut page.fit, &mut page.form)
            }
            Dialog::BatchRename(b) => (&mut b.fit, &mut b.form),
            _ => return None,
        };
        formscroll::follow(fit, form, ctx);
        Some((fit, form))
    }

    /// A reader's Focus or ScrollIntoView in the box up, which scrolls to the node.
    pub(crate) fn tall_box_reader(&mut self, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        self.tall_box(ctx).is_some_and(|(fit, form)| formscroll::reader(Some(fit), form, act, ctx))
    }

    pub(crate) fn dialog_input(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::Resized
            && let Some(d) = self.dialogs.up_mut()
        {
            d.wear_list_icons(ctx);
        }
        if matches!(ev, Event::CloseRequest) {
            return match self.dialogs.up() {
                Some(Dialog::Unlock(_, crate::zipkey::Unlocks::Extract(_))) => {
                    self.answer_extract(None)
                }
                _ => self.dismiss_up(ctx),
            };
        }
        if matches!(self.dialogs.up(), Some(Dialog::Connect(_) | Dialog::Login(_))) {
            return self.connect_event(ev, ctx);
        }
        if self.dialog().is_none() {
            return Reply::none();
        }
        if let (
            Some(Dialog::Message { text, .. }),
            Event::Key(KeyInput { edit: Some(textedit::EditKey::Copy), .. }),
        ) = (self.dialogs.up(), &ev)
        {
            return Reply { copy: Some(text.whole.clone()), ..Reply::none() };
        }
        match self.dialogs.up() {
            Some(Dialog::Browse(_)) => return self.browse_event(ev, ctx),
            Some(Dialog::ChooseProgram(_)) => return self.chooser_event(ev, ctx),
            Some(Dialog::Unlock(_, Unlocks::Drive(_) | Unlocks::Image(..))) => {
                return self.unlock_event(ev, ctx);
            }
            Some(Dialog::Unlock(..)) => return self.zip_key_event(ev, ctx),
            _ => {}
        }
        let out = if let Some(form) = self.dialogs.up_mut().and_then(Dialog::form_mut) {
            match ev {
                Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, time, mods }) => {
                    let hit = form.hit(x, y, &self.dialog_text, self.forms.fonts.size_px);
                    let at = ctx.theme.metrics.click(x, y, time);
                    let double = self.dialog_clicks.press(hit.map(|h| h.item), at);
                    if double {
                        form.double_click(hit)
                    } else if mods.shift {
                        form.shift_click(hit)
                    } else {
                        form.click(hit)
                    }
                }
                ev => match repriseapp::keys::form_input(form, &ev, ctx) {
                    Some(out) => out,
                    None => return Reply::none(),
                },
            }
        } else {
            let Some(mut f) = self.box_form(ctx.size) else {
                return Reply::none();
            };
            match ev {
                Event::Key(k) => match dialog_key(&k) {
                    Some(key) => {
                        let out = f.key(key);
                        self.keep_box_focus(&f);
                        out
                    }
                    None => return Reply::none(),
                },
                Event::Pointer(_) | Event::Blink => {
                    let step = oneshot::event(
                        &ev,
                        &self.dialog_text,
                        &self.forms,
                        &self.box_shown(),
                        || f.clone(),
                    );
                    match step {
                        Step::Out(out) => out,
                        Step::Redraw => return Reply::redraw(),
                        Step::None | Step::Closed => return Reply::none(),
                    }
                }
                _ => return Reply::none(),
            }
        };
        self.dialog_outcome(out, ctx)
    }

    /// Keeps `f`'s focused button for the next form, so Enter and Space press it.
    fn keep_box_focus(&mut self, f: &Form) {
        if let Some(slot) = self.dialogs.up_mut().and_then(Dialog::focus_slot) {
            *slot = f.focus().map(|i| f.items[i].id);
        }
    }

    pub(crate) fn dialog_outcome(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        enum Answer {
            Stay,
            Close,
            Accept,
        }
        if let (Some(Dialog::ChangeIcon { form, .. }), form::Event::Pressed(id)) =
            (self.dialogs.up_mut(), &out)
            && *id == reprisekit::controls::filesheet::CHANGE_ICON_RESTORE
        {
            reprisekit::controls::filesheet::change_icon_restore(form);
            return Reply::redraw();
        }
        if matches!(self.dialogs.up(), Some(Dialog::ChangeIcon { .. }))
            && out == form::Event::Pressed(reprisekit::controls::filesheet::CHANGE_ICON_BROWSE)
        {
            return self.choose_icon_picture();
        }
        if out == form::Event::Cancel {
            return self.dismiss_up(ctx);
        }
        let Some(d) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        if let Dialog::Replace(r) = d
            && out == form::Event::Changed(replacebox::ALL)
        {
            r.fields.for_all = r.fields.for_all.map(|ticked| !ticked);
            return Reply::redraw();
        }
        if let Dialog::Replace(r) = d
            && out == form::Event::Changed(replacebox::SAME)
        {
            if let Some(same) = &mut r.fields.skip_same {
                same.ticked = !same.ticked;
            }
            return Reply::redraw();
        }
        let answer = match d {
            Dialog::BatchRename(_) => return self.batch_rename_answered(out, ctx),
            Dialog::SortPhotos(_) => return self.sort_photos_answered(out, ctx),
            Dialog::NewShortcut(_) => return self.new_shortcut_answered(out, ctx),
            Dialog::AddFavorite(_) => return self.add_favorite_answered(out, ctx),
            Dialog::ChooseDetails(_) => return self.choose_details_answered(out, ctx),
            Dialog::Organize(_) => return self.organize_answered(out, ctx),
            Dialog::Question { choices, about, .. } => {
                let n = choices.len();
                let default = about.default_choice(n);
                return match out {
                    form::Event::Default => self.question_answered(Some(default), ctx),
                    form::Event::Pressed(id) => {
                        let i = (0..n).find(|&i| msgbox::button_id(i) == id);
                        self.question_answered(i, ctx)
                    }
                    form::Event::None => Reply::none(),
                    _ => Reply::redraw(),
                };
            }
            Dialog::Message { .. } => match out {
                form::Event::Default => Answer::Close,
                form::Event::Pressed(id) if id == msgbox::OK => Answer::Close,
                _ => Answer::Stay,
            },
            Dialog::Confirm(c) => {
                return match c.pressed(&out) {
                    Some(pick) => self.confirm_answered(pick, ctx),
                    None => Reply::redraw_if(out != form::Event::None),
                };
            }
            Dialog::About(..) => match out {
                form::Event::Default => Answer::Close,
                form::Event::Pressed(id) if id == form::OK => Answer::Close,
                _ => Answer::Stay,
            },
            // OK hands the pick to the sheet, Restore Defaults picks the standard folder again.
            Dialog::ChangeIcon { .. } => {
                use reprisekit::controls::filesheet::{CHANGE_ICON_CANCEL, CHANGE_ICON_OK};
                match out {
                    form::Event::Default | form::Event::Pressed(CHANGE_ICON_OK) => Answer::Accept,
                    form::Event::Pressed(CHANGE_ICON_CANCEL) => Answer::Close,
                    _ => Answer::Stay,
                }
            }
            Dialog::Advanced { live, .. } => match out {
                form::Event::Default | form::Event::Pressed(ADV_OK) if *live => Answer::Accept,
                form::Event::Default => Answer::Close,
                form::Event::Pressed(ADV_OK | ADV_CANCEL) => Answer::Close,
                _ => Answer::Stay,
            },
            Dialog::AttrConfirm(_) => match out {
                form::Event::Pressed(ATTR_CANCEL) => Answer::Close,
                form::Event::Default | form::Event::Pressed(ATTR_OK) => Answer::Accept,
                _ => Answer::Stay,
            },
            Dialog::Replace(r) => {
                return match replacebox::choice(&out, &r.fields) {
                    Some(c) => self.replace_answered(c, ctx),
                    None if out == form::Event::None => Reply::none(),
                    None => Reply::redraw(),
                };
            }
            // The picker has no form: `browse_event` answers it.
            Dialog::Browse(_) => Answer::Stay,
            // The chooser and Unlock Drive answer in `chooser_event` and
            // `unlock_event`; `dialog_event` never reaches here for them.
            Dialog::ChooseProgram(_)
            | Dialog::Unlock(..)
            | Dialog::Connect(_)
            | Dialog::Login(_)
            | Dialog::Paste(_)
            | Dialog::Reading(_) => Answer::Stay,
        };
        match answer {
            Answer::Stay if out == form::Event::None => Reply::none(),
            Answer::Stay => Reply::redraw(),
            Answer::Close => self.dismiss_up(ctx),
            Answer::Accept => match self.take_up() {
                Some(Dialog::AttrConfirm(a)) => self.attrs_confirmed(a, ctx),
                Some(Dialog::Advanced { form, .. }) => self.advanced_chosen(&form),
                Some(Dialog::ChangeIcon { form, .. }) => {
                    use reprisekit::controls::filesheet::{
                        CHANGE_ICON_RESTORE, STANDARD_FOLDER_ICON, change_icon_picked,
                    };
                    // A folder's box stands the standard folder for no icon of its own.
                    let folder = form.item(CHANGE_ICON_RESTORE).is_some();
                    let picked = change_icon_picked(&form)
                        .filter(|n| !(folder && n == STANDARD_FOLDER_ICON));
                    self.icon_chosen(picked, ctx)
                }
                _ => Reply::redraw_all(),
            },
        }
    }
}

impl Explorer {
    pub(crate) fn dismiss_up(&mut self, ctx: &mut Ctx) -> Reply {
        match self.take_up_if(Dialog::shows) {
            Some(d) => self.dismiss(d, ctx),
            None => Reply::none(),
        }
    }

    /// The one exit of a box that leaves unanswered: Escape, its close box, its owner gone, the
    /// window closing. Whoever waits on it gets its cancel answer, once.
    pub(crate) fn dismiss(&mut self, d: Dialog, ctx: &mut Ctx) -> Reply {
        use reprisefs::progress::Decision;
        let reply = match d {
            Dialog::Confirm(c) => match c.asks {
                Asks::Failed(job) => {
                    job.answer(Decision::Abort);
                    Reply::none()
                }
                Asks::TooBig(mut asker) => {
                    asker.answer(reprisefs::bincap::Answer::Cancel);
                    self.too_big_step(asker, ctx)
                }
                Asks::Delete { .. }
                | Asks::EmptyBin(_)
                | Asks::EraseFromBin(_)
                | Asks::InZip { .. }
                | Asks::Undo { .. }
                | Asks::Run { .. }
                | Asks::Mount(_)
                | Asks::SmallBackground { .. }
                | Asks::Launcher { .. }
                | Asks::NoUndo(_)
                | Asks::LinkedRestore(_) => Reply::none(),
            },
            Dialog::Replace(r) => {
                self.end_look();
                self.paste_dismissed(r.pending, r.asker, ctx)
            }
            Dialog::Paste(p) => {
                let (pending, asker) = *p;
                self.paste_dismissed(pending, asker, ctx)
            }
            Dialog::Reading(r) => {
                let (ask, ..) = *r;
                self.paste_dismissed(ask.pending, ask.asker, ctx)
            }
            Dialog::Browse(_) => {
                self.browse_errors.drain();
                Reply::none()
            }
            Dialog::Connect(_)
            | Dialog::Login(_)
            | Dialog::Question { about: crate::shares::Asking::Connection, .. } => {
                self.cancel_connection()
            }
            Dialog::Message { next: Some(next), .. } => self.start_next(next, ctx),
            Dialog::Question { about: crate::shares::Asking::NewEnding(typed, name), .. } => {
                self.new_ending_answered(false, typed, name, ctx)
            }
            Dialog::Unlock(
                _,
                Unlocks::Drive(Some(cancelled)) | Unlocks::Image(_, Some(cancelled)),
            ) => {
                cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
                std::thread::spawn(reprisebus::polkit::withdraw_alone);
                Reply::none()
            }
            Dialog::Message { .. } => {
                self.show_progress_dialogs();
                Reply::none()
            }
            Dialog::About(..)
            | Dialog::ChooseProgram(_)
            | Dialog::Advanced { .. }
            | Dialog::AttrConfirm(_)
            | Dialog::ChangeIcon { .. }
            | Dialog::Unlock(..)
            | Dialog::BatchRename(_)
            | Dialog::SortPhotos(_)
            | Dialog::NewShortcut(_)
            | Dialog::AddFavorite(_)
            | Dialog::ChooseDetails(_)
            | Dialog::Organize(_)
            | Dialog::Question {
                about:
                    crate::shares::Asking::Disconnect(_)
                    | crate::shares::Asking::Eject(_)
                    | crate::shares::Asking::Discard(_)
                    | crate::shares::Asking::OpenMany(..)
                    | crate::shares::Asking::ReadOnly(_),
                ..
            } => Reply::none(),
        };
        Reply { redraw_all: true, ..reply }
    }

    /// A paste whose prompt left unanswered is cancelled; on a closed window, where nothing can be
    /// asked, every clash answers No and the rest is put ([`Explorer::ask_replace`]).
    fn paste_dismissed(
        &mut self,
        pending: crate::fileops::Pending,
        mut asker: reprisefs::replace::Asker,
        ctx: &mut Ctx,
    ) -> Reply {
        if !self.answers_unasked(&pending) {
            asker.answer(replacebox::Answer::Cancel);
        }
        self.ask_replace(pending, asker, ctx)
    }

    /// A job that ended takes down its failure boxes and replace prompts, up or waiting.
    pub(crate) fn job_ended(
        &mut self,
        meter: &std::sync::Arc<reprisefs::progress::Meter>,
        ctx: &mut Ctx,
    ) {
        let ours = |d: &Dialog| match d {
            Dialog::Confirm(Confirm { asks: Asks::Failed(j), .. }) => j.is_for(meter),
            Dialog::Replace(r) => r.pending.holds(meter),
            Dialog::Paste(p) => p.0.holds(meter),
            Dialog::Reading(r) => r.0.pending.holds(meter),
            _ => false,
        };
        for d in self.dialogs.withdraw(ours) {
            self.dismiss(d, ctx);
        }
    }

    /// Takes the prompt's answer `c`, once the later files are compared where it asks to skip the
    /// same ones. Till then only Cancel counts.
    pub(crate) fn replace_answered(&mut self, c: replacebox::Answer, ctx: &mut Ctx) -> Reply {
        if let Some(Dialog::Replace(r)) = self.dialogs.up()
            && c != replacebox::Answer::Cancel
        {
            if r.comparing.is_some() {
                return Reply::none();
            }
            // Skip for all leaves the later files out whatever they hold.
            let skips_all = c == replacebox::Answer::No && r.fields.for_all == Some(true);
            if r.fields.skip_same.is_some_and(|s| s.ticked) && !skips_all {
                return self.compare_later(c, ctx);
            }
        }
        self.replace_decided(c, None, ctx)
    }

    /// `same` are the later files to skip as the same.
    pub(crate) fn replace_decided(
        &mut self,
        c: replacebox::Answer,
        same: Option<crate::replacelook::Sames>,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(Dialog::Replace(r)) = self.take_up() else {
            return Reply::none();
        };
        self.end_look();
        let ReplaceAsk { mut asker, pending, fields, .. } = *r;
        if let Some(same) = same {
            asker.skip_same(same);
        }
        match fields.for_all {
            Some(true) => asker.answer_all(c),
            _ => asker.answer(c),
        };
        let reply = self.ask_replace(pending, asker, ctx);
        Reply { redraw_all: true, ..reply }
    }

    /// After every event: a paste whose turn came asks its clash.
    pub(crate) fn raise_waiting(&mut self, reply: Reply, ctx: &mut Ctx) -> Reply {
        let reply = reply.and(self.ask_pastes(ctx));
        self.answer_ends();
        reply
    }

    /// Asks the clashes of the pastes up in turn, each in the place of the paste
    /// ([`Explorer::ask_replace`]), until a box or a replace prompt's read is up.
    pub(crate) fn ask_pastes(&mut self, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::none();
        while matches!(self.dialogs.up(), Some(Dialog::Paste(_))) {
            let Some(Dialog::Paste(p)) = self.take_up() else {
                break;
            };
            let (pending, asker) = *p;
            reply = reply.and(self.ask_replace(pending, asker, ctx));
        }
        reply
    }
}
