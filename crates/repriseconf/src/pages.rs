//! Settings pages and settings programs with their search words, listed in [`GROUPS`] order.
//! [`Page::find`] is the one matcher Settings and Start share.

mod terms;

use crate::search::{all_words, word_starts};
use reprisekit::i18n::Value;
use reprisekit::tr;
use std::path::Path;
use std::sync::OnceLock;

/// Formats a settings message with its variables, for [`Page::terms_with`].
pub type Lookup<'a> = &'a dyn Fn(&str, &[(&str, Value<'static>)]) -> String;

/// The login manager's program; the Login Manager page applies only where it is installed.
pub const LOGIN_MANAGER: &str = "/usr/bin/reprise-login";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Appearance,
    Background,
    ScreenSaverLock,
    FontsAndIcons,
    Effects,
    Taskbar,
    StartMenu,
    Search,
    Switcher,
    VirtualDesktops,
    WindowBehavior,
    WindowRules,
    Display,
    NightLight,
    Sound,
    ScreenCapture,
    Notifications,
    Keyboard,
    Shortcuts,
    Mouse,
    Touchpad,
    Cursor,
    Tablet,
    Thunderbolt,
    TextKeys,
    PointerAlerts,
    MagnifierFilters,
    Network,
    RemoteDesktop,
    Startup,
    DefaultPrograms,
    Privacy,
    RegionLanguage,
    LoginManager,
    Advanced,
    Backup,
}

/// A row under a heading of the Settings list: a page, or a separate program by its
/// [`PROGRAMS`] id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Page(Page),
    Program(&'static str),
}

/// What a search matched: the label, a keyword (with the one control it names, if any), or a
/// control's label. A control goes by the id `--focus` takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Label,
    Keyword(Option<&'static str>),
    Control(&'static str),
}

impl Hit {
    /// The control the hit names, for the page to focus.
    pub fn focus(self) -> Option<&'static str> {
        match self {
            Hit::Keyword(id) => id,
            Hit::Control(id) => Some(id),
            Hit::Label => None,
        }
    }

    /// Where a page found by this hit sorts among a query's pages, best first: the label, a
    /// keyword naming one control, another keyword, a control's label.
    pub fn rank(self) -> u8 {
        match self {
            Hit::Label => 0,
            Hit::Keyword(Some(_)) => 1,
            Hit::Keyword(None) => 2,
            Hit::Control(_) => 3,
        }
    }
}

/// A heading of the Settings list, over the entries [`GROUPS`] lists under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heading {
    Personalize,
    TaskbarWindows,
    DisplaySound,
    Devices,
    Accessibility,
    Network,
    System,
}

impl Heading {
    pub fn label(self) -> String {
        match self {
            Heading::Personalize => tr!("heading-personalize"),
            Heading::TaskbarWindows => tr!("heading-taskbar-windows"),
            Heading::DisplaySound => tr!("heading-display-sound"),
            Heading::Devices => tr!("heading-devices"),
            Heading::Accessibility => tr!("heading-accessibility"),
            Heading::Network => tr!("heading-network"),
            Heading::System => tr!("heading-system"),
        }
    }

    /// The heading's name in a nav row's `heading:` target; [`Heading::named`] reads it back.
    pub fn slug(self) -> &'static str {
        match self {
            Heading::Personalize => "personalize",
            Heading::TaskbarWindows => "taskbar-and-windows",
            Heading::DisplaySound => "display-and-sound",
            Heading::Devices => "devices",
            Heading::Accessibility => "accessibility",
            Heading::Network => "network",
            Heading::System => "system",
        }
    }

    pub fn named(slug: &str) -> Option<Heading> {
        GROUPS.iter().map(|(h, _)| *h).find(|h| h.slug() == slug)
    }

    /// The heading `entry` sits under.
    pub fn of(entry: Entry) -> Option<Heading> {
        GROUPS
            .iter()
            .find(|(_, rows)| rows.contains(&entry))
            .map(|(h, _)| *h)
    }

    /// The first page under the heading, which the heading opens on.
    pub fn first_page(self) -> Option<Page> {
        let (_, rows) = GROUPS.iter().find(|(h, _)| *h == self)?;
        rows.iter().find_map(|e| match e {
            Entry::Page(p) => Some(*p),
            Entry::Program(_) => None,
        })
    }
}

