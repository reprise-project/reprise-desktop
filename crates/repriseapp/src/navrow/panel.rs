//! The nav row of a window under a Settings heading: its crumbs run Control Panel ▸ the
//! heading ▸ the window, whose own crumb opens nothing.

use crate::navrow::Nav;
use repriseconf::pages::{self, Entry, GROUPS, Heading};
use reprisefs::apps::DesktopId;
use reprisekit::controls::breadcrumb::Crumb;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::propsheet::RowMenu;
use reprisekit::tr;
use std::ffi::OsString;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Settings,
    Heading(Heading),
    Page(pages::Page),
    /// A program by its desktop entry id.
    Program(&'static str),
}

impl Target {
    /// `None` for `me` itself, the asking window's desktop entry id.
    pub fn argv(&self, me: &str) -> Option<Vec<OsString>> {
        let settings = |page: Option<&str>| {
            let mut argv: Vec<OsString> = vec!["reprise-settings".into()];
            if let Some(p) = page {
                argv.extend(["--page".into(), p.into()]);
            }
            argv
        };
        match self {
            Target::Settings => Some(settings(None)),
            Target::Heading(h) => Some(settings(h.first_page().map(|p| p.name()))),
            Target::Page(p) => Some(settings(Some(p.name()))),
            Target::Program(id) if *id == me => None,
            Target::Program(id) => DesktopId::from_file_name(id).map(|d| vec![d.stem().into()]),
        }
    }
}

/// A menu row and what it starts.
pub type Row = (MenuItem, Option<Vec<OsString>>);

fn entry_target(e: &Entry) -> Target {
    match e {
        Entry::Page(p) => Target::Page(*p),
        Entry::Program(id) => Target::Program(id),
    }
}

pub fn root() -> String {
    tr!("navrow-control-panel")
}

/// `me`'s crumbs, the text its address edits from and its own name; `None` for an id under no
/// heading.
pub fn crumbs(me: &str) -> Option<(Vec<Crumb>, String, String)> {
    let (heading, label) = pages::trail(me)?;
    let root = tr!("navrow-control-panel");
    let heading_label = heading.label();
    let crumbs =
        [&root, &heading_label, &label].map(|l| Crumb { label: l.clone(), inert: false }).into();
    let text = format!("{root}\\{heading_label}\\{label}");
    Some((crumbs, text, label))
}

/// False for an id under no heading.
pub fn set_place(nav: &mut Nav, me: &str) -> bool {
    let Some((crumbs, text, label)) = crumbs(me) else {
        return false;
    };
    nav.set_place(crumbs, &text, &label);
    nav.row.crumbs.leaf = true;
    (nav.row.buttons.can_back, nav.row.buttons.can_forward) = (false, false);
    true
}

/// What crumb `i` of `me`'s row starts.
pub fn crumb(me: &str, i: usize) -> Option<Vec<OsString>> {
    match i {
        0 => Target::Settings.argv(me),
        1 => Target::Heading(pages::trail(me)?.0).argv(me),
        _ => None,
    }
}

/// The rows of a menu of `me`'s row, each with what it starts; `folded` holds «'s crumbs and
/// their places in the row.
pub fn menu(me: &str, m: RowMenu, folded: Vec<(String, usize)>) -> Vec<Row> {
    match m {
        RowMenu::Chevron(i) => chevron(me, i),
        RowMenu::Folded => {
            folded.iter().map(|(label, i)| (MenuItem::entry(label), crumb(me, *i))).collect()
        }
        RowMenu::Recent => Vec::new(),
    }
}

