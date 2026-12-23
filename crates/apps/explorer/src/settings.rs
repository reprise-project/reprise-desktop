//! Per-window preferences in `$XDG_STATE_HOME/reprise/explorer.toml`; every field has a default.
//! What every window shares comes from `config.toml` ([`Folders`]).

use crate::commands::mode_from_name;
use crate::pane::Plays;
use reprisekit::controls::shellview::{self, Field, Mode};
use reprisekit::controls::{explorerbar, listview, navrow, searchfield};
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

/// The width Glass's navigation pane opens at, its divider left out.
pub const NAV_W: i32 = 158;
/// The width Glass's preview pane opens at, its divider left out.
pub const PREVIEW_W: i32 = 260;
/// The widest a state file may set Glass's panes, in 100% px.
pub const MAX_PANE_W: i32 = 2000;

/// The folders whose own sort [`Settings::sorts`] keeps; past it the least recently set goes.
pub const MAX_SORTS: usize = 500;

/// A folder's own sort, Show in Groups and view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FolderSort {
    /// The sort's [`Field::key`].
    pub by: String,
    pub ascending: bool,
    pub groups: bool,
    /// The view picked in the folder ([`crate::commands::mode_name`]); None for its kind's
    /// ([`Settings::folder_view`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// When it was last set, counted across the folders: the lowest goes first past [`MAX_SORTS`].
    pub set: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The view of a place that keeps none of its own (Computer, the Recycle Bin, a device) and
    /// of a plain folder without one ([`Settings::folder_view`]).
    pub mode: String,
    /// The sort of the folder on view by [`Field::key`], ascending when true: its entry in
    /// [`Settings::sorts`], else Name ascending.
    #[serde(skip)]
    pub sort: (String, bool),
    /// View > Arrange Icons By > Show in Groups for the folder on view: a folder heads its items
    /// by the sort column.
    #[serde(skip)]
    pub groups: bool,
    /// The view picked in the folder on view: its entry's in [`Settings::sorts`].
    #[serde(skip)]
    pub view: Option<String>,
    /// Each folder's own sort, Show in Groups and view, by path, at most [`MAX_SORTS`]. A folder
    /// with none starts on Name ascending without groups, in its kind's view.
    pub sorts: BTreeMap<String, FolderSort>,
    /// The Folders tree holds the left column; off gives it to the task
    /// pane.
    pub folders: bool,
    pub status_bar: bool,
    pub toolbars: bool,
    pub address_bar: bool,
    /// Glass's layout: the menu bar kept shown, the navigation pane and the details pane. Blue's
    /// and Classic's keys above never carry into these.
    pub menu_bar: bool,
    pub nav_pane: bool,
    pub details_pane: bool,
    /// Glass's preview pane right of the view, and its width in 100% px, its divider left out.
    pub preview_pane: bool,
    pub preview_width: i32,
    /// The Folders bar's width in 100% px, grown by the text size when drawn.
    pub bar_width: i32,
    /// Glass's navigation pane width in 100% px, its divider left out.
    pub nav_width: i32,
    /// The width of Glass's search field right of the address, in 100% px.
    pub search_width: i32,
    /// The main window's client size in 100% px, grown by the text size at open.
    pub window: (i32, i32),
    /// A folder's Details column widths by [`Field::key`] in 100% px, grown by the text size
    /// when drawn. A field without one keeps its built-in width. Keyed by field, so windows
    /// that save different columns merge, whatever order each has.
    #[serde(deserialize_with = "widths_by_key")]
    pub columns: BTreeMap<String, i32>,
    /// A folder's Details columns by [`Field::key`], Name first; empty means the built-in
    /// order.
    #[serde(deserialize_with = "keys_or_none")]
    pub order: Vec<String>,
    /// The folder Details columns hidden, by [`Field::key`], sorted; Name never hides. Saved as
    /// a table of keys, so two windows that hide different columns merge.
    #[serde(serialize_with = "keys_as_table", deserialize_with = "hidden_keys")]
    pub hidden: Vec<String>,
    /// The [`UNSHOWN_FIELDS`] shown, kept as [`Settings::hidden`] is.
    #[serde(serialize_with = "keys_as_table", deserialize_with = "hidden_keys")]
    pub shown: Vec<String>,
    /// What the folder on view plays, for the [`Settings::song_fields`] its Details offer.
    #[serde(skip)]
    pub plays: Option<Plays>,
    /// The folder on view is a picture folder: its Details offer [`PICTURE_FIELDS`] too.
    #[serde(skip)]
    pub pictures: bool,
    /// Sort into Folders by Date makes a folder per month, else per year.
    #[serde(deserialize_with = "repriseconf::statefile::or_default")]
    pub sort_photos_by_month: bool,
    /// Sort into Folders by Date leaves the files that belong to a photo where they are.
    #[serde(deserialize_with = "repriseconf::statefile::or_default")]
    pub sort_photos_alone: bool,
    /// Sort into Folders by Date goes by the date of change where there are photos too, else by the
    /// date they were taken.
    #[serde(deserialize_with = "repriseconf::statefile::or_default")]
    pub sort_photos_by_change: bool,
    /// Which task pane sections the user has collapsed, by title. A
    /// title that is not here is open, so a new section needs no entry.
    pub pane_open: BTreeMap<String, bool>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            mode: "tiles".to_string(),
            sort: (Field::Name.key().to_string(), true),
            groups: false,
            view: None,
            sorts: BTreeMap::new(),
            folders: true,
            status_bar: true,
            toolbars: true,
            address_bar: true,
            menu_bar: false,
            nav_pane: true,
            details_pane: true,
            preview_pane: false,
            preview_width: PREVIEW_W,
            bar_width: 200,
            nav_width: NAV_W,
            search_width: searchfield::NAV_WIDTH,
            // The folder window opens at an outer 800x600; the client
            // area that leaves under its frame, caption and menu bar is
            // 792x573, and `initial_size` wants the client size.
            window: (792, 573),
            columns: BTreeMap::new(),
            order: Vec::new(),
            hidden: Vec::new(),
            shown: Vec::new(),
            plays: None,
            pictures: false,
            sort_photos_by_month: false,
            sort_photos_alone: false,
            sort_photos_by_change: false,
            pane_open: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The main window's client size where text grows by `units`.
    pub fn window_at(&self, units: TextUnits) -> (i32, i32) {
        units.size(self.window)
    }

    /// Keep client size `px`, drawn where text grows by `units`, as [`Settings::window`].
    pub fn keep_window(&mut self, px: (i32, i32), units: TextUnits) {
        self.window = (units.within(px.0), units.within(px.1));
    }

    /// The state file, read on [`IO`] for [`reprisexdg::worker::WAIT`] at most; past it (a home
    /// that stopped answering) the defaults.
    pub fn load() -> Settings {
        let read = IO.ask(reprisexdg::worker::WAIT, || {
            repriseconf::statefile::load::<Settings>(&repriseconf::statefile::path("explorer"))
        });
        read.unwrap_or_default().clamped()
    }

    pub(crate) fn clamped(mut self) -> Settings {
        self.bar_width = self.bar_width.max(explorerbar::MIN_W);
        self.nav_width = self.nav_width.clamp(explorerbar::MIN_W, MAX_PANE_W);
        self.preview_width = self.preview_width.clamp(explorerbar::MIN_W, MAX_PANE_W);
        self.search_width = self.search_width.clamp(navrow::SEARCH_MIN, MAX_PANE_W);
        self.window = (
            self.window.0.max(repriseapp::MIN_SIZE.0),
            self.window.1.max(repriseapp::MIN_SIZE.1),
        );
        self.columns
            .retain(|k, _| Field::from_key(k).is_some_and(|f| all_fields().contains(&f)));
        for w in self.columns.values_mut() {
            *w = (*w).max(listview::MIN_COL_W);
        }
        if self.order_fields().is_none() {
            self.order.clear();
        }
        for (keys, unshown) in [(&mut self.hidden, false), (&mut self.shown, true)] {
            keys.sort();
            keys.dedup();
            keys.retain(|k| {
                Field::from_key(k).is_some_and(|f| {
                    f != Field::Name
                        && all_fields().contains(&f)
                        && UNSHOWN_FIELDS.contains(&f) == unshown
                })
            });
        }
        self
    }

    /// [`Settings::order`] as fields when it holds each of [`all_fields`] once, Name first. An
    /// order saved without the [`UNSHOWN_FIELDS`], the other [`SONG_FIELDS`] or the
    /// [`PICTURE_FIELDS`] takes them after Name.
    fn order_fields(&self) -> Option<Vec<Field>> {
        if self.order.is_empty() {
            return None;
        }
        let mut fields: Vec<Field> = self
            .order
            .iter()
            .map(|k| Field::from_key(k))
            .collect::<Option<_>>()?;
        let (unshown, songs) = SONG_FIELDS.split_at(UNSHOWN_FIELDS.len());
        for later in [&PICTURE_FIELDS[..], songs, unshown] {
            if !fields.iter().any(|f| later.contains(f)) {
                fields.splice(1..1, later.iter().copied());
            }
        }
        let whole = same_fields(&fields, &all_fields());
        (whole && fields.first() == Some(&Field::Name)).then_some(fields)
    }

    /// Every field of [`all_fields`] in the saved order.
    fn full_order(&self) -> Vec<Field> {
        self.order_fields().unwrap_or_else(all_fields)
    }

    /// Every Details field the folder on view offers in the saved order, hidden ones too:
    /// [`PICTURE_FIELDS`] only in a picture folder.
    pub fn folder_order(&self) -> Vec<Field> {
        let mut fields = self.full_order();
        fields.retain(|f| self.song_fields().contains(f) || !SONG_FIELDS.contains(f));
        fields.retain(|f| self.pictures || !PICTURE_FIELDS.contains(f));
        fields
    }

    /// The [`SONG_FIELDS`] the folder on view offers: all in a Music folder, Length in a Videos
    /// folder.
    pub fn song_fields(&self) -> &'static [Field] {
        match self.plays {
            Some(Plays::Songs) => &SONG_FIELDS,
            Some(Plays::Videos) => &[Field::Length],
            None => &[],
        }
    }

    /// The [`Settings::song_fields`] Arrange Icons By lists: one of the [`UNSHOWN_FIELDS`] only
    /// while its column shows.
    pub fn sort_songs(&self) -> Vec<Field> {
        let listed = |f: &Field| !UNSHOWN_FIELDS.contains(f) || !self.is_hidden(*f);
        (self.song_fields().iter().copied())
            .filter(listed)
            .collect()
    }

    /// A folder's shown Details fields in the saved order.
    pub fn folder_fields(&self) -> Vec<Field> {
        let mut fields = self.folder_order();
        fields.retain(|f| !self.is_hidden(*f));
        fields
    }

    pub fn is_hidden(&self, field: Field) -> bool {
        let has = |keys: &[String]| keys.iter().any(|k| k == field.key());
        match UNSHOWN_FIELDS.contains(&field) {
            true => !has(&self.shown),
            false => has(&self.hidden),
        }
    }

    /// Shows or hides folder column `field`; Name stays. A hidden sort column sorts by Name
    /// again.
    pub fn set_hidden(&mut self, field: Field, hide: bool) {
        if field == Field::Name || self.is_hidden(field) == hide {
            return;
        }
        let (keys, listed) = match UNSHOWN_FIELDS.contains(&field) {
            true => (&mut self.shown, !hide),
            false => (&mut self.hidden, hide),
        };
        match listed {
            true => {
                keys.push(field.key().to_string());
                keys.sort();
            }
            false => keys.retain(|k| k != field.key()),
        }
        if hide && self.sort_field() == Some(field) {
            self.sort = (Field::Name.key().to_string(), true);
        }
    }

    /// Keeps `listed`, folder fields in a new order, as the order; every field not listed (a
    /// hidden one, or one the folder does not offer) keeps its place among them.
    pub fn keep_order(&mut self, listed: &[Field]) {
        let mut next = listed.iter();
        self.order = (self.full_order().into_iter())
            .map(|f| match listed.contains(&f) {
                true => next.next().copied().unwrap_or(f),
                false => f,
            })
            .map(|f| f.key().to_string())
            .collect();
    }

    /// A folder's Details columns in the saved order at the saved widths.
    pub fn folder_columns(&self) -> Vec<listview::Column> {
        let fields = self.folder_fields();
        let mut cols = columns_for(&fields);
        for (col, f) in cols.iter_mut().zip(&fields) {
            col.width = self.width(*f).unwrap_or(col.width);
        }
        cols
    }

    /// `field`'s saved width, None for its built-in one.
    pub fn width(&self, field: Field) -> Option<i32> {
        self.columns.get(field.key()).copied()
    }

    /// Keeps the widths of `cols`, laid out as `fields`, that differ from their built-in ones.
    pub fn keep_widths(&mut self, fields: &[Field], cols: &[listview::Column]) {
        for (f, c) in fields.iter().zip(cols) {
            self.keep_width(*f, c.width);
        }
    }

    /// Keeps folder column `field`'s width `w` when it differs from the built-in one.
    pub fn keep_width(&mut self, field: Field, w: i32) {
        let Some(built_in) = columns_for(&[field]).first().map(|c| c.width) else {
            return;
        };
        match w != built_in {
            true => self.columns.insert(field.key().to_string(), w),
            false => self.columns.remove(field.key()),
        };
    }

    /// The field the folder sort is by, None for a key this build doesn't know.
    pub fn sort_field(&self) -> Option<Field> {
        Field::from_key(&self.sort.0)
    }

    /// The folder sort as a column of [`Settings::folder_fields`], Name for an unknown field.
    pub fn folder_sort(&self) -> (usize, bool) {
        let at = self
            .sort_field()
            .and_then(|f| self.folder_fields().iter().position(|&g| g == f));
        (at.unwrap_or(0), self.sort.1)
    }

    /// Keeps `sort`, a column of `fields`, as the folder sort.
    pub fn keep_sort(&mut self, fields: &[Field], (col, asc): (usize, bool)) {
        if let Some(f) = fields.get(col) {
            self.sort = (f.key().to_string(), asc);
        }
    }

    /// Takes up folder `key`'s own sort, Show in Groups and view, or the defaults for a folder
    /// without and a place with no key.
    pub fn follow_folder(&mut self, key: Option<&str>) {
        let default = Settings::default();
        (self.sort, self.groups, self.view) = match key.and_then(|k| self.sorts.get(k)) {
            Some(f) => ((f.by.clone(), f.ascending), f.groups, f.view.clone()),
            None => (default.sort, default.groups, None),
        };
    }

    /// The view of the folder on view: the one picked in it, else `kind`'s (Details for music,
    /// Thumbnails for pictures and videos), else [`Settings::mode`].
    pub fn folder_view(&self, kind: Option<Mode>) -> Mode {
        match &self.view {
            Some(v) => mode_from_name(v),
            None => kind.unwrap_or_else(|| mode_from_name(&self.mode)),
        }
    }

    /// The view picked in folder `key`, if it keeps one.
    pub fn own_view(&self, key: &str) -> Option<Mode> {
        let view = self.sorts.get(key)?.view.as_deref()?;
        Some(mode_from_name(view))
    }

    /// Keeps the sort, Show in Groups and view as folder `key`'s own, dropping the least recently
    /// set folders past [`MAX_SORTS`].
    pub fn keep_folder(&mut self, key: &str) {
        let set = self.sorts.values().map(|f| f.set).max().unwrap_or(0) + 1;
        let own = FolderSort {
            by: self.sort.0.clone(),
            ascending: self.sort.1,
            groups: self.groups,
            view: self.view.clone(),
            set,
        };
        self.sorts.insert(key.to_string(), own);
        while self.sorts.len() > MAX_SORTS {
            let oldest = (self.sorts.iter())
                .min_by_key(|(_, f)| f.set)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.sorts.remove(&k);
            }
        }
    }

    /// Queues on [`IO`] a write of the keys changed since `base` over the file's, so other folder
    /// windows keep theirs; the answer is false when the write failed ([`Unsaved`]).
    pub fn save(&self, base: &Settings, unsaved: &Unsaved) -> reprisexdg::worker::Answer<bool> {
        let (now, base, unsaved) = (self.clone(), base.clone(), unsaved.clone());
        IO.send(move || {
            save_at(
                &repriseconf::statefile::path("explorer"),
                base,
                &now,
                &unsaved,
            )
        })
    }
}

