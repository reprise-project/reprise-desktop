//! The Properties sheet: General page, Advanced Attributes, Confirm Attribute Changes and the
//! multi-selection sheet. Pages and boxes are [`reprisekit::controls::filesheet`]; this side words
//! [`reprisefs::props::glance`]'s facts and keeps what Apply compares against.

use repriseapp::WinId;
use reprisefs::props::{
    AttrMoves, FileInfo, FolderTotals, SetInfo, at_least_size, format_contains, format_size,
    format_size_floor, format_time,
};
use reprisefs::rights::{Names, Rights};
use reprisefs::trash::Trashed;
use reprisekit::classic::widgets::CheckState;
use reprisekit::controls::filesheet;
pub use reprisekit::controls::filesheet::{
    ADV_CANCEL, ADV_OK, ADVANCED, ATTR_CANCEL, ATTR_OK, ATTR_SIZE, BIN_SHEET_H, CHANGE, Facts,
    ICON_PX, READ_ONLY, RESTORE, Row, SHEET_W, attr_tree_picked, bin_page, calculating,
    general_page,
};
use reprisekit::controls::form::{Control, Form};
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::text::TextRenderer;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use std::path::{Path, PathBuf};

/// The sheet's own window; modeless, its boxes come up modal over it in the [`DIALOG`] child.
pub const PROPS: WinId = WinId::named("props");

