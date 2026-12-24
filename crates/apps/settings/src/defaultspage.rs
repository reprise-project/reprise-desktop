//! The Default Programs page: a combo per kind of program, the terminal's arguments, what a plugged-in drive does (`[drives] on_insert`),
//! whether opening a script runs it bare or in the terminal (`script_open`), whether a script's
//! terminal stays open when it ends (`script_terminal`), whether a script asks before its first
//! run (`confirm_scripts`),
//! every file type with its program, a filter, and Change... and Restore Default. Defaults live in the mime-apps lists ([`reprisefs::props`]); edits wait in
//! [`Defaults::edits`] until Apply and go to the user's `mimeapps.list`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use reprisefs::apps::{AppEntry, MimeDb};
use reprisefs::mimetree::MimeTree;
use reprisefs::props;
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::listview::{self, Column, IconRows, ListView, Row};
use reprisekit::raster::Rect;

use crate::model::Label;
use crate::pages::{Area, FOOT, X, button};
use reprisekit::tr;

/// One kind of program: its combo and label, and the types it is the
/// default for. The combo shows the default of `types[0]` and offers the
/// programs that declare it; a pick becomes the default of the first
/// `always` types, and of the rest that the program declares.
pub struct Kind {
    pub id: &'static str,
    pub label_id: &'static str,
    pub label: Label,
    pub types: &'static [&'static str],
    pub always: usize,
}

pub const KINDS: [Kind; 8] = [
    Kind {
        id: "dp_browser",
        label_id: "dp_browser_label",
        label: || tr!("defaultspage-web-browser"),
        types: &[
            "x-scheme-handler/https",
            "x-scheme-handler/http",
            "text/html",
            "application/xhtml+xml",
        ],
        always: 3,
    },
    Kind {
        id: "dp_mail",
        label_id: "dp_mail_label",
        label: || tr!("defaultspage-mail"),
        types: &["x-scheme-handler/mailto"],
        always: 1,
    },
    Kind {
        id: "dp_music",
        label_id: "dp_music_label",
        label: || tr!("defaultspage-music"),
        types: &[
            "audio/mpeg",
            "audio/flac",
            "audio/x-flac",
            "audio/ogg",
            "audio/x-vorbis+ogg",
            "audio/x-opus+ogg",
            "audio/mp4",
            "audio/aac",
            "audio/x-wav",
        ],
        always: 1,
    },
    Kind {
        id: "dp_video",
        label_id: "dp_video_label",
        label: || tr!("defaultspage-video"),
        types: &[
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/mpeg",
            "video/quicktime",
            "video/x-msvideo",
            "video/ogg",
        ],
        always: 1,
    },
    Kind {
        id: "dp_photos",
        label_id: "dp_photos_label",
        label: || tr!("defaultspage-photos"),
        types: &[
            "image/jpeg",
            "image/png",
            "image/gif",
            "image/webp",
            "image/bmp",
            "image/tiff",
            "image/jxl",
            "image/avif",
            "image/heic",
            "image/heif",
        ],
        always: 1,
    },
    Kind {
        id: "dp_documents",
        label_id: "dp_documents_label",
        label: || tr!("defaultspage-documents"),
        types: &["application/pdf"],
        always: 1,
    },
    Kind {
        id: "dp_editor",
        label_id: "dp_editor_label",
        label: || tr!("defaultspage-text-editor"),
        types: &["text/plain"],
        always: 1,
    },
    Kind {
        id: "dp_files",
        label_id: "dp_files_label",
        label: || tr!("defaultspage-file-manager"),
        types: &["inode/directory"],
        always: 1,
    },
];

pub const TERMINAL: &str = "dp_terminal";
const TERMINAL_LABEL: &str = "dp_terminal_label";
pub const TERMINAL_ARGS: &str = "dp_terminal_args";
const TERMINAL_ARGS_LABEL: &str = "dp_terminal_args_label";
pub const DRIVE_INSERT: &str = "dp_drive_insert";
const DRIVE_INSERT_LABEL: &str = "dp_drive_insert_label";
pub const SCRIPT_OPEN: &str = "dp_script_open";
const SCRIPT_OPEN_LABEL: &str = "dp_script_open_label";
pub const SCRIPT_END: &str = "dp_script_end";
const SCRIPT_END_LABEL: &str = "dp_script_end_label";
pub const CONFIRM_SCRIPTS: &str = "dp_confirm_scripts";
pub const FILTER: &str = "dp_filter";
pub const CHANGE: &str = "dp_change";
pub const RESTORE: &str = "dp_restore";

pub fn none_row_text() -> String {
    tr!("defaultspage-none")
}

const ROW0: i32 = 48;
const ROW_STEP: i32 = 23;
const LABEL_W: i32 = 140;
const DROP_ROWS: usize = 12;

/// The page's item the File types list draws over ([`list`]). Once a window shorter than the
/// sheet takes the page's [`FOOT`], it keeps [`CUT_ROWS`] rows under its header and a sideways
/// scrollbar, and the page scrolls for them.
pub const TYPES: &str = "dp_types";
const CUT_ROWS: i32 = 3;

/// The File types list as built, under the kinds' rows and the six after them, taking the page's
/// [`FOOT`]: two rows at [`Area::MIN`], more with extra page height.
pub fn list(a: Area) -> Rect {
    let y = ROW0 + (KINDS.len() as i32 + 6) * ROW_STEP + 18;
    Rect::new(X, y, a.w, LIST_BOTTOM - y + a.foot + a.dh)
}

/// Where the File types list ends at [`Area::MIN`], before [`FOOT`](crate::pages::FOOT).
const LIST_BOTTOM: i32 = 420;
pub const COLUMNS: [(Label, i32); 3] = [
    (|| tr!("defaultspage-type"), 90),
    (|| tr!("defaultspage-description"), 140),
    (|| tr!("defaultspage-opens-with"), 108),
];
const RESTORE_W: i32 = 100;

/// The page in `a` as built, before [`fill`] puts the programs in. The
/// combos grow with the column up to their most.
pub fn page(a: Area) -> Form {
    let list = list(a);
    let mut items = Vec::new();
    let labels = KINDS
        .iter()
        .map(|k| (k.label_id, (k.label)(), k.id))
        .chain([(TERMINAL_LABEL, tr!("defaultspage-terminal"), TERMINAL)]);
    for (i, (label_id, label, id)) in labels.enumerate() {
        let y = ROW0 + i as i32 * ROW_STEP;
        items.push(Item::label_at(label_id, X, y, LABEL_W, &label));
        items.push(Item::combo(
            id,
            X + LABEL_W + 4,
            y - 4,
            a.combo(Area::MIN.w - LABEL_W - 4),
            &[],
            DROP_ROWS,
        ));
    }
    let y = ROW0 + (KINDS.len() as i32 + 1) * ROW_STEP;
    items.push(Item::label_at(
        TERMINAL_ARGS_LABEL,
        X,
        y,
        LABEL_W,
        &tr!("defaultspage-terminal-arguments"),
    ));
    items.push(Item::edit(
        TERMINAL_ARGS,
        Rect::new(
            X + LABEL_W + 4,
            y - 4,
            a.combo(Area::MIN.w - LABEL_W - 4),
            20,
        ),
        "",
        true,
    ));
    let y = y + ROW_STEP;
    items.push(Item::label_at(
        DRIVE_INSERT_LABEL,
        X,
        y,
        LABEL_W,
        &tr!("defaultspage-when-a-drive-is-plugged-in"),
    ));
    items.push(crate::pages::choice(
        DRIVE_INSERT,
        X + LABEL_W + 4,
        y - 4,
        a.combo(Area::MIN.w - LABEL_W - 4),
        crate::model::DRIVE_INSERTS,
    ));
    let y = y + ROW_STEP;
    items.push(Item::label_at(
        SCRIPT_OPEN_LABEL,
        X,
        y,
        LABEL_W,
        &tr!("defaultspage-when-a-script-is-opened"),
    ));
    items.push(crate::pages::choice(
        SCRIPT_OPEN,
        X + LABEL_W + 4,
        y - 4,
        a.combo(Area::MIN.w - LABEL_W - 4),
        crate::model::SCRIPT_OPENS,
    ));
    let y = y + ROW_STEP;
    items.push(Item::label_at(
        SCRIPT_END_LABEL,
        X,
        y,
        LABEL_W,
        &tr!("defaultspage-when-a-script-ends"),
    ));
    items.push(crate::pages::choice(
        SCRIPT_END,
        X + LABEL_W + 4,
        y - 4,
        a.combo(Area::MIN.w - LABEL_W - 4),
        crate::model::SCRIPT_ENDS,
    ));
    items.push(Item::check(
        CONFIRM_SCRIPTS,
        X,
        y + ROW_STEP,
        &tr!("defaultspage-ask-before-running-a-program"),
    ));
    let y = list.y - 20;
    items.push(Item::label_at(
        "dp_types_label",
        X,
        y,
        120,
        &tr!("defaultspage-file-types"),
    ));
    let fw = a.combo(150);
    items.push(Item::label_at(
        "dp_filter_label",
        a.right() - fw - 40,
        y,
        36,
        &tr!("defaultspage-filter"),
    ));
    items.push(Item::edit(
        FILTER,
        Rect::new(a.right() - fw, y - 4, fw, 20),
        "",
        true,
    ));
    let types = Item::new(TYPES, list, Control::Blank);
    items.push(match a.foot < FOOT {
        true => types.least_height(4 + (CUT_ROWS + 2) * listview::ROW_H),
        false => types,
    });
    let by = list.bottom() + 6;
    items.push(button(
        CHANGE,
        list.right() - RESTORE_W - BUTTON_GAP - BUTTON_W,
        by,
        &tr!("defaultspage-change"),
    ));
    items.push(Item::button(
        RESTORE,
        Rect::new(list.right() - RESTORE_W, by, RESTORE_W, BUTTON_H),
        &tr!("defaultspage-restore-default"),
        true,
        false,
    ));
    Form::new(items)
}

