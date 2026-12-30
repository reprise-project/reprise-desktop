//! The window (system) menu: Alt+Space, the caption icon, a right click of the title bar or taskbar
//! button. Row logic only; the compositor opens it and acts on the picked row.

use crate::menuview::Rows;
use crate::startmenu::{MenuGlyph, MenuItem};
use crate::text::escape_mnemonic;
use reprisekit::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowMenuRow {
    Restore,
    Move,
    Size,
    Minimize,
    Maximize,
    /// Rolls the window up to its caption, or back down.
    Shade,
    AlwaysOnTop,
    /// Writes or removes the window rule that opens the program's windows where this one is.
    OpenHere,
    /// Opens or closes the window's mini view (`miniview`).
    MiniView,
    AllDesktops,
    MoveToMenu,
    MoveTo(usize),
    ScreenMenu,
    /// Carries the window to the output at this index of the scene's outputs.
    MoveToScreen(usize),
    TabsOfMenu,
    TabsOf(crate::window::WindowId),
    LeaveTabs,
    Close,
    RecentMenu,
}

impl WindowMenuRow {
    pub fn opens_submenu(self) -> bool {
        matches!(self, Self::MoveToMenu | Self::ScreenMenu | Self::TabsOfMenu | Self::RecentMenu)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabRows {
    /// Another window could take this one as a tab: Add to Tabs of opens a submenu of them.
    pub targets: bool,
    pub grouped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenHereState {
    /// A dialog: no row.
    Absent,
    /// No app id a rule could match.
    Greyed,
    Off,
    /// A rule Always Open Here wrote matches the program.
    On,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowMenuState {
    pub maximized: bool,
    pub minimized: bool,
    /// Snapped into a zone: Restore gives back its size from before the snap.
    pub snapped: bool,
    /// Opened from the taskbar button: the bold default row is Maximize (or Restore), not Close.
    pub from_taskbar: bool,
    /// The title bar has Minimize (`Window::can_minimize`); a dialog without it greys Restore,
    /// Size, Minimize and Maximize regardless of state.
    pub can_minimize: bool,
    /// A fixed-size window greys out Size and Maximize.
    pub resizable: bool,
    /// Always on Top is checked. A window without Minimize shows its owner's state greyed.
    pub on_top: bool,
    pub open_here: OpenHereState,
    /// Mini View is checked: the window has one open.
    pub mini: bool,
    /// The window can have one (`miniview::offered`); else Mini View is greyed but to
    /// close an open one.
    pub mini_view: bool,
    pub desktops: usize,
    /// Show on All Desktops is checked and Move to Desktop greyed.
    pub sticky: bool,
    /// The outputs a window can be carried to; Move to Screen shows with two or more.
    pub screens: usize,
    /// The tab group rows, after the desktop rows; None for a window that cannot be a tab.
    pub tabs: Option<TabRows>,
    /// Whether it is rolled up, for the row after Maximize; None for one that cannot roll up.
    pub shade: Option<bool>,
}

pub fn window_menu(state: WindowMenuState, close_keys: Option<&str>) -> Rows<WindowMenuRow> {
    use WindowMenuRow::*;
    let normal = !state.maximized && !state.minimized;
    let can = state.can_minimize;
    let default = if !state.from_taskbar {
        Close
    } else if normal {
        Maximize
    } else {
        Restore
    };
    let mut rows = Vec::new();
    let mut add = |row: WindowMenuRow, label: String, enabled: bool| {
        if matches!(row, AlwaysOnTop | Close) {
            rows.push((MenuItem::Separator, None));
        }
        let mut item = MenuItem::item(&label)
            .enabled(enabled)
            .submenu(row.opens_submenu())
            .bold(row == default)
            .shortcut(close_keys.filter(|_| row == Close).map(str::to_string))
            .glyph(match row {
                Restore => Some(MenuGlyph::Restore),
                Minimize => Some(MenuGlyph::Minimize),
                Maximize => Some(MenuGlyph::Maximize),
                Close => Some(MenuGlyph::Close),
                _ => None,
            });
        match row {
            AlwaysOnTop => item.set_checked(state.on_top),
            OpenHere => item.set_checked(state.open_here == OpenHereState::On),
            MiniView => item.set_checked(state.mini),
            AllDesktops => item.set_checked(state.sticky),
            _ => {}
        }
        rows.push((item, Some(row)));
    };
    add(Restore, tr!("start-win-restore"), (!normal || state.snapped) && can);
    add(Move, tr!("start-win-move"), normal);
    let sizes = normal && state.resizable && can && state.shade != Some(true);
    add(Size, tr!("start-win-size"), sizes);
    add(Minimize, tr!("start-win-minimize"), !state.minimized && can);
    add(Maximize, tr!("start-win-maximize"), !state.maximized && can && state.resizable);
    match state.shade {
        Some(true) => add(Shade, tr!("start-win-roll-down"), true),
        Some(false) => add(Shade, tr!("start-win-roll-up"), normal),
        None => {}
    }
    add(AlwaysOnTop, tr!("start-win-always-on-top"), can);
    if state.open_here != OpenHereState::Absent {
        let enabled = state.open_here != OpenHereState::Greyed;
        add(OpenHere, tr!("start-win-open-here"), enabled);
    }
    add(MiniView, tr!("start-win-mini-view"), state.mini_view || state.mini);
    if state.desktops > 1 {
        add(AllDesktops, tr!("start-win-all-desktops"), can);
        add(MoveToMenu, tr!("start-win-move-to-desktop"), can && !state.sticky);
    }
    if state.screens > 1 {
        add(ScreenMenu, tr!("start-win-move-to-screen"), true);
    }
    if let Some(t) = state.tabs {
        add(TabsOfMenu, tr!("start-win-add-to-tabs"), t.targets);
        add(LeaveTabs, tr!("start-win-leave-tabs"), t.grouped);
    }
    add(Close, tr!("start-win-close"), true);
    rows
}

/// With the submenu of the program's recent files on top.
pub fn with_recent(mut rows: Rows<WindowMenuRow>) -> Rows<WindowMenuRow> {
    let recent = MenuItem::item(&recent_files()).submenu(true);
    rows.splice(0..0, [(recent, Some(WindowMenuRow::RecentMenu)), (MenuItem::Separator, None)]);
    rows
}

pub fn recent_files() -> String {
    tr!("start-win-recent-files")
}

/// The Move to Desktop submenu of windows on desktop `own`: every other of
/// the `count` desktops by its name in `names`, each doing `row(n)`. Shared with the jump list.
pub fn move_to_menu<R>(
    count: usize,
    own: usize,
    names: &[String],
    row: impl Fn(usize) -> R,
) -> Rows<R> {
    (0..count)
        .filter(|&n| n != own)
        .map(|n| {
            let named = names.get(n).is_some_and(|s| !s.trim().is_empty());
            let item = if named {
                MenuItem::entry(crate::config::desktop_name(names, n))
            } else {
                let number = (n + 1).to_string();
                let label = if n < 9 {
                    tr!("start-win-desktop-keyed", number = number)
                } else {
                    tr!("start-win-desktop", number = number)
                };
                MenuItem::item(&label)
            };
            (item, Some(row(n)))
        })
        .collect()
}

/// `screens`: each output's index in the scene's outputs, its display number as Display settings
/// and Identify count it, if it has one, and its label.
pub fn move_to_screen_menu(screens: Vec<(usize, Option<usize>, String)>) -> Rows<WindowMenuRow> {
    screens
        .into_iter()
        .map(|(i, number, label)| {
            let name = escape_mnemonic(&label);
            let label = match number {
                Some(n @ 1..=9) => {
                    tr!("start-win-screen-keyed", number = n.to_string(), name = name)
                }
                Some(n) => tr!("start-win-screen", number = n.to_string(), name = name),
                None => name,
            };
            (MenuItem::item(&label), Some(WindowMenuRow::MoveToScreen(i)))
        })
        .collect()
}

pub fn short_title(title: String) -> String {
    reprisekit::elide::cut_to(&title, 51).into()
}

/// A row per window in `targets`, titled ([`short_title`]) with its icon, each joining that window's group.
pub fn tabs_of_menu(
    targets: Vec<(crate::window::WindowId, String, Option<crate::raster::Canvas>)>,
) -> Rows<WindowMenuRow> {
    targets
        .into_iter()
        .map(|(w, title, icon)| {
            (MenuItem::entry(short_title(title)).icon(icon), Some(WindowMenuRow::TabsOf(w)))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::menuview::split;

    /// A resizable window, its menu from the caption.
    pub(crate) const PLAIN: WindowMenuState = WindowMenuState {
        maximized: false,
        minimized: false,
        snapped: false,
        from_taskbar: false,
        can_minimize: true,
        resizable: true,
        on_top: false,
        open_here: OpenHereState::Absent,
        mini: false,
        mini_view: true,
        desktops: 1,
        screens: 1,
        sticky: false,
        tabs: None,
        shade: None,
    };

    fn row(items: &[MenuItem], i: usize) -> (&str, bool, bool) {
        match &items[i] {
            MenuItem::Entry { label, enabled, bold, .. } => (label, *enabled, *bold),
            MenuItem::Separator | MenuItem::Heading(_) => ("-", false, false),
        }
    }

    #[test]
    fn normal_window_from_caption_defaults_to_close() {
        let st = PLAIN;
        let (items, actions) = split(window_menu(st, Some("Alt+F4")));
        assert_eq!(items.len(), 10);
        assert_eq!(actions[5], None);
        assert_eq!(actions[8], None);
        assert_eq!(row(&items, 0), ("Restore", false, false));
        let (snapped, _) = split(window_menu(WindowMenuState { snapped: true, ..st }, None));
        assert_eq!(row(&snapped, 0), ("Restore", true, false), "a snapped window restores");
        assert_eq!(row(&items, 1), ("Move", true, false));
        assert_eq!(row(&items, 2), ("Size", true, false));
        assert_eq!(row(&items, 3), ("Minimize", true, false));
        assert_eq!(row(&items, 4), ("Maximize", true, false));
        assert_eq!(row(&items, 9), ("Close", true, true));
        assert_eq!(row(&items, 6), ("Always on Top", true, false));
        assert_eq!(actions[6], Some(WindowMenuRow::AlwaysOnTop));
        assert_eq!(row(&items, 7), ("Mini View", true, false));
        assert_eq!(actions[7], Some(WindowMenuRow::MiniView));
        let (with_mini, _) = split(window_menu(WindowMenuState { mini: true, ..st }, None));
        assert!(matches!(&with_mini[7], MenuItem::Entry { checked: true, .. }));
        let (on_top, _) = split(window_menu(WindowMenuState { on_top: true, ..st }, None));
        assert!(matches!(&on_top[6], MenuItem::Entry { checked: true, enabled: true, .. }));
        assert!(matches!(&items[6], MenuItem::Entry { checked: false, mnemonic: Some(10), .. }));
        assert!(matches!(
            &items[9],
            MenuItem::Entry { shortcut: Some(s), mnemonic: Some(0), .. } if s == "Alt+F4"
        ));
        assert_eq!(actions[9], Some(WindowMenuRow::Close));
    }

    #[test]
    fn a_window_that_fills_or_hides_or_has_one_size_greys_its_rows() {
        let taskbar = WindowMenuState { from_taskbar: true, ..PLAIN };
        for (st, want) in [
            (
                WindowMenuState { maximized: true, ..taskbar },
                &[
                    (0, ("Restore", true, true)),
                    (1, ("Move", false, false)),
                    (2, ("Size", false, false)),
                    (3, ("Minimize", true, false)),
                    (4, ("Maximize", false, false)),
                    (9, ("Close", true, false)),
                ][..],
            ),
            (
                WindowMenuState { minimized: true, ..taskbar },
                &[
                    (0, ("Restore", true, true)),
                    (3, ("Minimize", false, false)),
                    (4, ("Maximize", true, false)),
                ],
            ),
            (
                WindowMenuState { resizable: false, ..PLAIN },
                &[
                    (1, ("Move", true, false)),
                    (2, ("Size", false, false)),
                    (4, ("Maximize", false, false)),
                    (9, ("Close", true, true)),
                ],
            ),
        ] {
            let (items, _) = split(window_menu(st, None));
            for &(i, w) in want {
                assert_eq!(row(&items, i), w, "{st:?}");
            }
        }
    }

    #[test]
    fn a_dialog_menu_offers_move_and_close_only() {
        let st = WindowMenuState { can_minimize: false, resizable: false, ..PLAIN };
        let (items, _) = split(window_menu(st, Some("Alt+F4")));
        assert_eq!(row(&items, 0), ("Restore", false, false));
        assert_eq!(row(&items, 1), ("Move", true, false));
        assert_eq!(row(&items, 2), ("Size", false, false));
        assert_eq!(row(&items, 3), ("Minimize", false, false));
        assert_eq!(row(&items, 4), ("Maximize", false, false));
        assert_eq!(row(&items, 6), ("Always on Top", false, false));
        assert_eq!(row(&items, 7), ("Mini View", true, false), "a dialog may have one");
        assert_eq!(row(&items, 9), ("Close", true, true));
        let modal = WindowMenuState { mini_view: false, ..st };
        let (items, _) = split(window_menu(modal, None));
        assert_eq!(row(&items, 7), ("Mini View", false, false), "a modal prompt may not");
        let (items, _) = split(window_menu(WindowMenuState { mini: true, ..modal }, None));
        assert_eq!(row(&items, 7), ("Mini View", true, false), "one open still closes");
    }

    #[test]
    fn always_open_here_follows_always_on_top_checked_greyed_or_absent() {
        let st = WindowMenuState { open_here: OpenHereState::Off, ..PLAIN };
        let checked =
            |items: &[MenuItem]| matches!(&items[7], MenuItem::Entry { checked: true, .. });
        let (items, actions) = split(window_menu(st, None));
        assert_eq!(items.len(), 11);
        assert_eq!(row(&items, 6), ("Always on Top", true, false));
        assert_eq!(row(&items, 7), ("Always Open Here", true, false));
        assert_eq!(actions[7], Some(WindowMenuRow::OpenHere));
        assert_eq!(row(&items, 8), ("Mini View", true, false));
        assert!(!checked(&items));
        assert!(matches!(&items[7], MenuItem::Entry { mnemonic: Some(7), .. }));
        let on = WindowMenuState { open_here: OpenHereState::On, ..st };
        assert!(checked(&split(window_menu(on, None)).0));
        let greyed = WindowMenuState { open_here: OpenHereState::Greyed, ..st };
        assert_eq!(row(&split(window_menu(greyed, None)).0, 7), ("Always Open Here", false, false));
        let dialog = WindowMenuState { open_here: OpenHereState::Absent, ..st };
        let (items, actions) = split(window_menu(dialog, None));
        assert_eq!(items.len(), 10);
        assert!(!actions.contains(&Some(WindowMenuRow::OpenHere)));
    }

    #[test]
    fn several_desktops_add_the_desktop_rows_after_always_on_top() {
        let st = WindowMenuState { desktops: 4, ..PLAIN };
        let (items, actions) = split(window_menu(st, Some("Alt+F4")));
        assert_eq!(items.len(), 12);
        assert_eq!(row(&items, 6), ("Always on Top", true, false));
        assert_eq!(row(&items, 8), ("Show on All Desktops", true, false));
        assert_eq!(row(&items, 9), ("Move to Desktop", true, false));
        assert_eq!(actions[8], Some(WindowMenuRow::AllDesktops));
        assert_eq!(actions[9], Some(WindowMenuRow::MoveToMenu));
        assert!(matches!(
            &items[9],
            MenuItem::Entry { submenu: true, checked: false, mnemonic: Some(8), .. }
        ));
        assert_eq!(actions[10], None);
        assert_eq!(row(&items, 11), ("Close", true, true));
        let (items, _) = split(window_menu(WindowMenuState { sticky: true, ..st }, None));
        assert!(matches!(&items[8], MenuItem::Entry { checked: true, .. }));
        assert_eq!(row(&items, 9), ("Move to Desktop", false, false));
        let (items, _) = split(window_menu(WindowMenuState { can_minimize: false, ..st }, None));
        assert_eq!(row(&items, 8), ("Show on All Desktops", false, false));
        assert_eq!(row(&items, 9), ("Move to Desktop", false, false));
    }

    #[test]
    fn two_screens_add_move_to_screen_after_the_desktop_rows() {
        let st = WindowMenuState { desktops: 4, screens: 2, ..PLAIN };
        let (items, actions) = split(window_menu(st, None));
        assert_eq!(row(&items, 9), ("Move to Desktop", true, false));
        assert_eq!(row(&items, 10), ("Move to Screen", true, false));
        assert_eq!(actions[10], Some(WindowMenuRow::ScreenMenu));
        assert!(matches!(&items[10], MenuItem::Entry { submenu: true, mnemonic: Some(11), .. }));
        let (one, _) = split(window_menu(WindowMenuState { screens: 1, ..st }, None));
        assert_eq!(one.len(), items.len() - 1, "one screen: no Move to Screen row");
        let (items, rows) = split(move_to_screen_menu(vec![
            (0, Some(1), "DELL U2415".into()),
            (2, Some(12), "R&D".into()),
            (3, None, "HDMI-A-1".into()),
        ]));
        assert_eq!(row(&items, 0), ("1. DELL U2415", true, false));
        assert_eq!(row(&items, 1), ("12. R&D", true, false));
        assert_eq!(row(&items, 2), ("HDMI-A-1", true, false));
        let keys: Vec<_> = (items.iter())
            .map(|i| match i {
                MenuItem::Entry { mnemonic, .. } => *mnemonic,
                _ => None,
            })
            .collect();
        assert_eq!(keys, [Some(0), None, None], "a one-digit number is the access key");
        assert_eq!(
            rows,
            [
                Some(WindowMenuRow::MoveToScreen(0)),
                Some(WindowMenuRow::MoveToScreen(2)),
                Some(WindowMenuRow::MoveToScreen(3))
            ]
        );
    }

    #[test]
    fn a_window_that_takes_tabs_gets_the_tab_rows_before_close() {
        let st = WindowMenuState { tabs: Some(TabRows { targets: true, grouped: false }), ..PLAIN };
        let (items, actions) = split(window_menu(st, None));
        assert_eq!(items.len(), 12);
        assert_eq!(row(&items, 6), ("Always on Top", true, false));
        assert_eq!(row(&items, 8), ("Add to Tabs of", true, false));
        assert_eq!(row(&items, 9), ("Remove from Tab Group", false, false));
        assert_eq!(actions[8], Some(WindowMenuRow::TabsOfMenu));
        assert_eq!(actions[9], Some(WindowMenuRow::LeaveTabs));
        assert!(matches!(&items[8], MenuItem::Entry { submenu: true, mnemonic: Some(9), .. }));
        assert!(matches!(&items[9], MenuItem::Entry { mnemonic: Some(16), .. }));
        assert_eq!(row(&items, 11).0, "Close");
        let tabs = Some(TabRows { targets: false, grouped: true });
        let (items, _) = split(window_menu(WindowMenuState { tabs, ..st }, None));
        assert_eq!(row(&items, 8), ("Add to Tabs of", false, false));
        assert_eq!(row(&items, 9), ("Remove from Tab Group", true, false));
    }

    #[test]
    fn tabs_of_lists_each_window_by_its_title() {
        let (a, b) = (crate::window::WindowId::next(), crate::window::WindowId::next());
        let long = "x".repeat(60);
        let (items, rows) = split(tabs_of_menu(vec![(a, "Notes".into(), None), (b, long, None)]));
        assert_eq!(row(&items, 0).0, "Notes");
        assert_eq!(row(&items, 1).0, format!("{}...", "x".repeat(48)));
        assert_eq!(rows, [Some(WindowMenuRow::TabsOf(a)), Some(WindowMenuRow::TabsOf(b))]);
    }

    #[test]
    fn move_to_desktop_lists_the_other_desktops() {
        let (items, rows) = split(move_to_menu(4, 1, &[], WindowMenuRow::MoveTo));
        let labels: Vec<&str> = (0..items.len()).map(|i| row(&items, i).0).collect();
        assert_eq!(labels, ["Desktop 1", "Desktop 3", "Desktop 4"]);
        assert_eq!(
            rows,
            [
                Some(WindowMenuRow::MoveTo(0)),
                Some(WindowMenuRow::MoveTo(2)),
                Some(WindowMenuRow::MoveTo(3))
            ]
        );
        assert!(matches!(&items[1], MenuItem::Entry { mnemonic: Some(8), .. }));
        let names = ["Work".to_string(), String::new(), "Chat & Mail".into()];
        let (items, _) = split(move_to_menu(4, 1, &names, WindowMenuRow::MoveTo));
        let labels: Vec<&str> = (0..items.len()).map(|i| row(&items, i).0).collect();
        assert_eq!(labels, ["Work", "Chat & Mail", "Desktop 4"]);
        assert!(matches!(&items[0], MenuItem::Entry { mnemonic: None, .. }));
        assert!(matches!(&items[2], MenuItem::Entry { mnemonic: Some(8), .. }));
        let (items, _) = split(move_to_menu(12, 0, &[], WindowMenuRow::MoveTo));
        assert_eq!(row(&items, 10).0, "Desktop 12");
        assert!(matches!(&items[10], MenuItem::Entry { mnemonic: None, .. }));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_window_menu() {
        // Writes target/winmenu-preview.png for a visual check.
        use crate::startmenu::{MenuLayout, MenuStyle, draw_menu};
        use crate::text::TextRenderer;
        use crate::theme::{FontConfig, Theme};
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let st = WindowMenuState { open_here: OpenHereState::Off, ..PLAIN };
        let (items, _) = split(window_menu(st, Some("Alt+F4")));
        let style = MenuStyle::context_for(&theme, &items).fit(
            &text,
            &items,
            theme.fonts.size_px,
            i32::MAX,
        );
        let layout = MenuLayout::compute_styled(&style, &items, usize::MAX);
        let mut c = crate::raster::Canvas::new(layout.width as u32, layout.height as u32);
        draw_menu(&mut c, &theme, &text, &layout, &items, Some(0), "", true);
        crate::raster::write_preview(&c, "winmenu-preview.png");
    }

    #[test]
    fn a_framed_window_rolls_up_after_maximize_and_a_rolled_one_rolls_down() {
        let st = WindowMenuState { shade: Some(false), ..PLAIN };
        let (items, actions) = split(window_menu(st, None));
        assert_eq!(row(&items, 5), ("Roll Up", true, false));
        assert_eq!(actions[5], Some(WindowMenuRow::Shade));
        assert!(matches!(&items[5], MenuItem::Entry { mnemonic: Some(5), .. }));
        assert_eq!(row(&items, 6), ("-", false, false));

        let (items, _) = split(window_menu(WindowMenuState { shade: Some(true), ..st }, None));
        assert_eq!(row(&items, 5), ("Roll Down", true, false));
        assert!(matches!(&items[5], MenuItem::Entry { mnemonic: Some(7), .. }));
        assert_eq!(row(&items, 2), ("Size", false, false), "no sizing while rolled up");
        assert_eq!(row(&items, 4), ("Maximize", true, false), "maximize rolls it down");

        let (items, _) = split(window_menu(WindowMenuState { maximized: true, ..st }, None));
        assert_eq!(row(&items, 5), ("Roll Up", false, false), "greyed while maximized");
    }
}
