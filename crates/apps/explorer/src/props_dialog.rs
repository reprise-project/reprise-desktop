//! The Properties sheet's pages and boxes over [`reprisekit::controls::filesheet`]: words
//! [`reprisefs::props::glance`]'s facts and keeps what Apply compares against.

use crate::props_host::set_caption;
use repriseapp::WinId;
use reprisefs::props::{
    AttrMoves, FileInfo, FolderTotals, SetInfo, at_least_size, format_contains, format_size,
    format_size_floor, format_time,
};
use reprisefs::rights::{Access, Change, Choices, Names, Picked, Rights, Shown};
use reprisefs::trash::Trashed;
use reprisekit::classic::widgets::CheckState;
use reprisekit::controls::filesheet;
pub use reprisekit::controls::filesheet::{
    ADV_CANCEL, ADV_OK, ADVANCED, ATTR_CANCEL, ATTR_OK, ATTR_SIZE, BIN_SHEET_H, CHANGE, Facts,
    ICON_PX, RESTORE, SHEET_W, attr_tree_picked, bin_page, calculating, general_page,
};
use reprisekit::controls::form::{Form, OK};
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::text::escape_mnemonic;
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// The sheet's own window; modeless, its boxes come up modal over it in the [`DIALOG`] child.
pub const PROPS: WinId = WinId::named("props");

pub fn facts(info: &FileInfo, is_12h: bool) -> Facts {
    let walking = info.is_dir && info.contains.is_none();
    let total = |v: String| {
        if walking { calculating().to_string() } else { size_text(v, info.partial, info.denied) }
    };
    Facts {
        is_dir: info.is_dir,
        type_name: info.type_name.clone(),
        opens_with: info.opens_with.clone(),
        description: info.description.clone(),
        location: crate::place::shown(Path::new(&info.location)),
        size: total(format_size(info.size)),
        on_disk: total(format_size(info.on_disk)),
        contains: match info.contains {
            Some((f, d)) => Some(contains_text(f, d, info.partial, info.denied)),
            None => walking.then(|| calculating().to_string()),
        },
        created: info.created.map(|t| format_time(t, is_12h)),
        modified: (info.modified).map(|t| format_time(t, is_12h)).unwrap_or_default(),
        accessed: (info.accessed).map(|t| format_time(t, is_12h)).unwrap_or_default(),
        read_only: info.read_only,
        executable: info.executable,
        can_set_executable: info.can_set_executable,
        hidden: info.hidden,
        fixed: info.fixed,
        rights: info.rights.as_ref().map(|r| rights_facts(r, &Names::new())),
    }
}

/// A folder's `size` as its walk leaves it: a floor where `partial`, not known where `denied`
/// ([`reprisefs::props::FolderTotals`]).
fn size_text(size: String, partial: bool, denied: bool) -> String {
    match denied {
        true => tr!("props-size-not-known"),
        false => at_least_size(size, partial),
    }
}

fn contains_text(files: u64, folders: u64, partial: bool, denied: bool) -> String {
    match denied {
        true => tr!("status-folder-tip-text-denied"),
        false => format_contains(files, folders, partial),
    }
}

/// The Name field at first: a `Name=` or a share's name, else the file's name less what the icon
/// and Hidden stand for.
pub(crate) fn shown_name(info: &FileInfo, hidden: bool) -> String {
    match info.labelled {
        true => info.name.clone(),
        false => {
            reprisefs::netshare::name_at(&info.path).unwrap_or_else(|| file_shown(info, hidden))
        }
    }
}

fn file_shown(info: &FileInfo, hidden: bool) -> String {
    filesheet::shown_name(&info.file_name(), &info.hidden_ext, hidden)
}

pub fn over(info: &FileInfo) -> filesheet::Over {
    use reprisefs::launcher::Kind;
    match &info.launcher {
        _ if info.is_dir => filesheet::Over::Folder,
        Some(l) => match l.kind {
            Kind::Program => filesheet::Over::Launcher,
            Kind::Symlink => filesheet::Over::Symlink { runs: l.runs },
            Kind::Web => filesheet::Over::WebLink,
        },
        None => filesheet::Over::File { shortcut: info.is_shortcut },
    }
}