/// The base of a window's earliest write that failed since one last landed: the next write takes
/// the keys changed since it, so the keys of every failed write are written with it.
pub(crate) type Unsaved = std::sync::Arc<std::sync::Mutex<Option<Settings>>>;

fn save_at(path: &std::path::Path, base: Settings, now: &Settings, unsaved: &Unsaved) -> bool {
    let earlier = lock(unsaved).clone();
    let base = earlier.unwrap_or(base);
    let written = repriseconf::statefile::save_changes(path, &base, now);
    let mut slot = lock(unsaved);
    match written {
        true => *slot = None,
        false => drop(slot.get_or_insert(base)),
    }
    written
}

/// Keeps `base` in `unsaved` for a write that never ran, in order with the writes.
pub(crate) fn unwritten(base: Settings, unsaved: &Unsaved) {
    let unsaved = unsaved.clone();
    drop(IO.send(move || {
        lock(&unsaved).get_or_insert(base);
    }));
}

/// Answers once every settings read and write queued before it has run.
pub(crate) fn queued_done() -> reprisexdg::worker::Answer<()> {
    IO.send(|| ())
}

/// Whether a settings write is still out past its wait.
pub(crate) fn writes_stuck() -> bool {
    IO.stuck()
}

fn lock(unsaved: &Unsaved) -> std::sync::MutexGuard<'_, Option<Settings>> {
    unsaved.lock().unwrap_or_else(|e| e.into_inner())
}

