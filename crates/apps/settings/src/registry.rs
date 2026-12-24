//! How each page of the Reprise Settings sheet is built. Which pages exist
//! and their headings live in [`repriseconf::pages`], shared with the
//! compositor's search; a page's index in `PropSheet::pages` is its place in [`Page::all`].

use reprisefs::xkb::Layout;
use reprisekit::controls::form::Form;
use reprisekit::controls::pagelist;
use reprisekit::controls::propsheet::PropSheet;

use crate::model::Settings;
use crate::pages::{self, Area};

pub use repriseconf::pages::{Entry, GROUPS, Heading, Page};

/// What the pages offer besides the settings: installed themes (sound themes included), Qt tools,
/// keyboard layouts and the compositor's outputs.
pub struct Sources<'a> {
    pub icon_themes: &'a [ThemeRow],
    pub gtk_themes: &'a [String],
    pub qt_tools: bool,
    pub cursor_themes: &'a [String],
    pub sound_themes: &'a [String],
    pub layouts: &'a [Layout],
    /// The keyboard models the Keyboard page offers.
    pub models: &'a [reprisefs::xkb::Model],
    /// The layouts an empty `[keyboard] layout` gives ([`crate::pages::system_layout`]).
    pub system_layout: &'a [(String, String)],
    pub heads: &'a [repriseapp::heads::Head],
    /// What [`pages::smooth_w`] measured, or [`pages::SMOOTH_W`] before the text is known.
    pub smooth_w: i32,
}

/// An installed theme: the folder the config names it by, and the name it shows.
pub struct ThemeRow {
    pub id: String,
    pub name: String,
}

/// Page `p` for area `a` before any value is pushed in. The Appearance,
/// Display and Tablet pages depend on what they show; the host rebuilds
/// those ([`crate::appearancepage::follow`], [`crate::displaypage::refresh`],
/// `tabletpage::page`). Remote Desktop starts off and `remotehost` fills it in, as `loginhost`
/// does Login Manager, `airplanehost` Network and `thunderbolthost` Thunderbolt.
pub fn build(p: Page, src: &Sources, a: Area) -> Form {
    match p {
        Page::Appearance => crate::appearancepage::page(&Settings::default(), a),
        Page::Background => crate::backgroundpage::page(a),
        Page::ScreenSaverLock => crate::saverpage::page(a),
        Page::Display => crate::displaypage::page(
            &crate::displaypage::Display::with_heads(src.heads.to_vec()),
            a,
        ),
        Page::NightLight => pages::night_light(a),
        Page::FontsAndIcons => pages::fonts_and_icons(
            a,
            src.icon_themes,
            src.gtk_themes,
            src.qt_tools,
            src.smooth_w,
        ),
        Page::Effects => pages::effects(a),
        Page::Taskbar => pages::taskbar(a),
        Page::StartMenu => crate::menupage::page(a, true),
        Page::Search => pages::search(a),
        Page::Switcher => pages::switcher(a),
        Page::VirtualDesktops => pages::virtual_desktops(a),
        Page::WindowBehavior => pages::window_behavior(a),
        Page::WindowRules => crate::rulespage::page(a),
        Page::Keyboard => pages::keyboard(a, src.models),
        Page::Shortcuts => pages::shortcuts_page(a),
        Page::Mouse => pages::mouse(a),
        Page::Touchpad => pages::touchpad(a),
        Page::Tablet => crate::tabletpage::page(a, &[], 0, &[]),
        Page::Cursor => pages::cursor(a, src.cursor_themes),
        Page::TextKeys => pages::text_and_keys(a),
        Page::PointerAlerts => pages::pointer_and_alerts(a),
        Page::MagnifierFilters => crate::magnifierpage::page(a),
        Page::Sound => pages::sound(a, src.sound_themes),
        Page::ScreenCapture => crate::capturepage::page(&Settings::default(), a),
        Page::Notifications => pages::notifications(a),
        Page::Startup => pages::startup(a),
        Page::DefaultPrograms => crate::defaultspage::page(a),
        Page::Privacy => pages::privacy(a),
        Page::RegionLanguage => crate::regionpage::page(a),
        Page::Network => pages::network(a),
        Page::Thunderbolt => pages::thunderbolt(a),
        Page::RemoteDesktop => pages::remote_desktop(a, None, false, None),
        Page::LoginManager => pages::login_manager(a),
        Page::Advanced => pages::advanced(a),
        Page::Backup => pages::backup(a),
    }
}

/// A list row's text and, for a program link, the name a screen reader reads.
type PageRow = (String, Option<String>);

/// Each heading of [`GROUPS`] with its rows, in list order: a page's label, or a program's row
/// label and screen reader name.
fn page_rows() -> Vec<(String, Vec<PageRow>)> {
    GROUPS
        .iter()
        .map(|(heading, entries)| {
            let labels = entries
                .iter()
                .map(|e| match e {
                    Entry::Page(p) => (p.label(), None),
                    Entry::Program(id) => {
                        let p = repriseconf::pages::program(id).expect("every link is in PROGRAMS");
                        (p.row_label(), Some(p.label()))
                    }
                })
                .collect();
            (heading.label(), labels)
        })
        .collect()
}

