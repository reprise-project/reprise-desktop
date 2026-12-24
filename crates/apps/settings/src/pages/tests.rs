use super::bind::{binds, show_gpu_copy};
use super::desktop::{
    DESKTOP_NAMES, DRAG_SNAP_CONTROLS, FLIP_NOTE, FPS_CONTROLS, OVERVIEW_NOTE, REVEAL_CONTROLS,
    SEARCH_NOTE, flip_note, overview_note, search_note,
};
use super::*;
use crate::model::{Settings, Shortcut, WATER_STYLES};
use crate::registry::Page;
use crate::{appearancepage, backgroundpage, notifypage, registry};
use reprisefs::autostart::Entry;
use reprisefs::xkb::Layout;
use reprisekit::controls::propsheet;
use reprisekit::controls::{form, listview};
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Color;
use reprisekit::theme::{FontConfig, Theme};

mod appearance;
mod capture;
mod desktop;
mod input;
mod system;
mod thunderbolt;

fn read_all(sheet: &PropSheet, s: &mut Settings) {
    for b in binds() {
        read_one(sheet, b.id(), s);
    }
}

/// The sheet for `s`, its Display page showing a built-in panel.
fn with(s: &Settings) -> PropSheet {
    registry::sheet(
        s,
        &registry::Sources {
            icon_themes: &icon_themes(),
            gtk_themes: &gtk_themes(),
            qt_tools: true,
            cursor_themes: &cursor_themes(),
            sound_themes: &sound_themes(),
            layouts: &reg(),
            models: &models(),
            system_layout: &system_layout(None, None),
            heads: &[crate::displaypage::test_head("eDP-1")],
            smooth_w: SMOOTH_W,
        },
    )
}

/// A bound control sits on one page at most under each interface, and on one
/// under some interface: none lost in a move or rebuild, none built twice.
#[test]
fn every_bind_names_a_control_on_exactly_one_page() {
    let mut sheets = ["classic", "blue", "glass"].map(under).to_vec();
    sheets.extend(capture_sheets());
    sheets.push(with(&Settings {
        taskbar_position: "right".into(),
        ..Settings::default()
    }));
    for b in binds() {
        let mut shown = false;
        for s in &sheets {
            let on: Vec<String> = Page::all()
                .filter(|p| s.pages[p.index()].item(b.id()).is_some())
                .map(Page::label)
                .collect();
            assert!(on.len() <= 1, "{} is on {on:?}", b.id());
            shown |= on.len() == 1;
        }
        assert!(shown, "{} is on no page under any interface", b.id());
    }
}