pub fn new_list() -> ListView<IconRows> {
    ListView {
        columns: COLUMNS
            .iter()
            .map(|(title, w)| Column::new(&title(), *w))
            .collect(),
        inactive: true,
        dotted: true,
        ..ListView::default()
    }
}

pub fn fit_columns(
    lv: &mut ListView<IconRows>,
    cm: &reprisekit::controls::metrics::ControlMetrics,
    rect: Rect,
) {
    lv.fill_beside_bar(2, rect, cm);
}

/// A terminal the Terminal combo offers: its name, and the words its `terminal` key starts with:
/// the program its entry runs, and through a launcher (`flatpak run ...`) the entry's whole line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terminal {
    pub name: String,
    pub words: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileType {
    pub mime: String,
    pub ext: Option<String>,
    pub description: String,
    /// The types sharing `ext` that show as this row: Change... and Restore Default edit them too.
    pub folded: Vec<String>,
}

pub struct Defaults {
    pub apps: Vec<AppEntry>,
    tree: MimeTree,
    /// Every mime-apps list in lookup order, the user's as it will be
    /// once `edits` are written, then each applications folder's
    /// `mimeinfo.cache` ([`props::mimeapps_paths`]).
    lists: Vec<String>,
    /// `lists`, parsed.
    parsed: Vec<props::MimeList>,
    user: usize,
    loaded: String,
    /// The changes waiting for Apply, in order, one per type: a program
    /// id, or None to drop the user's choice.
    pub edits: Vec<(String, Option<String>)>,
    pub types: Vec<FileType>,
    pub terminals: Vec<Terminal>,
    filter: String,
    pub shown: Vec<usize>,
}

impl Defaults {
    /// The page over the installed programs and the lists as they are
    /// on disk.
    pub fn load() -> Defaults {
        let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
        let paths = props::mimeapps_paths();
        let user_path = props::user_mimeapps().ok();
        let user = user_path
            .as_ref()
            .and_then(|u| paths.iter().position(|p| p == u))
            .unwrap_or(0);
        let lists = paths
            .iter()
            .map(|p| std::fs::read_to_string(p).unwrap_or_default())
            .collect();
        let globs = reprisefs::apps::mime_globs();
        Defaults::new(apps, MimeTree::load(), lists, user, &globs, &|m| {
            globs.description(m)
        })
    }

    /// The page over `apps` and `lists` (in lookup order, the user's at
    /// `user`): `globs` gives each type's extension, `describe` its name.
    pub fn new(
        apps: Vec<AppEntry>,
        tree: MimeTree,
        lists: Vec<String>,
        user: usize,
        globs: &MimeDb,
        describe: &dyn Fn(&str) -> Option<String>,
    ) -> Defaults {
        let types = file_types(&apps, &lists, globs, describe);
        let terminals = terminals(&apps);
        let mut d = Defaults {
            loaded: lists.get(user).cloned().unwrap_or_default(),
            apps,
            tree,
            parsed: lists.iter().map(|t| props::MimeList::parse(t)).collect(),
            lists,
            user,
            edits: Vec::new(),
            types,
            terminals,
            filter: String::new(),
            shown: Vec::new(),
        };
        d.refilter();
        d
    }

    pub fn current(&self, mime: &str) -> Option<usize> {
        props::default_in_lists(&self.parsed, &self.tree, mime, &self.apps)
    }

    /// Whether the lists take `id` off the type `mime`'s default is found on
    /// ([`props::default_type_in_lists`], [`props::removed_in_lists`]).
    pub fn removed(&self, mime: &str, id: &reprisefs::apps::DesktopId) -> bool {
        let at = props::default_type_in_lists(&self.parsed, &self.tree, mime, &self.apps);
        props::removed_in_lists(&self.parsed, &self.tree, &at, id)
    }

    /// [`reprisefs::apps::listed_as`] among `offer` for type `mime`.
    fn listed_as(&self, mime: &str, offer: &[usize], i: usize) -> usize {
        reprisefs::apps::listed_as(&self.apps, offer, i, &|id| self.removed(mime, id))
    }

    /// [`Defaults::current`] as the lists were loaded, before the edits: the program a shown twin
    /// picked in a combo or the chooser stands for ([`reprisefs::apps::listed_as`]).
    pub fn loaded_current(&self, mime: &str) -> Option<usize> {
        let mut lists = self.parsed.clone();
        if let Some(user) = lists.get_mut(self.user) {
            *user = props::MimeList::parse(&self.loaded);
        }
        props::default_in_lists(&lists, &self.tree, mime, &self.apps)
    }

    /// The program id for chooser row `id`. A program file Browse... picked
    /// (its path) gets a desktop entry for `mime` in applications folder
    /// `dir` (`None`: no home) and joins the programs.
    pub fn chosen(&mut self, id: &str, mime: &str, dir: Option<&Path>) -> std::io::Result<String> {
        if !Path::new(id).is_absolute() {
            return Ok(id.to_string());
        }
        let dir =
            dir.ok_or_else(|| std::io::Error::other(tr!("defaultspage-no-home-directory")))?;
        let entry = reprisefs::apps::program_entry_in(dir, Path::new(id), Some(mime))?;
        let id = entry.id.clone();
        match self.apps.iter_mut().find(|a| a.id == id) {
            Some(a) => *a = entry,
            None => self.apps.push(entry),
        }
        Ok(id.to_string())
    }

    /// Whether the user's list names a program for `mime` or a type folded into its row, edits
    /// included: what Restore Default takes away.
    pub fn user_set(&self, mime: &str) -> bool {
        let list = self.parsed.get(self.user);
        (self.row_mimes(mime).iter())
            .any(|m| list.is_some_and(|l| !l.ids("Default Applications", m).is_empty()))
    }