pub fn rights_facts(rights: &Rights, names: &Names) -> filesheet::RightsFacts {
    filesheet::RightsFacts {
        owner: match rights.kept() {
            true => rights.owner(names),
            false => (String::new(), 0),
        },
        lines: rights.lines(names),
        choices: rights.choices().map(|c| choice_facts(c, None, [None; 2])),
    }
}

/// The choices of `choices` with Read-only at `read_only` where that moved, and the rows picked.
fn choice_facts(
    choices: &Choices,
    read_only: Option<bool>,
    picked: [Option<Access>; 2],
) -> filesheet::ChoiceFacts {
    let (shown, live) = (choices.shown(read_only), choices.enabled());
    let offered = choices.offered();
    let change = Change { group: picked[0], others: picked[1] };
    let [group, others] = [0, 1].map(|k| {
        // What none of the rows offered stands for is a row of its own above them, which changes
        // nothing.
        let (own, is) = match &shown[k] {
            Shown::Is(access) => (None, Some(*access)),
            Shown::Other(text) => (Some(text.clone()), None),
            Shown::Differs => (Some(tr!("props-choice-differs")), None),
        };
        let at = |a: Access| offered.iter().position(|b| *b == a).unwrap_or(0);
        filesheet::Choice {
            selected: (picked[k].or(is)).map_or(0, |a| at(a) + usize::from(own.is_some())),
            rows: own.into_iter().chain(offered.iter().map(|a| a.text())).collect(),
            enabled: live[k],
        }
    });
    filesheet::ChoiceFacts {
        group,
        others,
        inside: (choices.has_folder()).then_some(live[1] && !change.is_empty()),
        folder: match choices.home(change) {
            Some(lines) => Some(filesheet::FolderNote {
                lines,
                rows: if choices.home_may_pass() { 6 } else { 4 },
            }),
            None => (choices.new_items(change, read_only))
                .map(|text| filesheet::FolderNote { lines: vec![text], rows: 3 }),
        },
        notes: choices.notes(),
    }
}

/// The choices a person picked on the page since it was read, and what the page showed then.
#[derive(Default)]
pub struct Asked {
    picked: [Option<Access>; 2],
    rows: [Option<usize>; 2],
    read_only: CheckState,
    /// Where Read-only was when a choice cleared it.
    unlocked: Option<CheckState>,
}

const CHOICES: [&str; 2] = [filesheet::ALLOW_GROUP, filesheet::ALLOW_OTHERS];

pub fn set_facts(set: &SetInfo) -> filesheet::SetFacts {
    let total = |v: String| {
        if set.walking { calculating().to_string() } else { v }
    };
    filesheet::SetFacts {
        has_dir: set.has_dir,
        count: total(set.count_text()),
        type_text: set.type_text(),
        location: set.location_text(crate::place::shown),
        size: total(at_least_size(format_size(set.size), set.partial)),
        on_disk: total(at_least_size(format_size(set.on_disk), set.partial)),
        read_only: filesheet::shared_state(set.read_only),
        hidden: filesheet::shared_state(set.hidden),
        fixed: set.fixed,
        rights: set.rights.as_ref().map(|r| rights_facts(r, &Names::new())),
    }
}

pub(crate) fn photo_facts(info: &FileInfo, is_12h: bool) -> filesheet::PhotoFacts {
    filesheet::PhotoFacts {
        taken: info.taken.map(|t| format_time(t, is_12h)),
        camera: info.camera.clone(),
    }
}

pub fn attr_form(attrs: &AttrMoves, hidden: Option<bool>, subject: filesheet::Subject) -> Form {
    filesheet::attr_form(&attrs.verbs(hidden), subject)
}

