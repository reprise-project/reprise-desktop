use super::Action;
use reprisekit::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLaunchEntry {
    pub label: String,
    pub icon: Option<String>,
    pub action: Action,
}

pub use reprisefs::quicklaunch::SEEDED_SHOW_DESKTOP;

pub(super) fn default_quicklaunch() -> Vec<QuickLaunchEntry> {
    let entry = |label: String, icon: &str, action: Action| QuickLaunchEntry {
        label,
        icon: Some(icon.into()),
        action,
    };
    vec![
        entry(
            tr!("misc-quicklaunch-browser"),
            "web-browser",
            Action::Spawn("xdg-open https://duckduckgo.com/".into()),
        ),
        entry(
            tr!("misc-quicklaunch-show-desktop"),
            SEEDED_SHOW_DESKTOP,
            Action::ShowDesktop,
        ),
        entry(
            tr!("misc-quicklaunch-terminal"),
            "utilities-terminal",
            Action::Terminal,
        ),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    Action(Action),
    Programs,
    /// Control Panel: the settings programs and the Settings pages with these row ids
    /// (`repriseconf::config::page_row_id`), every page for None (a `[[startmenu]]` row's).
    Settings(Option<Vec<String>>),
    Documents,
    Submenu(Vec<MenuEntry>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Separator,
    Item {
        label: String,
        icon: Option<String>,
        target: MenuTarget,
        tip: Option<String>,
    },
}

impl MenuEntry {
    pub(crate) fn item(label: &str, icon: &str, target: MenuTarget) -> MenuEntry {
        MenuEntry::Item {
            label: label.into(),
            icon: Some(icon.into()),
            target,
            tip: None,
        }
    }

    pub(crate) fn spawn(label: &str, icon: &str, cmd: &str) -> MenuEntry {
        MenuEntry::item(label, icon, MenuTarget::Action(Action::Spawn(cmd.into())))
    }

    pub(crate) fn tipped(self, tip: &str) -> MenuEntry {
        match self {
            MenuEntry::Item {
                label,
                icon,
                target,
                ..
            } => MenuEntry::Item {
                label,
                icon,
                target,
                tip: Some(tip.into()),
            },
            sep => sep,
        }
    }

    pub fn tip(&self) -> Option<&str> {
        match self {
            MenuEntry::Item { tip, .. } => tip.as_deref(),
            MenuEntry::Separator => None,
        }
    }

    /// Log Off, Turn Off, Lock or Exit: a row that ends or locks the session.
    pub fn ends_session(&self) -> bool {
        matches!(
            self,
            MenuEntry::Item {
                target: MenuTarget::Action(
                    Action::LogOff | Action::TurnOff | Action::Lock | Action::Exit
                ),
                ..
            }
        )
    }

    pub fn opens_submenu(&self) -> bool {
        !matches!(
            self,
            MenuEntry::Separator
                | MenuEntry::Item {
                    target: MenuTarget::Action(_),
                    ..
                }
        )
    }
}

/// The default Start menu, [`repriseconf::config::default_startmenu_entries`] converted.
pub(super) fn default_startmenu() -> Vec<MenuEntry> {
    (repriseconf::config::default_startmenu_entries().iter())
        .map(super::parse::menu_entry)
        .collect::<Result<_, _>>()
        .expect("the default Start menu parses")
}
