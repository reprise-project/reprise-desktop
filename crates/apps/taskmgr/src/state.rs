//! Task Manager's state in `$XDG_STATE_HOME/reprise/taskmgr.toml`: the Options and View menus'
//! picks, the Applications, Processes, Services and Networking columns, and the Networking
//! check boxes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Speed;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub on_top: bool,
    pub speed: Speed,
    pub per_core: bool,
    /// The Processes columns shown, in their order, by [`crate::columns::Spec::key`]; None shows
    /// the defaults.
    pub columns: Option<Vec<String>>,
    /// Column widths a divider drag set, in 100% px, by key.
    pub widths: BTreeMap<String, i32>,
    /// The Applications columns shown, in their order, by [`crate::apptree::Col::key`]; None
    /// shows the defaults.
    pub app_columns: Option<Vec<String>>,
    /// The Services columns shown, in their order, by [`crate::svcpage::SvcCol::key`]; None
    /// shows them all.
    pub svc_columns: Option<Vec<String>>,
    /// The Networking columns shown, in their order, by [`crate::netpage::Col::key`]; None
    /// shows the defaults.
    pub net_columns: Option<Vec<String>>,
    pub net_options: crate::netpage::Options,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_round_trips_and_a_partial_file_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reprise").join("taskmgr.toml");
        assert_eq!(
            repriseconf::statefile::load::<State>(&path),
            State::default(),
            "no file yet"
        );
        let s = State {
            on_top: true,
            speed: Speed::Low,
            per_core: true,
            columns: Some(vec!["name".into(), "command_line".into()]),
            widths: BTreeMap::from([("name".into(), 150)]),
            app_columns: Some(vec!["name".into(), "command_line".into()]),
            svc_columns: Some(vec!["name".into(), "status".into()]),
            net_columns: Some(vec!["process".into(), "rtt".into()]),
            net_options: crate::netpage::Options {
                hide_listening: true,
                hide_loopback: false,
                group: true,
            },
        };
        repriseconf::statefile::save(&path, &s);
        assert_eq!(repriseconf::statefile::load::<State>(&path), s);
        std::fs::write(&path, "speed = \"paused\"\n").unwrap();
        assert_eq!(
            repriseconf::statefile::load::<State>(&path),
            State {
                speed: Speed::Paused,
                ..State::default()
            }
        );
        std::fs::write(&path, "speed = 3\n").unwrap();
        assert_eq!(
            repriseconf::statefile::load::<State>(&path),
            State::default(),
            "a bad file is ignored"
        );
    }
}