pub const GROUPS: &[(Heading, &[Entry])] = &[
    (
        Heading::Personalize,
        &[
            Entry::Page(Page::Appearance),
            Entry::Page(Page::Background),
            Entry::Page(Page::ScreenSaverLock),
            Entry::Page(Page::FontsAndIcons),
            Entry::Page(Page::Effects),
        ],
    ),
    (
        Heading::TaskbarWindows,
        &[
            Entry::Page(Page::Taskbar),
            Entry::Page(Page::StartMenu),
            Entry::Page(Page::Search),
            Entry::Page(Page::Switcher),
            Entry::Page(Page::VirtualDesktops),
            Entry::Page(Page::WindowBehavior),
            Entry::Page(Page::WindowRules),
        ],
    ),
    (
        Heading::DisplaySound,
        &[
            Entry::Page(Page::Display),
            Entry::Page(Page::NightLight),
            Entry::Page(Page::Sound),
            Entry::Page(Page::ScreenCapture),
            Entry::Page(Page::Notifications),
        ],
    ),
    (
        Heading::Devices,
        &[
            Entry::Page(Page::Keyboard),
            Entry::Page(Page::Shortcuts),
            Entry::Page(Page::Mouse),
            Entry::Page(Page::Touchpad),
            Entry::Page(Page::Cursor),
            Entry::Page(Page::Tablet),
            Entry::Page(Page::Thunderbolt),
            Entry::Program("reprise-bluetooth.desktop"),
            Entry::Program("reprise-printers.desktop"),
        ],
    ),
    (
        Heading::Accessibility,
        &[
            Entry::Page(Page::TextKeys),
            Entry::Page(Page::PointerAlerts),
            Entry::Page(Page::MagnifierFilters),
        ],
    ),
    (
        Heading::Network,
        &[
            Entry::Program("reprise-network.desktop"),
            Entry::Page(Page::Network),
            Entry::Page(Page::RemoteDesktop),
        ],
    ),
    (
        Heading::System,
        &[
            Entry::Program("reprise-power.desktop"),
            Entry::Page(Page::Startup),
            Entry::Page(Page::DefaultPrograms),
            Entry::Page(Page::Privacy),
            Entry::Program("reprise-datetime.desktop"),
            Entry::Page(Page::RegionLanguage),
            Entry::Program("reprise-accounts.desktop"),
            Entry::Page(Page::LoginManager),
            Entry::Program("reprise-updates.desktop"),
            Entry::Page(Page::Advanced),
            Entry::Page(Page::Backup),
        ],
    ),
];

/// The pages Start's Control Panel menu lists beside the settings programs, each with its icon.
/// A page whose job a program there does (Sound, Network) is left to the program.
pub const CONTROL_PANEL: &[(Page, &str)] = &[
    (Page::Appearance, "preferences-desktop-theme"),
    (Page::Background, "preferences-desktop-wallpaper"),
    (Page::FontsAndIcons, "preferences-desktop-font"),
    (Page::Display, "preferences-desktop-display"),
    (Page::Keyboard, "preferences-desktop-keyboard"),
    (Page::Mouse, "input-mouse"),
    (Page::TextKeys, "preferences-desktop-accessibility"),
    (Page::RegionLanguage, "preferences-desktop-locale"),
];

/// Old `--page` names, each still opening its renamed page.
const ALIASES: &[(&str, Page)] = &[
    ("screen-saver", Page::ScreenSaverLock),
    ("launcher", Page::Search),
    ("desktops", Page::VirtualDesktops),
    ("windows", Page::WindowBehavior),
    ("mouse-and-touchpad", Page::Mouse),
    ("pointers", Page::Cursor),
    ("accessibility", Page::TextKeys),
    ("vision", Page::MagnifierFilters),
    ("sounds", Page::Sound),
    ("network", Page::Network),
];

/// Old `--page` names of pages a separate program took over.
const PROGRAM_ALIASES: &[(&str, &str)] = &[("power", "reprise-power.desktop")];

/// The list entry a `--page` name opens.
pub fn named(slug: &str) -> Option<Entry> {
    Page::named(slug).map(Entry::Page).or_else(|| {
        PROGRAM_ALIASES
            .iter()
            .find(|(old, _)| *old == slug)
            .map(|&(_, id)| Entry::Program(id))
    })
}

impl Page {
    /// The pages in list order.
    pub fn all() -> impl Iterator<Item = Page> {
        GROUPS.iter().flat_map(|(_, entries)| {
            entries.iter().filter_map(|e| match e {
                Entry::Page(p) => Some(*p),
                Entry::Program(_) => None,
            })
        })
    }

    /// Whether the page applies to this machine: the Login Manager page needs [`LOGIN_MANAGER`].
    pub fn installed(self) -> bool {
        self != Page::LoginManager || Path::new(LOGIN_MANAGER).exists()
    }

    pub fn at(i: usize) -> Option<Page> {
        Page::all().nth(i)
    }

    pub fn index(self) -> usize {
        Page::all()
            .position(|p| p == self)
            .expect("every page is in GROUPS")
    }