    /// The role combos a type of which the user's list, edits included, sets to a program other
    /// than the one the other lists give: those the page's Restore Defaults puts back.
    pub fn kinds_off_default(&self) -> Vec<&'static Kind> {
        let Some(user) = self.parsed.get(self.user) else {
            return Vec::new();
        };
        let mut others = self.parsed.clone();
        others[self.user] = props::MimeList::default();
        let off = |m: &str| {
            !user.ids("Default Applications", m).is_empty()
                && self.current(m) != props::default_in_lists(&others, &self.tree, m, &self.apps)
        };
        KINDS
            .iter()
            .filter(|k| k.types.iter().any(|m| off(m)))
            .collect()
    }

    /// Drops the user's choice for each type of `kinds` that the user's list, as loaded or with
    /// the edits, sets; the edits made, which wait for a write of their own.
    pub fn restore_kinds(&mut self, kinds: &[&Kind]) -> Vec<(String, Option<String>)> {
        let loaded = props::MimeList::parse(&self.loaded);
        let set = |d: &Defaults, m: &str| {
            [Some(&loaded), d.parsed.get(d.user)]
                .into_iter()
                .flatten()
                .any(|l| !l.ids("Default Applications", m).is_empty())
        };
        let mut out = Vec::new();
        for &m in kinds.iter().flat_map(|k| k.types.iter()) {
            if set(self, m) && !out.iter().any(|(t, _)| t == m) {
                self.set(m, None);
                out.push((m.to_string(), None));
            }
        }
        out
    }

    /// `mime` and the types folded into its row.
    fn row_mimes(&self, mime: &str) -> Vec<String> {
        let folded = self.types.iter().find(|t| t.mime == mime);
        std::iter::once(mime.to_string())
            .chain(folded.into_iter().flat_map(|t| t.folded.iter().cloned()))
            .collect()
    }

    /// Change... and Restore Default on the row of `mime`: [`Defaults::set`] for it and every
    /// type folded into it, so the extension opens with `id` however a file of it is typed.
    pub fn set_row(&mut self, mime: &str, id: Option<&str>) {
        for m in self.row_mimes(mime) {
            let now = self.current(&m).map(|i| self.apps[i].id.as_str());
            if id.is_none() || now != id {
                self.set(&m, id);
            }
        }
    }

    /// Make `id` the default for `mime`, or drop the user's choice with
    /// None; it waits for Apply.
    pub fn set(&mut self, mime: &str, id: Option<&str>) {
        self.edits.retain(|(m, _)| m != mime);
        self.edits.push((mime.to_string(), id.map(String::from)));
        self.rebuild_user();
    }

    fn rebuild_user(&mut self) {
        let text = props::with_edits(&self.loaded, &self.edits);
        let parsed = props::MimeList::parse(&text);
        match self.lists.get_mut(self.user) {
            Some(t) => {
                *t = text;
                self.parsed[self.user] = parsed;
            }
            None => {
                self.lists.push(text);
                self.parsed.push(parsed);
            }
        }
    }

    pub fn dirty(&self) -> bool {
        self.lists.get(self.user).map_or("", String::as_str) != self.loaded
    }

    /// The user's list as `written` left it; the edits made since it went out still wait.
    pub fn applied(&mut self, now: String, written: &[(String, Option<String>)]) {
        self.loaded = now;
        self.edits.retain(|e| !written.contains(e));
        self.rebuild_user();
    }

    pub fn revert(&mut self) {
        self.edits.clear();
        self.rebuild_user();
    }

    /// The programs kind `k`'s combo offers, by name: those that declare
    /// its first type, and its default if that is not one of them. With
    /// the default's place among them.
    pub fn offer(&self, k: &Kind) -> (Vec<usize>, Option<usize>) {
        let (offer, current) = self.openers(k.types[0]);
        let at = current.and_then(|c| offer.iter().position(|&i| i == c));
        (offer, at)
    }

    /// The programs that open `mime` in [`reprisefs::apps::sort_listed`]'s order: the shown ones
    /// that declare it, and its default unless a shown twin stands for it
    /// ([`reprisefs::apps::listed_as`]); with the pick that stands for the default.
    fn openers(&self, mime: &str) -> (Vec<usize>, Option<usize>) {
        let mut offer: Vec<usize> = (0..self.apps.len())
            .filter(|&i| {
                let a = &self.apps[i];
                a.shown && a.mime_types.iter().any(|m| m == mime)
            })
            .collect();
        reprisefs::apps::sort_listed(&self.apps, &mut offer);
        let current = (self.current(mime)).map(|c| self.listed_as(mime, &offer, c));
        if let Some(c) = current.filter(|c| !offer.contains(c)) {
            offer.push(c);
            reprisefs::apps::sort_listed(&self.apps, &mut offer);
        }
        (offer, current)
    }

    /// The combo's rows for kind `k` and the picked one: "(None)" first
    /// while its type has no program.
    pub fn kind_rows(&self, k: &Kind) -> (Vec<String>, usize) {
        let (offer, at) = self.offer(k);
        let names = reprisefs::apps::shown_names(&self.apps, &offer).into_iter();
        match at {
            Some(at) => (names.collect(), at),
            None => (
                std::iter::once(none_row_text().to_string())
                    .chain(names)
                    .collect(),
                0,
            ),
        }
    }

    /// Row `row` of kind `k`'s combo picked: its program becomes the
    /// default of the kind's types, the loaded default where the row is its
    /// shown twin. False for "(None)" or no change.
    pub fn pick(&mut self, k: &Kind, row: usize) -> bool {
        let (offer, at) = self.offer(k);
        let Some(&app) = (match at {
            Some(_) => offer.get(row),
            None => row.checked_sub(1).and_then(|r| offer.get(r)),
        }) else {
            return false;
        };
        if at.map(|a| offer[a]) == Some(app) {
            return false;
        }
        let app = match self.loaded_current(k.types[0]) {
            Some(l) if self.listed_as(k.types[0], &offer, l) == app => l,
            _ => app,
        };
        let entry = &self.apps[app];
        let id = entry.id.clone();
        let declares = |m: &str| entry.mime_types.iter().any(|t| t == m);
        let types: Vec<&str> = (k.types.iter().enumerate())
            .filter(|(i, m)| *i < k.always || declares(m))
            .map(|(_, m)| *m)
            .collect();
        for m in types {
            self.set(m, Some(id.as_str()));
        }
        true
    }

    /// The Terminal combo's rows and the picked one for the `terminal`
    /// key's `current` value. A command no installed terminal runs is a
    /// row of its own after them, so it is not silently dropped.
    pub fn terminal_rows(&self, current: &str) -> (Vec<String>, usize) {
        let mut rows: Vec<String> = self.terminals.iter().map(|t| t.name.clone()).collect();
        match self.terminal_at(current) {
            Some(i) => (rows, i),
            None => {
                rows.push(split_command(current).0);
                let n = rows.len() - 1;
                (rows, n)
            }
        }
    }

    /// The terminal the `terminal` key names: the same program, by path
    /// or by name, and through a launcher the entry's arguments first, the
    /// entry with the most of them where several fit.
    fn terminal_at(&self, current: &str) -> Option<usize> {
        let current = reprisefs::apps::exec_argv(current);
        let (program, args) = current.split_first()?;
        (self.terminals.iter().enumerate())
            .filter(|(_, t)| {
                file_name(&t.words[0]) == file_name(program) && args.starts_with(&t.words[1..])
            })
            .min_by_key(|(_, t)| std::cmp::Reverse(t.words.len()))
            .map(|(i, _)| i)
    }

    /// The `terminal` key for picking row `row` over `current`: `current`'s
    /// arguments stay, except to or from a launcher, whose arguments name
    /// the terminal it runs. None for the row `current` is on.
    pub fn terminal_pick(&self, row: usize, current: &str) -> Option<String> {
        let words = &self.terminals.get(row)?.words;
        if self.terminal_at(current) == Some(row) {
            return None;
        }
        let command: Vec<String> = words.iter().map(|w| command_word(w)).collect();
        let command = command.join(" ");
        let (program, args) = split_command(current);
        if args.is_empty() || is_launcher(&words[0]) || is_launcher(&program) {
            return Some(command);
        }
        Some(format!("{command} {args}"))
    }

    /// Show the types whose extension, type, description or program
    /// holds `filter`, case folded.
    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_lowercase();
        self.refilter();
    }

    fn refilter(&mut self) {
        let f = self.filter.clone();
        self.shown = (0..self.types.len())
            .filter(|&i| {
                let t = &self.types[i];
                f.is_empty()
                    || t.ext.as_deref().is_some_and(|e| e.contains(&f))
                    || t.mime.contains(&f)
                    || t.description.to_lowercase().contains(&f)
                    || self.program_name(&t.mime).to_lowercase().contains(&f)
            })
            .collect();
    }

    /// The [`reprisefs::apps::shown_name`] of `mime`'s default program.
    pub fn program_name(&self, mime: &str) -> String {
        let Some(c) = self.current(mime) else {
            return String::new();
        };
        reprisefs::apps::shown_name(&self.apps, &self.apps[c])
    }

    pub fn type_at(&self, row: usize) -> Option<&FileType> {
        self.shown.get(row).and_then(|&i| self.types.get(i))
    }
}