pub struct Props {
    pub info: FileInfo,
    pub sheet: PropSheet,
    pub opened_name: String,
    pub opened_read_only: CheckState,
    /// What the caption calls the thing; a shell folder is titled by its shell name while the field
    /// keeps the real name.
    pub caption: String,
    /// Over an item in the Recycle Bin: [`filesheet::bin_page`], read-only but Restore. Closes once
    /// the item leaves the listing.
    pub restore: Option<crate::fileops::BinItem>,
    /// Over a mounted drive: the drive the caption names, its mount what Eject acts on.
    pub drive: Option<reprisefs::places::Drive>,
    /// The drive's volume when its label can change: the name field is its label.
    pub relabel: Option<reprisefs::udisks::Volume>,
    /// The UDisks2 volume a drive's sheet stands for, as it was when the sheet opened: Eject
    /// acts on it only while it is still that volume ([`crate::Explorer::sheet_volume`]).
    pub volume: Option<reprisefs::udisks::Volume>,
    /// A label this sheet asked for is being written: Apply stays grey and OK waits for it.
    pub labelling: bool,
    /// Over several items: the set's page ([`filesheet::set_rows`]); nothing renames, OK and Apply
    /// write Read-only and Hidden across the set.
    pub set: Option<SetInfo>,
    pub robots: Option<[CheckState; 2]>,
    pub adv: Option<[CheckState; 2]>,
    pub summary: Option<[String; 6]>,
    pub own_icon: Option<String>,
    pub icon_chosen: Option<Option<String>>,
    /// The picture Choose Picture... or Restore Default (None) left, till OK or Apply writes it.
    pub picture_chosen: Option<Option<PathBuf>>,
    pub(crate) picks: crate::props_host::Picks,
    pub(crate) checksums: crate::checksums::Checksums,
    pub(crate) walk: reprisexdg::worker::StopOnDrop,
    /// The names read for the owner and permissions, kept while the sheet is up.
    pub(crate) names: Names,
    pub(crate) asked: Asked,
    pub(crate) id: crate::dialogs::SheetId,
}

pub fn bin_facts(info: &FileInfo, t: Option<&Trashed>, is_12h: bool) -> filesheet::BinFacts {
    filesheet::BinFacts {
        type_name: info.type_name.clone(),
        origin: t.and_then(|t| t.original.parent()).map(crate::place::shown).unwrap_or_default(),
        size: bin_size(info),
        deleted: t.and_then(|t| t.deleted).map(|s| format_time(s, is_12h)),
        created: info.created.map(|s| format_time(s, is_12h)),
        read_only: info.read_only,
        hidden: info.hidden,
    }
}

/// Blank where the file system reports no space. Used and Free need not add up to the capacity: a
/// reserve for the root user is in neither. Free is cut ([`format_size_floor`]) so it never reads
/// as more room than there is.
pub fn drive_facts(d: &reprisefs::places::Drive) -> filesheet::DriveFacts {
    let size = |n: u64, format: fn(u64) -> String| match d.space.total {
        0 => String::new(),
        _ => format(n),
    };
    filesheet::DriveFacts {
        type_name: d.kind().label(),
        file_system: reprisefs::places::fs_name(&d.fs).to_string(),
        used: size(d.space.used, format_size),
        free: size(d.space.free, format_size_floor),
        capacity: size(d.space.total, format_size),
        space: (d.space.used, d.space.total),
        device: d.device.clone(),
        eject: false,
        label: None,
    }
}

fn bin_size(info: &FileInfo) -> String {
    if info.is_dir && info.contains.is_none() {
        calculating().to_string()
    } else {
        size_text(crate::window::short_size(info.size), info.partial, info.denied)
    }
}

impl Props {
    pub(crate) fn of(info: FileInfo, sheet: PropSheet) -> Props {
        Props {
            opened_read_only: filesheet::read_only(&sheet.pages[0]),
            info,
            sheet,
            opened_name: String::new(),
            caption: String::new(),
            restore: None,
            drive: None,
            relabel: None,
            volume: None,
            labelling: false,
            set: None,
            robots: None,
            adv: None,
            summary: None,
            own_icon: None,
            icon_chosen: None,
            picture_chosen: None,
            picks: Default::default(),
            checksums: Default::default(),
            walk: Default::default(),
            names: Default::default(),
            asked: Default::default(),
            id: crate::dialogs::SheetId { win: PROPS, opened: 0 },
        }
    }

