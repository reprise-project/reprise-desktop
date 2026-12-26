//! `config.toml` as the sheet sees it: one flat [`Settings`], written back with `toml_edit` so
//! comments, key order and untouched tables survive. The defaults are
//! [`repriseconf::config::Config`]'s, the ones the compositor runs with.

use repriseconf::startmenu::one_side;
use reprisekit::glass;
use reprisekit::interface::Interface;

mod choices;
mod fields;
mod io;
mod shortcuts;

pub use choices::*;
pub use fields::Settings;
pub(crate) use fields::{FIELDS, INTERFACE};
#[cfg(test)]
pub use io::keys;
pub use io::{
    copy_keys, keys_apart, keys_in, load, rebase, save, snap_layouts_problem, switch_interface,
    switch_style, validate, without_keys,
};
pub(crate) use repriseconf::fields::text_to_list;
pub use shortcuts::{
    ACTIONS, KEYBINDS, ProgramShortcut, Row, Shortcut, action_text, and_list, check_program_keys,
    chord_text, default_chord, default_shortcuts, forget, keys_for, program_text, replace, rows,
};

/// One `[[outputs]]` entry's own wallpaper keys; "" leaves a key out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputWallpaper {
    pub name: String,
    pub monitor: Option<String>,
    pub wallpaper: String,
    pub position: String,
}

impl OutputWallpaper {
    pub fn same_entry(&self, other: &OutputWallpaper) -> bool {
        (&self.name, &self.monitor) == (&other.name, &other.monitor)
    }

    /// Settings names the monitor in an entry that did not: past the first `pass` that one is the
    /// same.
    fn became(pass: usize, old: &OutputWallpaper, new: &OutputWallpaper) -> bool {
        old.same_entry(new) || pass > 0 && old.name == new.name && old.monitor.is_none()
    }

    /// What the page moved, in the entry as the file names it now, or as the page does.
    fn met([base, mine, theirs]: [&OutputWallpaper; 3]) -> Option<OutputWallpaper> {
        Some(OutputWallpaper {
            name: theirs.name.clone(),
            monitor: theirs.monitor.clone().or_else(|| mine.monitor.clone()),
            wallpaper: one_side([&base.wallpaper, &mine.wallpaper, &theirs.wallpaper])?,
            position: one_side([&base.position, &mine.position, &theirs.position])?,
        })
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings::for_interface("classic")
    }
}

/// [`Settings::for_look`] built once per look, for the code that runs on each event.
pub fn defaults(interface: &str, style: &str) -> &'static Settings {
    const LOOKS: usize = 3 * glass::Style::ALL.len();
    static BUILT: [std::sync::OnceLock<Settings>; LOOKS] =
        [const { std::sync::OnceLock::new() }; LOOKS];
    let i = Interface::named(interface).unwrap_or(Interface::Classic);
    let st = glass::Style::named(style).unwrap_or_default();
    let at = match i {
        Interface::Classic => 0,
        Interface::Blue => 1,
        Interface::Glass => 2,
    } * glass::Style::ALL.len()
        + glass::Style::ALL.iter().position(|v| *v == st).unwrap_or(0);
    BUILT[at].get_or_init(|| Settings::for_look(i.name(), st.name()))
}

impl Settings {
    pub fn thumbnail_setting(&self) -> repriseconf::ThumbnailCache {
        repriseconf::ThumbnailCache {
            enabled: self.thumbnail_cache,
            max_mb: u32::try_from(self.thumbnail_max_mb).unwrap_or(0),
            external_thumbnailers: self.external_thumbnailers,
        }
    }

    pub fn for_interface(interface: &str) -> Settings {
        Settings::for_look(interface, "")
    }

    pub fn layouts(&self) -> Vec<(String, String)> {
        reprisefs::xkb::split(&self.kb_layout, &self.kb_variant)
    }

    fn set_layouts(&mut self, pairs: &[(String, String)]) {
        (self.kb_layout, self.kb_variant) = reprisefs::xkb::join(pairs);
    }

    /// The first one added to an empty list, which types with `system`, keeps `system` in front of
    /// it.
    pub fn add_layout(&mut self, layout: &str, variant: &str, system: &[(String, String)]) -> bool {
        let mut pairs = self.layouts();
        let added = (layout.to_string(), variant.to_string());
        if pairs.is_empty() && system != [added.clone()] {
            pairs.extend_from_slice(system);
        }
        if pairs.len() >= reprisefs::xkb::MAX_LAYOUTS {
            return false;
        }
        pairs.push(added);
        self.set_layouts(&pairs);
        true
    }

    pub fn remove_layout(&mut self, i: usize) {
        let mut pairs = self.layouts();
        if i < pairs.len() {
            pairs.remove(i);
            self.set_layouts(&pairs);
        }
    }

    pub fn move_layout_up(&mut self, i: usize) -> bool {
        let mut pairs = self.layouts();
        if i == 0 || i >= pairs.len() {
            return false;
        }
        pairs.swap(i - 1, i);
        self.set_layouts(&pairs);
        true
    }

    pub fn move_layout_down(&mut self, i: usize) -> bool {
        self.move_layout_up(i + 1)
    }
}

#[cfg(test)]
mod tests;