/// The state file's reads and writes, in order, off the loop, as it lies under home.
static IO: std::sync::LazyLock<reprisexdg::worker::Worker> =
    std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("explorer-settings"));

/// `columns` by field key, or as a file's older list in the built-in order.
fn widths_by_key<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, i32>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Widths {
        Keyed(BTreeMap<String, i32>),
        Listed(Vec<i32>),
    }
    Ok(match Widths::deserialize(d)? {
        Widths::Keyed(w) => w,
        Widths::Listed(w) => (shellview::details_fields().iter())
            .map(|f| f.key().to_string())
            .zip(w)
            .collect(),
    })
}

/// A list of field keys, or none for any other value, so a broken one leaves the file's other
/// keys alone.
fn keys_or_none<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Keys {
        Keys(Vec<String>),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Keys::deserialize(d)? {
        Keys::Keys(keys) => keys,
        Keys::Other(_) => Vec::new(),
    })
}

/// `keys` as a table of each key to true.
fn keys_as_table<S: Serializer>(keys: &[String], s: S) -> Result<S::Ok, S::Error> {
    s.collect_map(keys.iter().map(|k| (k, true)))
}

/// [`keys_as_table`]'s table, its keys set to true, or a list of keys as an older file holds it;
/// none for any other value.
fn hidden_keys<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Keys {
        Table(BTreeMap<String, bool>),
        Listed(Vec<String>),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Keys::deserialize(d)? {
        Keys::Table(keys) => keys
            .into_iter()
            .filter_map(|(k, on)| on.then_some(k))
            .collect(),
        Keys::Listed(keys) => keys,
        Keys::Other(_) => Vec::new(),
    })
}

