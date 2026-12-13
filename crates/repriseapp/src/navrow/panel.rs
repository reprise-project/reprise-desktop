//! The nav row of a window under a Settings heading: its crumbs run Control Panel ▸ the
//! heading ▸ the window. Control Panel opens Settings, a heading opens Settings on its first
//! page; Control Panel's chevron lists the headings and a heading's lists its rows, each opening
//! as its crumb would. The window's own crumb and row open nothing: it is already open.
//!
//! A crumb's target is a [`Target`] written as text, which [`Target::parse`] reads back.

use crate::navrow::Nav;
use repriseconf::pages::{self, Entry, GROUPS, Heading};
use reprisefs::apps::DesktopId;
use reprisekit::controls::breadcrumb::Crumb;
use reprisekit::controls::menu::MenuItem;
use reprisekit::tr;
use std::ffi::OsString;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Settings on its first page.
    Settings,
    Heading(Heading),
    Page(pages::Page),
    /// A program by its desktop entry id.
    Program(&'static str),
}

impl Target {
    /// The target as a crumb carries it, which [`Target::parse`] reads back.
    pub fn text(&self) -> String {
        match self {
            Target::Settings => "settings".into(),
            Target::Heading(h) => format!("heading:{}", h.slug()),
            Target::Page(p) => format!("page:{}", p.slug()),
            Target::Program(id) => format!("program:{id}"),
        }
    }

    pub fn parse(text: &str) -> Option<Target> {
        if text == "settings" {
            return Some(Target::Settings);
        }
        let (kind, rest) = text.split_once(':')?;
        match kind {
            "heading" => Heading::named(rest).map(Target::Heading),
            "page" => pages::Page::named(rest).map(Target::Page),
            "program" => pages::program(rest).map(|p| Target::Program(p.id)),
            _ => None,
        }
    }

    /// The command line that opens it from window `me` (a desktop entry id); `None` for `me`
    /// itself.
    pub fn argv(&self, me: &str) -> Option<Vec<OsString>> {
        let settings = |page: Option<String>| {
            let mut argv: Vec<OsString> = vec!["reprise-settings".into()];
            if let Some(p) = page {
                argv.extend(["--page".into(), p.into()]);
            }
            argv
        };
        match self {
            Target::Settings => Some(settings(None)),
            Target::Heading(h) => Some(settings(h.first_page().map(|p| p.slug()))),
            Target::Page(p) => Some(settings(Some(p.slug()))),
            Target::Program(id) if *id == me => None,
            Target::Program(id) => DesktopId::from_file_name(id).map(|d| vec![d.stem().into()]),
        }
    }
}

fn entry_target(e: &Entry) -> Target {
    match e {
        Entry::Page(p) => Target::Page(*p),
        Entry::Program(id) => Target::Program(id),
    }
}

/// The root crumb's name, which [`typed`] also takes as the root.
pub fn root() -> String {
    tr!("navrow-control-panel")
}

/// `me`'s crumbs, the text its address edits from and its own name; `None` for a desktop entry
/// id under no heading.
pub fn crumbs(me: &str) -> Option<(Vec<Crumb>, String, String)> {
    let (heading, label) = pages::trail(me)?;
    let root = tr!("navrow-control-panel");
    let heading_label = heading.label();
    let program = pages::program(me).map(|p| Target::Program(p.id));
    let crumb = |label: &str, t: Target| Crumb {
        label: label.to_string(),
        target: t.text(),
    };
    let own = program.unwrap_or(Target::Settings);
    let crumbs = vec![
        crumb(&root, Target::Settings),
        crumb(&heading_label, Target::Heading(heading)),
        crumb(&label, own),
    ];
    let text = format!("{root}\\{heading_label}\\{label}");
    Some((crumbs, text, label))
}

/// Shows `me`'s crumbs on `nav`, Back and Forward greyed; false for an id under no heading. The
/// window's own crumb is a [`leaf`](reprisekit::controls::breadcrumb::Breadcrumb::leaf).
pub fn set_place(nav: &mut Nav, me: &str) -> bool {
    let Some((crumbs, text, label)) = crumbs(me) else {
        return false;
    };
    nav.set_place(crumbs, &text, &label);
    nav.row.crumbs.leaf = true;
    (nav.row.buttons.can_back, nav.row.buttons.can_forward) = (false, false);
    true
}