    pub fn label(self) -> String {
        match self {
            Page::Appearance => tr!("page-appearance"),
            Page::Background => tr!("page-background"),
            Page::ScreenSaverLock => tr!("page-screen-saver-lock"),
            Page::Display => tr!("page-display"),
            Page::NightLight => tr!("page-night-light"),
            Page::FontsAndIcons => tr!("page-fonts-and-icons"),
            Page::Effects => tr!("page-effects"),
            Page::Taskbar => tr!("page-taskbar"),
            Page::StartMenu => tr!("page-start-menu"),
            Page::Search => tr!("page-search"),
            Page::Switcher => tr!("page-switcher"),
            Page::VirtualDesktops => tr!("page-virtual-desktops"),
            Page::WindowBehavior => tr!("page-window-behavior"),
            Page::WindowRules => tr!("page-window-rules"),
            Page::Keyboard => tr!("page-keyboard"),
            Page::Shortcuts => tr!("page-shortcuts"),
            Page::Mouse => tr!("page-mouse"),
            Page::Touchpad => tr!("page-touchpad"),
            Page::Tablet => tr!("page-tablet"),
            Page::Thunderbolt => tr!("page-thunderbolt"),
            Page::Cursor => tr!("page-cursor"),
            Page::TextKeys => tr!("page-text-keys"),
            Page::PointerAlerts => tr!("page-pointer-alerts"),
            Page::MagnifierFilters => tr!("page-magnifier-filters"),
            Page::Sound => tr!("page-sound"),
            Page::ScreenCapture => tr!("page-screen-capture"),
            Page::Notifications => tr!("page-notifications"),
            Page::Startup => tr!("page-startup"),
            Page::DefaultPrograms => tr!("page-default-programs"),
            Page::Privacy => tr!("page-privacy"),
            Page::RegionLanguage => tr!("page-region-language"),
            Page::Network => tr!("page-network"),
            Page::RemoteDesktop => tr!("page-remote-desktop"),
            Page::LoginManager => tr!("page-login-manager"),
            Page::Advanced => tr!("page-advanced"),
            Page::Backup => tr!("page-backup"),
        }
    }