/// Whether `a` holds the fields `b` does, in any order.
pub fn same_fields(a: &[Field], b: &[Field]) -> bool {
    a.len() == b.len() && b.iter().all(|f| a.contains(f))
}

/// The fields a Music folder's Details offers past every folder's.
pub const SONG_FIELDS: [Field; 5] = [
    Field::Track,
    Field::Title,
    Field::Artist,
    Field::Album,
    Field::Length,
];

/// The first of the [`SONG_FIELDS`], hidden until picked: all five leave no room for Name.
pub const UNSHOWN_FIELDS: [Field; 2] = [Field::Track, Field::Title];

/// The fields a picture folder's Details offers past every folder's.
pub const PICTURE_FIELDS: [Field; 2] = [Field::Taken, Field::Dimensions];

/// Every folder Details field in the built-in order: Name, a Music folder's [`SONG_FIELDS`],
/// a picture folder's [`PICTURE_FIELDS`], then Size, Type and Date Modified.
pub fn all_fields() -> Vec<Field> {
    let mut fields = shellview::details_fields();
    fields.splice(1..1, SONG_FIELDS.into_iter().chain(PICTURE_FIELDS));
    fields
}

/// [`SONG_FIELDS`]' columns, Track and Length aligned right.
fn song_columns() -> [listview::Column; 5] {
    [
        listview::Column {
            title: tr!("song-column-track"),
            width: 60,
            right: true,
            figure: None,
        },
        listview::Column::new(&tr!("song-column-title"), 160),
        listview::Column::new(&tr!("song-column-artist"), 140),
        listview::Column::new(&tr!("song-column-album"), 140),
        listview::Column {
            title: tr!("song-column-length"),
            width: 70,
            right: true,
            figure: None,
        },
    ]
}

fn picture_columns() -> [listview::Column; 2] {
    [
        listview::Column::new(&tr!("picture-column-taken"), 120),
        listview::Column::new(&tr!("picture-column-dimensions"), 90),
    ]
}

