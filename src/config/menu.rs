use super::Action;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLaunchEntry {
    pub label: String,
    pub icon: Option<String>,
    pub action: Action,
}

pub use reprisefs::quicklaunch::SEEDED_SHOW_DESKTOP;

pub(crate) fn default_quicklaunch() -> Vec<QuickLaunchEntry> {
    let entry = |icon: &str, action: Action| QuickLaunchEntry {
        label: (action.name()).and_then(reprisefs::quicklaunch::seeded_name).unwrap_or_default(),
        icon: Some(icon.into()),
        action,
    };
    vec![
        entry("web-browser", Action::Browser),
        entry(SEEDED_SHOW_DESKTOP, Action::ShowDesktop),
        entry("utilities-terminal", Action::Terminal),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    Action(Action),
    Programs,
    /// Control Panel, with the Settings pages of these row ids
    /// (`repriseconf::config::page_row_id`); None is every page, for a `[[startmenu]]` row.
    Settings(Option<Vec<String>>),
    Documents,
    Submenu(Vec<MenuEntry>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Separator,
    Item { label: String, icon: Option<String>, target: MenuTarget, tip: Option<String> },
}

impl MenuEntry {
    pub(crate) fn item(label: &str, icon: &str, target: MenuTarget) -> MenuEntry {
        MenuEntry::Item { label: label.into(), icon: Some(icon.into()), target, tip: None }
    }

    pub(crate) fn spawn(label: &str, icon: &str, cmd: &str) -> MenuEntry {
        MenuEntry::item(label, icon, MenuTarget::Action(Action::Spawn(cmd.into())))
    }

    pub(crate) fn tipped(self, tip: &str) -> MenuEntry {
        match self {
            MenuEntry::Item { label, icon, target, .. } => {
                MenuEntry::Item { label, icon, target, tip: Some(tip.into()) }
            }
            sep => sep,
        }
    }

    pub fn tip(&self) -> Option<&str> {
        match self {
            MenuEntry::Item { tip, .. } => tip.as_deref(),
            MenuEntry::Separator => None,
        }
    }

    /// Log Off, Turn Off, Lock or Exit.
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
            MenuEntry::Separator | MenuEntry::Item { target: MenuTarget::Action(_), .. }
        )
    }
}

pub(super) fn default_startmenu() -> Vec<MenuEntry> {
    (repriseconf::config::default_startmenu_entries().iter())
        .map(super::parse::menu_entry)
        .collect::<Result<_, _>>()
        .expect("the default Start menu parses")
}