    /// The words a search finds the page by besides its label, lower case. Formatted once per
    /// process, as its catalog loads once.
    pub fn keywords(self) -> &'static [String] {
        static KEYWORDS: OnceLock<Vec<Vec<String>>> = OnceLock::new();
        let all = KEYWORDS.get_or_init(|| {
            Page::all()
                .map(|p| split_keywords(&p.keywords_text()))
                .collect()
        });
        &all[self.index()]
    }

    fn keywords_text(self) -> String {
        match self {
            Page::Appearance => tr!("page-appearance-keywords"),
            Page::Background => tr!("page-background-keywords"),
            Page::ScreenSaverLock => tr!("page-screen-saver-lock-keywords"),
            Page::Display => tr!("page-display-keywords"),
            Page::NightLight => tr!("page-night-light-keywords"),
            Page::FontsAndIcons => tr!("page-fonts-and-icons-keywords"),
            Page::Effects => tr!("page-effects-keywords"),
            Page::Taskbar => tr!("page-taskbar-keywords"),
            Page::StartMenu => tr!("page-start-menu-keywords"),
            Page::Search => tr!("page-search-keywords"),
            Page::Switcher => tr!("page-switcher-keywords"),
            Page::VirtualDesktops => tr!("page-virtual-desktops-keywords"),
            Page::WindowBehavior => tr!("page-window-behavior-keywords"),
            Page::WindowRules => tr!("page-window-rules-keywords"),
            Page::Keyboard => tr!("page-keyboard-keywords"),
            Page::Shortcuts => tr!("page-shortcuts-keywords"),
            Page::Mouse => tr!("page-mouse-keywords"),
            Page::Touchpad => tr!("page-touchpad-keywords"),
            Page::Tablet => tr!("page-tablet-keywords"),
            Page::Thunderbolt => tr!("page-thunderbolt-keywords"),
            Page::Cursor => tr!("page-cursor-keywords"),
            Page::TextKeys => tr!("page-text-keys-keywords"),
            Page::PointerAlerts => tr!("page-pointer-alerts-keywords"),
            Page::MagnifierFilters => tr!("page-magnifier-filters-keywords"),
            Page::Sound => tr!("page-sound-keywords"),
            Page::ScreenCapture => tr!("page-screen-capture-keywords"),
            Page::Notifications => tr!("page-notifications-keywords"),
            Page::Startup => tr!("page-startup-keywords"),
            Page::DefaultPrograms => tr!("page-default-programs-keywords"),
            Page::Network => tr!("page-network-keywords"),
            Page::RemoteDesktop => tr!("page-remote-desktop-keywords"),
            Page::Privacy => tr!("page-privacy-keywords"),
            Page::RegionLanguage => tr!("page-region-language-keywords"),
            Page::LoginManager => tr!("page-login-manager-keywords"),
            Page::Advanced => tr!("page-advanced-keywords"),
            Page::Backup => tr!("page-backup-keywords"),
        }
    }

    /// Each labelled control on the page as (control id, label as shown), for search and --focus.
    /// Formatted once per process, as its catalog loads once.
    pub fn terms(self) -> &'static [(&'static str, String)] {
        static TERMS: OnceLock<Vec<Vec<(&'static str, String)>>> = OnceLock::new();
        let all = TERMS.get_or_init(|| {
            Page::all()
                .map(|p| p.terms_with(&|id, args| terms::SETTINGS.tr_args(id, args)))
                .collect()
        });
        &all[self.index()]
    }

    /// [`Page::terms`] with each label formatted by `tr` from its settings message, so Settings'
    /// tests can read the labels from the catalog they draw the pages with.
    pub fn terms_with(self, tr: Lookup) -> Vec<(&'static str, String)> {
        terms::of(self, tr)
    }

    /// Matches when every word of `query` starts a word of the label, a keyword or a
    /// control label; a control's hit names the first control holding a word the page lacks.
    pub fn find(self, query: &str) -> Option<Hit> {
        self.find_among(query, self.keywords(), self.terms())
    }

    /// [`Page::find`] with `keywords` and the control labels `terms`.
    fn find_among(
        self,
        query: &str,
        keywords: &[String],
        terms: &[(&'static str, String)],
    ) -> Option<Hit> {
        let keywords: Vec<&str> = keywords.iter().map(String::as_str).collect();
        match find_by_name(query, &self.label(), &keywords) {
            Some(Hit::Keyword(_)) => return Some(Hit::Keyword(self.sole_control(query, terms))),
            Some(hit) => return Some(hit),
            None => {}
        }
        let label = self.label();
        let page: Vec<&str> = [label.as_str()]
            .into_iter()
            .chain(keywords.iter().copied())
            .collect();
        let all: Vec<&str> = page
            .iter()
            .copied()
            .chain(terms.iter().map(|(_, l)| l.as_str()))
            .collect();
        if !all_words(query, &all) {
            return None;
        }
        let rest: Vec<&str> = query
            .split_whitespace()
            .filter(|w| !page.iter().any(|h| word_starts(w, h)))
            .collect();
        terms
            .iter()
            .find(|(_, l)| rest.iter().any(|w| word_starts(w, l)))
            .map(|&(id, _)| Hit::Control(id))
    }

    /// The keyword `query` found the page by: the first holding every word the label lacks, else
    /// the first holding one; None when the label holds them all.
    pub fn keyword_for(self, query: &str) -> Option<&'static str> {
        let keywords: Vec<&'static str> = self.keywords().iter().map(String::as_str).collect();
        keyword_for(query, &self.label(), &keywords)
    }

    /// Control `id`'s label as shown, without a trailing ":" or "...".
    pub fn control_label(self, id: &str) -> Option<&'static str> {
        let (_, label) = self.terms().iter().find(|(i, _)| *i == id)?;
        Some(label.trim_end_matches("...").trim_end_matches(':'))
    }

    /// The one control in `terms` whose label holds every word of `query` the page label lacks;
    /// `None` when no control or several do ("mouse speed" names three speeds).
    fn sole_control(self, query: &str, terms: &[(&'static str, String)]) -> Option<&'static str> {
        let label = self.label();
        let rest: Vec<&str> = query
            .split_whitespace()
            .filter(|w| !word_starts(w, &label))
            .collect();
        let rest = rest.join(" ");
        let mut ids = terms
            .iter()
            .filter(|(_, l)| all_words(&rest, &[l.as_str()]))
            .map(|&(id, _)| id);
        let id = ids.next()?;
        ids.all(|other| other == id).then_some(id)
    }

    /// Its `--page` name, fixed in code so a translated label never renames it.
    pub fn slug(self) -> String {
        match self {
            Page::Appearance => "appearance",
            Page::Background => "background",
            Page::ScreenSaverLock => "screen-saver-and-lock",
            Page::Display => "display",
            Page::NightLight => "night-light",
            Page::FontsAndIcons => "fonts-and-icons",
            Page::Effects => "effects",
            Page::Taskbar => "taskbar",
            Page::StartMenu => "start-menu",
            Page::Search => "search",
            Page::Switcher => "window-switcher",
            Page::VirtualDesktops => "virtual-desktops",
            Page::WindowBehavior => "window-behavior",
            Page::WindowRules => "window-rules",
            Page::Keyboard => "keyboard",
            Page::Shortcuts => "shortcuts",
            Page::Mouse => "mouse",
            Page::Touchpad => "touchpad",
            Page::Tablet => "tablet",
            Page::Thunderbolt => "thunderbolt",
            Page::Cursor => "cursor",
            Page::TextKeys => "text-and-keys",
            Page::PointerAlerts => "pointer-and-alerts",
            Page::MagnifierFilters => "magnifier-and-filters",
            Page::Sound => "sound",
            Page::ScreenCapture => "screen-capture",
            Page::Notifications => "notifications",
            Page::Startup => "startup",
            Page::DefaultPrograms => "default-programs",
            Page::Privacy => "privacy",
            Page::RegionLanguage => "region-and-language",
            Page::Network => "airplane-and-proxy",
            Page::RemoteDesktop => "remote-desktop",
            Page::LoginManager => "login-manager",
            Page::Advanced => "advanced",
            Page::Backup => "backup",
        }
        .to_string()
    }

    /// The page `name` opens: its slug, or an old name the page went by.
    pub fn named(name: &str) -> Option<Page> {
        Page::all().find(|p| p.slug() == name).or_else(|| {
            ALIASES
                .iter()
                .find(|(old, _)| *old == name)
                .map(|&(_, p)| p)
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Program {
    pub id: &'static str,
    label: fn() -> String,
    /// The link row's text where the heading above says the rest; [`Program::row_label`].
    short_label: Option<fn() -> String>,
    /// A `program-*-keywords` message, split as [`Page::keywords`] splits a page's.
    keywords: fn() -> String,
}

impl Program {
    /// The program's name, as search and menus show it.
    pub fn label(&self) -> String {
        (self.label)()
    }

    /// The link row's text; the list adds the "...".
    pub fn row_label(&self) -> String {
        self.short_label.unwrap_or(self.label)()
    }

    /// The words a search finds the program by besides its name, lower case. Formatted once per
    /// process, as its catalog loads once.
    pub fn keywords(&self) -> &'static [String] {
        static KEYWORDS: OnceLock<Vec<Vec<String>>> = OnceLock::new();
        let all = KEYWORDS.get_or_init(|| {
            (PROGRAMS.iter())
                .map(|p| split_keywords(&(p.keywords)()))
                .collect()
        });
        let at =
            (PROGRAMS.iter().position(|p| p.id == self.id)).expect("every program is in PROGRAMS");
        &all[at]
    }

    /// `name` is the program's desktop-entry name; a program has no control hits.
    pub fn find(&self, query: &str, name: &str) -> Option<Hit> {
        let keywords: Vec<&str> = self.keywords().iter().map(String::as_str).collect();
        find_by_name(query, name, &keywords)
    }

    /// [`Page::keyword_for`], `name` its desktop-entry name.
    pub fn keyword_for(&self, query: &str, name: &str) -> Option<&'static str> {
        let keywords: Vec<&'static str> = self.keywords().iter().map(String::as_str).collect();
        keyword_for(query, name, &keywords)
    }
}

fn keyword_for<'k>(query: &str, name: &str, keywords: &[&'k str]) -> Option<&'k str> {
    let rest: Vec<&str> = (query.split_whitespace())
        .filter(|w| !word_starts(w, name))
        .collect();
    if rest.is_empty() {
        return None;
    }
    let joined = rest.join(" ");
    (keywords.iter().copied())
        .find(|k| all_words(&joined, &[k]))
        .or_else(|| (keywords.iter().copied()).find(|k| rest.iter().any(|w| word_starts(w, k))))
}

/// The keywords in a `page-*-keywords` message: comma separated, each trimmed.
pub fn split_keywords(text: &str) -> Vec<String> {
    (text.split(','))
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(String::from)
        .collect()
}

fn find_by_name(query: &str, name: &str, keywords: &[&str]) -> Option<Hit> {
    if all_words(query, &[name]) {
        return Some(Hit::Label);
    }
    let hay: Vec<&str> = [name].into_iter().chain(keywords.iter().copied()).collect();
    all_words(query, &hay).then_some(Hit::Keyword(None))
}

/// The program `id` (a desktop entry id) names.
pub fn program(id: &str) -> Option<&'static Program> {
    PROGRAMS.iter().find(|p| p.id == id)
}

/// The list's link rows in [`GROUPS`] order; a link's number is its place here.
pub fn links() -> impl Iterator<Item = &'static Program> {
    GROUPS.iter().flat_map(|(_, entries)| {
        entries.iter().filter_map(|e| match e {
            Entry::Program(id) => Some(program(id).expect("every link is in PROGRAMS")),
            Entry::Page(_) => None,
        })
    })
}