/// The folder Details column of each of `fields`, at its built-in width.
pub fn columns_for(fields: &[Field]) -> Vec<listview::Column> {
    let all = shellview::details_fields()
        .into_iter()
        .zip(shellview::details_columns());
    let all: Vec<(Field, listview::Column)> = all
        .chain(SONG_FIELDS.into_iter().zip(song_columns()))
        .chain(PICTURE_FIELDS.into_iter().zip(picture_columns()))
        .collect();
    (fields.iter())
        .filter_map(|f| all.iter().find(|(g, _)| g == f).map(|(_, c)| c.clone()))
        .collect()
}

/// What `[folders]` and `[thumbnail_cache] enabled` in `config.toml` ask of
/// every Explorer window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Folders {
    pub new_window: bool,
    pub single_click: bool,
    pub show_hidden: bool,
    pub hide_extensions: bool,
    pub tips: bool,
    pub cache_thumbnails: bool,
}

impl Folders {
    pub fn of(c: &repriseconf::config::Config) -> Folders {
        Folders {
            new_window: c.folders.new_window,
            single_click: c.folders.single_click,
            show_hidden: c.folders.show_hidden,
            hide_extensions: c.folders.hide_extensions,
            tips: c.folders.tips,
            cache_thumbnails: c.thumbnail_cache.enabled,
        }
    }

