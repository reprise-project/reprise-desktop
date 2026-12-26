//! `$XDG_STATE_HOME/reprise/widgets.toml`: each widget's options, the monitor it stands on, and
//! its top-left cell on each monitor it has stood on, in 100% cells (`desktop::to_saved`).

use std::collections::BTreeMap;

use reprisekit::controls::deskwidget::{Face, Kind, MeterStyle};
use serde::{Deserialize, Serialize};

pub fn path() -> std::path::PathBuf {
    #[cfg(test)]
    return OWN_PATH
        .with_borrow(Clone::clone)
        .unwrap_or_else(|| crate::harness::scratch().join("widgets.toml"));
    #[cfg(not(test))]
    repriseconf::statefile::path("widgets")
}

#[cfg(test)]
thread_local! {
    /// A store of this test thread's own, for a test that reads back what other tests write.
    pub(crate) static OWN_PATH: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub clock: Widget,
    pub calendar: Widget,
    pub meter: Widget,
}

/// `face` and `seconds` are the clock's, `style` is the meter's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widget {
    #[serde(deserialize_with = "repriseconf::statefile::or_default")]
    pub face: Face,
    pub seconds: bool,
    #[serde(deserialize_with = "repriseconf::statefile::or_default")]
    pub style: MeterStyle,
    /// The monitor id (`State::saved_monitors`) it stands on.
    pub monitor: Option<String>,
    /// Its top-left cell by monitor id.
    pub cells: BTreeMap<String, (i32, i32)>,
}

impl Store {
    pub fn of(&self, kind: Kind) -> &Widget {
        match kind {
            Kind::Clock => &self.clock,
            Kind::Calendar => &self.calendar,
            Kind::Meter => &self.meter,
        }
    }

    pub fn of_mut(&mut self, kind: Kind) -> &mut Widget {
        match kind {
            Kind::Clock => &mut self.clock,
            Kind::Calendar => &mut self.calendar,
            Kind::Meter => &mut self.meter,
        }
    }

    /// The defaults for text that does not read.
    pub fn parse(text: &str) -> Store {
        toml::from_str(text).unwrap_or_else(|e| {
            log::warn!("widgets.toml: {e}; widgets start over");
            Store::default()
        })
    }

    pub fn render(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }

    /// The file at `path` as it stands, the defaults when there is none; Err when it is there and
    /// does not read.
    pub fn load_from(path: &std::path::Path) -> std::io::Result<Store> {
        Ok(Store::parse(&crate::state::text_of(path)?))
    }

    /// Write the store on the state writer thread.
    pub fn save(&self, _: crate::state::Read) {
        let text = self.render();
        let path = path();
        crate::state::run_in_order(move || {
            if crate::state::held(&path) {
                return;
            }
            let written = repriseconf::edit_or_reset(&path, |was| {
                repriseconf::statefile::read_or_keep::<Store>(&path, was)?;
                Ok::<_, std::io::Error>(text)
            });
            if let Err(e) = written.flatten() {
                log::warn!("{}: {e}", path.display());
            }
        });
    }
}