/// `word` of a program's entry as one word of the `terminal` key, which both `sh -c` and
/// `terminal_argv` read: nothing in it runs as shell text. The shell keeps a `%` doubled.
fn command_word(word: &str) -> String {
    reprisefs::apps::exec_arg(word).replace('%', "%%")
}

fn file_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn is_launcher(program: &str) -> bool {
    reprisefs::apps::LAUNCHERS.contains(&file_name(program))
}

fn terminals(apps: &[AppEntry]) -> Vec<Terminal> {
    let mut out: Vec<Terminal> = apps
        .iter()
        .filter(|a| a.shown && a.in_category("TerminalEmulator"))
        .filter_map(|a| {
            let mut words = reprisefs::apps::exec_argv(&a.exec_line);
            if !is_launcher(words.first()?) {
                words.truncate(1);
            }
            Some(Terminal {
                name: a.name.clone(),
                words,
            })
        })
        .collect();
    out.sort_by_key(|t| t.name.to_lowercase());
    let mut seen = Vec::new();
    out.retain(|t| {
        let fresh = !seen.contains(&t.words);
        seen.push(t.words.clone());
        fresh
    });
    out
}

/// The types the list shows: every type a shown program declares or a
/// list names a default for, but the URL schemes (the combos have those)
/// and the media kinds `x-content/*`, by extension, then the types with
/// none by name. Types sharing an extension show as the one a file with it
/// has (`MimeDb::mime_of_name`, as Explorer opens it), the others folded
/// into its row.
fn file_types(
    apps: &[AppEntry],
    lists: &[String],
    globs: &MimeDb,
    describe: &dyn Fn(&str) -> Option<String>,
) -> Vec<FileType> {
    let ext = globs.extensions();
    let declared = apps
        .iter()
        .filter(|a| a.shown)
        .flat_map(|a| a.mime_types.iter().map(|m| m.to_ascii_lowercase()));
    let listed = lists.iter().flat_map(|t| defaults_in(t));
    let mut mimes: Vec<String> = declared
        .chain(listed)
        .filter(|m| {
            m.contains('/') && !m.starts_with("x-scheme-handler/") && !m.starts_with("x-content/")
        })
        .collect();
    mimes.sort();
    mimes.dedup();
    let mut out: Vec<FileType> = mimes
        .into_iter()
        .map(|mime| FileType {
            ext: ext.get(&mime).cloned(),
            description: describe(&mime).unwrap_or_else(|| mime.clone()),
            mime,
            folded: Vec::new(),
        })
        .collect();
    let mut by_ext: HashMap<String, Vec<String>> = HashMap::new();
    for t in &out {
        if let Some(e) = &t.ext {
            by_ext.entry(e.clone()).or_default().push(t.mime.clone());
        }
    }
    let mut folded: HashMap<String, Vec<String>> = HashMap::new();
    for (e, mimes) in by_ext.into_iter().filter(|(_, m)| m.len() > 1) {
        let Some(opened) = globs.mime_of_name(&format!("file{e}")) else {
            continue;
        };
        if mimes.contains(&opened) {
            let others = mimes.into_iter().filter(|m| *m != opened).collect();
            folded.insert(opened, others);
        }
    }
    let gone: HashSet<&String> = folded.values().flatten().collect();
    out.retain(|t| !gone.contains(&t.mime));
    for t in &mut out {
        t.folded = folded.remove(&t.mime).unwrap_or_default();
    }
    out.sort_by(|a, b| {
        (a.ext.is_none(), a.ext.as_ref().unwrap_or(&a.mime))
            .cmp(&(b.ext.is_none(), b.ext.as_ref().unwrap_or(&b.mime)))
    });
    out
}

fn defaults_in(text: &str) -> Vec<String> {
    let mut in_defaults = false;
    let mut out = Vec::new();
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            in_defaults = t == "[Default Applications]";
        } else if in_defaults && let Some((k, _)) = t.split_once('=') {
            out.push(k.trim().to_ascii_lowercase());
        }
    }
    out
}

/// Put `d`'s programs in the page's combos, the pending terminal
/// `terminal`'s program picked and its arguments in their field, and grey
/// Change... and Restore Default as the picked row `row` allows.
pub fn fill(form: &mut Form, d: &Defaults, terminal: &str, row: Option<usize>) {
    for k in &KINDS {
        let (rows, at) = d.kind_rows(k);
        form.set_combo_rows(k.id, &rows, at, DROP_ROWS);
    }
    let args = split_command(terminal).1;
    let (rows, at) = d.terminal_rows(terminal);
    form.set_combo_rows(TERMINAL, &rows, at, DROP_ROWS);
    if let Some(Control::Edit { edit, first, .. }) =
        form.item_mut(TERMINAL_ARGS).map(|i| &mut i.control)
        && edit.text().trim() != args
    {
        *edit = reprisekit::textedit::TextEdit::new(args, false);
        first.set(0);
    }
    sync_buttons(form, d, row);
}

/// The `terminal` key split into its program, unquoted, and the arguments after it.
pub fn split_command(command: &str) -> (String, &str) {
    reprisefs::apps::exec_program_and_rest(command)
}

/// `command` run with `args` in place of its own, its program as it is written there: a quoted one
/// stays quoted for the shell.
pub fn with_args(command: &str, args: &str) -> String {
    let command = command.trim();
    let program = command.strip_suffix(split_command(command).1);
    format!("{} {}", program.unwrap_or(command).trim_end(), args.trim())
        .trim()
        .to_string()
}

/// Change... wants a picked type; Restore Default one the user set. A
/// greyed button is no tab stop, so its focus goes to Change... while
/// that is live, else to nothing.
pub fn sync_buttons(form: &mut Form, d: &Defaults, row: Option<usize>) {
    let t = row.and_then(|r| d.type_at(r));
    let change = t.is_some();
    let focused = form.focus().and_then(|f| form.items.get(f)).map(|i| i.id);
    form.set_enabled(CHANGE, change);
    form.set_enabled(RESTORE, t.is_some_and(|t| d.user_set(&t.mime)));
    let greyed = |id: &str| {
        matches!(
            form.item(id).map(|i| &i.control),
            Some(Control::Button { enabled: false, .. })
        )
    };
    if focused.is_some_and(|id| (id == CHANGE || id == RESTORE) && greyed(id)) {
        if change {
            form.focus_id(CHANGE);
        } else {
            form.set_focus(None);
        }
    }
}

/// Refill `lv` from the types `d` shows, the type `keep` picked again
/// where it is still shown.
pub fn fill_list(lv: &mut ListView<IconRows>, d: &Defaults, keep: Option<&str>) {
    lv.rows = d
        .shown
        .iter()
        .map(|&i| {
            let t = &d.types[i];
            Row {
                icon: None,
                cells: vec![
                    t.ext.clone().unwrap_or_else(|| t.mime.clone()),
                    t.description.clone(),
                    d.program_name(&t.mime),
                ],
            }
        })
        .collect();
    let at = keep.and_then(|m| (0..d.shown.len()).find(|&r| d.types[d.shown[r]].mime == m));
    lv.selection.set_only(at);
    lv.top = lv.top.min(lv.rows.len().saturating_sub(1));
}