    /// Takes over what is open on `was`, this sheet until it was read again: the tab, the file
    /// dialog, the names read for `rights`, and the checksums unless the file changed.
    pub(crate) fn keep_from(&mut self, mut was: Props, rights: Option<&Rights>) {
        if let Some(rights) = rights {
            self.names = was.names;
            let facts = rights_facts(rights, &self.names);
            filesheet::fill_rights(self.general_mut(), &facts);
        }
        let tab = &was.sheet.tabs.labels[was.sheet.tabs.open];
        if let Some(i) = self.sheet.tabs.labels.iter().position(|l| l == tab) {
            self.sheet.tabs.open = i;
            let page = self.sheet.open_mut();
            // OK where the control that had the focus is greyed, as Apply is: in Name, which opens
            // selected, the next letter typed would replace the file's name.
            page.focus_id(OK);
            page.carry_place(was.sheet.open());
        }
        self.picks.picture.keep_from(was.picks.picture);
        let pages = (&mut self.sheet.pages, &mut was.sheet.pages);
        if (self.info.size, self.info.modified) == (was.info.size, was.info.modified)
            && let (Some(page), Some(old)) =
                (filesheet::checksums_of(pages.0), filesheet::checksums_of(pages.1))
        {
            std::mem::swap(page, old);
            self.checksums = was.checksums;
            self.sheet.set_apply_enabled(false);
        }
    }

    pub fn general(&self) -> &Form {
        &self.sheet.pages[0]
    }

    pub fn general_mut(&mut self) -> &mut Form {
        &mut self.sheet.pages[0]
    }

    pub fn name(&self) -> String {
        filesheet::typed_name(self.general()).trim().to_string()
    }

    /// Several items' paths, or its one item's.
    pub(crate) fn paths(&self) -> &[PathBuf] {
        match &self.set {
            Some(set) => &set.paths,
            None => std::slice::from_ref(&self.info.path),
        }
    }

    /// Whether [`Props::set_totals`] takes a count: for several items once, as it adds up there.
    pub(crate) fn counts_folders(&self) -> bool {
        match &self.set {
            Some(set) => set.walking,
            None => self.info.is_dir && self.drive.is_none(),
        }
    }

    /// The item is at `path` now. The Name field and the Hidden box keep what a person changed
    /// there and show the new name otherwise: OK would take the old one for a name typed.
    pub(crate) fn item_renamed(&mut self, path: PathBuf) {
        let was = self.info.file_name();
        self.info.location = reprisefs::netshare::shown_location(&path);
        self.info.path = path;
        let now = self.info.file_name();
        for name in [&mut self.caption, &mut self.info.name] {
            if *name == was {
                name.clone_from(&now);
            }
        }
        let location = match &mut self.set {
            Some(set) => {
                if self.caption == set_caption(&was) {
                    self.caption = set_caption(&now);
                }
                if let Some(shared) = &mut set.location {
                    shared.clone_from(&self.info.location);
                }
                set.location_text(crate::place::shown)
            }
            None => crate::place::shown(Path::new(&self.info.location)),
        };
        self.general_mut().set_text("v_loc", &escape_mnemonic(&location));
        if self.set.is_some() || now == was {
            return;
        }
        let hidden = now.starts_with('.') || self.info.listed;
        let shown = shown_name(&self.info, hidden);
        if filesheet::typed_name(self.general()) == self.opened_name {
            self.general_mut().show_edit_text(filesheet::NAME, &shown);
        }
        self.opened_name = shown;
        if filesheet::hidden(self.general()) == self.info.hidden {
            self.general_mut().set_check(filesheet::HIDDEN, hidden);
            self.info.hidden = hidden;
        }
    }

    /// The `Name=` OK writes into a launcher or a web link.
    pub fn new_label(&self) -> Option<String> {
        let typed = self.name();
        (self.info.labelled && !typed.is_empty() && typed != self.info.name).then_some(typed)
    }