/// Every page's text fits its rects under each interface, in Tahoma and in DejaVu Sans, the
/// default family's second face, at each text size, Remote Desktop also as the login manager
/// lays it out, Login Manager naming another display manager and the reduce motion notes
/// showing. Buttons do not widen, so each button's label must fit with room for the focus rect.
#[test]
fn every_page_fits_its_text_under_every_interface() {
    let pages = |i: reprisekit::interface::Interface| {
        let sheet = under(i.as_str());
        let mut forms: Vec<(String, Form)> = Page::all()
            .map(|p| (p.label().to_string(), sheet.pages[p.index()].clone()))
            .collect();
        let mut managed = remote_desktop(Area::MIN, None, false, Some(&Prints::default()));
        let logins = super::Logins {
            enabled: true,
            port: 63389,
            running: true,
        };
        super::show_logins(&mut managed, Some(logins), Some("192.168.100.200"));
        forms.push(("Remote Desktop, managed".into(), managed));
        let side = with(&Settings {
            interface: i.as_str().into(),
            taskbar_position: "right".into(),
            ..Settings::default()
        });
        let side = side.pages[Page::Taskbar.index()].clone();
        forms.push(("Taskbar on the right".into(), side));
        let region = crate::regionpage::filled(Area::MIN);
        forms.push(("Region and Language, filled".into(), region));
        let mut login = sheet.pages[Page::LoginManager.index()].clone();
        super::login::show_other_manager(&mut login, Some("plasmalogin"));
        forms.push(("Login Manager, another display manager".into(), login));
        let still = with(&Settings {
            interface: i.as_str().into(),
            reduce_motion: true,
            ..Settings::default()
        });
        for p in [Page::Taskbar, Page::VirtualDesktops] {
            let label = format!("{}, reduce motion", p.label());
            forms.push((label, still.pages[p.index()].clone()));
        }
        for (k, c) in capture_sheets().iter().enumerate() {
            let label = format!("Screen Capture, other rows {k}");
            forms.push((label, c.pages[Page::ScreenCapture.index()].clone()));
        }
        forms.extend(display_notes());
        forms
    };
    let over = reprisekit::interfaces::form_overflows(|i, _, _| pages(i));
    assert!(over.is_empty(), "{}", over.join("\n"));
    let over = reprisekit::interfaces::overflows(|i, theme, text| {
        let px = theme.fonts.size_px;
        let mut over = Vec::new();
        for (name, form) in pages(i) {
            for it in &form.items {
                if let Control::Button { label, .. } = &it.control {
                    let label = reprisekit::text::split_mnemonic(label).0;
                    let by = text.ink_width(&label, false, px) + 12 - theme.text.len(it.rect.width);
                    if by > 0 {
                        over.push((format!("{name}, {label}"), it.id, by));
                    }
                }
            }
        }
        over
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// The Display page beside a second display, with its sensor note, then with its scale warning
/// (200% leaves the 1920 x 1080 panel 960 x 540).
fn display_notes() -> Vec<(String, Form)> {
    use crate::displaypage::{self, Display, test_head};
    let mut d = Display::with_heads(vec![test_head("eDP-1"), test_head("DP-1")]);
    d.sensor = Some(false);
    let sensor = displaypage::page(&d, Area::MIN);
    d.pick_scale(4);
    vec![
        ("Display, sensor note".into(), sensor),
        (
            "Display, scale warning".into(),
            displaypage::page(&d, Area::MIN),
        ),
    ]
}

/// The dialogs the pages open fit their text too, with long layout, variant and program names.
#[test]
fn every_dialog_fits_its_text_under_every_interface() {
    let reg = reprisefs::xkb::parse(
        "<layoutList>\
         <layout><configItem><name>us</name><description>English (US)</description>\
         </configItem><variantList><variant><configItem><name>intl</name>\
         <description>English (US, intl., with dead keys)</description></configItem>\
         </variant></variantList></layout>\
         <layout><configItem><name>hu</name><description>Hungarian</description>\
         </configItem><variantList><variant><configItem><name>101_qwerty_comma_dead</name>\
         <description>Hungarian (QWERTY, 101-key, comma, dead keys)</description>\
         </configItem></variant></variantList></layout>\
         </layoutList>",
    );
    let app = |name: &str| {
        let entry = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=true\n");
        reprisefs::apps::parse_desktop(&entry, &"a.desktop".parse().unwrap()).unwrap()
    };
    let long = Shortcut::new(
        "Super+Shift+Alt+Page_Down",
        "spawn",
        "flatpak run org.example.App",
    );
    let over = reprisekit::interfaces::form_overflows(|_, _, _| {
        let mut forms = vec![
            (
                "Add Item".into(),
                crate::additem::AddItemDialog::new(
                    vec![app("LibreOffice Impress"), app("Text Editor")],
                    "foot",
                )
                .form,
            ),
            (
                "Add Layout".into(),
                crate::layoutdlg::LayoutDialog::new(&reg).form,
            ),
            (
                "Keep display".into(),
                crate::monitordlg::MonitorDialog::new(15, None).form,
            ),
            (
                "Rename".into(),
                crate::renamedlg::NameBox::new("Documents").form,
            ),
            (
                "Shortcut".into(),
                crate::shortcutdlg::ShortcutDialog::new(Some(&long), vec![]).form,
            ),
            (
                "Shortcut taken".into(),
                crate::shortcutdlg::ShortcutDialog::new(
                    Some(&Shortcut::new("Super+Ctrl+Shift+Left", "close", "")),
                    vec![Shortcut::new(
                        "Super+Ctrl+Shift+Left",
                        "desktop-carry-prev",
                        "",
                    )],
                )
                .form,
            ),
            (
                "Program shortcut".into(),
                crate::shortcutdlg::ShortcutDialog::for_program("Ctrl+Alt+T", vec![]).form,
            ),
        ];
        let rule = crate::windowrules::Rule {
            app_id: "org.example.ALongProgramName".into(),
            title: Some("*a long window title*".into()),
            output: Some("Dell Inc.|DELL U2723QE|ABC123".into()),
            tab_group: Some("shells".into()),
            ..Default::default()
        };
        forms.push((
            "Window rule".into(),
            crate::ruledlg::RuleDialog::new(Some(&rule), vec!["DP-1".into()]).form,
        ));
        forms.push((
            "Password Prompts".into(),
            crate::promptsdlg::PromptsDialog::new(
                &["ksecretd".into(), "/usr/lib/kf6/kiod6".into()],
                vec![app("KDE Wallet Service with a long name")],
            )
            .form,
        ));
        for kind in reprisekit::saver::Kind::ALL {
            let d = crate::saverdlg::SaverDialog::new(kind, &Settings::default());
            forms.push((format!("{kind:?} settings"), d.form));
        }
        forms
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// Checks one [`row_pins`] per state in `states` against `tests/pins/<name>.txt`.
#[track_caller]
fn check_rows(name: &str, states: &[&str], rows: &[[u64; 3]]) {
    assert_eq!(states.len(), rows.len(), "{name}: one state per row");
    let got: Vec<_> = states
        .iter()
        .zip(rows)
        .flat_map(|(state, row)| {
            ["Classic", "Blue", "Glass"]
                .into_iter()
                .zip(row)
                .map(move |(look, &h)| (format!("{state} {look}"), h))
        })
        .collect();
    pin(name, &got);
}

/// [`reprisekit::pins::check_file`] on `tests/pins/<name>.txt`.
#[track_caller]
fn pin(name: &str, got: &[(String, u64)]) {
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join(format!("{name}.txt")), got);
}

/// A hash of `row` of `form` drawn in each of Classic, Blue and Glass, with the test fonts.
fn row_pins(form: &form::Form, row: Rect) -> [u64; 3] {
    row_pins_at(form, row, 1)
}

/// [`row_pins`] at output scale `scale`.
fn row_pins_at(form: &form::Form, row: Rect, scale: i32) -> [u64; 3] {
    row_crops(form, row, scale).map(|c| reprisekit::pins::fnv(&c))
}

/// [`row_pins`] of `page` on `sheet`, `row` in the coordinates the page was built in.
fn sheet_row_pins(sheet: &PropSheet, page: Page, row: Rect) -> [u64; 3] {
    row_pins(&sheet.pages[page.index()], on_sheet(sheet, row))
}

/// [`sheet_row_pins`] of the group `id` on `page`, cropped to the rect the page lays it out at.
fn group_pins(sheet: &PropSheet, page: Page, id: &str) -> [u64; 3] {
    sheet_row_pins(sheet, page, rect(sheet, page, id))
}

/// `row`, in the coordinates a page was built in, where `sheet` draws it.
fn on_sheet(sheet: &PropSheet, row: Rect) -> Rect {
    let (dx, dy) = sheet.page_offset();
    Rect::new(row.x + dx, row.y + dy, row.width, row.height)
}

/// `row` of `form` drawn in each of Classic, Blue and Glass at output scale `scale`, with the
/// test fonts.
fn row_crops(form: &form::Form, row: Rect, scale: i32) -> [Canvas; 3] {
    use reprisekit::interface::Interface;
    reprisekit::pins::fonts();
    let row = row.scaled(scale);
    [Interface::Classic, Interface::Blue, Interface::Glass].map(|i| {
        let theme = Theme {
            access_keys: true,
            ..reprisekit::interfaces::theme_for(i).scaled(scale)
        };
        let text = TextRenderer::load(&theme.fonts);
        let mut c = Canvas::new(row.right() as u32, row.bottom() as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(
            &mut c,
            &text,
            &theme.paint(),
            form,
            false,
            theme.fonts.size_px,
        );
        c.copy_rect(row)
    })
}

/// A group pinned off a sheet draws its frame within 3 px of both edges of the crop in every
/// look.
#[test]
fn sheet_group_pins_hold_the_whole_group() {
    let sheet = built();
    for (page, id) in [
        (Page::TextKeys, "shortcuts_group"),
        (Page::PointerAlerts, "mouse_keys_group"),
        (Page::Touchpad, "touchpad_group"),
        (Page::Advanced, "turnoff_group"),
    ] {
        let row = rect(&sheet, page, id);
        let crops = row_crops(&sheet.pages[page.index()], on_sheet(&sheet, row), 1);
        for (look, c) in ["Classic", "Blue", "Glass"].iter().zip(&crops) {
            let drawn = |x: i32| (1..row.height).any(|y| c.get(x, y) != c.get(x, 0));
            let w = row.width;
            assert!(
                (0..3).any(drawn),
                "{id} under {look} draws at its left edge"
            );
            assert!(
                (w - 3..w).any(drawn),
                "{id} under {look} draws at its right edge"
            );
        }
    }
}

/// JPG, Constant bitrate, AV1 through its CPU encoder and FLAC, with what plays recorded.
fn capture_other() -> Settings {
    Settings {
        screenshot_format: "jpg".into(),
        recording_rate: "constant".into(),
        recording_codec: "av1".into(),
        recording_encoder: "software".into(),
        recording_audio_codec: "flac".into(),
        screenshot_record_sound: true,
        ..Settings::default()
    }
}

/// The sheet for `s` with its Screen Capture page shown after `probe`.
fn capture_probed(s: &Settings, probe: &crate::capturepage::ProbeState) -> PropSheet {
    let mut sheet = with(s);
    crate::capturepage::show_probe(&mut sheet.pages[Page::ScreenCapture.index()], s, probe);
    sheet
}

/// Sheets whose Screen Capture page shows the JPG, JPEG XL, bitrate, Constant and FLAC rows, a
/// codec-named Software row, the failed probe's status and the longest stand-in status.
fn capture_sheets() -> [PropSheet; 4] {
    use crate::capturepage::ProbeState;
    use repriseconf::recording::{AudioCodec, Codec, Probed};
    use repriseconf::remote::EncoderChoice;
    let stand_in = Settings {
        recording_codec: "h265".into(),
        recording_encoder: "vulkan".into(),
        ..Settings::default()
    };
    let software = Probed {
        video: vec![(Codec::H265, EncoderChoice::Software)],
        audio: vec![AudioCodec::Aac],
    };
    [
        with(&Settings {
            screenshot_format: "jpg".into(),
            recording_rate: "average".into(),
            recording_audio_codec: "flac".into(),
            ..Settings::default()
        }),
        with(&Settings {
            screenshot_format: "jxl".into(),
            ..Settings::default()
        }),
        capture_probed(&capture_other(), &ProbeState::Failed),
        capture_probed(&stand_in, &ProbeState::Done(software)),
    ]
}

/// The sheet under `interface`, its Start menu in the interface's own style.
fn under(interface: &str) -> PropSheet {
    with(&Settings {
        interface: interface.into(),
        startmenu_style: Settings::for_interface(interface).startmenu_style,
        ..Settings::default()
    })
}

fn pick(s: &mut PropSheet, got: &mut Settings, page: Page, id: &str, row: usize) {
    if let Some(Control::Combo(c)) = s.pages[page.index()].item_mut(id).map(|i| &mut i.control) {
        c.selected = row;
    }
    read_one(s, id, got);
    follow(s, got);
}

fn tick(s: &mut PropSheet, got: &mut Settings, page: Page, id: &str, on: bool) {
    if let Some(Control::Check { checked, .. }) =
        s.pages[page.index()].item_mut(id).map(|i| &mut i.control)
    {
        *checked = on;
    }
    read_one(s, id, got);
    follow(s, got);
}

fn rows(s: &PropSheet, page: Page, id: &str) -> (Vec<String>, usize) {
    match &s.pages[page.index()]
        .item(id)
        .unwrap_or_else(|| panic!("{id} is on {}", page.label()))
        .control
    {
        Control::Combo(c) => (c.items.iter().map(|i| i.text.clone()).collect(), c.selected),
        _ => panic!("{id} is a combo"),
    }
}

/// The lists the host draws over the Startup, Keyboard and Privacy pages move with
/// their pages: right of the sheet's list, inside the page, flush with the buttons under them.
#[test]
fn the_side_lists_move_with_their_pages() {
    let text = TextRenderer::load(&FontConfig::default());
    let s = built();
    let page = s.layout(&text, Theme::default().fonts.size_px).page;
    let list = s.on_page(list(Area::MIN));
    assert_eq!((list.x, list.y, list.width), (178, 44, 358));
    assert!(list.x >= page.x && list.right() <= page.right() && list.bottom() <= page.bottom());
    let remove = s.pages[Page::Startup.index()].item(REMOVE).unwrap().rect;
    assert_eq!(
        remove.right(),
        list.right(),
        "Remove is flush with the list"
    );
    let shortcuts = s.on_page(shortcuts(Area::MIN));
    let delete = s.pages[Page::Shortcuts.index()]
        .item(SC_REMOVE)
        .unwrap()
        .rect;
    assert_eq!(delete.right(), shortcuts.right());
    let forget = rect(&s, Page::Privacy, FORGET);
    assert_eq!(
        forget.right(),
        Area::MIN.gright(),
        "Forget keeps to the group's edge"
    );
}

/// A window shorter than the sheet cuts off the pages' free foot before anything else.
#[test]
fn a_window_shorter_than_the_sheet_takes_the_foot_first() {
    let s = built();
    let (w, h) = s.size;
    let foot = |cut: i32| Area::shown(&s, (w, h - cut)).foot;
    assert_eq!(
        [foot(0), foot(10), foot(FOOT), foot(60)],
        [FOOT, FOOT - 10, 0, 0]
    );
    assert_eq!(Area::of(&s).foot, FOOT);
}

fn icon_themes() -> Vec<registry::ThemeRow> {
    let row = |id: &str, name: &str| registry::ThemeRow {
        id: id.into(),
        name: name.into(),
    };
    vec![row("Adwaita", "Adwaita"), row("hicolor", "Hicolor")]
}

fn reg() -> Vec<Layout> {
    reprisefs::xkb::parse(
        "<layoutList>\
         <layout><configItem><name>us</name><shortDescription>en</shortDescription>\
         <description>English (US)</description></configItem></layout>\
         <layout><configItem><name>hu</name><shortDescription>hu</shortDescription>\
         <description>Hungarian</description></configItem></layout>\
         </layoutList>",
    )
}

fn models() -> Vec<reprisefs::xkb::Model> {
    reprisefs::xkb::parse_models(
        "<modelList>\
         <model><configItem><name>pc105</name><description>Generic 105-key PC</description></configItem></model>\
         <model><configItem><name>applealu_ansi</name><description>Apple Aluminium (ANSI)</description></configItem></model>\
         </modelList>",
    )
}

fn cursor_themes() -> Vec<String> {
    vec!["Adwaita".into(), "breeze_cursors".into()]
}

fn sound_themes() -> Vec<String> {
    vec!["freedesktop".into(), "ocean".into()]
}

fn gtk_themes() -> Vec<String> {
    vec!["Adwaita".into(), "Arc-Dark".into()]
}

fn first_ink(c: &Canvas, r: Rect) -> Option<i32> {
    (r.x..r.right()).find(|&x| (r.y..r.bottom()).any(|y| c.get(x, y) & 0xFF < 0xA0))
}

/// The text under a check box or radio starts at that choice's label column in
/// every look: the shortcuts note, the indented rows on Virtual Desktops and the
/// Night Light times row under "At fixed times". That row takes the check
/// box's column, so under Classic and Blue, whose radio label sits a pixel left
/// of a check box's, it starts a pixel right of the radio's.
#[test]
fn lines_under_a_choice_start_at_its_label_in_every_look() {
    reprisekit::pins::fonts();
    use reprisekit::interface::Interface;
    let text = TextRenderer::load(&FontConfig::default());
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        let cm = theme.look.controls_at_100();
        for (form, choice, under, past) in [
            (
                text_and_keys(Area::MIN),
                "key_shortcuts",
                "shortcuts_note",
                0,
            ),
            (
                virtual_desktops(Area::MIN),
                "use_desktops",
                "desktops_label",
                0,
            ),
            (
                night_light(Area::MIN),
                "nl_fixed",
                "nl_from_label",
                cm.check_label - cm.radio_label,
            ),
        ] {
            let mut c = Canvas::new(420, CLIENT.1 as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            form::draw(&mut c, &text, &theme.paint(), &form, false, 11);
            let at = |id: &str| {
                let it = form.item(id).unwrap();
                let r = it.placed(&cm);
                Rect::new(r.x - 4, r.y, 60, 13)
            };
            let box_x = form.item(choice).unwrap().rect.x;
            let label = Rect {
                x: box_x + 14,
                ..at(choice)
            };
            assert_eq!(
                first_ink(&c, at(under)),
                first_ink(&c, label).map(|x| x + past),
                "{i:?}: {under} starts {past} px past {choice}'s label"
            );
        }
    }
}

/// A long note holds its text as one line and wraps it to its own width: on the widest page it
/// draws in the rows its whole text needs there, and on the smallest it fits its rect.
#[test]
fn a_long_note_wraps_to_the_width_of_its_page() {
    use reprisekit::classic::widgets::LINE_H;
    reprisekit::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let src = registry::Sources {
        icon_themes: &[],
        gtk_themes: &[],
        qt_tools: false,
        cursor_themes: &[],
        sound_themes: &[],
        layouts: &[],
        models: &[],
        system_layout: &system_layout(None, None),
        heads: &[],
        smooth_w: SMOOTH_W,
    };
    let notes = [
        (Page::Advanced, "note"),
        (Page::NightLight, "nl_note"),
        (Page::Backup, "backup_left_out"),
        (Page::Privacy, "clip_access_note"),
        (Page::Network, "proxy_note"),
        (Page::Search, "search_providers_note"),
        (Page::Search, super::desktop::CONTENTS_NOTE),
        (Page::WindowRules, "window_rules_note"),
    ];
    let wide = Area {
        w: Area::W_MAX,
        ..Area::MIN
    };
    for a in [Area::MIN, wide] {
        for (p, id) in notes {
            let mut form = registry::build(p, &src, a);
            show_contents(&mut form, Some(true));
            let it = form.item(id).unwrap();
            let r = it.rect;
            let Control::Lines(lines) = &it.control else {
                panic!("{id} is a note");
            };
            assert_eq!(lines.len(), 1, "{id} holds its text as one line");
            let needs = wrapped(text.dialog(form.font), lines, r, px).len() as i32;
            let mut c = Canvas::new(r.right() as u32 + 4, r.bottom() as u32 + 4);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            form::draw(&mut c, &text, &theme.paint(), &form, false, px);
            let inked = (0..r.height / LINE_H)
                .filter(|k| {
                    let row = Rect::new(r.x, r.y + k * LINE_H, r.width, LINE_H);
                    first_ink(&c, row).is_some()
                })
                .count() as i32;
            assert_eq!(
                inked,
                needs,
                "{id} on {} at {} px draws in {needs} rows",
                p.label(),
                a.w
            );
        }
    }
}

/// Note `lines` wrapped through the form's dialog font `text` to `r`'s width at `px` as the form
/// draws them, which must fit `r`'s rows.
fn wrapped(text: &TextRenderer, lines: &[String], r: Rect, px: u32) -> Vec<String> {
    let wrapped: Vec<String> = reprisekit::text::wrap(text, &lines.join(" "), r.width, px)
        .into_iter()
        .map(|l| l.text.into_owned())
        .collect();
    let rows = r.height / reprisekit::classic::widgets::LINE_H;
    assert!(
        wrapped.len() as i32 <= rows,
        "{} fits its {rows} rows at {} px",
        lines.join(" "),
        r.width
    );
    wrapped
}

/// Page `p` at `a` with its key note filled from `binds`: Search, Screen Capture or Magnifier.
fn key_note_page(p: Page, a: Area, binds: &[Shortcut]) -> Form {
    let src = registry::Sources {
        icon_themes: &[],
        gtk_themes: &[],
        qt_tools: false,
        cursor_themes: &[],
        sound_themes: &[],
        layouts: &[],
        models: &[],
        system_layout: &system_layout(None, None),
        heads: &[],
        smooth_w: SMOOTH_W,
    };
    let mut form = match p {
        Page::ScreenCapture => {
            let s = Settings {
                shortcuts: binds.to_vec(),
                ..Settings::default()
            };
            return crate::capturepage::page(&s, a);
        }
        _ => registry::build(p, &src, a),
    };
    match p {
        Page::Search => {
            let (note, short) = search_note(binds);
            form.set_note(SEARCH_NOTE, note, short);
        }
        _ => crate::magnifierpage::show_keys(&mut form, binds),
    }
    form
}

/// On a wide page the Search, Screen Capture and Magnifier key notes take only the rows they
/// draw: their group ends that much sooner and what follows moves up.
#[test]
fn a_key_note_on_a_wide_page_gives_back_the_rows_it_does_not_draw() {
    use reprisekit::classic::widgets::LINE_H;
    reprisekit::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let wide = Area {
        w: Area::W_MAX,
        ..Area::MIN
    };
    let notes = [
        (Page::Search, SEARCH_NOTE, Some("launcher_search_group")),
        (Page::ScreenCapture, crate::capturepage::RECORD_NOTE, None),
        (Page::MagnifierFilters, "mag_note", Some("mag_group")),
    ];
    for (p, id, group) in notes {
        let mut form = key_note_page(p, wide, &Settings::default().shortcuts);
        form.view = Some(form::View {
            rect: Rect::new(0, 0, Area::W_MAX + 40, 560),
            keep: &[],
        });
        let mut c = Canvas::new(Area::W_MAX as u32 + 40, 560);
        form::draw(&mut c, &text, &theme.paint(), &form, false, px);
        let note = form.item(id).unwrap();
        let Control::Lines(lines) = &note.control else {
            panic!("{id} is a note");
        };
        let rows =
            reprisekit::text::wrap(text.dialog(form.font), &lines[0], note.rect.width, px).len();
        let gave = note.rect.height - rows as i32 * LINE_H;
        assert!(gave > 0, "{id} draws fewer rows than it was built with");
        let r = form.rect(id).unwrap();
        assert_eq!(r.height, rows as i32 * LINE_H, "{id} takes {rows} rows");
        if let Some(g) = group {
            let built = form.item(g).unwrap().rect;
            let now = form.rect(g).unwrap();
            assert_eq!(
                (now.y, now.height),
                (built.y, built.height - gave),
                "{g} ends {gave} px sooner"
            );
        }
        for it in form
            .items
            .iter()
            .filter(|it| it.rect.y >= note.rect.bottom())
        {
            assert_eq!(
                form.rect(it.id).map(|r| r.y),
                Some(it.rect.y - gave),
                "{} moves up {gave} px",
                it.id
            );
        }
    }
}

/// In every look, the Search, Screen Capture and Magnifier key notes draw their whole sentence
/// wherever it fits their rows at the page's width, on fewer rows on a wide page, and their
/// shorter wording where long keys make it too long.
#[test]
fn a_key_note_keeps_its_long_sentence_where_it_fits_its_page() {
    use reprisekit::interface::Interface;
    reprisekit::pins::fonts();
    let page = key_note_page;
    let wide = Area {
        w: Area::W_MAX,
        ..Area::MIN
    };
    let defaults = Settings::default().shortcuts;
    let long_keys: Vec<Shortcut> = ["launcher", "record-screen", "zoom-in", "zoom-out"]
        .into_iter()
        .flat_map(|action| {
            [
                "Super+Ctrl+Alt+Shift+XF86AudioRaiseVolume",
                "Super+Ctrl+Alt+Shift+XF86MonBrightnessUp",
            ]
            .map(|keys| Shortcut::new(keys, action, ""))
        })
        .collect();
    let notes = [
        (Page::Search, SEARCH_NOTE),
        (Page::ScreenCapture, crate::capturepage::RECORD_NOTE),
        (Page::MagnifierFilters, "mag_note"),
    ];
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let drawn = |form: &Form| {
            let mut c = Canvas::new(Area::W_MAX as u32 + 40, 560);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            form::draw(&mut c, &text, &theme.paint(), form, false, px);
            c
        };
        let with_note = |form: &Form, id: &str, note: &str| {
            let mut form = form.clone();
            form.set_note(id, note.to_string(), None);
            drawn(&form)
        };
        let rows = |form: &Form, id: &str| {
            let note = form.item(id).unwrap();
            let Control::Lines(lines) = &note.control else {
                panic!("{id} is a note");
            };
            reprisekit::text::wrap(text.dialog(form.font), &lines[0], note.rect.width, px).len()
        };
        for (p, id) in notes {
            let own = |form: &Form| match &form.item(id).unwrap().control {
                Control::Lines(lines) => lines[0].clone(),
                _ => panic!("{id} is a note"),
            };
            let short = |form: &Form| form.item(id).unwrap().short.clone().unwrap();
            for a in [Area::MIN, wide] {
                let form = page(p, a, &defaults);
                assert!(
                    drawn(&form) == with_note(&form, id, &own(&form)),
                    "{i:?} {id} at {} px draws its whole sentence",
                    a.w
                );
            }
            let (narrow, wide_form) = (page(p, Area::MIN, &defaults), page(p, wide, &defaults));
            assert!(
                rows(&wide_form, id) < rows(&narrow, id),
                "{i:?} {id} takes fewer rows on a wide page"
            );
            let form = page(p, Area::MIN, &long_keys);
            assert!(
                drawn(&form) == with_note(&form, id, &short(&form)),
                "{i:?} {id} with long keys at {} px draws its shorter wording",
                Area::MIN.w
            );
            assert!(drawn(&form) != with_note(&form, id, &own(&form)));
            let form = page(p, wide, &long_keys);
            assert!(
                drawn(&form) == with_note(&form, id, &own(&form)),
                "{i:?} {id} with long keys at {} px draws its whole sentence",
                wide.w
            );
        }
    }
}

fn built() -> PropSheet {
    with(&Settings::default())
}

fn rect(sheet: &PropSheet, page: Page, id: &str) -> Rect {
    let r = sheet.pages[page.index()]
        .item(id)
        .unwrap_or_else(|| panic!("{id} is on {}", page.label()))
        .placed(&reprisekit::controls::metrics::ControlMetrics::CLASSIC);
    let (dx, dy) = sheet.page_offset();
    Rect::new(r.x - dx, r.y - dy, r.width, r.height)
}

/// `page`'s Tab stops from its first down, short of the sheet's buttons.
fn tab_order(s: &mut PropSheet, page: Page) -> Vec<&'static str> {
    let form = &mut s.pages[page.index()];
    let mut order = Vec::new();
    let mut moved = form.focus_edge(false);
    while moved {
        order.push(form.items[form.focus().unwrap()].id);
        moved = form.tab_no_wrap(false);
    }
    order.retain(|id| {
        ![
            propsheet::OK,
            propsheet::CANCEL,
            propsheet::APPLY,
            propsheet::RESTORE,
        ]
        .contains(id)
    });
    order
}

/// The page's inside ends 38 px over the sheet's foot, and a control built past that is cut: the
/// page doesn't scroll to it.
#[test]
fn every_pages_controls_end_inside_the_page_in_every_interface() {
    let end = CLIENT.1 - 38;
    let mut past = Vec::new();
    for i in ["classic", "blue", "glass"] {
        let s = under(i);
        for page in Page::all() {
            let items = s.pages[page.index()].items.iter();
            // A note's rect holds more rows than its text takes.
            let shown = items.filter(|it| !matches!(it.control, Control::Lines(_)));
            for it in shown.filter(|it| it.rect.y < end && it.rect.bottom() > end) {
                past.push(format!("{i} {}: {} {:?}", page.label(), it.id, it.rect));
            }
        }
    }
    assert!(past.is_empty(), "{past:#?}");
}

/// Each pair of `page`'s Tab stops in a row reads in order: left to right when they share a
/// row, else down the page, at 100% and in the grown layout at 125%. Background's two columns are
/// pinned by their own test.
#[test]
fn every_page_tabs_in_reading_order_in_every_interface() {
    use reprisekit::interface::Interface;
    let mut pairs = 0;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut s = with(&Settings {
            interface: i.as_str().into(),
            ..Settings::default()
        });
        for pct in [100, 125] {
            s.drawn_with(
                &reprisekit::interfaces::theme_for(i)
                    .with_text_size(pct)
                    .paint(),
            );
            for page in Page::all().filter(|p| *p != Page::Background) {
                let order = tab_order(&mut s, page);
                let form = &s.pages[page.index()];
                for pair in order.windows(2) {
                    let (a, b) = (form.rect(pair[0]).unwrap(), form.rect(pair[1]).unwrap());
                    let same_row = a.y < b.bottom() && b.y < a.bottom();
                    let reads = match same_row {
                        true => b.x > a.x,
                        false => b.y >= a.bottom(),
                    };
                    assert!(
                        reads,
                        "{} {pct}% {}: {} at {a:?} then {} at {b:?} in {order:?}",
                        i.as_str(),
                        page.label(),
                        pair[0],
                        pair[1]
                    );
                    pairs += 1;
                }
            }
        }
    }
    assert!(pairs > 0, "the pages have Tab stops to check");
}

fn inside_page(sheet: &PropSheet, page: Page) {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let p = sheet.layout(&text, px).page;
    for item in &sheet.pages[page.index()].items {
        let r = item.placed(&reprisekit::controls::metrics::ControlMetrics::CLASSIC);
        if matches!(
            item.id,
            propsheet::OK | propsheet::CANCEL | propsheet::APPLY
        ) {
            continue;
        }
        assert!(
            r.x >= p.x && r.y >= p.y && r.right() <= p.right() && r.bottom() <= p.bottom(),
            "{} at {r:?} escapes the page {p:?}",
            item.id
        );
    }
}

/// A label's text, one entry per line.
fn lines(s: &PropSheet, page: Page, id: &str) -> Vec<String> {
    match &s.pages[page.index()]
        .item(id)
        .unwrap_or_else(|| panic!("{id} is on {}", page.label()))
        .control
    {
        Control::Label { text, .. } => vec![text.clone()],
        Control::Lines(l) => l.clone(),
        Control::Check { label, .. } => vec![label.clone()],
        _ => panic!("{id} is a label"),
    }
}

/// An up-down whose value has a unit has a `_units` label starting within 8 px right of it on
/// its text row, as placed (indents under a check box included).
#[test]
fn every_spin_shows_its_unit() {
    use reprisekit::interface::Interface;
    const COUNTS: [&str; 7] = [
        "desktops",
        crate::menupage::PROGRAMS,
        crate::capturepage::JXL_EFFORT,
        crate::capturepage::FLAC_COMPRESSION,
        super::system::REMOTE_PORT,
        super::login::LOGIN_PORT,
        super::login::LOGIN_SESSIONS,
    ];
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let cm = reprisekit::interfaces::theme_for(i).look.controls_at_100();
        let s = under(i.as_str());
        let mut missing = Vec::new();
        let mut seen = 0;
        let capture = capture_sheets().map(|c| c.pages[Page::ScreenCapture.index()].clone());
        let forms = Page::all()
            .map(|p| (p, &s.pages[p.index()]))
            .chain(capture.iter().map(|f| (Page::ScreenCapture, f)));
        for (p, f) in forms {
            for u in f
                .items
                .iter()
                .filter(|it| matches!(it.control, Control::UpDown(_)))
            {
                if COUNTS.contains(&u.id) || super::network::PROXY_PORTS.contains(&u.id) {
                    continue;
                }
                seen += 1;
                let r = u.placed(&cm);
                let unit = f.items.iter().any(|l| {
                    matches!(l.control, Control::Label { .. })
                        && l.id.ends_with("_units")
                        && l.placed(&cm).y == r.y + 4
                        && (r.right()..=r.right() + 8).contains(&l.placed(&cm).x)
                });
                if !unit {
                    missing.push(format!("{}: {}", p.label(), u.id));
                }
            }
        }
        assert!(seen > 0, "{}: the sweep finds the up-downs", i.as_str());
        assert!(
            missing.is_empty(),
            "{}: no unit after {missing:?}",
            i.as_str()
        );
    }
}

fn enabled_on(s: &PropSheet, page: Page, id: &str) -> bool {
    enabled(&s.pages[page.index()], id)
}

/// Whether `id` on `f` is lit; panics for a control with no greyed state.
fn enabled(f: &Form, id: &str) -> bool {
    match &f.item(id).unwrap_or_else(|| panic!("{id}")).control {
        Control::Check { enabled, .. }
        | Control::Label { enabled, .. }
        | Control::Edit { enabled, .. }
        | Control::Button { enabled, .. }
        | Control::Radio { enabled, .. } => *enabled,
        Control::Combo(c) => c.enabled,
        Control::UpDown(u) => u.enabled,
        Control::TrackBar(t) => t.enabled,
        Control::Time(t) => t.enabled,
        Control::Memo(m) => m.enabled,
        _ => panic!("{id} has no greyed state here"),
    }
}

#[test]
fn values_go_in_and_come_back_out() {
    let want = Settings {
        desktop_icons: false,
        hide_extensions: true,
        wallpaper_position: "tile".into(),
        background: "#336699".into(),
        system_icons: vec!["computer".into(), "recycle-bin".into()],
        start_icon: false,
        preview_taskbar: false,
        osd_caps_lock: false,
        osd_num_lock: false,
        osd_layout: false,
        auto_rotate: false,
        previews_fps: 24,
        switcher_style: "thumbnails".into(),
        screenshot_save: false,
        clipboard_history: false,
        desktops: 9,
        desktop_animation: "zoom".into(),
        desktop_animation_ms: 400,
        remember_windows: false,
        session_restore: true,
        session_exclude: vec!["foot".into(), "steam*".into()],
        session_end_processes: false,
        clipboard_terminal_apps: vec!["st".into()],
        taskbar_attention_flash: 5,
        restart_notice: false,
        hibernate: "zzz".into(),
        lock_on_sleep: false,
        taskbar_height: 32,
        icon_theme: "hicolor".into(),
        font_family: "Verdana".into(),
        color_scheme: "Brick".into(),
        ..Settings::default()
    };
    let sheet = with(&want);

    let mut got = Settings::default();
    read_all(&sheet, &mut got);
    assert_eq!(got, want);

    let glass = Settings {
        interface: "glass".into(),
        glass_color: "ruby".into(),
        glass_intensity: 70,
        glass_transparency: false,
        glass_blur: 4,
        glass_streaks: false,
        glass_fast_drag: false,
        glass_blur_frames: false,
        glass_opaque_max: false,
        ..Settings::default()
    };
    let sheet = with(&glass);
    let mut got = Settings {
        interface: "glass".into(),
        ..Settings::default()
    };
    read_all(&sheet, &mut got);
    assert_eq!(got, glass);
}

#[test]
fn only_the_control_that_changed_is_read_back() {
    // Past the idle up-down's maximum: the control has to clamp it to show it at
    // all, but that clamp must not reach `Settings` and be written over a key the user never touched.
    let want = Settings {
        lock_after: 99_999_999,
        ..Settings::default()
    };
    let sheet = with(&want);

    let mut got = want.clone();
    read_one(&sheet, "taskbar_height", &mut got);
    assert_eq!(
        got.lock_after, 99_999_999,
        "an untouched field keeps what the file said"
    );

    // Naming it is the user having worked it, and then the clamp is what they see and what gets written.
    read_one(&sheet, "lock_after", &mut got);
    assert_eq!(got.lock_after, 1440 * 60);
}

#[test]
fn lock_after_is_in_minutes_and_rounds_a_part_of_one_up() {
    for (seconds, minutes) in [(0, 0), (45, 1), (600, 10), (601, 11)] {
        let mut got = Settings {
            lock_after: seconds,
            ..Settings::default()
        };
        let mut sheet = with(&got);
        let form = &mut sheet.pages[Page::ScreenSaverLock.index()];
        let Some(Control::UpDown(u)) = form.item_mut("lock_after").map(|i| &mut i.control) else {
            panic!("an up-down");
        };
        assert_eq!(u.value(), minutes, "{seconds} s");
        u.set(5);
        read_one(&sheet, "lock_after", &mut got);
        assert_eq!(got.lock_after, 300);
    }
}

/// Writes target/reprise-settings-<page>.png for each page.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_the_pages() {
    let theme = Theme {
        access_keys: true,
        ..Theme::default()
    };
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let two = Settings {
        kb_layout: "us,hu".into(),
        ..Settings::default()
    };
    let mut sheet = with(&two);
    fill_layouts(
        &mut sheet,
        &two,
        &reg(),
        &system_layout(None, None),
        Some(1),
    );
    let ground = (theme.colors.window, theme.colors.window_text);
    let pic = crate::cursors::preview(
        reprisebus::testsession::ICONS,
        32,
        preview_size(Area::MIN, reprisekit::theme::TextUnits::ONE),
        ground,
        1,
    );
    sheet.pages[Page::Cursor.index()].set_picture(CURSOR_PREVIEW, pic);
    backgroundpage::show(
        &mut sheet.pages[Page::Background.index()],
        &two,
        "",
        None,
        None,
        false,
    );
    let mut lv = new_list();
    let entries: Vec<Entry> = [
        (
            "reprise-sound",
            "Sounds and Audio Devices",
            "reprise-sound --tray",
            false,
        ),
        ("nm-applet", "Network", "nm-applet", false),
        ("mine", "My Script", "/home/user/bin/mine", true),
    ]
    .iter()
    .map(|(id, name, exec, user)| Entry {
        id: (*id).into(),
        name: (*name).into(),
        exec: (*exec).into(),
        exec_line: (*exec).into(),
        hidden: false,
        only_show_in: Vec::new(),
        not_show_in: Vec::new(),
        try_exec: None,
        path: None,
        terminal: false,
        under_systemd: false,
        user: *user,
        stand_in: false,
    })
    .collect();
    fill_list(&mut lv, &entries, &Default::default(), &[true, false, true]);
    lv.selection.set_only(Some(0));
    let mut places = new_permission_list();
    fit_permission_columns(
        &mut places,
        &reprisekit::controls::metrics::ControlMetrics::CLASSIC,
        permissions(Area::MIN),
    );
    fill_permissions(
        &mut places,
        &[
            ("Maps".into(), "Location".into(), true),
            (
                "org.example.Talk".into(),
                "Capture keyboard and mouse".into(),
                true,
            ),
            (
                "org.example.Weather".into(),
                "Run in background".into(),
                false,
            ),
        ],
    );
    let keyboard = crate::model::load(
        "[[global_shortcuts]]\napp = \"org.example.Talk\"\nid = \"talk\"\n\
         description = \"Hold to talk\"\nkeys = \"Pause\"\n\
         [portal]\nshortcuts_denied = [\"org.example.Notes\"]\n",
    );
    let mut sc = new_shortcut_list();
    fill_shortcuts(&mut sc, &keyboard, &[], &|a| {
        a.strip_prefix("org.example.").unwrap_or(a).into()
    });
    let n = keyboard.shortcuts.len();
    sc.top = n - 2;
    sc.selection.set_only(Some(n));

    let mut shown = crate::displaypage::test_head("DP-1");
    shown.adaptive_sync = repriseapp::heads::AdaptiveSync::Off;
    let display = crate::displaypage::Display::with_heads(vec![
        shown,
        crate::displaypage::test_head("HDMI-A-1"),
    ]);
    crate::displaypage::refresh(&mut sheet, &display, &two);
    show_clearing(
        &mut sheet.pages[Page::Advanced.index()],
        Clearing::Done(Cleared {
            files: 214,
            bytes: 1_384_448,
        }),
    );
    for p in Page::all() {
        sheet.tabs.open = p.index();
        sheet.reveal_open();
        let mut c = Canvas::new(sheet.size.0 as u32, sheet.size.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(&mut c, &text, &theme.paint(), &sheet, true, px);
        if p == Page::Startup {
            draw_list(
                &mut c,
                &text,
                &theme,
                &lv,
                sheet.on_page(list(Area::MIN)),
                px,
                1,
            );
        }
        if p == Page::Shortcuts {
            draw_list(
                &mut c,
                &text,
                &theme,
                &sc,
                sheet.on_page(shortcuts(Area::MIN)),
                px,
                1,
            );
        }
        if p == Page::Privacy {
            draw_list(
                &mut c,
                &text,
                &theme,
                &places,
                sheet.on_page(permissions(Area::MIN)),
                px,
                1,
            );
        }
        reprisekit::raster::write_preview(&c, &format!("reprise-settings-{}.png", p.slug()));
    }
    let mut glass = with(&Settings {
        interface: "glass".into(),
        ..two.clone()
    });
    glass.tabs.open = Page::Appearance.index();
    let mut c = Canvas::new(glass.size.0 as u32, glass.size.1 as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    propsheet::draw(&mut c, &text, &theme.paint(), &glass, true, px);
    reprisekit::raster::write_preview(&c, "reprise-settings-appearance-glass.png");
}

#[test]
fn a_page_drawn_band_by_band_is_the_page_drawn_whole() {
    const BAND: usize = 61;
    let differs = reprisekit::interfaces::overflows(|i, theme, text| {
        if ![100, 200].contains(&theme.text.len(100)) {
            return Vec::new();
        }
        let mut sheet = under(i.as_str());
        let glass = i == reprisekit::interface::Interface::Glass;
        sheet.set_row(glass, &theme.controls());
        let (w, h) = (sheet.size.0, sheet.size.1 + sheet.row_height());
        let mut differs = Vec::new();
        for p in Page::all() {
            sheet.tabs.open = p.index();
            sheet.reveal_open();
            let draw = |c: &mut Canvas| {
                c.fill_rect(c.bounds(), theme.colors.button_face);
                propsheet::draw(c, text, &theme.paint(), &sheet, true, theme.fonts.size_px);
                c.take_glass_top()
            };
            let mut whole = Canvas::new(w as u32, h as u32);
            let glass_top = draw(&mut whole);
            assert_eq!(glass_top > 0, glass);
            let mut bands = whole.clone();
            for y in (0..h).step_by(BAND) {
                let band = Rect::new(0, y, w, BAND as i32);
                let top = bands.with_clip(band, |c| {
                    c.clear_rect(band);
                    draw(c)
                });
                assert_eq!(top, glass_top, "a clipped frame leaves the glass as it was");
            }
            let pairs = whole.pixels.iter().zip(&bands.pixels);
            let off = pairs.filter(|(a, b)| a != b).count() as i32;
            if off > 0 {
                differs.push((p.slug().to_string(), "pixels", off));
            }
        }
        differs
    });
    assert!(differs.is_empty(), "{}", differs.join("\n"));
}

fn names(keys: &[repriseconf::Key]) -> Vec<String> {
    keys.iter()
        .map(|k| format!("{}.{}", k.table, k.name))
        .collect()
}

/// The config keys page `p`'s controls write, as `table.name`.
fn keys_on(s: &PropSheet, p: Page) -> Vec<String> {
    names(&keys_of(&s.pages[p.index()]))
}

/// Under Glass, the focusable control `id` is built on `to`, listed in its search terms, and
/// focusing it there lands on it; an unbound one (a button) is also checked off `from`.
fn assert_moved(id: &str, from: Page, to: Page) {
    let mut s = under("glass");
    assert!(
        s.pages[to.index()].item(id).is_some(),
        "{id} is on {}",
        to.label()
    );
    if !binds().iter().any(|b| b.id() == id) {
        assert!(
            s.pages[from.index()].item(id).is_none(),
            "{id} is off {}",
            from.label()
        );
    }
    assert!(
        to.terms().iter().any(|(t, _)| *t == id),
        "{id} is in {}'s terms",
        to.label()
    );
    s.tabs.open = to.index();
    s.focus_control(id);
    let form = &s.pages[to.index()];
    assert_eq!(form.focus().map(|f| form.items[f].id), Some(id));
}

#[test]
fn widgets_and_water_live_on_background() {
    for id in ["widget_clock", "widget_calendar", "widget_meter"] {
        assert_moved(id, Page::VirtualDesktops, Page::Background);
    }
    assert_moved(WATER, Page::Advanced, Page::Background);
    let s = built();
    assert_eq!(
        keys_on(&s, Page::Background),
        [
            ".desktop_icons",
            "folders.hide_extensions",
            "wallpaper.image",
            "wallpaper.position",
            "wallpaper.water",
            "wallpaper.slideshow",
            "wallpaper.desktops",
            "wallpaper.interval",
            "wallpaper.shuffle",
            "colors.background",
            ".system_icons",
            ".desktop_widgets",
        ]
    );
    for k in ["widgets", "water"] {
        assert!(Page::Background.keywords().contains(&k.to_string()), "{k}");
    }
}

#[test]
fn restore_defaults_takes_a_pages_keys_from_its_controls() {
    let s = built();
    assert_eq!(
        keys_on(&s, Page::Sound),
        [
            "sounds.theme",
            "sounds.bell",
            "sounds.events",
            "sounds.allow_boost"
        ]
    );
    assert_eq!(keys_on(&s, Page::Cursor), ["cursor.theme", "cursor.size"]);
    assert!(keys_on(&s, Page::Keyboard).contains(&"keyboard.layout".to_string()));
    let advanced = keys_on(&s, Page::Advanced);
    for key in ["power.standby", "storage.low_space_percent"] {
        assert!(advanced.contains(&key.to_string()), "{key} in {advanced:?}");
    }
    let saver = keys_on(&s, Page::ScreenSaverLock);
    for key in ["screensaver.name", "idle.lock_after"] {
        assert!(saver.contains(&key.to_string()), "{key} in {saver:?}");
    }
    assert_eq!(keys_on(&s, Page::Display), ["display.auto_rotate"]);
    for p in [Page::Tablet, Page::Backup] {
        assert_eq!(
            keys_on(&s, p),
            Vec::<String>::new(),
            "{p:?} writes no config key"
        );
    }
    let glass = under("glass");
    let glass_keys = keys_on(&glass, Page::Appearance);
    assert!(glass_keys.contains(&"glass.material".to_string()));
    assert!(!keys_on(&s, Page::Appearance).contains(&"glass.material".to_string()));
}

#[test]
fn a_page_rebuilt_with_other_controls_reports_its_own_keys() {
    let mine = keys_of(&remote_desktop(Area::MIN, None, false, None));
    let managed = keys_of(&remote_desktop(
        Area::MIN,
        None,
        false,
        Some(&Prints::default()),
    ));
    assert!(!managed.is_empty());
    assert_ne!(mine, managed, "a managed page has no Allow check box");
    assert_eq!(keys_of(&remote_desktop(Area::MIN, None, false, None)), mine);
}

#[test]
fn the_remote_desktop_page_says_how_clients_sign_in() {
    let note = |f: &form::Form| {
        f.item("sign_in_note").map(|i| match &i.control {
            form::Control::Lines(lines) => lines.join("\n"),
            c => panic!("a note, not {c:?}"),
        })
    };
    assert_eq!(
        note(&remote_desktop(Area::MIN, None, false, None)).as_deref(),
        Some("Clients sign in with TLS security and your login password.")
    );
    let managed = remote_desktop(Area::MIN, None, false, Some(&Prints::default()));
    assert_eq!(
        note(&managed),
        None,
        "the login manager's page names the Remote Desktop password"
    );
}

/// Every key the field table reads is on a page under one interface or another, so Restore
/// Defaults reaches it.
#[test]
fn every_key_the_sheet_writes_is_on_a_page() {
    let mut seen = Vec::new();
    for i in ["classic", "blue", "glass"] {
        let s = under(i);
        for p in Page::all() {
            seen.extend(keys_of(&s.pages[p.index()]));
        }
    }
    let missing: Vec<String> = (crate::model::keys().iter())
        .filter(|k| !seen.contains(k))
        .map(|k| format!("{}.{}", k.table, k.name))
        .collect();
    assert_eq!(missing, Vec::<String>::new());
}
