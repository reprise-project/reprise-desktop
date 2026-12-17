//! Enter in the search asks the host for a search below the folder shown ([`Event::Search`]).
//! What it finds takes the view's place ([`FileDlg::set_found`]) in Details, whose columns gain
//! In Folder, each result's folder, until the search's text changes, Esc empties it or another
//! folder opens, or Files of type or hidden items move, when the folder's own listing, view,
//! columns and sort come back. A view picked while results show stays. Only the latest
//! Enter's answer is taken. A pick names a result by its full path ([`found_path`]); Rename,
//! Delete and Pin leave results alone.

use super::{Event, FileDlg, FolderId};
use crate::controls::listview;
use crate::controls::shellview::{self, Entry, Field, Mode};
use crate::textedit::TextEdit;

/// The searches the dialog asked for, and the folder's columns behind results shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Found {
    /// Searches asked so far, which numbers each.
    asked: u64,
    /// The search the dialog waits for.
    running: Option<u64>,
    behind: Option<Behind>,
    /// The search a look without the search field set aside ([`FileDlg::set_search_aside`]).
    aside: Option<Aside>,
    /// Enter's search came back with a look and waits to be asked again ([`FileDlg::take_rerun`]).
    rerun: bool,
}

/// A search set aside: the folder it was in, the field, and whether Enter's search was asked.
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

/// The text a pick names a result by: its In Folder text and its name joined.
pub fn found_path(folder: &str, name: &str) -> String {
    match folder.ends_with('/') {
        true => format!("{folder}{name}"),
        false => format!("{folder}/{name}"),
    }
}

impl FileDlg {
    /// Enter in the search with `text` in it.
    pub(super) fn deep_search(&mut self, text: &str) -> Event {
        let f = &mut self.chrome.found;
        f.asked += 1;
        f.running = Some(f.asked);
        Event::Search {
            serial: f.asked,
            text: text.trim().to_string(),
        }
    }

    /// A look without the search field takes over: the field and whether Enter's search was
    /// asked wait for the next look with it.
    pub(super) fn set_search_aside(&mut self) {
        let deep = self.chrome.found.running.is_some() || self.found_shown();
        self.chrome.found.aside = Some(Aside {
            folder: self.folder,
            edit: self.chrome.nav.search.edit.clone(),
            deep,
        });
    }

    /// A look with the search field again: the search set aside comes back while its folder still
    /// shows, narrowing the view, and Enter's search is due again ([`FileDlg::take_rerun`]).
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

    /// Enter's search a look switch brought back, asked again as Enter asks it: its serial and
    /// text, for the host to run as an [`Event::Search`].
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

    /// The search the dialog waits for, by the serial its [`Event::Search`] carried.
    pub fn searching(&self) -> Option<u64> {
        self.chrome.found.running
    }

    /// The host stopped the search under way, or cannot run it: the dialog no longer waits.
    pub fn stop_search(&mut self) {
        self.chrome.found.running = None;
    }

    /// What search `serial` found, each entry's `folder` its In Folder text, taken only while
    /// the dialog waits for that search: true then. The view shows them, nothing selected.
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

    /// Whether search results take the view's place.
    pub fn found_shown(&self) -> bool {
        self.chrome.found.behind.is_some()
    }

    /// The fields and sort the folder's own view has, behind any results shown and a listing by
    /// last use.
    pub(super) fn folder_sort(&self) -> (&[Field], Option<(usize, bool)>) {
        let (fields, sort) = match &self.chrome.found.behind {
            Some(b) => (&b.fields[..], b.sort),
            None => (&self.shell.fields[..], self.shell.sort),
        };
        (fields, sort.or(self.used_aside))
    }

    /// The folder's own view: the one results replaced with Details, or one picked over them.
    pub(super) fn folder_mode(&self) -> Mode {
        match &self.chrome.found.behind {
            Some(b) => b.mode,
            None => self.shell.mode,
        }
    }

    /// A view picked from Views: it shows now and stays once results give way.
    pub(super) fn pick_view(&mut self, mode: Mode) {
        self.shell.set_mode(mode);
        if let Some(b) = &mut self.chrome.found.behind {
            b.mode = mode;
        }
    }

    /// A search under way stops, and results shown give way to the folder's whole listing, its
    /// view, columns and sort. True when results were shown.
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

    /// Files of type or hidden items moved: a search under way stops, and results shown, read
    /// under the old filter, give way to the folder narrowed by the search's text, as typing
    /// does, before the host relists it.
    pub(super) fn end_found_for_relist(&mut self) {
        self.chrome.found.running = None;
        if self.found_shown() {
            self.searched();
        }
    }

    /// The name a pick gives entry `e`: a result's full path.
    pub(super) fn pick_name(&self, e: &Entry) -> String {
        match self.found_shown() {
            true => found_path(&e.folder, &e.name),
            false => e.name.clone(),
        }
    }

    /// File name's `names` as a pick gives them: a name a selected result holds names that
    /// result, each result once, so two selected results of one name name both.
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