    /// The name OK gives the item ([`reprisefs::props::rename_for`]); the refusal text when the
    /// rename rules refuse the typed one.
    pub fn new_name(&self) -> Result<Option<std::ffi::OsString>, String> {
        let share = || reprisefs::netshare::name_at(&self.info.path).is_some();
        if self.set.is_some() || self.drive.is_some() || self.volume.is_some() || share() {
            return Ok(None);
        }
        let kept = file_shown(&self.info, self.info.hidden);
        reprisefs::props::rename_for(
            &self.info.path,
            match self.info.labelled {
                true => &kept,
                false => filesheet::typed_name(self.general()),
            },
            filesheet::hidden(self.general()),
            self.info.listed,
            &self.info.hidden_ext,
        )
    }

    /// [`Props::new_name`] with a file's type kept ([`reprisefs::names::ending`]), which goes by
    /// the names without the dot that stands for Hidden: a name of another type is refused, as the
    /// sheet has no question to ask.
    pub fn name_to_write(
        &self,
        globs: &reprisefs::apps::MimeDb,
    ) -> Result<Option<std::ffi::OsString>, String> {
        use reprisefs::names::{Ending, ending, other_type_text};
        let Some(new) = self.new_name()? else {
            return Ok(None);
        };
        let folder = self.info.is_dir || self.info.links_folder;
        let Some(name) = new.to_str().filter(|_| !folder) else {
            return Ok(Some(new));
        };
        let old = self.info.file_name();
        let bare = old.strip_prefix('.');
        let hidden = filesheet::hidden(self.general());
        let dot = match reprisefs::hidden::wants_dot(hidden, bare.is_some(), self.info.listed) {
            true => ".",
            false => "",
        };
        let typed = name.strip_prefix(dot).unwrap_or(name);
        match ending(bare.unwrap_or(&old), typed, globs) {
            Ending::Stays => Ok(Some(new)),
            Ending::PutOn(whole) => Ok(Some(format!("{dot}{whole}").into())),
            Ending::Changes(was) => Err(other_type_text(&old, name, &was)),
        }
    }

    pub fn hidden(&self) -> Option<bool> {
        if self.set.is_some() {
            return self.set_moves().1;
        }
        let now = self.general().checked(filesheet::HIDDEN)?;
        (now != self.info.hidden).then_some(now)
    }

    pub fn read_only(&self) -> Option<bool> {
        if self.set.is_some() {
            return self.set_moves().0;
        }
        match filesheet::read_only(self.general()) {
            CheckState::Mixed => None,
            state if state == self.opened_read_only => None,
            state => Some(state.is_on()),
        }
    }

    pub fn executable(&self) -> Option<bool> {
        if self.set.is_some() {
            return None;
        }
        let now = filesheet::executable(self.general())?;
        (now != self.info.executable).then_some(now)
    }

    fn choices(&self) -> Option<&Choices> {
        let rights = match &self.set {
            Some(set) => &set.rights,
            None => &self.info.rights,
        };
        rights.as_ref()?.choices()
    }

    fn inside(&self) -> bool {
        (self.general().checked(filesheet::ALLOW_INSIDE)).unwrap_or(false)
    }

    /// The choices to write: those picked that say something else than the items do or pass on, or
    /// all of those picked when they are for everything inside too.
    pub fn allow(&self) -> Option<Picked> {
        if self.asked.picked == [None; 2] {
            return None;
        }
        let choices = self.choices()?;
        let (is, will) = (choices.shown(None), choices.shown(self.read_only()));
        let moved = |k: usize| {
            self.asked.picked[k].filter(|a| {
                self.inside()
                    || [&is[k], &will[k]].iter().any(|s| **s != Shown::Is(*a))
                    || choices.renews(k, *a)
            })
        };
        let change = Change { group: moved(0), others: moved(1) };
        (!change.is_empty()).then(|| choices.picked(change, self.inside()))
    }

    fn rows_now(&self) -> ([Option<usize>; 2], CheckState) {
        let page = self.general();
        let rows = CHOICES.map(|id| page.combo_selected(id));
        (rows, filesheet::read_only(page))
    }

    /// Notes what the page just built shows, for [`Props::follow_rights`].
    pub fn start_rights(&mut self) {
        (self.asked.rows, self.asked.read_only) = self.rows_now();
    }