    pub fn current() -> Folders {
        Folders::of(&repriseconf::current())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_song_and_picture_column_shows_its_title_whole_beside_the_sort_arrow_in_each_interface()
    {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut cut = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                let theme = reprisekit::interfaces::theme_for(look).with_text_size(pct);
                let text = reprisekit::text::TextRenderer::load(&theme.fonts);
                let (px, u, p) = (theme.fonts.size_px, theme.text, theme.paint());
                for col in song_columns().into_iter().chain(picture_columns()) {
                    let need = listview::sorted_title_width(&col, &text, &p, px, u);
                    if need > col.width {
                        cut.push(format!(
                            "{look:?} {pct}% {} {} < {need}",
                            col.title, col.width
                        ));
                    }
                }
            }
        }
        assert!(cut.is_empty(), "titles cut: {cut:?}");
    }

    #[test]
    fn a_write_after_two_failed_ones_carries_the_keys_of_both() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("file"), "").expect("write");
        let (broken, file) = (
            dir.path().join("file/explorer"),
            dir.path().join("explorer"),
        );
        let s0 = Settings::default();
        assert!(save_at(&file, s0.clone(), &s0, &Unsaved::default()));
        let unsaved = Unsaved::default();
        let s1 = Settings {
            mode: "details".into(),
            ..s0.clone()
        };
        let s2 = Settings {
            status_bar: !s0.status_bar,
            ..s1.clone()
        };
        let s3 = Settings {
            bar_width: s0.bar_width + 40,
            ..s2.clone()
        };
        assert!(!save_at(&broken, s0.clone(), &s1, &unsaved));
        assert!(!save_at(&broken, s1, &s2, &unsaved));
        assert!(save_at(&file, s2, &s3, &unsaved));
        let read = repriseconf::statefile::load::<Settings>(&file);
        assert_eq!(
            read, s3,
            "the view, the status bar and the width are written"
        );
        assert_eq!(*lock(&unsaved), None, "nothing is left unsaved");
    }

    #[test]
    fn load_raises_zero_and_negative_sizes_to_their_minimums() {
        let s = toml::from_str::<Settings>(
            "bar_width = -5\nwindow = [0, -300]\ncolumns = [0, -40, 180]\n",
        )
        .unwrap()
        .clamped();
        assert_eq!(s.bar_width, explorerbar::MIN_W);
        assert_eq!(s.window, repriseapp::MIN_SIZE);
        let min = listview::MIN_COL_W;
        assert_eq!(s.width(Field::Name), Some(min));
        assert_eq!(s.width(Field::Size), Some(min));
        assert_eq!(s.width(Field::Kind), Some(180));
        assert_eq!(Settings::default().clamped(), Settings::default());
        let s = toml::from_str::<Settings>("columns = { type = 90, deleted = 50, folder = 70 }\n")
            .unwrap()
            .clamped();
        assert_eq!(
            s.columns.keys().collect::<Vec<_>>(),
            ["type"],
            "a key naming no folder column drops"
        );
    }

    #[test]
    fn the_window_is_kept_in_100_units_and_grows_by_the_text_size() {
        let mut s = Settings::default();
        let twice = TextUnits::new(22, 11);
        assert_eq!(s.window_at(TextUnits::ONE), (792, 573));
        assert_eq!(s.window_at(twice), (1584, 1146));
        s.keep_window((1584, 1146), twice);
        assert_eq!(s.window, (792, 573));
        s.keep_window((1001, 700), twice);
        assert_eq!(s.window, (500, 350), "never reopens larger than it closed");
        let half_again = TextUnits::new(17, 11);
        for side in [120, 573, 792, 1001] {
            s.keep_window(half_again.size((side, side)), half_again);
            assert_eq!(s.window, (side, side), "{side} comes back from 150%");
        }
    }

    #[test]
    fn default_is_tiles_with_every_bar_shown() {
        let s = Settings::default();
        assert_eq!(s.mode, "tiles");
        assert_eq!(s.folder_sort(), (0, true));
        assert!(s.folders && s.status_bar && s.toolbars && s.address_bar);
        assert!(
            !s.menu_bar && s.nav_pane && s.details_pane,
            "Glass hides only the menu bar"
        );
        assert_eq!(s.window, (792, 573));
    }

    #[test]
    fn round_trips_through_toml_and_tolerates_a_partial_file() {
        let mut s = Settings {
            mode: "details".to_string(),
            sort: ("type".to_string(), false),
            columns: [("name", 200), ("type", 100)]
                .map(|(k, w)| (k.to_string(), w))
                .into(),
            ..Settings::default()
        };
        s.keep_folder("/home/u/Letters");
        let mut back = toml::from_str::<Settings>(&toml::to_string(&s).unwrap()).unwrap();
        back.follow_folder(Some("/home/u/Letters"));
        assert_eq!(back, s);
        let older = toml::from_str::<Settings>("sort = [2, false]\ncolumns = [200, 80]\n").unwrap();
        assert_eq!(
            older.sort,
            Settings::default().sort,
            "a sort for every folder is let go"
        );
        assert_eq!(
            (older.width(Field::Name), older.width(Field::Size)),
            (Some(200), Some(80))
        );
        assert_eq!(older.width(Field::Kind), None);
        assert_eq!(
            toml::from_str::<Settings>("mode = \"list\"\n").unwrap(),
            Settings {
                mode: "list".to_string(),
                ..Settings::default()
            }
        );
        assert_eq!(toml::from_str::<Settings>("").unwrap(), Settings::default());
    }

    #[test]
    fn a_saved_order_lays_out_the_widths_in_it_and_a_broken_one_is_dropped() {
        let s = toml::from_str::<Settings>(
            "order = [\"name\", \"type\", \"size\", \"modified\"]\n\
             columns = { name = 200, type = 90, size = 70, modified = 110 }\n\
             sorts.\"/f\" = { by = \"size\", ascending = true, groups = false, set = 1 }\n",
        )
        .unwrap()
        .clamped();
        let mut s = s;
        s.follow_folder(Some("/f"));
        assert_eq!(
            s.folder_fields(),
            [Field::Name, Field::Kind, Field::Size, Field::Modified]
        );
        let cols = s.folder_columns();
        let got: Vec<(&str, i32, bool)> = (cols.iter())
            .map(|c| (c.title.as_str(), c.width, c.right))
            .collect();
        assert_eq!(
            got,
            [
                ("Name", 200),
                ("Type", 90),
                ("Size", 70),
                ("Date Modified", 110)
            ]
            .map(|(t, w)| (t, w, t == "Size"))
        );
        assert_eq!(s.folder_sort(), (2, true), "Size, wherever it sits");
        for broken in [
            "order = [\"type\", \"name\", \"size\", \"modified\"]",
            "order = [\"name\", \"size\", \"size\", \"modified\"]",
            "order = [\"name\", \"size\", \"type\"]",
            "order = [\"name\", \"size\", \"type\", \"deleted\"]",
            "order = [\"name\", \"size\", \"kind\", \"modified\"]",
        ] {
            let s = toml::from_str::<Settings>(&format!("{broken}\ncolumns = {{ type = 90 }}"))
                .unwrap()
                .clamped();
            assert!(s.order.is_empty(), "{broken}");
            assert_eq!(s.folder_fields(), shellview::details_fields(), "{broken}");
            assert_eq!(
                s.folder_columns()[2].width,
                90,
                "{broken}: Type keeps its width"
            );
        }
    }

    #[test]
    fn song_columns_show_only_in_music_and_videos_folders_and_an_older_order_takes_them_after_name()
    {
        let mut s =
            toml::from_str::<Settings>("order = [\"name\", \"type\", \"size\", \"modified\"]\n")
                .unwrap()
                .clamped();
        let others = [Field::Kind, Field::Size, Field::Modified];
        assert_eq!(s.folder_fields()[1..], others);
        s.plays = Some(Plays::Songs);
        assert_eq!(s.folder_fields()[1..4], SONG_FIELDS[2..]);
        assert_eq!(s.folder_fields()[4..], others);
        let got: Vec<(String, i32, bool)> = (s.folder_columns()[1..4].iter())
            .map(|c| (c.title.clone(), c.width, c.right))
            .collect();
        assert_eq!(
            got,
            [
                ("Artist", 140, false),
                ("Album", 140, false),
                ("Length", 70, true)
            ]
            .map(|(t, w, r)| (t.to_string(), w, r))
        );
        s.plays = Some(Plays::Videos);
        assert_eq!(s.folder_fields()[1..2], [Field::Length], "a Videos folder");
        assert_eq!(s.folder_fields()[2..], others);
        s.plays = None;
        s.keep_order(&[Field::Name, Field::Modified, Field::Kind, Field::Size]);
        s.plays = Some(Plays::Songs);
        assert_eq!(
            s.folder_fields(),
            [
                Field::Name,
                Field::Artist,
                Field::Album,
                Field::Length,
                Field::Modified,
                Field::Kind,
                Field::Size
            ],
            "a move outside a Music folder leaves the song columns in place"
        );
    }

    #[test]
    fn track_and_title_stay_hidden_until_picked_and_an_older_order_takes_them_after_name() {
        let mut s = toml::from_str::<Settings>(
            "order = [\"name\", \"album\", \"size\", \"artist\", \"length\", \"taken\", \
             \"dimensions\", \"type\", \"modified\"]\n\
             hidden = { title = true }\nshown = { album = true }\n",
        )
        .unwrap()
        .clamped();
        s.plays = Some(Plays::Songs);
        assert_eq!(s.folder_order()[..4], {
            use Field::*;
            [Name, Track, Title, Album]
        });
        assert_eq!(s.folder_fields()[..2], [Field::Name, Field::Album]);
        assert_eq!(s.sort_songs(), SONG_FIELDS[2..]);
        s.set_hidden(Field::Track, false);
        assert_eq!(s.folder_fields()[..2], [Field::Name, Field::Track]);
        for plays in [None, Some(Plays::Videos)] {
            s.plays = plays;
            let shown = s.folder_fields().contains(&Field::Track);
            assert!(!shown, "a picked Track stays out of {plays:?}");
        }
        s.plays = Some(Plays::Songs);
        let mut back = toml::from_str::<Settings>(&toml::to_string(&s).unwrap())
            .unwrap()
            .clamped();
        back.plays = s.plays;
        assert_eq!(back, s);
        s.sort = ("track".into(), true);
        s.set_hidden(Field::Track, true);
        assert_eq!(s.shown, Vec::<String>::new());
        assert_eq!(s.sort.0, "name", "a hidden sort column gives the sort up");
    }

    #[test]
    fn picture_columns_show_only_in_a_picture_folder_and_an_order_with_songs_takes_them() {
        let mut s = toml::from_str::<Settings>(
            "order = [\"name\", \"size\", \"artist\", \"album\", \"length\", \"type\", \"modified\"]\n",
        )
        .unwrap()
        .clamped();
        let others = [Field::Size, Field::Kind, Field::Modified];
        assert_eq!(s.folder_fields()[1..], others);
        s.pictures = true;
        assert_eq!(s.folder_fields()[1..3], PICTURE_FIELDS);
        assert_eq!(s.folder_fields()[3..], others);
        s.set_hidden(Field::Dimensions, true);
        assert_eq!(s.folder_fields()[1..3], [Field::Taken, Field::Size]);
    }

    #[test]
    fn hidden_columns_round_trip_and_a_broken_entry_is_dropped() {
        let s = toml::from_str::<Settings>(
            "hidden = [\"size\", \"name\", \"deleted\", \"bogus\", \"size\", \"modified\"]\n",
        )
        .unwrap()
        .clamped();
        assert_eq!(
            s.hidden,
            ["modified", "size"],
            "Name, other kinds' and repeats go"
        );
        assert_eq!(s.folder_fields(), [Field::Name, Field::Kind]);
        assert_eq!(s.folder_order(), shellview::details_fields());
        let back = toml::from_str::<Settings>(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn a_hidden_or_order_value_that_is_no_list_of_keys_drops_only_that_key() {
        for broken in [
            "hidden = \"size\"",
            "hidden = [1]",
            "hidden = { size = 1 }",
            "order = 3",
        ] {
            let s = toml::from_str::<Settings>(&format!("{broken}\nwindow = [800, 500]\n"))
                .unwrap()
                .clamped();
            assert_eq!(s.window, (800, 500), "{broken}: the window size stays");
            assert!(s.hidden.is_empty() && s.order.is_empty(), "{broken}");
        }
    }

    #[test]
    fn a_photo_sort_choice_that_is_no_boolean_drops_only_itself() {
        let read = |v: &str| {
            let text = format!(
                "sort_photos_by_month = {v}\nsort_photos_alone = {v}\nsort_photos_by_change = {v}\nwindow = [800, 500]\n"
            );
            let s = toml::from_str::<Settings>(&text).unwrap();
            assert_eq!(s.window, (800, 500));
            [
                s.sort_photos_by_month,
                s.sort_photos_alone,
                s.sort_photos_by_change,
            ]
        };
        assert_eq!(read("\"yes\""), [false; 3]);
        assert_eq!(read("true"), [true; 3]);
    }

    #[test]
    fn each_folder_keeps_its_own_sort_and_a_new_one_starts_on_the_defaults() {
        let fields = shellview::details_fields();
        let mut s = Settings::default();
        s.follow_folder(Some("/a"));
        s.keep_sort(&fields, (2, false));
        s.groups = true;
        s.keep_folder("/a");
        s.follow_folder(Some("/b"));
        assert_eq!(
            (s.folder_sort(), s.groups),
            ((0, true), false),
            "Name, no groups"
        );
        s.keep_sort(&fields, (1, true));
        s.keep_folder("/b");
        s.follow_folder(Some("/a"));
        assert_eq!((s.folder_sort(), s.groups), ((2, false), true));
        s.follow_folder(Some("/b"));
        assert_eq!((s.folder_sort(), s.groups), ((1, true), false));
    }

    #[test]
    fn each_folder_keeps_its_own_view_and_one_without_takes_its_kinds_then_the_general_one() {
        let mut s = Settings {
            mode: "list".into(),
            ..Settings::default()
        };
        s.follow_folder(Some("/videos"));
        assert_eq!(s.folder_view(Some(Mode::Thumbnails)), Mode::Thumbnails);
        s.view = Some("icons".into());
        s.keep_folder("/videos");
        s.follow_folder(Some("/music"));
        assert_eq!(s.folder_view(Some(Mode::Details)), Mode::Details);
        s.follow_folder(Some("/docs"));
        assert_eq!(s.folder_view(None), Mode::List);
        s.follow_folder(Some("/videos"));
        assert_eq!(s.folder_view(Some(Mode::Thumbnails)), Mode::Icons);
    }

    #[test]
    fn a_folder_saved_without_a_view_keeps_its_sort_and_takes_its_kinds_view() {
        let mut s: Settings = toml::from_str(
            "[sorts.\"/music\"]\nby = \"size\"\nascending = false\ngroups = true\nset = 1\n",
        )
        .unwrap();
        s.follow_folder(Some("/music"));
        assert_eq!(
            (s.sort.0.as_str(), s.sort.1, s.groups),
            ("size", false, true)
        );
        assert_eq!(s.folder_view(Some(Mode::Details)), Mode::Details);
    }

    #[test]
    fn past_the_cap_the_least_recently_set_folder_goes() {
        let mut s = Settings::default();
        for i in 0..MAX_SORTS {
            s.keep_folder(&format!("/f{i}"));
        }
        s.keep_folder("/f0");
        s.keep_folder("/new");
        assert_eq!(s.sorts.len(), MAX_SORTS);
        assert!(s.sorts.contains_key("/f0") && s.sorts.contains_key("/new"));
        assert!(!s.sorts.contains_key("/f1"), "set longest ago");
    }

    #[test]
    fn hiding_the_sort_column_sorts_by_name_and_name_never_hides() {
        let mut s = Settings {
            sort: (Field::Size.key().to_string(), false),
            ..Settings::default()
        };
        s.set_hidden(Field::Kind, true);
        assert_eq!(s.sort_field(), Some(Field::Size));
        s.set_hidden(Field::Size, true);
        assert_eq!(s.sort, (Field::Name.key().to_string(), true));
        s.set_hidden(Field::Name, true);
        assert!(!s.is_hidden(Field::Name));
        s.set_hidden(Field::Size, false);
        assert_eq!(
            s.folder_fields(),
            [Field::Name, Field::Size, Field::Modified]
        );
    }

    #[test]
    fn two_windows_saving_a_move_and_a_resize_keep_each_width_on_its_field() {
        use repriseconf::statefile;
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("explorer.toml");
        let base = Settings::default();
        let built_in = shellview::details_fields();
        let moved = [Field::Name, Field::Kind, Field::Size, Field::Modified];

        let mut a = base.clone();
        a.order = moved.iter().map(|f| f.key().to_string()).collect();
        let mut cols = columns_for(&moved);
        cols[1].width = 130;
        a.keep_widths(&moved, &cols);
        a.keep_sort(&moved, (1, false));
        a.keep_folder("/f");
        assert!(statefile::save_changes(&path, &base, &a));

        let mut b = base.clone();
        let mut cols = columns_for(&built_in);
        cols[1].width = 150;
        b.keep_widths(&built_in, &cols);
        assert!(statefile::save_changes(&path, &base, &b));
        let b_base = b.clone();
        b.keep_sort(&built_in, (1, true));
        b.keep_folder("/f");
        assert!(statefile::save_changes(&path, &b_base, &b));

        let mut back = statefile::load::<Settings>(&path).clamped();
        back.follow_folder(Some("/f"));
        let got: Vec<(String, i32)> = (back.folder_columns().into_iter())
            .map(|c| (c.title, c.width))
            .collect();
        let want: Vec<(String, i32)> = (columns_for(&moved).into_iter().zip([0, 130, 150, 0]))
            .map(|(c, w)| (c.title, if w == 0 { c.width } else { w }))
            .collect();
        assert_eq!(
            got, want,
            "A's order with Type at A's width and Size at B's"
        );
        assert_eq!(
            back.folder_sort(),
            (2, true),
            "B's sort by Size, at Size's place in A's order"
        );
    }

    #[test]
    fn two_windows_hiding_different_columns_keep_both_and_a_shown_one_comes_back() {
        use repriseconf::statefile;
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("explorer.toml");
        let base = Settings::default();
        let mut a = base.clone();
        a.set_hidden(Field::Size, true);
        assert!(statefile::save_changes(&path, &base, &a));
        let mut b = base.clone();
        b.set_hidden(Field::Kind, true);
        assert!(statefile::save_changes(&path, &base, &b));
        let back = statefile::load::<Settings>(&path).clamped();
        assert_eq!(
            back.hidden,
            ["size", "type"],
            "each window's hidden column stays hidden"
        );

        let a_base = a.clone();
        a.set_hidden(Field::Size, false);
        assert!(statefile::save_changes(&path, &a_base, &a));
        let back = statefile::load::<Settings>(&path).clamped();
        assert_eq!(
            back.hidden,
            ["type"],
            "Size shows again; B's Type stays hidden"
        );
    }

    #[test]
    fn a_hidden_list_an_older_file_holds_reads_as_its_keys() {
        let s = toml::from_str::<Settings>("hidden = [\"type\", \"size\"]\n")
            .unwrap()
            .clamped();
        assert_eq!(s.hidden, ["size", "type"]);
    }

    #[test]
    fn a_collapsed_pane_section_round_trips() {
        let mut s = Settings::default();
        s.pane_open.insert("Details".to_string(), false);
        s.pane_open.insert("Other Places".to_string(), true);
        let text = toml::to_string(&s).unwrap();
        let back = toml::from_str::<Settings>(&text).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.pane_open.get("Details"), Some(&false));
        assert!(
            toml::from_str::<Settings>("mode = \"list\"\n")
                .unwrap()
                .pane_open
                .is_empty()
        );
    }
}