/// The whole sheet at [`Area::MIN`] with `s` pushed in ([`pages::write`]).
pub fn sheet(s: &Settings, src: &Sources) -> PropSheet {
    let rows = page_rows();
    let items: Vec<(&str, Vec<pagelist::Item>)> = rows
        .iter()
        .map(|(h, labels)| {
            let items = labels
                .iter()
                .map(|(label, name)| match name {
                    None => pagelist::Item::Page(label),
                    Some(name) => pagelist::Item::Link { label, name },
                })
                .collect();
            (h.as_str(), items)
        })
        .collect();
    let groups: Vec<(&str, &[pagelist::Item])> =
        items.iter().map(|(h, l)| (*h, l.as_slice())).collect();
    let forms = Page::all().map(|p| build(p, src, Area::MIN)).collect();
    let mut sheet =
        PropSheet::with_list(&groups, forms, pages::CLIENT).with_list_width(pages::LIST_W);
    crate::appearancepage::show_mode_face(&mut sheet, s);
    pages::write(&mut sheet, s, src.layouts, src.system_layout);
    sheet
}

pub fn open(sheet: &PropSheet) -> Page {
    Page::at(sheet.tabs.open).expect("one page per row of the list")
}

/// What the sheet shows: the program whose link the list's keys rest on, else the open page.
pub fn shown(sheet: &PropSheet) -> Entry {
    let resting = (sheet.resting_link()).and_then(|k| repriseconf::pages::links().nth(k));
    resting.map_or(Entry::Page(open(sheet)), |p| Entry::Program(p.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseconf::search::all_words;
    use reprisekit::raster::Rect;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::{FontConfig, Theme};

    /// The one icon theme the test sheets offer.
    pub fn hicolor() -> Vec<ThemeRow> {
        vec![ThemeRow {
            id: "hicolor".into(),
            name: "Hicolor".into(),
        }]
    }

    pub fn built() -> PropSheet {
        sheet(
            &Settings::default(),
            &Sources {
                icon_themes: &hicolor(),
                gtk_themes: &[],
                qt_tools: false,
                cursor_themes: &[],
                sound_themes: &[],
                layouts: &[],
                models: &[],
                system_layout: &crate::pages::system_layout(None, None),
                heads: &[],
                smooth_w: pages::SMOOTH_W,
            },
        )
    }

    #[test]
    fn seven_headings_over_the_pages() {
        let labels: Vec<String> = Page::all().map(Page::label).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        assert_eq!(
            labels,
            [
                "Appearance",
                "Background",
                "Screen Saver and Lock",
                "Fonts and Icons",
                "Effects",
                "Taskbar",
                "Start Menu",
                "Search",
                "Window Switcher",
                "Virtual Desktops",
                "Window Behavior",
                "Window Rules",
                "Display",
                "Night Light",
                "Sound",
                "Screen Capture",
                "Notifications",
                "Keyboard",
                "Shortcuts",
                "Mouse",
                "Touchpad",
                "Mouse Pointer",
                "Tablet",
                "Thunderbolt",
                "Text and Keys",
                "Pointer and Alerts",
                "Magnifier and Filters",
                "Airplane and Proxy",
                "Remote Desktop",
                "Startup",
                "Default Programs",
                "Privacy",
                "Region and Language",
                "Login Manager",
                "Advanced",
                "Backup",
            ]
        );
        let headings: Vec<String> = GROUPS.iter().map(|g| g.0.label()).collect();
        assert_eq!(
            headings,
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
        for (i, p) in Page::all().enumerate() {
            assert_eq!((p.index(), Page::at(i)), (i, Some(p)));
        }
        assert_eq!(Page::at(Page::all().count()), None);
    }

    #[test]
    fn a_page_is_named_by_its_slug_or_its_old_name() {
        use repriseconf::pages::Entry;
        assert_eq!(Page::ScreenSaverLock.slug(), "screen-saver-and-lock");
        assert_eq!(Page::Touchpad.slug(), "touchpad");
        assert_eq!(Page::TextKeys.slug(), "text-and-keys");
        assert_eq!(Page::MagnifierFilters.slug(), "magnifier-and-filters");
        for p in Page::all() {
            assert_eq!(Page::named(&p.slug()), Some(p));
        }
        for (old, now) in [
            ("screen-saver", Page::ScreenSaverLock),
            ("launcher", Page::Search),
            ("desktops", Page::VirtualDesktops),
            ("windows", Page::WindowBehavior),
            ("mouse-and-touchpad", Page::Mouse),
            ("pointers", Page::Cursor),
            ("accessibility", Page::TextKeys),
            ("vision", Page::MagnifierFilters),
            ("sounds", Page::Sound),
        ] {
            assert_eq!(Page::named(old), Some(now), "{old}");
            assert_eq!(
                repriseconf::pages::named(old),
                Some(Entry::Page(now)),
                "{old}"
            );
        }
        assert_eq!(Page::named("autostart"), None, "the page is Startup");
        assert_eq!(Page::named("Night Light"), None);
    }

    #[test]
    fn the_sheet_is_the_pages_client_plus_the_list() {
        let s = built();
        assert_eq!(
            s.size,
            (pages::CLIENT.0 + pages::LIST_ADVANCE, pages::CLIENT.1)
        );
        assert_eq!(s.size, (556, 528));
        assert_eq!(s.pages.len(), Page::all().count());
        assert_eq!(
            s.tabs.labels,
            Page::all().map(Page::label).collect::<Vec<_>>()
        );
        assert_eq!(open(&s), Page::Appearance, "the first page opens");
    }

    /// The list's inside is 456 px at the smallest sheet and its rows take 874 px, so it scrolls
    /// until the sheet is 418 px taller. On a sheet 56 px shorter, a page opened from its end
    /// (keys or `--page`) comes into view.
    #[test]
    fn the_list_scrolls_to_the_open_page() {
        use reprisekit::controls::form::Key;
        use reprisekit::controls::propsheet::Hit;
        let text = TextRenderer::load(&FontConfig::default());
        let px = Theme::default().fonts.size_px;
        let mut sheet = built();
        let list = sheet.layout(&text, px).list.expect("a list sheet");
        assert_eq!(list.rows.len(), 50, "seven headings, 36 pages, seven links");
        assert_eq!((list.total, list.inner.height), (874, 456));
        assert!(list.scrollbar.is_some(), "the rows overflow by 418 px");
        sheet.size.1 += 418;
        let list = sheet.layout(&text, px).list.unwrap();
        assert!(list.scrollbar.is_none(), "every row shows");

        sheet.size.1 -= 474;
        let list = sheet.layout(&text, px).list.unwrap();
        assert_eq!((list.total, list.inner.height), (874, 400));
        let bar = list.scrollbar.expect("the rows overflow");
        assert_eq!(bar.right(), list.inner.right() + bar.width);
        let last = *list.rows.last().unwrap();
        assert!(last.bottom() > list.inner.bottom(), "Backup is out of view");

        let row = |s: &PropSheet| {
            let l = s.layout(&text, px).list.unwrap();
            let i = l.rows.len() - 1;
            (l.rows[i], l.inner)
        };
        sheet.tabs.open = Page::Backup.index();
        assert!(sheet.reveal_open());
        let (r, inner) = row(&sheet);
        assert_eq!(r.bottom(), inner.bottom(), "Backup at the bottom");
        assert_eq!(
            sheet.hit(r.x + 20, r.y + 8, &text, px),
            Some(Hit::Tab(Page::Backup.index()))
        );

        sheet.click(Some(Hit::Tab(Page::Backup.index())));
        assert!(sheet.tabs.focused);
        sheet.key(Key::Home, None);
        let l = sheet.layout(&text, px).list.unwrap();
        assert_eq!(l.top, 0, "Home scrolls back to the Personalize heading");
        sheet.key(Key::End, None);
        assert_eq!(row(&sheet).0.bottom(), row(&sheet).1.bottom());
    }

    /// With Tahoma the list keeps its narrowest width in each look, and every row's text, a
    /// link's with its dots, fits beside the scrollbar at scale 1 and 2 where the list is at its
    /// shortest.
    #[test]
    fn every_list_row_fits_beside_the_scrollbar_in_every_look() {
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::theme_for;
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = theme_for(i);
            let text = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            let mut sheet = built();
            sheet.drawn_with(&theme.paint());
            assert!(
                !sheet.fit_list(&text, px),
                "{i:?}: the list keeps its width"
            );
            assert_eq!(sheet.list_advance(), pages::LIST_ADVANCE);
            let font = sheet.font;
            let mut labels = sheet.tabs.labels.clone();
            let list = sheet.list_mut().unwrap();
            labels.extend(list.links.iter().map(|l| format!("{}...", l.label)));
            let lay = sheet.layout(&text, px).list.unwrap();
            assert!(lay.scrollbar.is_some());
            for s in [1, 2] {
                let room = s * (lay.rows[1].width - pagelist::PAGE_X);
                for l in &labels {
                    let w = text.dialog(font).measure(l, false, s as u32 * px);
                    assert!(
                        w <= room,
                        "{i:?} at {s}x: {l} is {w} px, the row holds {room}"
                    );
                }
            }
        }
    }

    const LARGE: (i32, i32) = (1400, 900);

    const SIDE_LIST: &str = "side_list";

    /// Every page in `a` at its fullest: the Glass Appearance page, two outputs,
    /// a pad with two columns of rows; then each other form a page swaps in ([`variants`]). A
    /// page with a host-drawn list carries its rect as an item, so nothing may cover it.
    fn every_page(a: Area) -> Vec<(Page, Form)> {
        let themes = vec!["hicolor".to_string()];
        let icon_themes = hicolor();
        let src = Sources {
            icon_themes: &icon_themes,
            gtk_themes: &themes,
            qt_tools: true,
            cursor_themes: &themes,
            sound_themes: &themes,
            layouts: &[],
            models: &[],
            system_layout: &crate::pages::system_layout(None, None),
            heads: &[],
            smooth_w: pages::SMOOTH_W,
        };
        let glass = Settings {
            interface: "glass".into(),
            ..Settings::default()
        };
        let mut display = crate::displaypage::Display::with_heads(vec![
            crate::displaypage::test_head("eDP-1"),
            crate::displaypage::test_head("HDMI-A-1"),
        ]);
        display.sensor = Some(false);
        let pad = reprisebus::tray::Pad {
            name: "Pad".into(),
            buttons: 13,
            rings: 1,
            strips: 1,
            dials: 1,
            keys: crate::tabletpage::PAD_KEYS.map(|k| k.0.to_string()).into(),
        };
        let side = |r| {
            reprisekit::controls::form::Item::new(
                SIDE_LIST,
                r,
                reprisekit::controls::form::Control::Picture {
                    canvas: None,
                    frame: 2,
                    sharp: None,
                },
            )
            .grows()
        };
        Page::all()
            .map(|p| {
                let mut f = match p {
                    Page::Appearance => crate::appearancepage::page(&glass, a),
                    Page::Display => crate::displaypage::page(&display, a),
                    Page::Tablet => crate::tabletpage::page(a, std::slice::from_ref(&pad), 0, &[]),
                    _ => build(p, &src, a),
                };
                let list = match p {
                    Page::Startup => Some(pages::list(a)),
                    Page::Shortcuts => Some(pages::shortcuts(a)),
                    Page::Privacy => Some(pages::permissions(a)),
                    _ => None,
                };
                f.items.extend(list.map(side));
                (p, f)
            })
            .chain(variants(a))
            .collect()
    }

    /// The forms a page swaps in for its state, besides [`every_page`]'s: the Appearance page
    /// under Classic and Blue, the Taskbar page of a side bar, the panel Start menus' page,
    /// Remote Desktop under the login manager and with its server running, and the Screen
    /// Capture rows ([`capture_variants`]).
    fn variants(a: Area) -> impl Iterator<Item = (Page, Form)> {
        let appearance = ["classic", "blue"].map(|i| {
            let s = Settings {
                interface: i.into(),
                ..Settings::default()
            };
            (Page::Appearance, crate::appearancepage::page(&s, a))
        });
        let managed = pages::Prints {
            fingerprint: String::new(),
            thumbprint: String::new(),
        };
        let running = reprisebus::remote::Status {
            encoder: "Software H.264".into(),
            ..Default::default()
        };
        let mut side_bar = pages::taskbar(a);
        let right = Settings {
            taskbar_position: "right".into(),
            ..Settings::default()
        };
        pages::follow_bar_size(&mut side_bar, &right);
        let others = [
            (Page::Taskbar, side_bar),
            (Page::StartMenu, crate::menupage::page(a, false)),
            (
                Page::RemoteDesktop,
                pages::remote_desktop(a, None, false, Some(&managed)),
            ),
            (
                Page::RemoteDesktop,
                pages::remote_desktop(a, Some(&running), true, None),
            ),
        ];
        appearance
            .into_iter()
            .chain(others)
            .chain(capture_variants(a))
    }

    /// Alt plus a letter reaches the first control holding it, so on no page, in any form it
    /// takes under any interface, does a control share an access key with another or with the
    /// sheet's button row (Restore Defaults, OK, Cancel, Apply). A control whose label has no
    /// letter but the row's ("Add...") keeps D, and Restore Defaults goes without a key there.
    #[test]
    fn no_page_gives_an_access_key_twice() {
        use reprisekit::controls::form::Control;
        use reprisekit::controls::propsheet::{APPLY, CANCEL, OK, RESTORE};
        use reprisekit::text::{access_key, split_mnemonic};
        let row = [
            (RESTORE, reprisekit::kit_tr!("restore-defaults")),
            (OK, reprisekit::kit_tr!("ok")),
            (CANCEL, reprisekit::kit_tr!("cancel")),
            (APPLY, reprisekit::kit_tr!("apply")),
        ];
        let row_keys: Vec<char> = row.iter().filter_map(|(_, l)| access_key(l)).collect();
        let restore_key = access_key(&row[0].1).expect("Restore Defaults has a key");
        let only_row_letters = |l: &str| {
            (split_mnemonic(l).0.chars())
                .filter(|c| c.is_alphanumeric())
                .all(|c| row_keys.contains(&c.to_ascii_lowercase()))
        };
        let mut clashes = Vec::new();
        for (p, f) in every_page(Area::MIN) {
            let mut held = std::collections::BTreeMap::<char, Vec<&str>>::new();
            for (id, label) in &row {
                if let Some(k) = access_key(label) {
                    held.entry(k).or_default().push(id);
                }
            }
            let mut restore_yields = false;
            for it in &f.items {
                let label = match &it.control {
                    Control::Label { text: l, .. }
                    | Control::Check { label: l, .. }
                    | Control::Radio { label: l, .. }
                    | Control::Button { label: l, .. } => l,
                    _ => continue,
                };
                if let Some(k) = access_key(label) {
                    restore_yields |= k == restore_key && only_row_letters(label);
                    held.entry(k).or_default().push(it.id);
                }
            }
            if restore_yields {
                held.entry(restore_key)
                    .or_default()
                    .retain(|id| *id != RESTORE);
            }
            clashes.extend(
                (held.into_iter())
                    .filter(|(_, ids)| ids.len() > 1)
                    .map(|(k, ids)| format!("{} {k}: {ids:?}", p.label())),
            );
        }
        assert!(clashes.is_empty(), "access keys held twice: {clashes:#?}");
    }

    #[test]
    fn every_button_on_a_page_has_an_access_key() {
        use reprisekit::controls::form::Control;
        let bare: Vec<String> = every_page(Area::MIN)
            .into_iter()
            .flat_map(|(p, f)| {
                f.items.into_iter().filter_map(move |it| match &it.control {
                    Control::Button { label, .. }
                        if reprisekit::text::access_key(label).is_none() =>
                    {
                        Some(format!("{} {}: {label:?}", p.label(), it.id))
                    }
                    _ => None,
                })
            })
            .collect();
        assert!(bare.is_empty(), "buttons with no access key: {bare:#?}");
    }

    /// The Screen Capture page with each row the format, rate mode and audio codec swap in.
    fn capture_variants(a: Area) -> impl Iterator<Item = (Page, Form)> {
        let jpg = Settings {
            screenshot_format: "jpg".into(),
            recording_rate: "average".into(),
            recording_audio_codec: "flac".into(),
            ..Settings::default()
        };
        let jxl = Settings {
            screenshot_format: "jxl".into(),
            ..Settings::default()
        };
        [jpg, jxl]
            .into_iter()
            .map(move |s| (Page::ScreenCapture, crate::capturepage::page(&s, a)))
    }

    /// Item `it`'s placed rect, widened for a check box's or radio's label.
    fn extent(
        it: &reprisekit::controls::form::Item,
        cm: &reprisekit::controls::metrics::ControlMetrics,
        text: &TextRenderer,
        px: u32,
    ) -> Rect {
        use reprisekit::controls::form::Control;
        let r = it.placed(cm);
        match &it.control {
            Control::Check { label, .. } | Control::Radio { label, .. } => {
                let (shown, _) = reprisekit::text::split_mnemonic(label);
                let w = cm.check_label + text.measure(&shown, false, px);
                Rect::new(r.x, r.y, w, r.height)
            }
            _ => r,
        }
    }

    fn overlap(a: Rect, b: Rect) -> bool {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    }

    fn inside(inner: Rect, outer: Rect) -> bool {
        inner.x >= outer.x
            && inner.y >= outer.y
            && inner.right() <= outer.right()
            && inner.bottom() <= outer.bottom()
    }

    /// A group box's rect less its frame's bottom line.
    fn interior(g: Rect) -> Rect {
        const FOOT: i32 = 2;
        Rect::new(g.x, g.y, g.width, g.height - FOOT)
    }

    /// At the smallest, default and a large size, in every look, each page keeps
    /// to its column (the Display page's well alone takes the room past it): no
    /// control covers another (check box labels included), each sits wholly inside
    /// a group box's interior or outside it, and group boxes don't overlap.
    #[test]
    fn no_control_covers_another_or_leaves_the_page_at_any_size() {
        use reprisekit::controls::form::Control;
        use reprisekit::interface::Interface;
        let sizes = [
            Area::MIN.sheet_size(pages::LIST_ADVANCE),
            crate::winstate::DEFAULT,
            LARGE,
        ];
        let mut clashes = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::interfaces::theme_for(i);
            let text = TextRenderer::load(&theme.fonts);
            let (cm, px) = (theme.look.controls_at_100(), theme.fonts.size_px);
            for size in sizes {
                let a = Area::of_size(size, pages::LIST_ADVANCE);
                let page = Rect::new(6, 28, a.w + 28, 464 + a.dh);
                let wide = Rect::new(6, 28, a.w + a.room + 28, 464 + a.dh);
                for (p, f) in every_page(a) {
                    let rects: Vec<(&str, bool, Rect)> = f
                        .items
                        .iter()
                        .map(|it| {
                            let group = matches!(it.control, Control::Group { .. });
                            (it.id, group, extent(it, &cm, &text, px))
                        })
                        .collect();
                    for (k, &(id, group, r)) in rects.iter().enumerate() {
                        let at = format!("{i:?} {size:?} {}: {id} at {r:?}", p.label());
                        let well = (p, id) == (Page::Display, crate::displaypage::ARRANGE);
                        let bound = if well { wide } else { page };
                        assert!(inside(r, bound), "{at} leaves the page {bound:?}");
                        if !group && !well {
                            assert!(r.right() <= a.right(), "{at} passes the column");
                        }
                        for &(other, other_group, o) in &rects[k + 1..] {
                            let clash = match (group, other_group) {
                                (false, false) | (true, true) => overlap(r, o),
                                (true, false) => overlap(r, o) && !inside(o, interior(r)),
                                (false, true) => overlap(r, o) && !inside(r, interior(o)),
                            };
                            if clash {
                                clashes.push(format!("{at} overlaps {other} at {o:?}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(clashes.is_empty(), "{}", clashes.join("\n"));
    }

    /// At every text size, in each look and face, what each page draws keeps to its own box: no
    /// control or label's text covers another, and no check box's or radio's label is cut. The pages
    /// are laid out at the smallest and the default size and, from 125%, where a 720-line screen
    /// cuts the window short, narrowed for the page's scrollbar ([`Area::shown`]).
    #[test]
    fn no_control_covers_another_at_any_text_size() {
        use reprisekit::controls::form::Control;
        use reprisekit::text::{Align, split_mnemonic};
        let clashes = reprisekit::interfaces::overflows(|_, theme, text| {
            let px = theme.fonts.size_px;
            let cm = theme.look.controls_at_100().grown(theme.text);
            let wide = |t: &str| {
                let t = split_mnemonic(t).0;
                (t.split('\n').map(|l| text.measure(l, false, px)).max()).unwrap_or(0)
            };
            let mut areas = vec![
                Area::MIN,
                Area::of_size(crate::winstate::DEFAULT, pages::LIST_ADVANCE),
            ];
            if theme.text.len(100) >= 125 {
                areas.push(Area {
                    w: Area::MIN.w - theme.text.design(cm.scroll),
                    foot: 0,
                    ..Area::MIN
                });
            }
            let mut clashes = Vec::new();
            for a in areas {
                for (p, f) in every_page(a) {
                    f.drawn_with(&theme.paint());
                    let at = format!("{} at {}", p.label(), a.w);
                    let choice = |id| {
                        (f.items.iter()).any(|it| {
                            it.id == id
                                && matches!(
                                    it.control,
                                    Control::Check { .. } | Control::Radio { .. }
                                )
                        })
                    };
                    for (id, by) in f.overflows(text, px) {
                        if choice(id) {
                            clashes.push((format!("{at}: label cut"), id, by));
                        }
                    }
                    let placed: Vec<(Rect, bool)> = (f.items.iter())
                        .map(|it| {
                            let r = f.rect(it.id).unwrap();
                            (r, matches!(it.control, Control::Group { .. }))
                        })
                        .collect();
                    // A check box's or radio's label is cut at the next control on its row and
                    // inside its group box, as the form draws it. A blank, a rule or an empty
                    // rect stops no label.
                    let stops: Vec<bool> = (f.items.iter().zip(&placed))
                        .map(|(it, &(r, group))| {
                            let apart = matches!(
                                it.control,
                                Control::Blank
                                    | Control::GroupTitle(_)
                                    | Control::Separator
                                    | Control::Rule
                            );
                            !group && !apart && !r.is_empty()
                        })
                        .collect();
                    let cut = |r: Rect| {
                        let next = (placed.iter().zip(&stops))
                            .filter(|&(&(o, _), &stop)| stop && o.x > r.x && o.y < r.bottom())
                            .filter(|&(&(o, _), _)| r.y < o.bottom())
                            .map(|(&(o, _), _)| o.x);
                        let group = (placed.iter())
                            .filter(|&&(g, group)| group && inside(r, g))
                            .map(|&(g, _)| g.right() - theme.text.len(2));
                        next.chain(group).min().unwrap_or(i32::MAX)
                    };
                    let drawn: Vec<(&'static str, bool, Rect)> = (f.items.iter())
                        .zip(&placed)
                        .map(|(it, &(r, group))| {
                            let r = match &it.control {
                                Control::Check { label, .. } | Control::Radio { label, .. } => {
                                    let right = (r.x + cm.check_label + wide(label)).min(cut(r));
                                    Rect::new(r.x, r.y, right - r.x, r.height)
                                }
                                Control::Label { text, align, .. } => {
                                    let w = wide(text).min(r.width);
                                    match align {
                                        Align::Right => Rect::new(r.right() - w, r.y, w, r.height),
                                        _ => Rect::new(r.x, r.y, w, r.height),
                                    }
                                }
                                _ => r,
                            };
                            (it.id, group, r)
                        })
                        .collect();
                    for (k, &(id, group, r)) in drawn.iter().enumerate() {
                        for &(other, other_group, o) in &drawn[k + 1..] {
                            let clash = match (group, other_group) {
                                (false, false) | (true, true) => overlap(r, o),
                                (true, false) => overlap(r, o) && !inside(o, interior(r)),
                                (false, true) => overlap(r, o) && !inside(r, interior(o)),
                            };
                            if clash {
                                clashes.push((format!("{at}: {id} {r:?} covers"), other, 1));
                            }
                        }
                    }
                }
            }
            clashes
        });
        assert!(clashes.is_empty(), "{}", clashes.join("\n"));
    }

    /// From the smallest to a large size, content holders grow (group boxes that
    /// end at the column's right edge, the Display page's resolution group by half the extra
    /// width, fields, lists, the tree, other previews); combos and trackbars
    /// grow no more than their most; check boxes, radios, buttons, up-downs, colour buttons, time
    /// fields and the Appearance sample keep their size. Each listed page's list or preview takes
    /// the extra height; the Appearance page leaves it empty under its rows.
    #[test]
    fn content_grows_with_the_window_and_fixed_controls_keep_their_size() {
        use reprisekit::controls::form::Control;
        let (small, large) = (Area::MIN, Area::of_size(LARGE, pages::LIST_ADVANCE));
        assert!(large.dw() > 0 && large.dh > 0);
        let before = every_page(small);
        for ((p, f), (_, g)) in before.iter().zip(every_page(large)) {
            assert_eq!(f.items.len(), g.items.len(), "{}", p.label());
            for (it, now) in f.items.iter().zip(&g.items) {
                let (r, n) = (it.rect, now.rect);
                let at = format!("{}: {} from {r:?} to {n:?}", p.label(), it.id);
                assert_eq!(it.id, now.id);
                match &it.control {
                    Control::Group { .. } if r.right() == small.right() => {
                        assert_eq!(n.right(), large.right(), "{at}")
                    }
                    Control::Group { .. } if (*p, it.id) == (Page::Display, "res_group") => {
                        assert_eq!(n.width, r.width + large.dw() / 2, "{at}")
                    }
                    Control::Group { .. } => assert_eq!(n.width, r.width, "{at}"),
                    Control::Edit { .. }
                    | Control::ListBox { .. }
                    | Control::Tree(_)
                    | Control::Arrange(_)
                    | Control::Lines(_) => assert!(n.width > r.width, "{at}"),
                    Control::Combo(_) => assert!(
                        n.width >= r.width && n.width <= pages::COMBO_MAX.max(r.width),
                        "{at}"
                    ),
                    Control::TrackBar(_) => assert!(
                        n.width >= r.width && n.width <= pages::TRACK_MAX.max(r.width),
                        "{at}"
                    ),
                    Control::Check { .. }
                    | Control::Sample { .. }
                    | Control::Radio { .. }
                    | Control::Button { .. }
                    | Control::UpDown(_)
                    | Control::Color(_)
                    | Control::Time(_)
                    | Control::Monitor(_) => {
                        assert_eq!((n.width, n.height), (r.width, r.height), "{at}")
                    }
                    _ => {}
                }
            }
        }
        let grower = |p: Page, id: &str| {
            let h = |pages: &[(Page, Form)]| {
                let (_, f) = &pages[p.index()];
                f.item(id).unwrap().rect.height
            };
            (h(&before), h(&every_page(large)))
        };
        for (p, id) in [
            (Page::Background, crate::backgroundpage::WALLPAPER),
            (Page::Display, crate::displaypage::ARRANGE),
            (Page::StartMenu, crate::menupage::TREE),
            (Page::Cursor, pages::CURSOR_PREVIEW),
            (Page::Startup, SIDE_LIST),
            (Page::Shortcuts, SIDE_LIST),
            (Page::DefaultPrograms, crate::defaultspage::TYPES),
            (Page::Search, crate::providerpage::LIST),
        ] {
            let (was, now) = grower(p, id);
            assert_eq!(now, was + large.dh, "{}: {id}", p.label());
        }
        let (loc_was, loc_now) = grower(Page::Privacy, SIDE_LIST);
        let (clip_was, clip_now) = grower(Page::Privacy, crate::clipaccess::LIST);
        assert_eq!(
            (loc_now - loc_was) + (clip_now - clip_was),
            large.dh,
            "Privacy's two lists share the extra height"
        );
    }

    #[test]
    fn each_page_names_each_control_once() {
        for (p, f) in every_page(Area::MIN) {
            let mut ids: Vec<&str> = f.items.iter().map(|it| it.id).collect();
            ids.sort_unstable();
            let n = ids.len();
            ids.dedup();
            assert_eq!(ids.len(), n, "{}", p.label());
        }
    }

    /// Each control `f`'s access tree names, with the label it is named by
    /// (the rule `Form::access` follows), access keys dropped.
    fn control_labels(f: &Form) -> Vec<(&'static str, String)> {
        use reprisekit::controls::form::Control as C;
        let shown = |s: &str| reprisekit::text::split_mnemonic(s).0;
        let mut label = None;
        let mut out = Vec::new();
        for it in &f.items {
            let named = match &it.control {
                C::Label { text, .. } | C::GroupTitle(text) => {
                    label = Some(shown(text));
                    continue;
                }
                C::Lines(lines) | C::GreyedLines(lines) => {
                    label = Some(shown(&lines.join(" ")));
                    continue;
                }
                C::Group { .. } => {
                    label = None;
                    continue;
                }
                C::Separator
                | C::Rule
                | C::Blank
                | C::Picture { .. }
                | C::Monitor(_)
                | C::Spectrum
                | C::Pie { .. }
                | C::PieKey(_)
                | C::Sample { .. }
                | C::Clock(_) => continue,
                C::Check { label: l, .. }
                | C::Radio { label: l, .. }
                | C::Button { label: l, .. } => Some(shown(l)),
                // A link leads to another page's setting, which that page's terms find.
                C::Link { .. } => {
                    label = None;
                    continue;
                }
                C::Edit { .. }
                | C::Combo(_)
                | C::ListBox { .. }
                | C::Tree(_)
                | C::UpDown(_)
                | C::TrackBar(_)
                | C::Color(_)
                | C::Calendar(_)
                | C::Time(_)
                | C::HotKey(_)
                | C::Memo(_)
                | C::IconList(_)
                | C::Arrange(_)
                | C::Progress { .. } => it.name.clone().or(label),
            };
            label = None;
            out.extend(named.map(|l| (it.id, l)));
        }
        out
    }

    #[test]
    fn unlabelled_controls_are_named_after_their_setting() {
        let pages = every_page(Area::MIN);
        for (p, id, name) in [
            (Page::Display, crate::displaypage::MODE, "Screen resolution"),
            (Page::NightLight, "nl_temperature", "Color temperature"),
            (Page::Mouse, "mouse_speed", "Pointer speed"),
            (Page::Touchpad, "touchpad_speed", "Touchpad speed"),
            (Page::Mouse, "double_click_ms", "Double-click speed"),
            (Page::Mouse, "mouse_scroll_speed", "Scroll speed"),
            (Page::Touchpad, "touchpad_scroll_speed", "Scroll speed"),
            (
                Page::TextKeys,
                "slow_keys_delay",
                "Keys must be held down for:",
            ),
            (
                Page::TextKeys,
                "bounce_keys_delay",
                "Ignore a key pressed again within:",
            ),
            (Page::PointerAlerts, "mouse_keys_speed", "MouseKeys speed"),
            (
                Page::PointerAlerts,
                "mouse_keys_acceleration",
                "MouseKeys acceleration",
            ),
            (Page::RemoteDesktop, "quality", "Picture quality"),
            (Page::Appearance, "dark_to", "Dark until"),
            (Page::StartMenu, crate::menupage::TREE, "Start menu"),
            (
                Page::ScreenCapture,
                crate::capturepage::QUALITY,
                "Recording quality",
            ),
            (
                Page::ScreenCapture,
                crate::capturepage::PNG_COMPRESSION,
                "PNG compression",
            ),
            (
                Page::ScreenCapture,
                crate::capturepage::AUDIO_CODEC,
                "Audio codec",
            ),
            (
                Page::ScreenCapture,
                crate::capturepage::AUDIO_BITRATE,
                "Audio bitrate",
            ),
        ] {
            let (_, f) = &pages[p.index()];
            let named = control_labels(f).into_iter().find(|(i, _)| *i == id);
            assert_eq!(named, Some((id, name.to_string())), "{}", p.label());
        }
        let variants: Vec<(Page, Form)> = capture_variants(Area::MIN).collect();
        for (f, id, name) in [
            (
                &variants[0].1,
                crate::capturepage::JPG_QUALITY,
                "JPG quality",
            ),
            (
                &variants[1].1,
                crate::capturepage::JXL_QUALITY,
                "JPEG XL quality",
            ),
            (
                &variants[0].1,
                crate::capturepage::FLAC_COMPRESSION,
                "FLAC compression",
            ),
        ] {
            let named = control_labels(f).into_iter().find(|(i, _)| *i == id);
            assert_eq!(named, Some((id, name.to_string())));
        }
    }

    /// Labels made from run-time data, compared by id only.
    const RUNTIME_LABELS: &[(Page, &str)] = &[(Page::Background, "home")]; // the user's name

    /// Whether a control's label is left out of search: a tablet row's id is its position on
    /// the pad, so its label changes with the pad.
    /// Controls search leaves out: the tablet rows, and the preview radios, which hold no setting.
    fn unlisted(p: Page, id: &str) -> bool {
        use crate::appearancepage::{FACE_DARK, FACE_LIGHT};
        p == Page::Tablet && crate::tabletpage::ROW_IDS.contains(&id)
            || p == Page::Appearance && [FACE_LIGHT, FACE_DARK].contains(&id)
    }

    #[test]
    fn every_control_label_is_in_its_pages_search_terms() {
        let mut built: Vec<(Page, Vec<(&str, String)>)> =
            Page::all().map(|p| (p, Vec::new())).collect();
        use reprisekit::controls::form::Control as C;
        let mut titles: Vec<(Page, String)> = Vec::new();
        for (p, f) in every_page(Area::MIN) {
            let (_, terms) = built.iter_mut().find(|(q, _)| *q == p).unwrap();
            for t in control_labels(&f) {
                if !unlisted(p, t.0) && !terms.contains(&t) {
                    terms.push(t);
                }
            }
            titles.extend(f.items.iter().filter_map(|it| match &it.control {
                C::Group { title: t, .. } | C::GroupTitle(t) => {
                    Some((p, reprisekit::text::split_mnemonic(t).0))
                }
                _ => None,
            }));
        }
        let same = |p: Page, a: &(&str, String), b: &(&str, String)| {
            a.0 == b.0 && (a.1 == b.1 || RUNTIME_LABELS.contains(&(p, a.0)))
        };
        let lines = |ts: Vec<&(&str, String)>| -> String {
            ts.iter()
                .map(|(id, l)| format!("        ({id:?}, {l:?}),\n"))
                .collect()
        };
        let mut report = String::new();
        for (p, built) in &built {
            let listed = p.terms_with(&|id, args| crate::i18n::STRINGS.tr_args(id, args));
            let missing: Vec<_> = built
                .iter()
                .filter(|t| !listed.iter().any(|l| same(*p, t, l)))
                .collect();
            let stale: Vec<_> = listed
                .iter()
                .filter(|l| !built.iter().any(|t| same(*p, t, l)))
                .collect();
            let twice: Vec<_> = listed
                .iter()
                .enumerate()
                .filter(|(i, l)| listed[..*i].iter().any(|k| k.0 == l.0))
                .map(|(_, l)| l)
                .collect();
            if !twice.is_empty() {
                report += &format!("Page::{p:?} lists an id twice:\n{}", lines(twice));
            }
            if !missing.is_empty() {
                report += &format!("Page::{p:?} is missing:\n{}", lines(missing));
            }
            if !stale.is_empty() {
                report += &format!("Page::{p:?} lists, with no such control:\n{}", lines(stale));
            }
        }
        assert!(
            report.is_empty(),
            "Page::terms (crates/repriseconf/src/pages/terms.rs) is out of step:\n{report}"
        );
        let unfound: Vec<&(Page, String)> = titles
            .iter()
            .filter(|(p, t)| {
                let label = p.label();
                let hay: Vec<&str> = [label.as_str()]
                    .into_iter()
                    .chain(p.keywords().iter().map(String::as_str))
                    .chain(p.terms().iter().map(|(_, l)| l.as_str()))
                    .collect();
                !UNSEARCHED_TITLES.contains(&t.as_str()) && !all_words(t, &hay)
            })
            .collect();
        assert!(
            unfound.is_empty(),
            "group titles a search misses, to add as page keywords: {unfound:?}"
        );
    }

    /// Group titles that name nothing a user searches for.
    const UNSEARCHED_TITLES: &[&str] = &["Preview", "Connected Computers", "Sample"];

    #[test]
    fn the_area_follows_the_sheet_size() {
        let advance = built().list_advance();
        assert_eq!(advance, pages::LIST_ADVANCE);
        assert_eq!(Area::MIN.sheet_size(advance), built().size);
        assert_eq!(
            Area::of_size((100, 100), advance),
            Area::MIN,
            "never smaller"
        );
        let a = Area::of_size(crate::winstate::DEFAULT, advance);
        assert_eq!(a.sheet_size(advance), crate::winstate::DEFAULT);
        assert_eq!((a.w, a.dh), (760 - 198, 680 - 528));
        let wide = Area::of_size(LARGE, advance);
        assert_eq!(
            (wide.w, wide.room, wide.dh),
            (Area::W_MAX, LARGE.0 - 198 - Area::W_MAX, LARGE.1 - 528),
            "a wide window keeps the rows in the widest column and gives the rest as room"
        );
        assert_eq!(wide.sheet_size(advance), LARGE);
    }
}