    /// Takes in the choices picked and the Read-only box since the last call, and keeps them one
    /// truth: "Can open and change" clears Read-only for as long as it is picked, and setting
    /// Read-only leaves "Can open". Whether anything was picked.
    pub fn follow_rights(&mut self) -> bool {
        let chosen = self.general_mut().take_chosen();
        let (rows, read_only) = self.rows_now();
        let picked = [0, 1].map(|k| rows[k] != self.asked.rows[k] || chosen == Some(CHOICES[k]));
        let locked = read_only != self.asked.read_only;
        if !locked && picked == [false; 2] {
            return false;
        }
        let Some(choices) = self.choices().cloned() else {
            return false;
        };
        let was = choice_facts(&choices, None, [None; 2]);
        let offered = choices.offered();
        let own = [was.group.rows.len(), was.others.rows.len()].map(|n| n - offered.len());
        for k in (0..2).filter(|k| picked[*k]) {
            let row = rows[k].and_then(|r| r.checked_sub(own[k]));
            self.asked.picked[k] = row.and_then(|r| offered.get(r).copied());
        }
        let edits = |a: &Option<Access>| *a == Some(Access::Change);
        if locked {
            self.asked.unlocked = None;
        }
        if locked && read_only.is_on() {
            for a in self.asked.picked.iter_mut().filter(|a| edits(a)) {
                *a = Some(Access::Open);
            }
        } else if (0..2).any(|k| picked[k] && edits(&self.asked.picked[k]))
            && choices.read_only(self.read_only())
        {
            let state = match choices.read_only(None) {
                true => CheckState::Off,
                false => self.opened_read_only,
            };
            self.asked.unlocked = Some(read_only);
            filesheet::set_read_only(self.general_mut(), state);
        } else if !self.asked.picked.iter().any(edits)
            && let Some(was) = self.asked.unlocked.take()
        {
            filesheet::set_read_only(self.general_mut(), was);
        }
        let now = choice_facts(&choices, self.read_only(), self.asked.picked);
        for (id, choice) in CHOICES.into_iter().zip([&now.group, &now.others]) {
            filesheet::set_choice(self.general_mut(), id, choice);
        }
        if let Some(live) = now.inside {
            filesheet::set_inside(self.general_mut(), live);
        }
        if let Some(note) = &now.folder {
            filesheet::set_folder_note(self.general_mut(), &note.lines);
        }
        self.start_rights();
        true
    }

    fn set_moves(&self) -> (Option<bool>, Option<bool>) {
        match &self.set {
            Some(set) => filesheet::set_moves(
                self.general(),
                (filesheet::shared_state(set.read_only), filesheet::shared_state(set.hidden)),
            ),
            None => (None, None),
        }
    }

    /// The label typed for a drive that takes one, when it differs from the one it opened with
    /// and no label is being written.
    pub fn label_move(&self) -> Option<String> {
        self.relabel.as_ref().filter(|_| !self.labelling)?;
        let typed = self.name();
        (typed != self.opened_name.trim()).then_some(typed)
    }

    pub fn dirty(&self) -> bool {
        self.new_name() != Ok(None)
            || self.label_move().is_some()
            || !self.attrs().is_empty()
            || self.hidden().is_some()
            || !self.summary_moves().is_empty()
            || self.icon_move().is_some()
            || self.picture_move().is_some()
            || !self.launcher_edits().is_empty()
            || self.new_label().is_some()
    }

    /// What was asked for is written, but for what went to a job: it counts as the sheet's own, so
    /// that only what is picked from here on is unsaved.
    pub(crate) fn sent(&mut self) {
        if let Some(icon) = self.icon_chosen.take() {
            self.own_icon = icon;
        }
        if let Some(picture) = self.picture_chosen.take() {
            self.info.own_picture = picture;
        }
        self.opened_read_only = filesheet::read_only(self.general());
        let hidden = filesheet::hidden_state(self.general());
        let on = |state: CheckState| (state != CheckState::Mixed).then(|| state.is_on());
        match &mut self.set {
            Some(set) => (set.read_only, set.hidden) = (on(self.opened_read_only), on(hidden)),
            None => self.info.hidden = hidden.is_on(),
        }
        self.robots = self.robots_shown();
        self.adv = None;
        self.asked = Asked::default();
        self.start_rights();
        self.sheet.set_apply_enabled(self.dirty());
    }

