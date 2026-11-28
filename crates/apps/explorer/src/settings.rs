//! Per-window preferences in `$XDG_STATE_HOME/reprise/explorer.toml`; every field has a default.
//! What every window shares comes from `config.toml` ([`Folders`]).

use reprisekit::controls::{explorerbar, listview};
use reprisekit::theme::TextUnits;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The width Glass's navigation pane opens at, its divider left out.
pub const NAV_W: i32 = 158;
/// The width Glass's preview pane opens at, its divider left out.
pub const PREVIEW_W: i32 = 260;
/// The widest a state file may set Glass's panes, in 100% px.
pub const MAX_PANE_W: i32 = 2000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: String,
    pub sort: (usize, bool),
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
    /// The main window's client size in 100% px, grown by the text size at open.
    pub window: (i32, i32),
    /// Details view column widths in 100% px, grown by the text size when
    /// drawn; empty means the built-in defaults.
    pub columns: Vec<i32>,
    /// Which task pane sections the user has collapsed, by title. A
    /// title that is not here is open, so a new section needs no entry.
    pub pane_open: BTreeMap<String, bool>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            mode: "tiles".to_string(),
            sort: (0, true),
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
            // The folder window opens at an outer 800x600; the client
            // area that leaves under its frame, caption and menu bar is
            // 792x573, and `initial_size` wants the client size.
            window: (792, 573),
            columns: Vec::new(),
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

    pub fn load() -> Settings {
        repriseconf::statefile::load::<Settings>(&repriseconf::statefile::path("explorer"))
            .clamped()
    }

    pub(crate) fn clamped(mut self) -> Settings {
        self.bar_width = self.bar_width.max(explorerbar::MIN_W);
        self.nav_width = self.nav_width.clamp(explorerbar::MIN_W, MAX_PANE_W);
        self.preview_width = self.preview_width.clamp(explorerbar::MIN_W, MAX_PANE_W);
        self.window = (
            self.window.0.max(repriseapp::MIN_SIZE.0),
            self.window.1.max(repriseapp::MIN_SIZE.1),
        );
        for w in &mut self.columns {
            *w = (*w).max(listview::MIN_COL_W);
        }
        self
    }

    /// Writes the keys changed since `base` over the file's, so other folder windows keep theirs;
    /// false when the write failed.
    pub fn save(&self, base: &Settings) -> bool {
        repriseconf::statefile::save_changes(&repriseconf::statefile::path("explorer"), base, self)
    }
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
    fn load_raises_zero_and_negative_sizes_to_their_minimums() {
        let s = toml::from_str::<Settings>(
            "bar_width = -5\nwindow = [0, -300]\ncolumns = [0, -40, 180]\n",
        )
        .unwrap()
        .clamped();
        assert_eq!(s.bar_width, explorerbar::MIN_W);
        assert_eq!(s.window, repriseapp::MIN_SIZE);
        assert_eq!(s.columns, [listview::MIN_COL_W, listview::MIN_COL_W, 180]);
        assert_eq!(Settings::default().clamped(), Settings::default());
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
        assert_eq!(s.sort, (0, true));
        assert!(s.folders && s.status_bar && s.toolbars && s.address_bar);
        assert!(
            !s.menu_bar && s.nav_pane && s.details_pane,
            "Glass hides only the menu bar"
        );
        assert_eq!(s.window, (792, 573));
    }

    #[test]
    fn round_trips_through_toml_and_tolerates_a_partial_file() {
        let s = Settings {
            mode: "details".to_string(),
            sort: (2, false),
            columns: vec![200, 80, 100],
            ..Settings::default()
        };
        let text = toml::to_string(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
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