/// The rows of the chevron after crumb `i`: the headings after Control Panel, the heading's
/// rows after it. The window's own crumb is a leaf, with no chevron.
pub fn chevron(me: &str, i: usize) -> Vec<(MenuItem, Option<String>)> {
    let row = |label: &str, t: Target| {
        let live = t.argv(me).is_some();
        let item = MenuItem::entry(label).checked(!live);
        (item, live.then(|| t.text()))
    };
    match i {
        0 => GROUPS
            .iter()
            .map(|(h, _)| row(&h.label(), Target::Heading(*h)))
            .collect(),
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

/// Whether the address's text `text` names nothing: no crumb target, no name [`typed`] knows.
/// Blank text is no address.
pub fn unknown(text: &str) -> bool {
    !text.trim().is_empty() && Target::parse(text).is_none() && typed(text).is_none()
}

/// What a window says of an [`unknown`] address `typed`.
pub fn not_found(typed: &str) -> String {
    tr!("navrow-not-found", typed = typed)
}

/// [`typed`] without the programs: typed text opens a place, never starts a program.
pub fn typed_place(text: &str) -> Option<Target> {
    typed(text).filter(|t| !matches!(t, Target::Program(_)))
}

/// What a crumb's target or the typed address opens: a place, never a program. A row carries
/// both as one text, so a typed `program:` target is unknown text; menu rows use
/// [`Target::parse`].
pub fn row_place(text: &str) -> Option<Target> {
    (Target::parse(text).filter(|t| !matches!(t, Target::Program(_)))).or_else(|| typed_place(text))
}

/// [`row_place`] that also starts a program the typed address names, as the folder windows'
/// address does. A `program:` target is the window's own crumb and starts nothing.
pub fn row_target(text: &str) -> Option<Target> {
    match Target::parse(text) {
        Some(t) => Some(t).filter(|t| !matches!(t, Target::Program(_))),
        None => typed(text),
    }
}

/// What text typed into the address names: its last `\`-separated part, matched without case
/// to a page's or a program's name, a heading or Control Panel. None for text that names none of
/// them, which the window answers with [`not_found`]'s box ([`unknown`]).
pub fn typed(text: &str) -> Option<Target> {
    let name = text
        .trim()
        .trim_end_matches('\\')
        .rsplit('\\')
        .next()?
        .trim();
    let is = |s: &str| s.eq_ignore_ascii_case(name);
    if is(&tr!("navrow-control-panel")) {
        return Some(Target::Settings);
    }
    if let Some((h, _)) = GROUPS.iter().find(|(h, _)| is(&h.label()) || is(h.slug())) {
        return Some(Target::Heading(*h));
    }
    if let Some(p) = pages::Page::all().find(|p| is(&p.label()) || is(&p.slug())) {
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
        let (crumbs, ..) = super::crumbs(ME).expect("under Network");
        let argv = |i: usize| Target::parse(&crumbs[i].target).and_then(|t| t.argv(ME));
        assert_eq!(argv(0), Some(vec!["reprise-settings".into()]));
        assert_eq!(
            argv(1),
            Some(vec![
                "reprise-settings".into(),
                "--page".into(),
                "airplane-and-proxy".into()
            ])
        );
        assert_eq!(argv(2), None, "this window is already open");
    }

    #[test]
    fn a_row_opens_places_and_never_a_program() {
        assert_eq!(
            row_place("heading:system"),
            Some(Target::Heading(Heading::System))
        );
        assert_eq!(
            row_place("Network"),
            Some(Target::Heading(Heading::Network))
        );
        assert_eq!(row_place(&format!("program:{ME}")), None);
        assert_eq!(
            Target::parse(&format!("program:{ME}")),
            Some(Target::Program(ME)),
            "a menu row still starts it"
        );
    }

    #[test]
    fn the_chevrons_list_the_headings_and_the_headings_rows() {
        let labels = |rows: Vec<(MenuItem, Option<String>)>| -> Vec<String> {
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
        assert_eq!(
            labels(rows),
            [
                "Network Connections",
                "Airplane and Proxy",
                "Remote Desktop"
            ]
        );
    }

    #[test]
    fn the_windows_own_crumb_is_a_leaf() {
        let mut nav = Nav::default();
        assert!(set_place(&mut nav, ME));
        assert!(
            nav.row.crumbs.leaf,
            "no chevron follows Network Connections"
        );
    }

    #[test]
    fn a_typed_page_or_program_name_opens_it_and_anything_else_nothing() {
        assert_eq!(
            typed("night light"),
            Some(Target::Page(pages::Page::NightLight))
        );
        assert_eq!(
            typed("Control Panel\\Devices\\Printers"),
            Some(Target::Program("reprise-printers.desktop"))
        );
        assert_eq!(typed("devices"), Some(Target::Heading(Heading::Devices)));
        assert_eq!(typed("/etc"), None);
    }

    #[test]
    fn text_that_names_nothing_is_unknown_and_the_box_names_it() {
        assert!(unknown("Netwrk Conections"));
        assert!(unknown("Control Panel\\Nowhere"));
        let known = [
            "printers",
            "heading:system",
            "Control Panel",
            "Control Panel\\Devices\\",
            "  ",
        ];
        for known in known {
            assert!(!unknown(known), "{known:?}");
        }
        assert_eq!(
            not_found("zzz"),
            "Cannot find 'zzz'. Check the spelling and try again."
        );
    }

    #[test]
    fn a_sheet_row_starts_a_typed_program_but_not_a_program_target() {
        let printers = Some(Target::Program("reprise-printers.desktop"));
        assert_eq!(row_target("Printers"), printers);
        assert_eq!(row_target("program:reprise-printers.desktop"), None);
        assert_eq!(
            row_target("heading:system"),
            Some(Target::Heading(Heading::System))
        );
        assert_eq!(
            row_place("Printers"),
            None,
            "Settings searches for it instead"
        );
    }

    #[test]
    fn a_program_target_runs_its_desktop_entry_stem() {
        assert_eq!(
            Target::Program("reprise-printers.desktop").argv(ME),
            Some(vec!["reprise-printers".into()])
        );
    }
}