fn chevron(me: &str, i: usize) -> Vec<Row> {
    let row = |label: &str, t: Target| {
        let argv = t.argv(me);
        (MenuItem::entry(label).checked(argv.is_none()), argv)
    };
    match i {
        0 => GROUPS.iter().map(|(h, _)| row(&h.label(), Target::Heading(*h))).collect(),
        1 => {
            let Some((heading, _)) = pages::trail(me) else {
                return Vec::new();
            };
            let Some((_, rows)) = GROUPS.iter().find(|(h, _)| *h == heading) else {
                return Vec::new();
            };
            (rows.iter())
                .map(|e| {
                    let label = match e {
                        Entry::Page(p) => p.label(),
                        Entry::Program(id) => {
                            pages::program(id).map_or(String::new(), |p| p.label())
                        }
                    };
                    row(&label, entry_target(e))
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// What text typed into an address does.
#[derive(Debug, PartialEq)]
pub enum Opened {
    Spawn(Vec<OsString>),
    /// It names nothing.
    NotFound(String),
    /// It is blank, or the window itself.
    Nothing,
}

/// `text` typed into `me`'s address.
pub fn go(me: &str, text: String) -> Opened {
    match typed(&text) {
        Some(t) => t.argv(me).map_or(Opened::Nothing, Opened::Spawn),
        None if text.trim().is_empty() => Opened::Nothing,
        None => Opened::NotFound(text),
    }
}

pub fn not_found(typed: &str) -> String {
    tr!("navrow-not-found", typed = typed)
}

/// The place typed text names in Settings, where the name of a program is searched for.
pub fn typed_place(text: &str) -> Option<Target> {
    typed(text).filter(|t| !matches!(t, Target::Program(_)))
}

/// The page, program or heading the last `\`-separated part of `text` names, without case.
fn typed(text: &str) -> Option<Target> {
    let name = text.trim().trim_end_matches('\\').rsplit('\\').next()?.trim();
    let is = |s: &str| s.eq_ignore_ascii_case(name);
    if is(&tr!("navrow-control-panel")) {
        return Some(Target::Settings);
    }
    if let Some((h, _)) = GROUPS.iter().find(|(h, _)| is(&h.label()) || is(h.name())) {
        return Some(Target::Heading(*h));
    }
    if let Some(p) = pages::Page::all().find(|p| is(&p.label()) || is(p.name())) {
        return Some(Target::Page(p));
    }
    (pages::PROGRAMS.iter())
        .find(|p| is(&p.label()) || is(&p.row_label()))
        .map(|p| Target::Program(p.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "reprise-network.desktop";

    #[test]
    fn the_crumbs_run_control_panel_the_heading_and_the_window() {
        let (crumbs, text, label) = super::crumbs(ME).expect("under Network");
        let labels: Vec<&str> = crumbs.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["Control Panel", "Network", "Network Connections"]);
        assert_eq!(text, "Control Panel\\Network\\Network Connections");
        assert_eq!(label, "Network Connections");
        assert_eq!(super::crumbs("reprise-nothing.desktop"), None);
    }

    #[test]
    fn control_panel_and_a_heading_open_settings_and_the_window_itself_nothing() {
        assert_eq!(crumb(ME, 0), Some(vec!["reprise-settings".into()]));
        assert_eq!(
            crumb(ME, 1),
            Some(vec!["reprise-settings".into(), "--page".into(), "airplane-and-proxy".into()])
        );
        assert_eq!(crumb(ME, 2), None, "this window is already open");
    }

    #[test]
    fn the_chevrons_list_the_headings_and_the_headings_rows() {
        let labels = |rows: Vec<Row>| -> Vec<String> {
            (rows.into_iter())
                .map(|(m, _)| match m {
                    MenuItem::Entry { label, .. } => label,
                    _ => String::new(),
                })
                .collect()
        };
        let heads = labels(chevron(ME, 0));
        assert_eq!(heads.first().map(String::as_str), Some("Personalize"));
        assert_eq!(heads.len(), GROUPS.len());
        let rows = chevron(ME, 1);
        let own = rows.first().expect("the window's own row");
        assert_eq!(own.1, None, "the window's own row opens nothing");
        assert_eq!(labels(rows), ["Network Connections", "Airplane and Proxy", "Remote Desktop"]);
    }

    #[test]
    fn the_windows_own_crumb_is_a_leaf() {
        let mut nav = Nav::default();
        assert!(set_place(&mut nav, ME));
        assert!(nav.row.crumbs.leaf, "no chevron follows Network Connections");
    }

    #[test]
    fn a_typed_page_or_program_name_opens_it_and_anything_else_nothing() {
        assert_eq!(typed("night light"), Some(Target::Page(pages::Page::NightLight)));
        assert_eq!(
            typed("Control Panel\\Devices\\Printers"),
            Some(Target::Program("reprise-printers.desktop"))
        );
        assert_eq!(typed("devices"), Some(Target::Heading(Heading::Devices)));
        assert_eq!(typed("/etc"), None);
    }

    #[test]
    fn a_typed_address_starts_what_it_names_and_anything_else_is_not_found() {
        let printers = vec!["reprise-printers".into()];
        assert_eq!(go(ME, "Printers".into()), Opened::Spawn(printers));
        assert_eq!(typed_place("Printers"), None, "Settings searches for it instead");
        assert!(matches!(go(ME, "Control Panel\\Devices\\".into()), Opened::Spawn(_)));
        assert_eq!(go(ME, "Network Connections".into()), Opened::Nothing, "this window");
        assert_eq!(go(ME, "  ".into()), Opened::Nothing);
        for unknown in ["Netwrk Conections", "program:reprise-printers.desktop"] {
            assert_eq!(go(ME, unknown.into()), Opened::NotFound(unknown.into()));
        }
        assert_eq!(not_found("zzz"), "Cannot find 'zzz'. Check the spelling and try again.");
    }
}