    pub fn shown_picture(&self) -> Option<&Path> {
        match &self.picture_chosen {
            Some(chosen) => chosen.as_deref(),
            None => self.info.own_picture.as_deref(),
        }
    }

    pub fn picture_move(&self) -> Option<Option<PathBuf>> {
        (self.picture_chosen.clone()).filter(|c| *c != self.info.own_picture)
    }

    pub fn icon_move(&self) -> Option<Option<String>> {
        self.icon_chosen.clone().filter(|c| *c != self.own_icon)
    }

    pub fn folder_icon_move(&self) -> Option<Option<String>> {
        self.icon_move().filter(|_| self.info.launcher.is_none())
    }

    pub fn launcher_edits(&self) -> Vec<(reprisefs::launcher::Key, String)> {
        match (&self.info.launcher, filesheet::shortcut_of(&self.sheet.pages)) {
            (Some(l), Some(page)) => {
                l.edits(&filesheet::shortcut_moves(page, &l.fields()), self.icon_move())
            }
            _ => Vec::new(),
        }
    }

    pub fn shown_icon(&self) -> String {
        self.icon_chosen
            .clone()
            .unwrap_or_else(|| self.own_icon.clone())
            .unwrap_or_else(|| filesheet::STANDARD_FOLDER_ICON.to_string())
    }

    pub fn summary_moves(&self) -> Vec<(usize, String)> {
        match (&self.summary, filesheet::summary_of(&self.sheet.pages)) {
            (Some(opened), Some(page)) => filesheet::summary_moves(page, opened),
            _ => Vec::new(),
        }
    }

    pub fn attrs(&self) -> AttrMoves {
        let [backup, index] = match (self.robots, self.adv) {
            (Some(o), Some(c)) => filesheet::robots_moves(o, c),
            _ => [None, None],
        };
        AttrMoves {
            read_only: self.read_only(),
            backup,
            index,
            executable: self.executable(),
            allow: self.allow(),
        }
    }

    pub fn robots_shown(&self) -> Option<[CheckState; 2]> {
        self.robots.map(|read| self.adv.unwrap_or(read))
    }

    pub fn size(&self) -> (i32, i32) {
        self.sheet.size
    }

    pub fn set_totals(&mut self, t: FolderTotals) {
        if let Some(set) = self.set.as_mut() {
            set.add_totals(t);
            let facts = set_facts(set);
            let page = self.general_mut();
            for (id, value) in
                [(filesheet::COUNT, facts.count), ("v_size", facts.size), ("v_disk", facts.on_disk)]
            {
                page.set_text(id, &value);
            }
            return;
        }
        self.info.add_totals(t);
        let size = if self.restore.is_some() {
            bin_size(&self.info)
        } else {
            size_text(format_size(t.size), t.partial, t.denied)
        };
        let page = self.general_mut();
        for (id, value) in [
            ("v_size", size),
            ("v_disk", size_text(format_size(t.on_disk), t.partial, t.denied)),
            ("v_has", contains_text(t.files, t.folders, t.partial, t.denied)),
        ] {
            page.set_text(id, &value);
        }
    }
}

/// What OK or Apply writes once it is known how far it reaches. A folder's icon and picture are as
/// [`reprisefs::meta::FolderLook`] has them.
#[derive(Clone, Default, PartialEq)]
pub struct Moves {
    pub icon: Option<Option<String>>,
    pub picture: Option<Option<PathBuf>>,
    pub new_name: Option<std::ffi::OsString>,
    pub attrs: AttrMoves,
    pub hidden: Option<bool>,
}

pub struct AttrConfirm {
    pub set: Option<Vec<PathBuf>>,
    pub moves: Moves,
    pub close: bool,
    pub form: Form,
}

pub(crate) fn folder_has_contents(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_some())
}

#[cfg(test)]
#[path = "props_tests.rs"]
pub(crate) mod tests;