/// The Settings heading `entry` sits under and the entry's own name, for a window's crumbs:
/// `entry` is a [`PROGRAMS`] id or a page's `--page` name.
pub fn trail(entry: &str) -> Option<(Heading, String)> {
    let (label, found) = match program(entry) {
        Some(p) => (p.label(), Entry::Program(p.id)),
        None => {
            let page = named(entry)?;
            let label = match page {
                Entry::Page(p) => p.label(),
                Entry::Program(id) => program(id)?.label(),
            };
            (label, page)
        }
    };
    Some((Heading::of(found)?, label))
}

pub const PROGRAMS: &[Program] = &[
    Program {
        id: "reprise-network.desktop",
        label: || tr!("program-network"),
        short_label: Some(|| tr!("program-network-short")),
        keywords: || tr!("program-network-keywords"),
    },
    Program {
        id: "reprise-sound.desktop",
        label: || tr!("program-sound"),
        short_label: None,
        keywords: || tr!("program-sound-keywords"),
    },
    Program {
        id: "reprise-bluetooth.desktop",
        label: || tr!("program-bluetooth"),
        short_label: None,
        keywords: || tr!("program-bluetooth-keywords"),
    },
    Program {
        id: "reprise-power.desktop",
        label: || tr!("program-power"),
        short_label: None,
        keywords: || tr!("program-power-keywords"),
    },
    Program {
        id: "reprise-datetime.desktop",
        label: || tr!("program-datetime"),
        short_label: None,
        keywords: || tr!("program-datetime-keywords"),
    },
    Program {
        id: "reprise-accounts.desktop",
        label: || tr!("program-accounts"),
        short_label: None,
        keywords: || tr!("program-accounts-keywords"),
    },
    Program {
        id: "reprise-printers.desktop",
        label: || tr!("program-printers"),
        short_label: None,
        keywords: || tr!("program-printers-keywords"),
    },
    Program {
        id: "reprise-updates.desktop",
        label: || tr!("program-updates"),
        short_label: None,
        keywords: || tr!("program-updates-keywords"),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_are_lower_case_and_no_page_repeats_its_label() {
        let words = Page::all()
            .flat_map(|p| p.keywords().iter().map(move |k| (p.label(), k.as_str())))
            .chain(
                PROGRAMS
                    .iter()
                    .flat_map(|p| p.keywords().iter().map(|k| (p.label(), k.as_str()))),
            );
        let dead: Vec<(String, &str)> = words
            .inspect(|(owner, k)| assert_eq!(*k, k.to_lowercase(), "{owner}: {k}"))
            .filter(|(owner, k)| all_words(k, &[owner.as_str()]))
            .collect();
        assert_eq!(dead, [], "keywords the label already finds");
    }

    #[test]
    fn the_slugs_the_compositor_and_portal_pass_are_current() {
        for s in [
            "night-light",
            "keyboard",
            "shortcuts",
            "taskbar",
            "background",
            "text-and-keys",
        ] {
            assert_eq!(Page::named(s).map(Page::slug).as_deref(), Some(s));
        }
    }

    #[test]
    fn a_page_is_found_by_label_then_keyword_then_control_label() {
        assert_eq!(Page::NightLight.find("night"), Some(Hit::Label));
        assert_eq!(Page::FontsAndIcons.find("icons fonts"), Some(Hit::Label));
        assert_eq!(
            Page::FontsAndIcons.find("smoothing"),
            Some(Hit::Keyword(None))
        );
        assert_eq!(
            Page::FontsAndIcons.find("font smoothing"),
            Some(Hit::Keyword(None))
        );
        assert_eq!(
            Page::FontsAndIcons.find("antialias"),
            Some(Hit::Keyword(None))
        );
        assert_eq!(
            Page::DefaultPrograms.find("default browser"),
            Some(Hit::Keyword(Some("dp_browser")))
        );
        assert_eq!(
            Page::Keyboard.find("delay"),
            Some(Hit::Control("repeat_delay"))
        );
        assert_eq!(
            Page::Keyboard.find("keyboard delay"),
            Some(Hit::Control("repeat_delay")),
            "the label takes one word, a control the other"
        );
        assert_eq!(
            Page::Switcher.find("picture size"),
            Some(Hit::Control("switcher_size"))
        );
        assert_eq!(
            Page::Shortcuts.find("hotkeys"),
            Some(Hit::Keyword(None)),
            "the bindings have their own page"
        );
        assert_eq!(Page::Keyboard.find("hotkeys"), None);
        assert_eq!(
            Page::Shortcuts.find("keyboard shortcuts"),
            Some(Hit::Keyword(None))
        );
        assert_eq!(Page::Keyboard.find("keyboard shortcuts"), None);
        assert_eq!(Page::Keyboard.find("delay zzz"), None);
        assert_eq!(Page::Keyboard.find(""), None);
        assert_eq!(Page::Keyboard.find("  "), None);
    }

    #[test]
    fn the_app_permissions_list_is_found_by_what_it_holds() {
        for q in [
            "permission",
            "capture",
            "screenshot",
            "background",
            "location",
        ] {
            assert!(Page::Privacy.find(q).is_some(), "{q}");
        }
    }

    #[test]
    fn a_keyword_hit_names_the_one_control_holding_the_words_the_label_lacks() {
        assert_eq!(
            Page::Privacy.find("history"),
            Some(Hit::Keyword(Some("clipboard_history")))
        );
        assert_eq!(
            Page::Notifications.find("quiet hours"),
            Some(Hit::Keyword(Some("quiet_hours")))
        );
        assert_eq!(
            Page::Switcher.find("3d"),
            Some(Hit::Keyword(Some("switcher_flip")))
        );
        assert_eq!(Page::Switcher.find("flip"), Some(Hit::Keyword(None)));
        assert_eq!(
            Page::Mouse.find("mouse speed"),
            Some(Hit::Keyword(None)),
            "three speeds: none is the one"
        );
        assert_eq!(
            Hit::Keyword(Some("quiet_hours")).focus(),
            Some("quiet_hours")
        );
        assert_eq!(Hit::Control("repeat_delay").focus(), Some("repeat_delay"));
        assert_eq!(Hit::Label.focus(), None);
    }

    #[test]
    fn a_keyword_hit_names_the_keyword_holding_the_words_the_label_lacks() {
        assert_eq!(Page::Advanced.keyword_for("disk"), Some("low disk space"));
        assert_eq!(Page::Advanced.keyword_for("advanced"), None, "a label hit");
        assert_eq!(
            Page::FontsAndIcons.keyword_for("fonts antialias"),
            Some("antialias"),
            "the word the label lacks"
        );
        assert_eq!(
            Page::Notifications.keyword_for("quiet hours"),
            Some("quiet hours"),
            "the keyword holding both words before one holding either"
        );
        let network = program("reprise-network.desktop").unwrap();
        assert_eq!(
            network.keyword_for("wifi", "Network Connections"),
            Some("wifi")
        );
        assert_eq!(network.keyword_for("network", "Network Connections"), None);
    }

    #[test]
    fn a_control_is_found_by_its_translated_label_and_not_by_its_english_one() {
        use reprisekit::i18n::Catalog;
        let english = Catalog::english(terms::SETTINGS_EN);
        let ftl: String = terms::of(Page::NightLight, &|id, args| english.tr_args(id, args))
            .iter()
            .zip(terms::ids(Page::NightLight))
            .map(|((_, label), (_, id))| format!("{id} = {}\n", label.replace('e', "é")))
            .collect();
        let catalog = Catalog::from_texts(&[
            ("en-XA".parse().unwrap(), ftl.as_str()),
            ("en".parse().unwrap(), terms::SETTINGS_EN),
        ]);
        let pseudo = terms::of(Page::NightLight, &|id, args| catalog.tr_args(id, args));
        let sun = Some(Hit::Control("nl_sun"));
        let keywords = Page::NightLight.keywords();
        let find = |q| Page::NightLight.find_among(q, keywords, &pseudo);
        assert_eq!(find("sunsét"), sun);
        assert_eq!(find("sunset"), None);
        assert_eq!(
            Page::NightLight.find("sunset"),
            sun,
            "English draws English"
        );
    }

    #[test]
    fn a_page_is_found_by_its_translated_keyword_and_not_by_its_english_one() {
        let pseudo = split_keywords(&Page::NightLight.keywords_text().replace('e', "é"));
        let terms = Page::NightLight.terms();
        let find = |q| Page::NightLight.find_among(q, &pseudo, terms);
        assert_eq!(find("schédulé"), Some(Hit::Keyword(None)));
        assert_eq!(find("schedule"), None);
        assert_eq!(
            Page::NightLight.find("schedule"),
            Some(Hit::Keyword(None)),
            "English draws English"
        );
    }

    #[test]
    fn a_control_label_drops_its_colon_and_dots() {
        assert_eq!(Page::Keyboard.control_label("repeat_delay"), Some("Delay"));
        assert_eq!(Page::Background.control_label("browse"), Some("Browse"));
        assert_eq!(
            Page::Notifications.control_label("quiet_hours"),
            Some("Hold notifications during quiet hours")
        );
        assert_eq!(Page::Keyboard.control_label("nothing"), None);
    }

    #[test]
    fn screen_capture_is_found_by_its_formats_and_codecs() {
        for q in ["jxl", "hevc", "screen recording", "screenshots", "opus"] {
            assert!(
                matches!(Page::ScreenCapture.find(q), Some(Hit::Keyword(_))),
                "{q}"
            );
        }
        assert_eq!(Page::named("screen-capture"), Some(Page::ScreenCapture));
        assert_eq!(Page::Sound.find("screen recording"), None);
    }

    #[test]
    fn record_finds_the_shortcuts_beside_screen_capture() {
        for q in ["record", "screen recording", "record an area"] {
            assert!(
                matches!(Page::Shortcuts.find(q), Some(Hit::Keyword(_))),
                "{q}"
            );
        }
        assert!(Page::ScreenCapture.find("record").is_some());
    }

    #[test]
    fn everyday_words_for_seeing_and_typing_find_their_pages() {
        for (q, pages) in [
            ("bigger", &[Page::TextKeys, Page::MagnifierFilters][..]),
            ("accent", &[Page::Keyboard, Page::Appearance]),
            ("caret", &[Page::MagnifierFilters]),
            (
                "ease of access",
                &[Page::TextKeys, Page::PointerAlerts, Page::MagnifierFilters],
            ),
            ("onyx", &[Page::Appearance]),
            ("on-screen keyboard", &[Page::Keyboard]),
            ("make text bigger", &[Page::TextKeys, Page::Display]),
        ] {
            for p in pages {
                assert!(p.find(q).is_some(), "{q}: {}", p.label());
            }
        }
    }

    #[test]
    fn everyday_words_find_the_programs_settings_opens() {
        for (q, id) in [
            ("uninstall", "reprise-updates.desktop"),
            ("remove programs", "reprise-updates.desktop"),
            ("set the clock", "reprise-datetime.desktop"),
            ("set the time", "reprise-datetime.desktop"),
        ] {
            let p = program(id).unwrap();
            assert!(p.find(q, &p.label()).is_some(), "{q}");
        }
    }

    #[test]
    fn power_names_power_options() {
        assert_eq!(Page::named("power"), None);
        assert_eq!(
            named("power"),
            Some(Entry::Program("reprise-power.desktop"))
        );
        let labels: Vec<String> = links().map(|p| p.label()).collect();
        assert_eq!(
            labels,
            [
                "Bluetooth",
                "Printers",
                "Network Connections",
                "Power Options",
                "Date and Time",
                "User Accounts",
                "Software Updates"
            ]
        );
    }

    /// A test cannot swap the catalog (it loads once per process), so this pins the names
    /// themselves; the old label-derived ones, and `network`, still open their pages.
    #[test]
    fn page_names_are_fixed_and_the_old_ones_still_open() {
        let fixed: Vec<String> = Page::all().map(Page::slug).collect();
        assert_eq!(
            fixed,
            [
                "appearance",
                "background",
                "screen-saver-and-lock",
                "fonts-and-icons",
                "effects",
                "taskbar",
                "start-menu",
                "search",
                "window-switcher",
                "virtual-desktops",
                "window-behavior",
                "window-rules",
                "display",
                "night-light",
                "sound",
                "screen-capture",
                "notifications",
                "keyboard",
                "shortcuts",
                "mouse",
                "touchpad",
                "cursor",
                "tablet",
                "thunderbolt",
                "text-and-keys",
                "pointer-and-alerts",
                "magnifier-and-filters",
                "airplane-and-proxy",
                "remote-desktop",
                "startup",
                "default-programs",
                "privacy",
                "region-and-language",
                "login-manager",
                "advanced",
                "backup",
            ]
        );
        for (p, name) in Page::all().zip(&fixed) {
            assert_eq!(Page::named(name), Some(p));
        }
        assert_eq!(Page::named("network"), Some(Page::Network));
    }

    #[test]
    fn no_entry_shares_its_headings_name() {
        for (heading, entries) in GROUPS {
            let heading = heading.label();
            for e in *entries {
                let label = match e {
                    Entry::Page(p) => p.label(),
                    Entry::Program(id) => program(id).unwrap().label(),
                };
                assert_ne!(label, heading, "an entry under {heading} has its own name");
            }
        }
        assert_eq!(
            trail("network"),
            Some((Heading::Network, "Airplane and Proxy".to_string()))
        );
    }

    #[test]
    fn trail_names_the_heading_and_the_entry() {
        assert_eq!(
            trail("reprise-network.desktop"),
            Some((Heading::Network, "Network Connections".to_string()))
        );
        assert_eq!(
            trail("reprise-printers.desktop"),
            Some((Heading::Devices, "Printers".to_string()))
        );
        assert_eq!(
            trail("night-light"),
            Some((Heading::DisplaySound, "Night Light".to_string()))
        );
        assert_eq!(
            trail("power"),
            Some((Heading::System, "Power Options".to_string())),
            "an old page name of a program"
        );
        assert_eq!(trail("reprise-nothing.desktop"), None);
    }

    #[test]
    fn a_heading_opens_on_its_first_page() {
        assert_eq!(
            Heading::Network.first_page(),
            Some(Page::Network),
            "past its program"
        );
        assert_eq!(Heading::Devices.first_page(), Some(Page::Keyboard));
    }

    #[test]
    fn headings_read_back_from_their_slugs_and_label_from_fluent() {
        for (h, _) in GROUPS {
            assert_eq!(Heading::named(h.slug()), Some(*h));
        }
        assert_eq!(Heading::named("Network"), None, "a slug, not the label");
        let labels: Vec<String> = GROUPS.iter().map(|(h, _)| h.label()).collect();
        assert_eq!(
            labels,
            [
                "Personalize",
                "Taskbar and Windows",
                "Display and Sound",
                "Devices",
                "Accessibility",
                "Network",
                "System"
            ]
        );
    }

    #[test]
    fn link_rows_name_programs_in_tree_order() {
        let rows: Vec<String> = links().map(Program::row_label).collect();
        assert_eq!(rows[2], "Connections", "the Network heading says the rest");
        for (_, entries) in GROUPS {
            for e in *entries {
                if let Entry::Program(id) = e {
                    assert!(program(id).is_some(), "{id} is in PROGRAMS");
                }
            }
        }
    }

    #[test]
    fn a_program_is_found_by_its_name_then_its_keywords() {
        let power = PROGRAMS
            .iter()
            .find(|p| p.id == "reprise-power.desktop")
            .unwrap();
        assert_eq!(
            power.find("options power", "Power Options"),
            Some(Hit::Label)
        );
        assert_eq!(
            power.find("sleep", "Power Options"),
            Some(Hit::Keyword(None))
        );
        assert_eq!(
            power.find("power sleep", "Power Options"),
            Some(Hit::Keyword(None))
        );
        assert_eq!(
            power.find("hibernate", "Power Options"),
            Some(Hit::Keyword(None)),
            "a lid, button and battery action"
        );
        assert_eq!(power.find("delay", "Power Options"), None);
        assert_eq!(power.find("", "Power Options"), None);
    }
}
