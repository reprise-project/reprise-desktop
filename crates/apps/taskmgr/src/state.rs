//! Task Manager's state in `$XDG_STATE_HOME/reprise/taskmgr.toml`.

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
    /// As the other lists', by [`crate::columns::Spec::key`], in order; None shows the defaults.
    pub columns: Option<Vec<String>>,
    /// Processes column widths the user set, in 100% px, by key, as the other lists' are.
    pub widths: BTreeMap<String, i32>,
    pub app_columns: Option<Vec<String>>,
    pub app_widths: BTreeMap<String, i32>,
    pub svc_columns: Option<Vec<String>>,
    pub svc_widths: BTreeMap<String, i32>,
    pub system_services: bool,
    pub net_columns: Option<Vec<String>>,
    pub net_widths: BTreeMap<String, i32>,
    pub net_options: crate::netpage::Options,
    pub all_users: bool,
    pub app_sort: Option<Sort>,
    pub proc_sort: Option<Sort>,
    pub net_sort: Option<Sort>,
    pub svc_sort: Option<Sort>,
    pub user_sort: Option<Sort>,
    pub user_widths: BTreeMap<String, i32>,
}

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

    pub fn find<C>(kept: &Option<Sort>, by_key: impl Fn(&str) -> Option<C>) -> Option<(C, bool)> {
        let k = kept.as_ref()?;
        Some((by_key(&k.column)?, k.ascending))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_this_build_does_not_know_opens_applications_and_keeps_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("taskmgr.toml");
        std::fs::write(&path, "page = \"later\"\nspeed = \"low\"\n").unwrap();
        assert_eq!(
            repriseconf::statefile::load::<State>(&path).unwrap(),
            State { speed: Speed::Low, ..State::default() }
        );
    }
}
