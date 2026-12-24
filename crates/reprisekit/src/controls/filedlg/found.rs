//! A search below the folder shown ([`Event::Search`]). Its results take the view's place in
//! Details, with an In Folder column, until the search or the listing changes; then the folder's
//! own listing, view, columns and sort come back. Only the latest search's answer is taken. A pick
//! names a result by its full path; Rename, Delete and Pin leave results alone.

use super::{Event, FileDlg, FolderId};
use crate::controls::listview;
use crate::controls::shellview::{self, Entry, Field, Mode};
use crate::textedit::TextEdit;

/// The searches asked for, and the folder's view behind results shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Found {
    /// Numbers the searches.
    asked: u64,
    /// The search waited for.
    running: Option<u64>,
    behind: Option<Behind>,
    /// See [`FileDlg::set_search_aside`].
    aside: Option<Aside>,
    /// See [`FileDlg::take_rerun`].
    rerun: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Aside {
    folder: Option<FolderId>,
    edit: TextEdit,
    deep: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Behind {
    mode: Mode,
    columns: Vec<listview::Column>,
    fields: Vec<Field>,
    sort: Option<(usize, bool)>,
}

/// A result's full path.
pub fn found_path(folder: &str, name: &str) -> String {
    match folder.ends_with('/') {
        true => format!("{folder}{name}"),
        false => format!("{folder}/{name}"),
    }
}

impl FileDlg {
    pub(super) fn deep_search(&mut self, text: &str) -> Event {
        let f = &mut self.chrome.found;
        f.asked += 1;
        f.running = Some(f.asked);
        Event::Search {
            serial: f.asked,
            text: text.trim().to_string(),
        }
    }

    /// Keeps the search for the next look with a search field.
    pub(super) fn set_search_aside(&mut self) {
        let deep = self.chrome.found.running.is_some() || self.found_shown();
        self.chrome.found.aside = Some(Aside {
            folder: self.folder,
            edit: self.chrome.nav.search.edit.clone(),
            deep,
        });
    }

    /// Restores the search set aside while its folder still shows; Enter's search is due again
    /// ([`FileDlg::take_rerun`]).
    pub(super) fn bring_search_back(&mut self) {
        let Some(aside) = self.chrome.found.aside.take() else {
            return;
        };
        if aside.folder != self.folder {
            return;
        }
        self.chrome.nav.search.edit = aside.edit;
        self.searched();
        self.chrome.found.rerun = aside.deep;
    }

    /// A search a look switch brought back: its serial and text, for the host to run as an
    /// [`Event::Search`].
    pub fn take_rerun(&mut self) -> Option<(u64, String)> {
        if !std::mem::take(&mut self.chrome.found.rerun) {
            return None;
        }
        let text = self.chrome.nav.search.text().to_string();
        match self.deep_search(&text) {
            Event::Search { serial, text } => Some((serial, text)),
            _ => None,
        }
    }

    /// The serial of the search the dialog waits for.
    pub fn searching(&self) -> Option<u64> {
        self.chrome.found.running
    }

    /// The host stopped the search, or cannot run it.
    pub fn stop_search(&mut self) {
        self.chrome.found.running = None;
    }

    /// Shows what search `serial` found, each entry's `folder` its In Folder text. False when the
    /// dialog no longer waits for that search.
    pub fn set_found(&mut self, serial: u64, entries: Vec<Entry>) -> bool {
        let f = &mut self.chrome.found;
        if f.running != Some(serial) {
            return false;
        }
        f.running = None;
        let sv = &mut self.shell;
        if f.behind.is_none() {
            let by = sv
                .sort
                .and_then(|(col, asc)| Some((*sv.fields.get(col)?, asc)));
            f.behind = Some(Behind {
                mode: sv.mode,
                columns: std::mem::replace(&mut sv.columns, shellview::search_columns()),
                fields: std::mem::replace(&mut sv.fields, shellview::search_fields()),
                sort: sv.sort,
            });
            sv.sort = by.map(|(field, asc)| {
                let col = sv.fields.iter().position(|f| *f == field).unwrap_or(0);
                (col, asc)
            });
            sv.mode = Mode::Details;
        }
        sv.set_entries(entries);
        shellview::sort(sv);
        sv.selection.set_only(None);
        sv.edit = None;
        (sv.top, sv.left) = (0, 0);
        self.marquee = None;
        self.note_misses();
        true
    }

    pub fn found_shown(&self) -> bool {
        self.chrome.found.behind.is_some()
    }

    /// The folder's own fields and sort, behind results shown and a listing by last use.
    pub(super) fn folder_sort(&self) -> (&[Field], Option<(usize, bool)>) {
        let (fields, sort) = match &self.chrome.found.behind {
            Some(b) => (&b.fields[..], b.sort),
            None => (&self.shell.fields[..], self.shell.sort),
        };
        (fields, sort.or(self.used_aside))
    }

    /// The folder's own view, behind results shown.
    pub(super) fn folder_mode(&self) -> Mode {
        match &self.chrome.found.behind {
            Some(b) => b.mode,
            None => self.shell.mode,
        }
    }

    /// The view stays once results give way.
    pub(super) fn pick_view(&mut self, mode: Mode) {
        self.shell.set_mode(mode);
        if let Some(b) = &mut self.chrome.found.behind {
            b.mode = mode;
        }
    }

    /// Stops a search and puts the folder's whole listing, view, columns and sort back. True when
    /// results were shown.
    pub(super) fn end_found(&mut self) -> bool {
        self.chrome.found.running = None;
        let mode = self.folder_mode();
        let Some(b) = self.chrome.found.behind.take() else {
            return false;
        };
        let sv = &mut self.shell;
        sv.mode = mode;
        sv.set_entries(self.chrome.unsearched.take().unwrap_or_default());
        (sv.columns, sv.fields, sv.sort) = (b.columns, b.fields, b.sort);
        shellview::sort(sv);
        true
    }

    /// Files of type or hidden items moved: results read under the old filter give way to the
    /// folder, narrowed by the search's text, before the host relists it.
    pub(super) fn end_found_for_relist(&mut self) {
        self.chrome.found.running = None;
        if self.found_shown() {
            self.searched();
        }
    }

    pub(super) fn pick_name(&self, e: &Entry) -> String {
        match self.found_shown() {
            true => found_path(&e.folder, &e.name),
            false => e.name.clone(),
        }
    }

    /// File name's `names` with each selected result's name swapped for its path, once each, so two
    /// results of one name give both.
    pub(super) fn pick_names(&self, names: Vec<String>) -> Vec<String> {
        if !self.found_shown() {
            return names;
        }
        let sv = &self.shell;
        let mut selected: Vec<Option<&Entry>> = (sv.selection.set.iter())
            .map(|&i| sv.entries.get(i))
            .collect();
        (names.into_iter())
            .map(|n| {
                let slot = selected.iter_mut().find(|e| e.is_some_and(|e| e.name == n));
                match slot.and_then(Option::take) {
                    Some(e) => found_path(&e.folder, &e.name),
                    None => n,
                }
            })
            .collect()
    }
}