pub fn picked<'a>(lv: &ListView<IconRows>, d: &'a Defaults) -> Option<&'a FileType> {
    lv.selection.picked().and_then(|r| d.type_at(r))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn app(
        id: &str,
        name: &str,
        exec: &str,
        mimes: &[&str],
        categories: &[&str],
    ) -> AppEntry {
        AppEntry {
            plain_name: None,
            name: name.into(),
            exec_line: exec.into(),
            terminal: false,
            id: id.parse().unwrap(),
            icon: None,
            startup_wm_class: None,
            categories: categories.iter().map(|c| c.to_string()).collect(),
            mime_types: mimes.iter().map(|m| m.to_string()).collect(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
            origin: None,
            added_from: None,
        }
    }

    const WEB: [&str; 4] = [
        "text/html",
        "x-scheme-handler/http",
        "x-scheme-handler/https",
        "application/xhtml+xml",
    ];

    pub(crate) fn defaults() -> Defaults {
        let apps = vec![
            app("firefox.desktop", "Firefox", "firefox %u", &WEB, &[]),
            app(
                "chromium.desktop",
                "Chromium",
                "chromium %U",
                &WEB[..3],
                &[],
            ),
            app(
                "notepad.desktop",
                "Notepad",
                "notepad %f",
                &["text/plain"],
                &[],
            ),
            app(
                "zed.desktop",
                "Zed",
                "zed %F",
                &["text/plain", "text/x-rust"],
                &[],
            ),
            app(
                "foot.desktop",
                "Foot",
                "foot",
                &[],
                &["System", "TerminalEmulator"],
            ),
            app(
                "kitty.desktop",
                "kitty",
                "/usr/bin/kitty",
                &[],
                &["TerminalEmulator"],
            ),
        ];
        let user = "[Default Applications]\n\
                    x-scheme-handler/https=chromium.desktop\n\
                    x-scheme-handler/http=chromium.desktop\n";
        let desktop =
            "[Default Applications]\ntext/plain=notepad.desktop\nimage/png=gone.desktop\n";
        let globs = MimeDb::parse(["50:text/plain:*.txt\n50:text/x-rust:*.rs\n"]);
        Defaults::new(
            apps,
            MimeTree::default(),
            vec![String::new(), user.into(), desktop.into()],
            1,
            &globs,
            &|m| (m == "text/plain").then(|| "Plain text document".to_string()),
        )
    }

    fn kind(id: &str) -> &'static Kind {
        KINDS.iter().find(|k| k.id == id).unwrap()
    }

    fn id_of(d: &Defaults, mime: &str) -> Option<String> {
        d.current(mime).map(|i| d.apps[i].id.to_string())
    }

    #[test]
    fn a_browsed_program_gets_an_entry_and_becomes_the_default() {
        let dir = std::env::temp_dir().join(format!("reprise-dp-browse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut d = defaults();
        let n = d.apps.len();
        assert_eq!(
            d.chosen("notepad.desktop", "text/plain", None).unwrap(),
            "notepad.desktop",
            "an installed program is taken as it is"
        );
        let id = d.chosen("/opt/view", "text/plain", Some(&dir)).unwrap();
        assert_eq!(id, "reprise-userapp-view.desktop");
        assert!(dir.join(&id).is_file(), "the entry is written");
        d.set("text/plain", Some(&id));
        assert_eq!(
            d.current("text/plain").map(|i| d.apps[i].id.as_str()),
            Some(id.as_str())
        );
        assert_eq!(
            d.chosen("/opt/view", "text/x-rust", Some(&dir)).unwrap(),
            id
        );
        assert_eq!(d.apps.len(), n + 1, "picked again: the entry is reused");
        assert_eq!(d.apps[n].mime_types, ["text/plain", "text/x-rust"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_browser_pick_sets_its_schemes_and_web_pages() {
        let mut d = defaults();
        let rows = d.kind_rows(kind("dp_browser"));
        assert_eq!(rows, (vec!["Chromium".into(), "Firefox".into()], 0));
        assert!(!d.dirty());
        assert!(d.pick(kind("dp_browser"), 1), "Firefox");
        for m in WEB {
            assert_eq!(id_of(&d, m).as_deref(), Some("firefox.desktop"), "{m}");
        }
        assert!(d.dirty());
        assert!(!d.pick(kind("dp_browser"), 1), "picked again: no change");
        d.revert();
        assert_eq!(
            id_of(&d, "x-scheme-handler/https").as_deref(),
            Some("chromium.desktop")
        );
        assert!(!d.dirty());
    }

    #[test]
    fn a_pick_sets_the_optional_types_its_program_declares() {
        let mut d = defaults();
        d.pick(kind("dp_browser"), 1);
        d.pick(kind("dp_browser"), 0);
        let set: Vec<&str> = d.edits.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(
            set,
            [
                "application/xhtml+xml",
                "x-scheme-handler/https",
                "x-scheme-handler/http",
                "text/html"
            ],
            "one edit per type, the latest last"
        );
        assert_eq!(
            id_of(&d, "application/xhtml+xml").as_deref(),
            Some("firefox.desktop")
        );
        assert_eq!(id_of(&d, "text/html").as_deref(), Some("chromium.desktop"));
    }

    /// The page over `apps`, with `desktop` as the desktop's list and none of the user's.
    fn with_programs(apps: Vec<AppEntry>, desktop: &str) -> Defaults {
        let lists = vec![String::new(), String::new(), desktop.into()];
        Defaults::new(
            apps,
            MimeTree::default(),
            lists,
            1,
            &MimeDb::empty(),
            &|_| None,
        )
    }

    #[test]
    fn a_photos_pick_sets_jpeg_xl_when_the_program_reads_it() {
        let apps = vec![
            app("still.desktop", "Still", "still %f", &["image/jpeg"], &[]),
            app(
                "viewer.desktop",
                "Viewer",
                "viewer %f",
                &["image/jpeg", "image/jxl"],
                &[],
            ),
        ];
        let desktop = "[Default Applications]\nimage/jpeg=still.desktop\n";
        let mut d = with_programs(apps, desktop);
        let (rows, _) = d.kind_rows(kind("dp_photos"));
        let viewer = rows.iter().position(|r| r == "Viewer").unwrap();
        assert!(d.pick(kind("dp_photos"), viewer));
        let set: Vec<&str> = d.edits.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(
            set,
            ["image/jpeg", "image/jxl"],
            "the types Viewer declares"
        );
    }

    #[test]
    fn documents_offers_the_pdf_readers_and_sets_the_pdf_default() {
        let apps = vec![
            app(
                "reprise-docview.desktop",
                "Document Viewer",
                "reprise-docview %f",
                &["application/pdf"],
                &[],
            ),
            app(
                "browser.desktop",
                "Browser",
                "browser %u",
                &["text/html", "application/pdf"],
                &[],
            ),
            app(
                "notepad.desktop",
                "Notepad",
                "notepad %f",
                &["text/plain"],
                &[],
            ),
        ];
        let desktop = "[Default Applications]\napplication/pdf=browser.desktop\n";
        let mut d = with_programs(apps, desktop);
        let (rows, at) = d.kind_rows(kind("dp_documents"));
        assert_eq!(rows[at], "Browser", "the combo shows the PDF default");
        let viewer = rows.iter().position(|r| r == "Document Viewer").unwrap();
        assert!(!rows.iter().any(|r| r == "Notepad"), "only PDF readers");
        assert!(d.pick(kind("dp_documents"), viewer));
        assert_eq!(
            id_of(&d, "application/pdf").as_deref(),
            Some("reprise-docview.desktop")
        );
    }

    #[test]
    fn two_programs_of_a_name_show_their_makers_in_the_combo_and_the_type_list() {
        let pdf = &["application/pdf"];
        let apps = vec![
            app(
                "reprise-docview.desktop",
                "Document Viewer",
                "x %f",
                pdf,
                &[],
            ),
            app(
                "org.gnome.Papers.desktop",
                "Document Viewer",
                "y %f",
                pdf,
                &[],
            ),
            app("browser.desktop", "Browser", "browser %u", pdf, &[]),
        ];
        let desktop = "[Default Applications]\napplication/pdf=org.gnome.Papers.desktop\n";
        let mut d = with_programs(apps, desktop);
        let (rows, at) = d.kind_rows(kind("dp_documents"));
        assert_eq!(
            rows,
            [
                "Browser",
                "Document Viewer (Reprise)",
                "Document Viewer (GNOME)"
            ]
        );
        assert_eq!(at, 2);
        assert_eq!(d.program_name("application/pdf"), "Document Viewer (GNOME)");
        assert!(d.pick(kind("dp_documents"), 1));
        assert_eq!(
            id_of(&d, "application/pdf").as_deref(),
            Some("reprise-docview.desktop")
        );
        assert_eq!(d.program_name("text/plain"), "");
    }

    #[test]
    fn a_nodisplay_mail_default_shows_as_its_shown_twin_s_one_row() {
        let mail = &["x-scheme-handler/mailto"];
        let mut apps = vec![
            app(
                "thunderbird.desktop",
                "Thunderbird Mail",
                "tb %u",
                mail,
                &[],
            ),
            app(
                "thunderbird_thunderbird.desktop",
                "Thunderbird Mail",
                "snap %u",
                mail,
                &[],
            ),
            app("mutt.desktop", "Mutt", "mutt %u", mail, &[]),
        ];
        apps[0].shown = false;
        let desktop = "[Default Applications]\nx-scheme-handler/mailto=thunderbird.desktop\n";
        let mut d = with_programs(apps, desktop);
        let (rows, at) = d.kind_rows(kind("dp_mail"));
        assert_eq!(rows, ["Mutt", "Thunderbird Mail"]);
        assert_eq!(at, 1, "the twin's row is picked");
        assert!(!d.pick(kind("dp_mail"), 1), "picking it changes nothing");
        assert_eq!(
            id_of(&d, "x-scheme-handler/mailto").as_deref(),
            Some("thunderbird.desktop")
        );
        assert!(d.pick(kind("dp_mail"), 0));
        assert!(d.pick(kind("dp_mail"), 1));
        assert_eq!(
            id_of(&d, "x-scheme-handler/mailto").as_deref(),
            Some("thunderbird.desktop"),
            "Mutt then the twin stages the hidden default back"
        );
    }

    #[test]
    fn programs_of_one_name_are_offered_in_one_order_and_the_first_twin_stands_in() {
        let mail = &["x-scheme-handler/mailto"];
        let mut apps = vec![
            app(
                "thunderbird_thunderbird.desktop",
                "Thunderbird Mail",
                "snap %u",
                mail,
                &[],
            ),
            app(
                "thunderbird.desktop",
                "Thunderbird Mail",
                "tb %u",
                mail,
                &[],
            ),
            app(
                "org.mozilla.Thunderbird.desktop",
                "Thunderbird Mail",
                "fp %u",
                mail,
                &[],
            ),
            app(
                "org.gnome.Evolution.desktop",
                "Evolution",
                "evolution %u",
                mail,
                &[],
            ),
            app(
                "evolution_evolution.desktop",
                "Evolution",
                "snap %u",
                mail,
                &[],
            ),
        ];
        apps[1].shown = false;
        let desktop = "[Default Applications]\nx-scheme-handler/mailto=thunderbird.desktop\n";
        let d = with_programs(apps, desktop);
        let (offer, at) = d.offer(kind("dp_mail"));
        let ids: Vec<&str> = offer.iter().map(|&i| d.apps[i].id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "evolution_evolution.desktop",
                "org.gnome.Evolution.desktop",
                "org.mozilla.Thunderbird.desktop",
                "thunderbird_thunderbird.desktop"
            ]
        );
        assert_eq!(at, Some(2), "the first twin in that order stands in");
    }

    #[test]
    fn a_kind_with_no_program_offers_none_first() {
        let mut d = defaults();
        let rows = d.kind_rows(kind("dp_mail"));
        assert_eq!(rows, (vec![none_row_text().to_string()], 0));
        assert!(!d.pick(kind("dp_mail"), 0), "(None) sets nothing");
        let rows = d.kind_rows(kind("dp_editor"));
        assert_eq!(rows, (vec!["Notepad".into(), "Zed".into()], 0));
    }

    #[test]
    fn restore_default_drops_the_users_choice() {
        let mut d = defaults();
        assert!(d.user_set("x-scheme-handler/https"));
        assert!(!d.user_set("text/plain"), "the desktop's list set it");
        d.set("text/plain", Some("zed.desktop"));
        assert!(d.user_set("text/plain"));
        d.set("text/plain", None);
        assert!(!d.user_set("text/plain"));
        assert_eq!(id_of(&d, "text/plain").as_deref(), Some("notepad.desktop"));
        assert!(!d.dirty(), "set and taken back is no change");
        d.set("x-scheme-handler/https", None);
        assert_eq!(
            id_of(&d, "x-scheme-handler/https").as_deref(),
            Some("chromium.desktop"),
            "with no default, the first program by name that declares it"
        );
        assert!(d.dirty());
        let written = d.edits.clone();
        d.applied(
            "[Default Applications]\nx-scheme-handler/http=chromium.desktop\n".into(),
            &written,
        );
        assert!(!d.dirty() && d.edits.is_empty());
        assert!(!d.user_set("x-scheme-handler/https"));
    }

    #[test]
    fn restore_defaults_puts_back_the_role_combos_the_users_list_sets_apart() {
        let mut d = defaults();
        assert!(
            d.kinds_off_default().is_empty(),
            "the user's browser is the one the other lists give"
        );
        d.set("text/plain", Some("zed.desktop"));
        d.set("text/x-rust", Some("zed.desktop"));
        let off = d.kinds_off_default();
        assert_eq!(off.iter().map(|k| k.id).collect::<Vec<_>>(), ["dp_editor"]);
        assert_eq!(d.restore_kinds(&off), [("text/plain".to_string(), None)]);
        assert_eq!(id_of(&d, "text/plain").as_deref(), Some("notepad.desktop"));
        assert_eq!(
            id_of(&d, "text/x-rust").as_deref(),
            Some("zed.desktop"),
            "a type set on its own row stays"
        );
        assert!(d.kinds_off_default().is_empty());
        let browser = d.restore_kinds(&[kind("dp_browser")]);
        assert_eq!(
            browser,
            [
                ("x-scheme-handler/https".to_string(), None),
                ("x-scheme-handler/http".to_string(), None)
            ],
            "what the user's list sets, though it gives the same program"
        );
        assert!(!d.user_set("x-scheme-handler/https"));
    }

    #[test]
    fn the_terminal_combo_finds_the_key_by_program() {
        let d = defaults();
        let names = vec!["Foot".to_string(), "kitty".to_string()];
        assert_eq!(d.terminal_rows("foot"), (names.clone(), 0));
        assert_eq!(d.terminal_rows("kitty"), (names.clone(), 1), "by name");
        assert_eq!(d.terminal_rows("/usr/bin/foot"), (names, 0), "by path");
        let (rows, at) = d.terminal_rows("wezterm start");
        assert_eq!((rows[2].as_str(), at), ("wezterm", 2));
        let pick = |row, current| d.terminal_pick(row, current);
        assert_eq!(pick(1, "foot").as_deref(), Some("/usr/bin/kitty"));
        assert_eq!(pick(2, "wezterm start"), None, "the key's own value");
    }

    const PTYXIS: &str =
        "/usr/bin/flatpak run --branch=stable --command=ptyxis app.devsuite.Ptyxis";
    const WEZTERM: &str = "/usr/bin/flatpak run --branch=stable org.wezfurlong.wezterm";
    const GHOSTTY: &str = "env BAMF_DESKTOP_FILE_HINT=/var/lib/ghostty.desktop /snap/bin/ghostty";

    /// Foot, Ghostty (a Snap), Ptyxis and WezTerm (Flatpaks), in the combo's order.
    fn packaged_terminals() -> Defaults {
        let term = &["TerminalEmulator"];
        let apps = vec![
            app("foot.desktop", "Foot", "foot --hold", &[], term),
            app(
                "ghostty_ghostty.desktop",
                "Ghostty",
                &format!("{GHOSTTY} %U"),
                &[],
                term,
            ),
            app("app.devsuite.Ptyxis.desktop", "Ptyxis", PTYXIS, &[], term),
            app(
                "org.wezfurlong.wezterm.desktop",
                "WezTerm",
                WEZTERM,
                &[],
                term,
            ),
        ];
        with_programs(apps, "")
    }

    #[test]
    fn each_flatpak_and_snap_terminal_has_its_row_and_a_pick_writes_its_whole_command() {
        let d = packaged_terminals();
        for (row, command) in [(1, GHOSTTY), (2, PTYXIS), (3, WEZTERM)] {
            assert_eq!(d.terminal_pick(row, "foot").as_deref(), Some(command));
            let (rows, at) = d.terminal_rows(command);
            assert_eq!(rows, ["Foot", "Ghostty", "Ptyxis", "WezTerm"]);
            assert_eq!(at, row, "{command}");
            let more = format!("{command} --maximized");
            assert_eq!(d.terminal_rows(&more).1, row, "an argument added by hand");
        }
        let (rows, at) = d.terminal_rows("/usr/bin/flatpak");
        assert_eq!((rows[at].as_str(), at), ("/usr/bin/flatpak", 4));
    }

    #[test]
    fn a_picked_terminals_words_reach_it_whole_through_the_shell_and_without_it() {
        let words = [
            "env",
            "LS_COLORS=di=1;34",
            "x';echo ran;'",
            "$HOME `id` \"q\" a\\b",
            "a&b|c<d>e(f)*~#",
            "",
        ];
        let entry = |words: &[&str]| {
            let line: Vec<String> = words
                .iter()
                .map(|w| reprisefs::apps::exec_quote(w))
                .collect();
            let term = &["TerminalEmulator"];
            let d = with_programs(vec![app("t.desktop", "T", &line.join(" "), &[], term)], "");
            d.terminal_pick(0, "foot").unwrap()
        };
        let command = entry(&words);
        assert_eq!(reprisefs::apps::exec_argv(&command), words);
        let script = command.replacen("env", "printf '%s\\n'", 1);
        let out = (std::process::Command::new("sh").args(["-c", &script]))
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        assert_eq!(said, words[1..].join("\n") + "\n", "{script}");
        let percent = ["env", "A=50%", "%U"];
        assert_eq!(reprisefs::apps::exec_argv(&entry(&percent)), percent);
        assert_eq!(entry(&["/opt/a;b/term"]), "\"/opt/a;b/term\"");
    }

    #[test]
    fn a_terminal_switch_keeps_arguments_only_between_programs_run_directly() {
        let d = packaged_terminals();
        let pick = |row, current: &str| d.terminal_pick(row, current).unwrap();
        assert_eq!(pick(0, "kitty --hold"), "foot --hold");
        assert_eq!(pick(2, "foot --hold"), PTYXIS);
        assert_eq!(pick(0, PTYXIS), "foot", "Flatpak to a plain program");
        assert_eq!(pick(3, PTYXIS), WEZTERM, "Flatpak to Flatpak");
        assert_eq!(pick(0, GHOSTTY), "foot");
        let kept = format!("{PTYXIS} --maximized");
        assert_eq!(d.terminal_pick(2, &kept), None, "the row it is on");
    }

    #[test]
    fn a_terminal_command_splits_into_its_program_and_arguments_and_joins_back() {
        assert_eq!(split_command("foot"), ("foot".to_string(), ""));
        assert_eq!(
            split_command(" foot  -e tmux new "),
            ("foot".to_string(), "-e tmux new")
        );
        assert_eq!(with_args("foot", "-e tmux"), "foot -e tmux");
        assert_eq!(with_args("/usr/bin/kitty -1", "  "), "/usr/bin/kitty");
        assert_eq!(with_args(" ~/bin/term  a b ", "c"), "~/bin/term c");
        assert_eq!(with_args("\"/opt/a;b/term\" a", "c"), "\"/opt/a;b/term\" c");
        assert_eq!(
            split_command("\"/opt/My Term/term\" --hold"),
            ("/opt/My Term/term".to_string(), "--hold"),
            "a quoted program is one program"
        );
        let key = with_args("\"/home/u/My Apps/x.AppImage\"", "--hold");
        assert_eq!(key, "\"/home/u/My Apps/x.AppImage\" --hold");
        assert_eq!(
            split_command(&key),
            ("/home/u/My Apps/x.AppImage".to_string(), "--hold")
        );
    }

    #[test]
    fn the_terminal_row_picks_the_program_and_the_field_holds_its_arguments() {
        let d = defaults();
        let mut form = page(Area::MIN);
        let args = |f: &Form| match f.item(TERMINAL_ARGS).map(|i| &i.control) {
            Some(Control::Edit { edit, .. }) => edit.text().to_string(),
            _ => panic!("the arguments field is an edit"),
        };
        fill(
            &mut form,
            &d,
            "kitty --single-instance -o font_size=9",
            None,
        );
        assert_eq!(form.combo_selected(TERMINAL), Some(1), "kitty");
        assert_eq!(args(&form), "--single-instance -o font_size=9");
        let (rows, at) = d.terminal_rows("wezterm start --cwd .");
        fill(&mut form, &d, "wezterm start --cwd .", None);
        assert_eq!(form.combo_selected(TERMINAL), Some(at));
        assert_eq!(
            rows[at], "wezterm",
            "an unknown program's own row, without its arguments"
        );
        assert_eq!(args(&form), "start --cwd .");
        fill(&mut form, &d, "foot", None);
        assert_eq!(args(&form), "", "no arguments");
    }

    #[test]
    fn the_file_types_are_declared_or_listed_and_filter_by_any_column() {
        let mut d = defaults();
        let types: Vec<(&str, Option<&str>)> = (d.types.iter())
            .map(|t| (t.mime.as_str(), t.ext.as_deref()))
            .collect();
        assert_eq!(
            types,
            [
                ("text/x-rust", Some(".rs")),
                ("text/plain", Some(".txt")),
                ("application/xhtml+xml", None),
                ("image/png", None),
                ("text/html", None),
            ],
            "by extension, then by type; no URL schemes"
        );
        assert_eq!(d.types[1].description, "Plain text document");
        assert_eq!(
            d.types[3].description, "image/png",
            "no description: the type"
        );
        assert_eq!(d.program_name("image/png"), "", "its program is gone");
        d.set_filter("PLAIN");
        assert_eq!(d.shown, [1]);
        d.set_filter("zed");
        assert_eq!(d.shown, [0], "by program");
        d.set_filter(".rs");
        assert_eq!(d.type_at(0).map(|t| t.mime.as_str()), Some("text/x-rust"));
        d.set_filter("");
        assert_eq!(d.shown.len(), 5);
    }

    #[test]
    fn types_sharing_an_extension_show_as_the_one_a_file_with_it_opens_as() {
        let globs = MimeDb::parse(["50:application/x-iso9660-appimage:*.appimage\n\
             60:application/vnd.appimage:*.appimage\n\
             50:text/plain:*.txt\n"]);
        let installer = app(
            "installer.desktop",
            "Package Installer",
            "installer %f",
            &[
                "application/x-iso9660-appimage",
                "application/vnd.appimage",
                "text/plain",
            ],
            &[],
        );
        let d = Defaults::new(
            vec![installer],
            MimeTree::default(),
            vec![String::new()],
            0,
            &globs,
            &|_| Some("AppImage application bundle".into()),
        );
        let rows: Vec<(&str, Option<&str>)> = (d.types.iter())
            .map(|t| (t.mime.as_str(), t.ext.as_deref()))
            .collect();
        assert_eq!(
            rows,
            [
                ("application/vnd.appimage", Some(".appimage")),
                ("text/plain", Some(".txt")),
            ],
            "one .appimage row, the heavier glob's type"
        );
        assert_eq!(
            globs.mime_of_name("Tool.AppImage").as_deref(),
            Some(rows[0].0),
            "the row is the type a double-click opens"
        );
    }

    #[test]
    fn a_folded_rows_change_and_restore_take_every_type_of_its_extension() {
        let globs = MimeDb::parse(["50:application/x-iso9660-appimage:*.appimage\n\
             60:application/vnd.appimage:*.appimage\n"]);
        let both = ["application/x-iso9660-appimage", "application/vnd.appimage"];
        let apps = vec![
            app(
                "installer.desktop",
                "Package Installer",
                "installer %f",
                &both,
                &[],
            ),
            app("shelly.desktop", "Shelly", "shelly %f", &both, &[]),
        ];
        let user = "[Default Applications]\napplication/x-iso9660-appimage=shelly.desktop\n";
        let mut d = Defaults::new(
            apps,
            MimeTree::default(),
            vec![user.into()],
            0,
            &globs,
            &|_| None,
        );
        assert_eq!(d.types.len(), 1, "one .appimage row");
        let row = d.types[0].mime.clone();
        assert_eq!(row, "application/vnd.appimage");
        assert!(
            d.user_set(&row),
            "the folded type's own default leaves Restore Default live"
        );
        d.set_row(&row, Some("installer.desktop"));
        for m in both {
            assert_eq!(id_of(&d, m).as_deref(), Some("installer.desktop"), "{m}");
        }
        d.set_row(&row, None);
        assert!(!d.user_set(&row));
        assert!(
            !d.user_set("application/x-iso9660-appimage"),
            "Restore Default drops the folded type's default too"
        );
    }

    fn drawn(dropped: bool) -> (reprisekit::raster::Canvas, Rect, Rect) {
        use crate::registry::{self, Page, Sources};
        use reprisekit::controls::propsheet;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let px = theme.fonts.size_px;
        let mut sheet = registry::sheet(
            &crate::model::Settings::default(),
            &Sources {
                icon_themes: &[],
                gtk_themes: &[],
                qt_tools: false,
                cursor_themes: &[],
                sound_themes: &[],
                layouts: &[],
                models: &[],
                system_layout: &crate::pages::system_layout(None, None),
                heads: &[],
                smooth_w: crate::pages::SMOOTH_W,
            },
        );
        sheet.tabs.open = Page::DefaultPrograms.index();
        let d = defaults();
        let mut lv = new_list();
        fill_list(&mut lv, &d, Some("text/plain"));
        let page = &mut sheet.pages[Page::DefaultPrograms.index()];
        fill(page, &d, "foot", lv.selection.focus);
        if dropped && let Some(Control::Combo(c)) = page.item_mut(TERMINAL).map(|i| &mut i.control)
        {
            let rows: Vec<String> = (0..DROP_ROWS).map(|i| format!("Terminal {i}")).collect();
            c.set_rows(&rows, 0, DROP_ROWS);
            c.toggle();
        }
        let mut c = reprisekit::raster::Canvas::new(sheet.size.0 as u32, sheet.size.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(&mut c, &text, &theme.paint(), &sheet, true, px);
        let list = sheet.on_page(list(Area::MIN));
        crate::pages::draw_list(&mut c, &text, &theme, &lv, list, px, 1);
        propsheet::draw_popups(&mut c, &text, &theme.paint(), &sheet, px);
        let terminal = page_rect(&sheet, TERMINAL);
        (c, list, terminal)
    }

    fn page_rect(sheet: &reprisekit::controls::propsheet::PropSheet, id: &str) -> Rect {
        sheet.pages[crate::registry::Page::DefaultPrograms.index()]
            .item(id)
            .unwrap()
            .rect
    }

    #[test]
    fn the_page_geometry() {
        let f = page(Area::MIN);
        let at = |id| f.item(id).unwrap().rect;
        assert_eq!(at("dp_browser_label"), Rect::new(20, 48, 140, 13));
        assert_eq!(at("dp_browser"), Rect::new(164, 44, 214, 21));
        assert_eq!(at(TERMINAL_LABEL), Rect::new(20, 232, 140, 13));
        assert_eq!(at(TERMINAL), Rect::new(164, 228, 214, 21));
        assert_eq!(at(TERMINAL_ARGS_LABEL), Rect::new(20, 255, 140, 13));
        assert_eq!(at(TERMINAL_ARGS), Rect::new(164, 251, 214, 20));
        assert_eq!(at(DRIVE_INSERT_LABEL), Rect::new(20, 278, 140, 13));
        assert_eq!(at(DRIVE_INSERT), Rect::new(164, 274, 214, 21));
        assert_eq!(at(SCRIPT_OPEN_LABEL), Rect::new(20, 301, 140, 13));
        assert_eq!(at(SCRIPT_OPEN), Rect::new(164, 297, 214, 21));
        assert_eq!(at(SCRIPT_END_LABEL), Rect::new(20, 324, 140, 13));
        assert_eq!(at(SCRIPT_END), Rect::new(164, 320, 214, 21));
        assert_eq!(at(CONFIRM_SCRIPTS), Rect::new(20, 347, 13, 13));
        assert_eq!(at("dp_types_label"), Rect::new(20, 368, 120, 13));
        assert_eq!(at(FILTER), Rect::new(228, 364, 150, 20));
        assert_eq!(at(CHANGE), Rect::new(197, 460, 75, 23));
        assert_eq!(at(RESTORE), Rect::new(278, 460, 100, 23));
        assert_eq!(
            at(RESTORE).right(),
            list(Area::MIN).right(),
            "flush with the list"
        );
        assert!(at(RESTORE).bottom() <= 492, "inside the page");
        let lay = reprisekit::controls::listview::layout(
            &new_list(),
            list(Area::MIN),
            &reprisekit::controls::metrics::ControlMetrics::CLASSIC,
        );
        assert_eq!(lay.rows, 2, "two rows of 17 px under the header");
    }

    #[test]
    fn the_script_row_pins_its_pixels_in_every_look() {
        reprisekit::pins::fonts();
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        use reprisekit::pins::fnv;
        use reprisekit::raster::Canvas;
        let row = Rect::new(X, 320, 358, 21);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::theme::Theme {
                access_keys: true,
                ..reprisekit::interfaces::theme_for(i)
            };
            let text = reprisekit::text::TextRenderer::load(&theme.fonts);
            let mut hashes = [0; 2];
            for (k, hash) in hashes.iter_mut().enumerate() {
                let mut f = page(Area::MIN);
                f.set_combo(SCRIPT_END, k);
                let mut c = Canvas::new(row.right() as u32, row.bottom() as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                form::draw(
                    &mut c,
                    &text,
                    &theme.paint(),
                    &f,
                    false,
                    theme.fonts.size_px,
                );
                *hash = fnv(&c.copy_rect(row));
            }
            assert_ne!(hashes[0], hashes[1], "{i:?}: each choice shows its text");
            let states = ["keep open", "close"];
            got.extend(
                states
                    .into_iter()
                    .zip(hashes)
                    .map(|(state, h)| (format!("{i:?} {state}"), h)),
            );
        }
        let file = reprisekit::crate_dir!().join("tests/pins/script_row.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// The File types list at the smallest sheet: its header and two rows, Classic at 100%.
    #[test]
    fn the_file_types_list_pins_its_pixels() {
        reprisekit::pins::fonts();
        let (c, list, _) = drawn(false);
        let got = [(
            "Classic".to_string(),
            reprisekit::pins::fnv(&c.copy_rect(list)),
        )];
        let file = reprisekit::crate_dir!().join("tests/pins/file_types_list.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn the_page_draws_the_list_under_a_dropped_combo() {
        let cs = reprisekit::theme::Theme::default().colors;
        let (c, list, terminal) = drawn(false);
        assert_eq!((list.x, list.y), (178, 388));
        let header = (list.x + 80, list.y + 6);
        let row = |r: i32| list.y + 2 + 17 + 17 * r + 8;
        let lit = |c: &reprisekit::raster::Canvas, y| {
            (list.x + 3..list.x + 60).any(|x| c.get(x, y) == cs.button_face.argb())
        };
        assert_eq!(
            c.get(header.0, header.1),
            cs.button_face.argb(),
            "the header"
        );
        assert!(
            lit(&c, row(1)),
            "the picked row, in the face colour without the keyboard"
        );
        assert!(!lit(&c, row(0)), "the row above it");
        assert_eq!(c.get(list.x + 3, row(0)), cs.window.argb(), "the body");
        let field = (terminal.right() - 30, terminal.y + 10);
        assert_eq!(c.get(field.0, field.1), cs.window.argb(), "the field");
        let (open, _, _) = drawn(true);
        assert!(
            (list.y..list.bottom()).any(|y| open.get(list.x + 330, y) != c.get(list.x + 330, y)),
            "the dropped list covers the list's top"
        );
    }

    #[test]
    fn the_list_keeps_its_pick_and_the_buttons_follow_it() {
        let mut d = defaults();
        let mut form = page(Area::MIN);
        let mut lv = new_list();
        fill_list(&mut lv, &d, None);
        assert_eq!(lv.rows[1].cells, [".txt", "Plain text document", "Notepad"]);
        fill(&mut form, &d, "foot", None);
        assert_eq!(form.combo_selected(TERMINAL), Some(0));
        let lit = |f: &Form, id| match f.item(id).map(|i| &i.control) {
            Some(Control::Button { enabled, .. }) => *enabled,
            _ => panic!("{id} is a button"),
        };
        assert!(
            !lit(&form, CHANGE) && !lit(&form, RESTORE),
            "nothing picked"
        );
        fill_list(&mut lv, &d, Some("text/plain"));
        assert_eq!(lv.selection.focus, Some(1));
        sync_buttons(&mut form, &d, lv.selection.focus);
        assert!(lit(&form, CHANGE) && !lit(&form, RESTORE));
        d.set("text/plain", Some("zed.desktop"));
        d.set_filter("text");
        fill_list(&mut lv, &d, Some("text/plain"));
        assert_eq!(lv.rows[1].cells[2], "Zed");
        sync_buttons(&mut form, &d, lv.selection.focus);
        assert!(lit(&form, RESTORE), "the user chose its program");
        form.focus_id(RESTORE);
        d.set("text/plain", None);
        sync_buttons(&mut form, &d, lv.selection.focus);
        assert!(!lit(&form, RESTORE));
        let focused = form.focus().map(|f| form.items[f].id);
        assert_eq!(focused, Some(CHANGE), "the focus leaves the greyed button");
    }
}
