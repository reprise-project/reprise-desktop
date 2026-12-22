//! Task Manager's state in `$XDG_STATE_HOME/reprise/taskmgr.toml`: the Options and View menus'
//! picks, the open tab, the Applications, Processes, Services and Networking columns, each
//! list's sort, and the Services and Networking check boxes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Page, Speed};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub on_top: bool,
    pub speed: Speed,
    pub per_core: bool,
    #[serde(deserialize_with = "repriseconf::statefile::or_default")]
    pub page: Page,
    /// The Processes columns shown, in their order, by [`crate::columns::Spec::key`]; None shows
    /// the defaults.
    pub columns: Option<Vec<String>>,
    /// Processes column widths the user set, in 100% px, by key.
    pub widths: BTreeMap<String, i32>,
    /// The Applications columns shown, in their order, by [`crate::apptree::Col::key`]; None
    /// shows the defaults.
    pub app_columns: Option<Vec<String>>,
    /// The Services columns shown, in their order, by [`crate::svcpage::SvcCol::key`]; None
    /// shows them all.
    pub svc_columns: Option<Vec<String>>,
    /// Services column widths the user set, in 100% px, by key.
    pub svc_widths: BTreeMap<String, i32>,
    /// Services' Show system services.
    pub system_services: bool,
    /// The Networking columns shown, in their order, by [`crate::netpage::Col::key`]; None
    /// shows the defaults.
    pub net_columns: Option<Vec<String>>,
    pub net_options: crate::netpage::Options,
    pub app_sort: Option<Sort>,
    pub proc_sort: Option<Sort>,
    pub net_sort: Option<Sort>,
    pub svc_sort: Option<Sort>,
    pub user_sort: Option<Sort>,
}

/// A list's sort: its column by key, and whether ascending.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub column: String,
    pub ascending: bool,
}

impl Sort {
    pub fn new(column: &str, ascending: bool) -> Sort {
        let column = column.to_string();
        Sort { column, ascending }
    }

    /// The column `kept` names, through `by_key`, with its direction.
    pub fn find<C>(kept: &Option<Sort>, by_key: impl Fn(&str) -> Option<C>) -> Option<(C, bool)> {
        let k = kept.as_ref()?;
        Some((by_key(&k.column)?, k.ascending))
    }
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
            page: Page::Services,
            columns: Some(vec!["name".into(), "command_line".into()]),
            widths: BTreeMap::from([("name".into(), 150)]),
            app_columns: Some(vec!["name".into(), "command_line".into()]),
            svc_columns: Some(vec!["name".into(), "status".into()]),
            svc_widths: BTreeMap::from([("status".into(), 120)]),
            system_services: true,
            net_columns: Some(vec!["process".into(), "rtt".into()]),
            net_options: crate::netpage::Options {
                hide_listening: true,
                hide_loopback: false,
                group: true,
            },
            app_sort: Some(Sort::new("cpu", false)),
            proc_sort: Some(Sort::new("memory", true)),
            net_sort: Some(Sort::new("rtt", false)),
            svc_sort: Some(Sort::new("group", false)),
            user_sort: Some(Sort::new("status", true)),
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
        std::fs::write(&path, "page = \"later\"\nspeed = \"low\"\n").unwrap();
        assert_eq!(
            repriseconf::statefile::load::<State>(&path),
            State {
                speed: Speed::Low,
                ..State::default()
            },
            "a tab this build does not know opens Applications and keeps the rest"
        );
        std::fs::write(&path, "speed = 3\n").unwrap();
        assert_eq!(
            repriseconf::statefile::load::<State>(&path),
            State::default(),
            "a bad file is ignored"
        );
    }
}