pub fn facts(info: &FileInfo, is_12h: bool) -> Facts {
    let walking = info.is_dir && info.contains.is_none();
    let total = |v: String| {
        if walking {
            calculating().to_string()
        } else {
            size_text(v, info.partial, info.denied)
        }
    };
    Facts {
        is_dir: info.is_dir,
        type_name: info.type_name.clone(),
        opens_with: info.opens_with.clone(),
        description: info.description.clone(),
        location: info.location.clone(),
        size: total(format_size(info.size)),
        on_disk: total(format_size(info.on_disk)),
        contains: match info.contains {
            Some((f, d)) => Some(contains_text(f, d, info.partial, info.denied)),
            None => walking.then(|| calculating().to_string()),
        },
        created: info.created.map(|t| format_time(t, is_12h)),
        modified: (info.modified)
            .map(|t| format_time(t, is_12h))
            .unwrap_or_default(),
        accessed: (info.accessed)
            .map(|t| format_time(t, is_12h))
            .unwrap_or_default(),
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

/// A folder's Contains line, as [`size_text`].
fn contains_text(files: u64, folders: u64, partial: bool, denied: bool) -> String {
    match denied {
        true => tr!("props-contains-denied"),
        false => format_contains(files, folders, partial),
    }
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
        None => filesheet::Over::File {
            shortcut: info.is_shortcut,
        },
    }
}

pub fn rights_facts(rights: &Rights, names: &Names) -> filesheet::RightsFacts {
    filesheet::RightsFacts {
        owner: rights.owner(names),
        lines: rights.lines(names),
    }
}

pub fn rows(info: &FileInfo, is_12h: bool) -> Vec<Row> {
    filesheet::rows(&facts(info, is_12h))
}

pub fn set_facts(set: &SetInfo) -> filesheet::SetFacts {
    let total = |v: String| {
        if set.walking {
            calculating().to_string()
        } else {
            v
        }
    };
    filesheet::SetFacts {
        has_dir: set.has_dir,
        count: total(set.count_text()),
        type_text: set.type_text(),
        location: set.location_text(),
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

pub fn attr_form(
    attrs: &AttrMoves,
    hidden: Option<bool>,
    subject: filesheet::Subject,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
) -> Form {
    filesheet::attr_form(&attrs.verbs(hidden), subject, text, px, u)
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
    pub(crate) walk: crate::props_host::WalkStop,
    /// The names read for the owner and permissions, kept while the sheet is up.
    pub(crate) names: Names,
    /// Which opening of the sheet window this is ([`crate::dialogs::SheetId`]).
    pub(crate) opened: u64,
}

pub fn bin_facts(
    info: &FileInfo,
    t: Option<&Trashed>,
    is_12h: bool,
    shares: &[reprisefs::netshare::Share],
) -> filesheet::BinFacts {
    filesheet::BinFacts {
        type_name: info.type_name.clone(),
        origin: t
            .and_then(|t| t.original.parent())
            .map(|d| crate::place::Place::from_path(d).title_in(shares))
            .unwrap_or_default(),
        size: bin_size(info),
        deleted: t.and_then(|t| t.deleted).map(|s| format_time(s, is_12h)),
        created: info.created.map(|s| format_time(s, is_12h)),
        read_only: info.read_only,
        hidden: info.hidden,
    }
}

/// What a mounted drive's page says, its space as its file system reports it; blank when it
/// reports none. Used and Free need not add up to the capacity: a reserve for the root user is
/// in neither. Free is cut ([`format_size_floor`]) so it never reads as more room than there is.
pub fn drive_facts(d: &reprisefs::places::Drive) -> filesheet::DriveFacts {
    let size = |n: u64, format: fn(u64) -> String| match d.total {
        0 => String::new(),
        _ => format(n),
    };
    filesheet::DriveFacts {
        type_name: d.kind().label(),
        file_system: reprisefs::places::fs_name(&d.fs).to_string(),
        used: size(d.used, format_size),
        free: size(d.free, format_size_floor),
        capacity: size(d.total, format_size),
        space: (d.used, d.total),
        device: d.device.clone(),
        eject: false,
        label: None,
    }
}

fn bin_size(info: &FileInfo) -> String {
    if info.is_dir && info.contains.is_none() {
        calculating().to_string()
    } else {
        size_text(
            crate::window::short_size(info.size),
            info.partial,
            info.denied,
        )
    }
}

impl Props {
    pub(crate) fn id(&self) -> crate::dialogs::SheetId {
        crate::dialogs::SheetId {
            win: PROPS,
            opened: self.opened,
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

    /// The name OK gives the item ([`reprisefs::props::rename_for`]); the refusal text when the
    /// rename rules refuse the typed one.
    pub fn new_name(&self) -> Result<Option<std::ffi::OsString>, String> {
        if self.set.is_some() || self.drive.is_some() || self.volume.is_some() {
            return Ok(None);
        }
        reprisefs::props::rename_for(
            &self.info.path,
            filesheet::typed_name(self.general()),
            filesheet::hidden(self.general()),
            self.info.listed,
            &self.info.hidden_ext,
        )
    }

    pub fn wanted_name(&self, typed: &str) -> String {
        let dotted = self
            .info
            .path
            .file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
        let hidden = filesheet::hidden(self.general());
        let dot = reprisefs::hidden::wants_dot(hidden, dotted, self.info.listed);
        filesheet::wanted_name(typed, dot, &self.info.hidden_ext)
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

    fn set_moves(&self) -> (Option<bool>, Option<bool>) {
        match &self.set {
            Some(set) => filesheet::set_moves(
                self.general(),
                (
                    filesheet::shared_state(set.read_only),
                    filesheet::shared_state(set.hidden),
                ),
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
    }

    /// The folder's picture as the sheet shows it: the one chosen, else its own.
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
        match (
            &self.info.launcher,
            filesheet::shortcut_of(&self.sheet.pages),
        ) {
            (Some(l), Some(page)) => l.edits(
                &filesheet::shortcut_moves(page, &l.fields()),
                self.icon_move(),
            ),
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
        }
    }

    pub fn robots_shown(&self) -> Option<[CheckState; 2]> {
        self.robots.map(|read| self.adv.unwrap_or(read))
    }

    pub fn title(&self) -> String {
        tr!("props-dialog-title", caption = self.caption.as_str())
    }

    pub fn size(&self) -> (i32, i32) {
        self.sheet.size
    }

    pub fn set_totals(&mut self, t: FolderTotals) {
        if let Some(set) = self.set.as_mut() {
            set.add_totals(t);
            let facts = set_facts(set);
            let page = self.general_mut();
            for (id, value) in [
                (filesheet::COUNT, facts.count),
                ("v_size", facts.size),
                ("v_disk", facts.on_disk),
            ] {
                if let Some(it) = page.item_mut(id)
                    && let Control::Label { text, .. } = &mut it.control
                {
                    *text = value;
                }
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
            (
                "v_disk",
                size_text(format_size(t.on_disk), t.partial, t.denied),
            ),
            (
                "v_has",
                contains_text(t.files, t.folders, t.partial, t.denied),
            ),
        ] {
            if let Some(it) = page.item_mut(id)
                && let Control::Label { text, .. } = &mut it.control
            {
                *text = value;
            }
        }
    }
}

pub struct AttrConfirm {
    pub set: Option<Vec<PathBuf>>,
    pub new_name: Option<std::ffi::OsString>,
    pub attrs: AttrMoves,
    pub hidden: Option<bool>,
    pub close: bool,
    pub form: Form,
}

pub(crate) fn folder_has_contents(path: &Path) -> bool {
    std::fs::read_dir(path).is_ok_and(|mut d| d.next().is_some())
}

#[cfg(test)]
#[path = "props_tests.rs"]
pub(crate) mod tests;
