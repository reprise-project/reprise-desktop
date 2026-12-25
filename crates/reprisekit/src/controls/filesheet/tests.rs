use super::summary::SUM_COMMENTS;
use super::*;
use crate::controls::fingerprints::tests::hash_form;
use crate::controls::form::Key;
use crate::look::classic_paint;
use crate::text::TextRenderer;
use crate::theme::{FontConfig, TextUnits, Theme};

fn text() -> TextRenderer {
    TextRenderer::load(&FontConfig::default())
}

fn px() -> u32 {
    Theme::default().fonts.size_px
}

#[test]
fn a_sets_picture_is_32_px_and_doubles_at_scale_2() {
    let one = set_picture(1);
    let two = set_picture(2);
    assert_eq!((one.width, one.height), (32, 32));
    assert_eq!((two.width, two.height), (64, 64));
    for y in 0..32 {
        for x in 0..32 {
            assert_eq!(two.get(2 * x + 1, 2 * y + 1), one.get(x, y), "({x}, {y})");
        }
    }
    assert_eq!(one.get(0, 0) >> 24, 0, "a clear corner");
    assert_eq!(one.get(16, 20) >> 24, 255, "the pages");
}

#[test]
fn the_summary_labels_fit_in_a_wider_face() {
    let family = "DejaVu Sans";
    let text =
        TextRenderer::load(&FontConfig { family: vec![family.into()], ..FontConfig::default() });
    if !text.has_face(family) {
        crate::pins::skip!("DejaVu Sans is not installed");
    }
    let page = summary_page(None, &PhotoFacts::default());
    page.drawn_with(&Theme::default().paint());
    assert_eq!(page.overflows(&text, px()), Vec::new());
    let comments = page.rect(SUMMARY_IDS[5]).unwrap();
    assert!(comments.x > SUM_COMMENTS.x, "{comments:?}");
    assert_eq!(comments.right(), SUM_COMMENTS.right());
}

#[test]
fn the_hidden_note_sits_under_the_last_attribute_box() {
    for (rows, last) in [
        (rows(&facts(false)), EXECUTABLE),
        (rows(&facts(true)), EXECUTABLE),
        (set_rows(&set_facts(true)), HIDDEN),
    ] {
        let (page, h) = general_page(&rows, "a", None, None);
        let note = page.rect(HIDDEN_NOTE).expect("the note");
        let above = page.rect(last).expect("the last box");
        assert_eq!((note.x, note.y), (LABEL_X, above.y + CHECK_PITCH));
        assert!(note.bottom() < h, "{note:?} inside a page {h} high");
    }
}

#[test]
fn a_long_date_wraps_inside_its_row() {
    let family = "DejaVu Sans";
    let text =
        TextRenderer::load(&FontConfig { family: vec![family.into()], ..FontConfig::default() });
    if !text.has_face(family) {
        crate::pins::skip!("DejaVu Sans is not installed");
    }
    let date = "Wednesday, September 30, 2026, 12:00:00 PM";
    let mut f = facts(false);
    f.modified = date.into();
    let (page, _) = general_page(&rows(&f), "a", None, None);
    page.drawn_with(&Theme::default().paint());
    let r = page.rect("v_mod").unwrap();
    assert!(text.measure(date, false, px()) > r.width);
    assert_eq!(page.overflows(&text, px()), Vec::new());
    assert_eq!(page.rect("l_acc").unwrap().y, r.y + ROW_PITCH);
}

#[test]
fn a_long_program_name_wraps_beside_change() {
    let name = "Compressed (zipped) Folders";
    for family in ["Tahoma", "DejaVu Sans"] {
        let text = TextRenderer::load(&FontConfig {
            family: vec![family.into()],
            ..FontConfig::default()
        });
        if !text.has_face(family) {
            continue;
        }
        let mut f = facts(false);
        f.opens_with = Some(name.into());
        let (page, _) = general_page(&rows(&f), "a", None, None);
        page.drawn_with(&Theme::default().paint());
        let r = page.rect("v_opens").unwrap();
        assert!(text.measure(name, false, px()) > r.width, "{family}");
        assert_eq!(page.overflows(&text, px()), Vec::new(), "{family}");
        assert_eq!(page.rect(CHANGE), Some(Rect::new(234, 118, 105, 23)));
        assert_eq!(page.rect("sep1").unwrap().y, r.y + ROW_PITCH);
    }
}

fn facts(is_dir: bool) -> Facts {
    Facts {
        is_dir,
        type_name: if is_dir { "File Folder" } else { "Text Document" }.into(),
        opens_with: (!is_dir).then(|| "Notepad".to_string()),
        description: None,
        location: "/home/user/Desktop".into(),
        size: "8 bytes (8 bytes)".into(),
        on_disk: "4.00 KB (4,096 bytes)".into(),
        contains: is_dir.then(|| "1 Files, 1 Folders".to_string()),
        created: Some("Monday, September 14, 2026, 3:43:34 PM".into()),
        modified: "Monday, September 14, 2026, 3:43:53 PM".into(),
        accessed: "Sunday, September 20, 2026, 12:24:12 PM".into(),
        read_only: false,
        executable: false,
        can_set_executable: !is_dir,
        fixed: Default::default(),
        hidden: false,
        rights: None,
    }
}

fn page(is_dir: bool) -> (Form, i32) {
    general_page(&rows(&facts(is_dir)), "New Folder", None, None)
}

#[test]
fn a_folder_without_a_created_date_draws_one_separator_before_its_attributes() {
    let undated = Facts { created: None, ..facts(true) };
    let undated = rows(&undated);
    let has = undated.iter().position(|r| matches!(r, Row::Pair { ids: ("l_has", _), .. }));
    let has = has.expect("a Contains row");
    assert_eq!(undated[has + 1], Row::Separator);
    assert!(matches!(undated[has + 2], Row::Attributes { .. }));
    let dated = rows(&facts(true));
    assert!(matches!(&dated[has + 2], Row::Pair { ids: ("l_made", _), .. }));
}

#[test]
fn the_general_labels_keep_a_gap_before_their_values() {
    let common = [
        ("l_type", "v_type"),
        ("l_loc", "v_loc"),
        ("l_size", "v_size"),
        ("l_disk", "v_disk"),
        ("l_made", "v_made"),
        ("l_attr", READ_ONLY),
    ];
    for (is_dir, more) in [
        (true, [("l_has", "v_has")].as_slice()),
        (false, &[("l_opens", "opens_icon"), ("l_mod", "v_mod"), ("l_acc", "v_acc")]),
    ] {
        let pairs: Vec<_> = common.iter().chain(more).copied().collect();
        let h = page(is_dir).1;
        let short = crate::interfaces::short_label_gaps(|| page(is_dir).0, (SHEET_W, h), &pairs);
        assert_eq!(short, Vec::<String>::new(), "folder: {is_dir}");
    }
}

#[test]
fn a_photos_summary_ends_with_when_it_was_taken_and_its_camera() {
    let page = |taken: bool, camera: bool| {
        let photo = PhotoFacts {
            taken: taken.then(|| "Monday, September 14, 2026, 3:43:34 PM".into()),
            camera: camera.then(|| "Canon EOS 5D".into()),
        };
        summary_page(None, &photo)
    };
    let both = [("sum_l_taken", "sum_taken"), ("sum_l_camera", "sum_camera")];
    let size = (SHEET_W, SUMMARY_SHEET_H);
    let short = crate::interfaces::short_label_gaps(|| page(true, true), size, &both);
    assert_eq!(short, Vec::<String>::new());
    let y = |p: &Form, id: &str| p.item(id).map(|i| i.rect.y);
    let whole = page(true, true);
    assert!(y(&whole, SUMMARY_ADVANCED) < y(&whole, "sum_sep1"));
    assert!(y(&whole, "sum_taken") < y(&whole, "sum_camera"));
    assert_eq!(
        y(&page(false, true), "sum_camera"),
        y(&whole, "sum_taken"),
        "no gap for a missing date"
    );
    assert_eq!(y(&page(false, false), "sum_sep1"), None);
}

/// Owner and group are both `group`, or a number while None.
fn rights(group: Option<&str>) -> RightsFacts {
    let end = ": open, add, delete own items";
    let name = group.unwrap_or("1001");
    let group = format!("Group {name}");
    RightsFacts {
        owner: (format!("{name} (you)"), " (you)".len()),
        lines: vec![
            ("Owner: open, add and delete items".into(), 0),
            (format!("{group}{end}"), end.len()),
            ("Everyone else: add, delete own, see no names".into(), 0),
            (format!("User 1002{end}"), end.len()),
            ("Everyone else: open, add, delete own items".into(), 0),
            ("Everyone else: change and run, but not open".into(), 0),
            ("and 12 more entries".into(), 0),
        ],
        choices: None,
    }
}

fn choices(inside: bool) -> RightsFacts {
    let choice = |selected, enabled| Choice {
        rows: ["Differs between the items", "No access", "Can open", "Can open and change"]
            .map(String::from)
            .into(),
        selected,
        enabled,
    };
    let mut facts = rights(None);
    facts.lines[1] = ("Group 1001:".into(), 1);
    facts.lines[2] = ("Everyone else:".into(), 0);
    facts.choices = Some(ChoiceFacts {
        group: choice(0, false),
        others: choice(3, true),
        inside: inside.then_some(true),
        folder: inside
            .then(|| FolderNote { lines: vec!["Hidden items get no new rights.".into()], rows: 4 }),
        notes: vec![
            ("This item has rules for single people or groups.".into(), 0),
            ("Folder 'user' above keeps everyone else out anyway.".into(), 0),
        ],
    });
    facts
}

#[test]
fn the_choices_stand_beside_their_labels_and_fit() {
    for is_dir in [true, false] {
        let page = rights_page(is_dir, choices(is_dir)).0;
        let rect = |id: &str| page.item(id).map(|it| it.rect);
        let need = |id: &str| rect(id).expect(id);
        for (label, field) in [("v_right1", ALLOW_GROUP), ("v_right2", ALLOW_OTHERS)] {
            assert!(need(label).right() <= need(field).x);
            assert!((need(field).y..need(field).bottom()).contains(&need(label).y));
        }
        assert_eq!(rect(ALLOW_INSIDE).is_some(), is_dir);
        let order = ["v_right0", ALLOW_GROUP, ALLOW_OTHERS, "v_right3", "v_right6"];
        let after = [ALLOW_INSIDE, "v_folder"].into_iter().filter(|_| is_dir);
        let rest = after.chain(["v_note0", "v_note1", "l_attr"]);
        let all: Vec<_> = order.into_iter().chain(rest).map(need).collect();
        assert!(all.windows(2).all(|w| w[0].bottom() <= w[1].y), "{all:?}");
        assert_eq!(page.combo_selected(ALLOW_OTHERS), Some(3));
        let name = page.item(ALLOW_GROUP).and_then(|it| it.name.as_deref());
        assert_eq!(name, Some("Group 1001:"));
        let live = [ALLOW_GROUP, ALLOW_OTHERS].map(|id| match &page.item(id).expect(id).control {
            Control::Combo(c) => c.enabled,
            _ => panic!("{id} is a choice"),
        });
        assert_eq!(live, [false, true]);
    }
    let over = crate::interfaces::overflows(|_, theme, text| {
        let page = rights_page(true, choices(true)).0;
        page.drawn_with(&theme.paint());
        let ours =
            ["v_right2", ALLOW_GROUP, ALLOW_OTHERS, ALLOW_INSIDE, "v_folder", "v_note0", "v_note1"];
        let mut long = choices(true);
        long.lines[1] = ("Group domain-users-of-the-whole-company:".into(), 1);
        if let Some(choices) = &mut long.choices {
            choices.notes = [
                "Folder 'home' above keeps all but its own group out.",
                "A link among them has no permissions of its own.",
            ]
            .map(|note| (note.into(), 0))
            .into();
        }
        let mut long = rights_page(true, long).0;
        let home = [
            "Hidden items directly in your home folder get no new rights; only those in other folders do.",
            "Others can then open Documents, Pictures and hidden items too, if only this folder kept them closed.",
        ];
        set_folder_note(&mut long, &home.map(String::from));
        long.drawn_with(&theme.paint());
        let mut over = Vec::new();
        let noted = |rows, lines: &[&str]| {
            let mut facts = choices(true);
            if let Some(choices) = &mut facts.choices {
                let lines = lines.iter().map(|l| (*l).into()).collect();
                choices.folder = Some(FolderNote { lines, rows });
            }
            let page = rights_page(true, facts).0;
            page.drawn_with(&theme.paint());
            page
        };
        let later = noted(
            3,
            &[
                "Files and folders made in it so far keep their rights, and the folders go on passing them on. The box above ends that for your own.",
            ],
        );
        let passed =
            "With the box ticked, what is made later in the folders inside gets the same rights.";
        let strict = noted(6, &[home[0], home[1], passed]);
        for (name, page, ours) in [
            ("short", page, &ours[..]),
            ("long", long, &ours[1..]),
            ("later", later, &ours[..]),
            ("strict", strict, &ours[..]),
        ] {
            let all = page.overflows(text, theme.fonts.size_px).into_iter();
            let ours = all.filter(|(id, _)| ours.contains(id));
            over.extend(ours.map(|(id, by)| (name.to_string(), id, by)));
        }
        over
    });
    assert_eq!(over, Vec::<String>::new());
}

fn rights_page(is_dir: bool, rights: RightsFacts) -> (Form, i32) {
    let facts = Facts { rights: Some(rights), ..facts(is_dir) };
    general_page(&rows(&facts), "New Folder", None, None)
}

#[test]
fn the_owner_and_the_permissions_stand_above_the_attributes_and_fit() {
    let ids: Vec<&str> = ["v_owner"].into_iter().chain(general::V_RIGHTS).collect();
    for is_dir in [true, false] {
        let (rows, h) = rights_page(is_dir, rights(None));
        let y = |id: &str| rows.item(id).expect(id).rect.y;
        assert!(ids.windows(2).all(|w| y(w[0]) < y(w[1])));
        assert!(y("v_right6") + ROW_PITCH <= y("l_attr"));
        let (plain, short) = page(is_dir);
        let moved = y("l_attr") - plain.item("l_attr").expect("the attributes").rect.y;
        assert_eq!(h - short, moved);
        let mut all: Vec<_> = rows.items.iter().map(|it| it.id).collect();
        all.sort_unstable();
        assert!(all.windows(2).all(|w| w[0] != w[1]), "one item an id");
        let link = RightsFacts { lines: Vec::new(), ..rights(None) };
        let link = rights_page(is_dir, link).0;
        assert!(link.item("v_owner").is_some() && link.item("l_rights").is_none());
        let build = || rights_page(is_dir, rights(None)).0;
        let pairs = [("l_owner", "v_owner")];
        let gaps = crate::interfaces::short_label_gaps(build, (SHEET_W, h), &pairs);
        assert_eq!(gaps, Vec::<String>::new(), "folder: {is_dir}");
    }
    let over = crate::interfaces::overflows(|_, theme, text| {
        let mut over = Vec::new();
        for (name, is_dir) in [("folder", true), ("file", false)] {
            let page = rights_page(is_dir, rights(None)).0;
            page.drawn_with(&theme.paint());
            let all = page.overflows(text, theme.fonts.size_px).into_iter();
            let ours = all.filter(|(id, _)| ids.contains(id) || id.starts_with("l_"));
            over.extend(ours.map(|(id, by)| (name.to_string(), id, by)));
        }
        over
    });
    assert_eq!(over, Vec::<String>::new());
}

#[test]
fn a_late_name_takes_its_numbers_place_and_a_long_one_leaves_the_permissions_whole() {
    let rects = |f: &Form| f.items.iter().map(|it| it.rect).collect::<Vec<_>>();
    let wide = "\u{5de5}".repeat(30);
    for name in ["staff", "domain-users-of-the-whole-company", &wide] {
        let mut page = rights_page(true, rights(None)).0;
        let before = rects(&page);
        fill_rights(&mut page, &rights(Some(name)));
        assert_eq!(rects(&page), before, "{name}");
        let line = format!("Group {name}: open, add, delete own items");
        assert_eq!(label_of(&page, "v_right1"), line);

        let (t, px) = (text(), px());
        for (id, start, end) in
            [("v_right1", "Group ", ": open, add, delete own items"), ("v_owner", "", " (you)")]
        {
            let (it, whole) = (page.item(id).expect(id), label_of(&page, id));
            let cut = t.ellipsize_keeping(whole, it.keep, it.rect.width, false, px);
            assert!(cut.text.starts_with(start), "{}", cut.text);
            assert!(cut.text.ends_with(end), "{}", cut.text);
            assert!(cut.text.contains("...") == (name != "staff") || id == "v_owner");
        }
    }
}

fn label_of<'a>(page: &'a Form, id: &str) -> &'a str {
    match &page.item(id).expect(id).control {
        Control::Label { text, .. } => text,
        other => panic!("{id} is a label, not {other:?}"),
    }
}

#[test]
fn a_reader_calls_the_name_field_name() {
    let (page, _) = general_page(&rows(&facts(false)), "notes.txt", None, None);
    let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
    let mut t = crate::access::Tree::window("", (400, 400));
    page.access(&mut t, crate::access::ROOT, &text, 11);
    let (_, field) = t
        .nodes()
        .find(|(_, n)| n.role() == crate::access::accesskit::Role::TextInput)
        .expect("the name field");
    assert_eq!(field.label(), Some(tr!("filesheet-name-field").as_str()));
}

#[test]
fn an_ampersand_in_a_name_type_or_location_shows_and_is_no_access_key() {
    let f = Facts { location: "/srv/R&D".into(), ..facts(false) };
    let (general, _) = general_page(&rows(&f), "R&D notes.txt", None, None);
    let bin = bin_page(&bin_facts(), "R&D notes.txt", None);
    let link = ShortcutFacts {
        name: "R&D".into(),
        target_type: "Q&A Document".into(),
        target_location: "Q&A".into(),
        ..shortcut_facts()
    };
    let link = shortcut_page(&link, None);
    let web = web_page(&WebFacts { name: "R&D Wiki".into(), ..web_facts() }, None);
    for (page, id, want) in [
        (&general, "v_loc", "/srv/R&D"),
        (&bin, NAME, "R&D notes.txt"),
        (&link, "sc_name", "R&D"),
        (&link, "sc_type", "Q&A Document"),
        (&link, "sc_where", "Q&A"),
        (&web, "wd_name", "R&D Wiki"),
    ] {
        let shown = crate::text::split_mnemonic(label_of(page, id));
        assert_eq!(shown, (want.to_string(), None), "{id}");
    }
}

#[test]
fn at_200_percent_the_files_icon_and_its_programs_icon_grow_with_the_text() {
    let (page, _) = page(false);
    page.drawn_with(&Theme::default().with_text_size(200).paint());
    let u = TextUnits::new(2, 1);
    let size = |id: &str| page.rect(id).map(|r| (r.width, r.height)).expect(id);
    let rect = |id: &str| page.rect(id).expect(id);
    assert_eq!(size("icon"), (u.icon(ICON_PX), u.icon(ICON_PX)));
    assert_eq!(size("opens_icon"), (u.icon(APP_ICON_PX), u.icon(APP_ICON_PX)));
    let (icon, name) = (rect("opens_icon"), rect("v_opens"));
    assert_eq!(icon.y, name.y, "the program's icon stands level with its name");
}

fn set_facts(has_dir: bool) -> SetFacts {
    SetFacts {
        has_dir,
        count: "2 Files, 2 Folders".into(),
        type_text: "Multiple Types".into(),
        location: "All in /home/user/Desktop".into(),
        size: "148 bytes (148 bytes)".into(),
        on_disk: "8.00 KB (8,192 bytes)".into(),
        read_only: CheckState::Off,
        hidden: CheckState::Mixed,
        fixed: Default::default(),
        rights: None,
    }
}

fn set_page(has_dir: bool) -> (Form, i32) {
    general_page(&set_rows(&set_facts(has_dir)), "", None, None)
}

#[test]
fn folder_column_pages_are_set_in_the_second_dialog_font() {
    let page_font = |rows: Vec<Row>| general_page(&rows, "x", None, None).0.font;
    assert_eq!(page_font(rows(&facts(true))), DialogFont::ShellDlg);
    assert_eq!(page_font(rows(&facts(false))), DialogFont::Ui);
    assert_eq!(set_page(false).0.font, DialogFont::ShellDlg);
    assert_eq!(set_page(true).0.font, DialogFont::Ui);
}

#[test]
fn a_sets_boxes_have_three_states_only_where_its_items_differ() {
    let (mut page, _) = set_page(true);
    assert_eq!(read_only(&page), CheckState::Off);
    assert_eq!(hidden_state(&page), CheckState::Mixed);
    page.focus_id(READ_ONLY);
    page.key(Key::Space);
    page.key(Key::Space);
    assert_eq!(read_only(&page), CheckState::Off, "Read-only flips");
    page.focus_id(HIDDEN);
    let mut seen = Vec::new();
    for _ in 0..3 {
        page.key(Key::Space);
        seen.push(hidden_state(&page));
    }
    assert_eq!(seen, [CheckState::Off, CheckState::On, CheckState::Mixed]);
}

#[test]
fn a_sets_boxes_speak_of_the_selected_items() {
    let (t, px) = (text(), px());
    let line = |f: &Form, id: &str| match &f.item(id).expect(id).control {
        Control::Label { text, .. } | Control::Radio { label: text, .. } => text.clone(),
        other => panic!("{other:?}"),
    };
    for (has_dir, first) in [
        (false, "Choose the options you want for this file."),
        (true, "Choose the settings you want for the selected items"),
    ] {
        let set = Subject::Set { has_dir };
        let adv = advanced_form(set, None, None, &t, px, TextUnits::ONE);
        assert_eq!(line(&adv, "adv_l0"), first);
        assert_eq!(advanced_size(set), advanced_size(Subject::single(has_dir)));
        assert_eq!(adv.item("adv_l1").is_some(), has_dir);
    }
    let set = Subject::Set { has_dir: true };
    let f = attr_form("set read-only", set, &t, px, TextUnits::ONE);
    assert_eq!(line(&f, ATTR_ONLY), set_attr_labels()[0]);
    assert_eq!(line(&f, ATTR_TREE), set_attr_labels()[1]);
    assert!(line(&f, "attr_q0").contains("the selected items only"));
    let folder = attr_form("set read-only", Subject::Folder, &t, px, TextUnits::ONE);
    assert_eq!(line(&folder, ATTR_ONLY), attr_labels()[0]);
}

#[test]
fn the_attribute_radios_keep_their_whole_labels_at_200() {
    let t = text();
    let theme = Theme::default().with_text_size(200);
    let px = theme.fonts.size_px;
    let mut form = attr_form("set read-only", Subject::Folder, &t, px, theme.text);
    let (w, h) = (theme.text.len(ATTR_SIZE.0), theme.text.len(ATTR_SIZE.1));
    let mut c = Canvas::new(w as u32, h as u32);
    crate::controls::form::draw(&mut c, &t, &theme.paint(), &form, false, px);
    for id in [ATTR_ONLY, ATTR_TREE] {
        let r = form.rect(id).unwrap();
        form.motion(r.x + 80, r.y + r.height / 2, None);
        assert!(!form.tip_tick(), "{id} draws its whole label");
    }
}

#[test]
fn the_archive_and_index_boxes_are_live_over_what_was_read() {
    let (t, px) = (text(), px());
    let read = robots_states(Some([Some(true), None])).unwrap();
    assert_eq!(read, [CheckState::On, CheckState::Mixed]);
    let mut f =
        advanced_form(Subject::Set { has_dir: true }, None, Some(read), &t, px, TextUnits::ONE);
    let enabled = |f: &Form, id: &str| {
        matches!(f.item(id).map(|i| &i.control), Some(Control::Check { enabled: true, .. }))
    };
    assert!(enabled(&f, ADV_ARCHIVE) && enabled(&f, ADV_INDEX));
    assert!(!enabled(&f, "adv_compress") && !enabled(&f, "adv_encrypt"));
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(ADV_ARCHIVE));
    assert_eq!(robots_chosen(&f), read);
    f.key(Key::Space);
    assert_eq!(robots_moves(read, robots_chosen(&f)), [Some(false), None]);
    f.focus_id(ADV_INDEX);
    f.key(Key::Space);
    assert_eq!(robots_moves(read, robots_chosen(&f)), [Some(false), Some(false)]);
    let greyed = advanced_form(Subject::File, None, None, &t, px, TextUnits::ONE);
    assert!(!enabled(&greyed, ADV_ARCHIVE));
    assert_eq!(greyed.check_state(ADV_ARCHIVE), Some(CheckState::Off));
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_set_sheet() {
    for (name, theme) in [
        ("filesheet-set.png", Theme { access_keys: true, ..Theme::default() }),
        (
            "filesheet-set-blue.png",
            crate::theme::Theme {
                access_keys: true,
                ..crate::interfaces::theme_for(crate::interface::Interface::Blue)
            },
        ),
    ] {
        let t = text();
        let (page, height) = set_page(true);
        let sheet =
            crate::controls::propsheet::PropSheet::new(&["General"], vec![page], (SHEET_W, height));
        let mut c = Canvas::new(SHEET_W as u32, height as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        crate::controls::propsheet::draw(&mut c, &t, &theme.paint(), &sheet, true, px());
        crate::raster::write_preview(&c, name);
    }
}

#[test]
fn a_page_opens_on_its_name_field_with_the_name_selected() {
    let focused = |f: &Form| f.focus().map(|i| f.items[i].id);
    for (p, _) in [page(false), page(true)] {
        assert_eq!(focused(&p), Some(NAME));
        let Some(Control::Edit { edit, .. }) = p.item(NAME).map(|i| &i.control) else {
            panic!("the name field");
        };
        assert_eq!(edit.selected_text(), "New Folder");
    }
    let (set, _) = set_page(false);
    assert_eq!(focused(&set), Some(READ_ONLY), "a set has no name field");
}

#[test]
fn each_kind_of_sheet_gets_its_tabs() {
    let shortcuts = |document, program| {
        sheet_tabs(Over::Set { document, shortcut: true, program, folder: false })
    };
    let set = |document, folder| {
        sheet_tabs(Over::Set { document, shortcut: false, program: false, folder })
    };
    assert_eq!(sheet_tabs(Over::File { shortcut: false }), [Tab::Summary, Tab::Checksums]);
    assert_eq!(sheet_tabs(Over::File { shortcut: true }), []);
    assert_eq!(sheet_tabs(Over::Launcher), [Tab::Shortcut, Tab::Compatibility]);
    assert_eq!(sheet_tabs(Over::Folder), [Tab::Sharing, Tab::Customize]);
    assert_eq!(set(true, false), [Tab::Summary]);
    assert_eq!(set(true, true), [Tab::Summary]);
    assert_eq!(set(false, true), [Tab::Customize]);
    assert_eq!(shortcuts(false, true), [Tab::Compatibility]);
    assert_eq!(shortcuts(true, true), [Tab::Compatibility, Tab::NoSummary]);
    assert_eq!(shortcuts(false, false), []);
    assert_eq!(shortcuts(true, false), [Tab::NoSummary], "a link to a document");
}

#[test]
fn the_change_icon_box_picks_an_icon() {
    use crate::controls::iconlist::IconList;
    let names: Vec<String> = FOLDER_ICON_NAMES.iter().map(|n| n.to_string()).collect();
    let n = names.len();
    let mut list = IconList::new(names, vec![None; n], None);
    list.pick("folder-music");
    let mut f = change_icon_form("hicolor", list, true);
    let rect = |f: &Form, id: &str| f.item(id).expect(id).rect;
    assert_eq!(rect(&f, "ci_file"), Rect::new(11, 29, 185, 21));
    assert_eq!(rect(&f, CHANGE_ICON_LIST), Rect::new(11, 77, 267, 198));
    assert_eq!(rect(&f, CHANGE_ICON_OK), Rect::new(122, 292, 75, 23));
    assert_eq!(change_icon_picked(&f).as_deref(), Some("folder-music"));
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CHANGE_ICON_LIST));
    assert_eq!(f.key(Key::Down), crate::controls::form::Event::Changed(CHANGE_ICON_LIST));
    assert_eq!(change_icon_picked(&f).as_deref(), Some("folder-pictures"));
    if let Some(Control::IconList(l)) = f.item_mut(CHANGE_ICON_LIST).map(|i| &mut i.control) {
        l.left = 2;
    }
    change_icon_restore(&mut f);
    assert_eq!(change_icon_picked(&f).as_deref(), Some(STANDARD_FOLDER_ICON));
    let Some(Control::IconList(l)) = f.item(CHANGE_ICON_LIST).map(|i| &i.control) else {
        unreachable!()
    };
    assert_eq!(l.left, 0, "the picked column shows");
}

#[test]
fn the_summary_page_opens_on_its_title_and_reports_its_moves() {
    let values: [String; 6] = ["Report", "", "Ann", "", "q3", "first\nsecond"].map(String::from);
    let mut p = summary_page(Some(&values), &PhotoFacts::default());
    assert!(!enabled_of(&p, SUMMARY_ADVANCED));
    assert_eq!(summary_values(&p), values);
    assert_eq!(p.focus().map(|i| p.items[i].id), Some(SUMMARY_IDS[0]));
    p.key(Key::Edit(crate::textedit::EditKey::End { select: false }));
    p.key(Key::Char('!'));
    assert_eq!(summary_moves(&p, &values), [(0, "Report!".to_string())]);

    let greyed = summary_page(None, &PhotoFacts::default());
    assert_eq!(greyed.focus(), None, "nothing on it is live");
    assert_eq!(summary_values(&greyed), <[String; 6]>::default());
}

fn shortcut_facts() -> ShortcutFacts {
    ShortcutFacts {
        name: "Firefox".into(),
        target_type: "Application".into(),
        target_location: "bin".into(),
        symlink: false,
        fields: ["firefox %u".into(), "/home/user".into(), "Browse the web".into()],
    }
}

fn symlink_facts() -> ShortcutFacts {
    ShortcutFacts {
        name: "Folder Link".into(),
        target_type: "File Folder".into(),
        target_location: "user".into(),
        symlink: true,
        fields: ["/home/user/Documents".into(), String::new(), String::new()],
    }
}

fn web_facts() -> WebFacts {
    WebFacts { name: "Web Page".into(), url: "http://www.example.com/".into() }
}

#[test]
fn a_shortcuts_page_has_its_description_in_opens_withs_place() {
    let link = Facts {
        type_name: "Shortcut".into(),
        opens_with: None,
        description: Some("Documents".into()),
        ..facts(false)
    };
    let (page, height) = general_page(&rows(&link), "Folder Link", None, None);
    let rect = |id: &str| page.item(id).expect(id).rect;
    assert_eq!(rect("l_desc"), Rect::new(21, 121, 76, 13));
    assert_eq!(rect("v_desc"), Rect::new(97, 121, 242, 13));
    assert!(page.item(CHANGE).is_none());
    assert_eq!(rect("l_loc").y, 160);
    assert_eq!(height, 478);
    let opens = Facts { description: Some("unused".into()), ..facts(false) };
    let (page, _) = general_page(&rows(&opens), "a", None, None);
    assert!(page.item("l_desc").is_none(), "a program shows instead");
}

#[test]
fn symlink_and_web_link_sheets_open_on_their_own_tab() {
    assert_eq!(sheet_tabs(Over::Symlink { runs: false }), [Tab::Shortcut]);
    assert_eq!(sheet_tabs(Over::Symlink { runs: true }), [Tab::Shortcut, Tab::Compatibility]);
    assert_eq!(sheet_tabs(Over::WebLink), [Tab::WebDocument]);
    let (general, height) = page(false);
    let s = sheet(general, height, &sheet_tabs(Over::WebLink), |_| web_page(&web_facts(), None));
    assert_eq!(s.tabs.labels, ["General", "Web Document"]);
    assert_eq!(s.size, (SHEET_W, SHORTCUT_SHEET_H));
    assert_eq!(s.tabs.open, 1);
    assert!(shortcut_of(&s.pages).is_some_and(|p| std::ptr::eq(p, s.open())));
    let (general, height) = page(false);
    let s = sheet(general, height, &sheet_tabs(Over::Symlink { runs: false }), |_| {
        shortcut_page(&symlink_facts(), None)
    });
    assert_eq!(s.tabs.labels, ["General", "Shortcut"]);
    assert_eq!(s.tabs.open, 1);
}

#[test]
fn a_symlinks_shortcut_page_has_its_target_as_its_one_field() {
    let facts = symlink_facts();
    let mut p = shortcut_page(&facts, None);
    assert_eq!(label_of(&p, "sc_type"), "File Folder");
    assert_eq!(label_of(&p, "sc_where"), "user");
    for id in [SHORTCUT_IDS[1], SHORTCUT_IDS[2], "sc_start_l", "sc_comment_l", CHANGE_ICON] {
        assert!(!enabled_of(&p, id), "{id} is greyed");
    }
    assert!(enabled_of(&p, SHORTCUT_IDS[0]) && enabled_of(&p, FIND_TARGET));
    assert!(enabled_of(&p, "sc_target_l"));
    assert_eq!(p.focus().map(|i| p.items[i].id), Some(SHORTCUT_IDS[0]));
    p.key(Key::Edit(crate::textedit::EditKey::End { select: false }));
    p.key(Key::Char('s'));
    assert_eq!(shortcut_moves(&p, &facts.fields), [(0, "/home/user/Documentss".to_string())]);
    let launcher = shortcut_page(&shortcut_facts(), None);
    assert!(enabled_of(&launcher, SHORTCUT_IDS[1]) && enabled_of(&launcher, CHANGE_ICON));
}

#[test]
fn the_web_page_opens_on_its_url_and_reports_its_move() {
    let facts = web_facts();
    let mut p = web_page(&facts, None);
    assert!(!enabled_of(&p, "wd_key") && !enabled_of(&p, "wd_key_l"));
    assert_eq!(p.focus().map(|i| p.items[i].id), Some(SHORTCUT_IDS[0]));
    assert_eq!(p.focused_edit().and_then(|e| e.copy_text()), Some(facts.url.clone()));
    let opened = [facts.url.clone(), String::new(), String::new()];
    assert_eq!(shortcut_values(&p), opened);
    p.key(Key::Edit(crate::textedit::EditKey::End { select: false }));
    p.key(Key::Char('a'));
    assert_eq!(shortcut_moves(&p, &opened), [(0, "http://www.example.com/a".to_string())]);
}

#[test]
fn a_launchers_sheet_opens_on_its_shortcut_tab() {
    let (general, height) = page(false);
    let s = sheet(general, height, &sheet_tabs(Over::Launcher), |_| {
        shortcut_page(&shortcut_facts(), None)
    });
    assert_eq!(s.size, (SHEET_W, SHORTCUT_SHEET_H));
    assert_eq!(s.pages.len(), 3);
    assert_eq!(s.tabs.open, 1);
    assert!(shortcut_of(&s.pages).is_some_and(|p| std::ptr::eq(p, s.open())));
}

#[test]
fn the_shortcut_page_opens_on_its_target_and_reports_its_moves() {
    let facts = shortcut_facts();
    let mut p = shortcut_page(&facts, None);
    let live =
        ["sc_key", "sc_run", "sc_advanced", FIND_TARGET, CHANGE_ICON].map(|id| enabled_of(&p, id));
    assert_eq!(live, [false, false, false, true, true]);
    assert_eq!(p.focus().map(|i| p.items[i].id), Some(SHORTCUT_IDS[0]));
    assert_eq!(p.focused_edit().and_then(|e| e.copy_text()).as_deref(), Some("firefox %u"));
    assert_eq!(shortcut_values(&p), facts.fields);
    p.focus_id(SHORTCUT_IDS[2]);
    p.key(Key::Edit(crate::textedit::EditKey::End { select: false }));
    p.key(Key::Char('!'));
    assert_eq!(shortcut_moves(&p, &facts.fields), [(2, "Browse the web!".to_string())]);
}

#[test]
fn a_launchers_change_icon_box_takes_a_picture_and_a_folders_does_not() {
    use crate::controls::iconlist::IconList;
    let names: Vec<String> = (0..40).map(|n| format!("icon{n}")).collect();
    let list = || IconList::new(names.clone(), vec![None; 40], Some(39));
    let browses = |f: &Form| enabled_of(f, CHANGE_ICON_BROWSE);
    assert!(!browses(&change_icon_form("hicolor", list(), true)));
    let mut f = change_icon_form("hicolor", list(), false);
    assert!(browses(&f));
    assert!(f.item(CHANGE_ICON_RESTORE).is_none());

    let own = "/data/own.png";
    for _ in 0..2 {
        change_icon_add(&mut f, own, Canvas::new(32, 32));
        assert_eq!(change_icon_picked(&f).as_deref(), Some(own));
        let list = change_icon_list_mut(&mut f).unwrap();
        assert_eq!((list.names.len(), list.icons.len()), (41, 41), "once");
        assert_eq!((list.selected, list.left), (Some(0), 0), "first, in view");
        list.pick("icon3");
    }
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_shortcut_page() {
    let t = text();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let (general, height) = page(false);
    let s = sheet(general, height, &sheet_tabs(Over::Launcher), |_| {
        shortcut_page(&shortcut_facts(), None)
    });
    let mut c = Canvas::new(SHEET_W as u32, s.size.1 as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    crate::controls::propsheet::draw(&mut c, &t, &theme.paint(), &s, true, px());
    crate::raster::write_preview(&c, "filesheet-shortcut.png");
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_link_pages() {
    let t = text();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let pages: [(Over, Form, &str); 2] = [
        (
            Over::Symlink { runs: false },
            shortcut_page(&symlink_facts(), None),
            "filesheet-symlink.png",
        ),
        (Over::WebLink, web_page(&web_facts(), None), "filesheet-web.png"),
    ];
    for (over, own, file) in pages {
        let (general, height) = page(false);
        let mut own = Some(own);
        let s = sheet(general, height, &sheet_tabs(over), |_| own.take().expect("one own page"));
        let mut c = Canvas::new(SHEET_W as u32, s.size.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        crate::controls::propsheet::draw(&mut c, &t, &theme.paint(), &s, true, px());
        crate::raster::write_preview(&c, file);
    }
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_summary_page() {
    let t = text();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let (general, _) = page(false);
    let values: [String; 6] = ["Report", "", "Ann", "", "q3", "first\nsecond"].map(String::from);
    let mut s = sheet(general, 478, &[Tab::Summary], |_| {
        summary_page(Some(&values), &PhotoFacts::default())
    });
    s.open_tab(1);
    let mut c = Canvas::new(SHEET_W as u32, s.size.1 as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    crate::controls::propsheet::draw(&mut c, &t, &theme.paint(), &s, true, px());
    crate::raster::write_preview(&c, "filesheet-summary.png");
}

#[test]
fn a_sheet_is_as_tall_as_its_tallest_page() {
    let (general, _) = page(true);
    let s = sheet(general.clone(), 424, &[Tab::Sharing], |_| Form::new(vec![]));
    assert_eq!(s.size, (SHEET_W, 424));
    assert_eq!(s.pages.len(), 2);
    let s = sheet(general.clone(), 424, &[Tab::Compatibility], |_| Form::new(vec![]));
    assert_eq!(s.size.1, 437);
    let s = sheet(general, 424, &[Tab::Compatibility, Tab::NoSummary], |_| Form::new(vec![]));
    assert_eq!(s.size.1, 478);
}

#[test]
fn the_sharing_and_compatibility_pages_have_nothing_to_use_and_fit_their_text() {
    let sharing = sharing_page(None, None);
    let notes = ["sh_a0", "sh_b0", "sh_c0", "sh_d0", "sh_more"];
    let readable = |id: &str| matches!(sharing.item(id).expect(id).control, Control::Lines(_));
    assert_eq!(notes.map(readable), [true, true, true, true, false]);
    let t = text();
    crate::pins::fonts();
    for p in [&sharing, &compat_page()] {
        assert_eq!(p.focus(), None);
        for it in &p.items {
            let lines = match &it.control {
                Control::Label { text: s, .. } => std::slice::from_ref(s),
                Control::Lines(l) | Control::GreyedLines(l) => l.as_slice(),
                _ => continue,
            };
            for s in lines {
                let w = t.measure(s, false, px());
                assert!(w <= it.rect.width, "{} is {w} px in {}", it.id, it.rect.width);
            }
        }
    }
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_tab_pages() {
    let t = text();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let (general, _) = page(true);
    let mut s = sheet(general, 424, &[Tab::Sharing, Tab::Compatibility], |_| Form::new(vec![]));
    for (i, name) in [(1, "filesheet-sharing.png"), (2, "filesheet-compat.png")] {
        s.open_tab(i);
        let mut c = Canvas::new(SHEET_W as u32, s.size.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        crate::controls::propsheet::draw(&mut c, &t, &theme.paint(), &s, true, px());
        crate::raster::write_preview(&c, name);
    }
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_file_sheet() {
    let t = text();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let (page, height) = page(false);
    let sheet =
        crate::controls::propsheet::PropSheet::new(&["General"], vec![page], (SHEET_W, height));
    let mut c = Canvas::new(SHEET_W as u32, height as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    crate::controls::propsheet::draw(&mut c, &t, &theme.paint(), &sheet, true, px());
    crate::raster::write_preview(&c, "filesheet-file.png");
}

#[test]
fn a_folders_read_only_box_has_three_states() {
    let (mut folder, _) = page(true);
    assert!(matches!(
        folder.item(HIDDEN).map(|i| &i.control),
        Some(Control::Check { enabled: true, .. })
    ));
    assert!(matches!(
        folder.item(ADVANCED).map(|i| &i.control),
        Some(Control::Button { enabled: true, .. })
    ));
    assert_eq!(read_only(&folder), CheckState::Mixed);
    folder.focus_id(READ_ONLY);
    let mut seen = Vec::new();
    for _ in 0..3 {
        folder.key(Key::Space);
        seen.push(read_only(&folder));
    }
    assert_eq!(seen, [CheckState::Off, CheckState::On, CheckState::Mixed]);
    let (mut file, _) = page(false);
    assert_eq!(read_only(&file), CheckState::Off);
    file.focus_id(READ_ONLY);
    file.key(Key::Space);
    file.key(Key::Space);
    assert_eq!(read_only(&file), CheckState::Off, "a file's box flips");
}

fn exec_page(is_dir: bool, executable: bool, can_set_executable: bool) -> Form {
    let f = Facts { executable, can_set_executable, ..facts(is_dir) };
    general_page(&rows(&f), "hi.sh", None, None).0
}

#[test]
fn the_executable_box_shows_the_bit_and_greys_where_it_cannot_change() {
    let mut file = exec_page(false, false, true);
    assert!(executable(&file) == Some(false) && enabled_of(&file, EXECUTABLE));
    file.focus_id(EXECUTABLE);
    file.key(Key::Space);
    assert_eq!(executable(&file), Some(true), "a click ticks it");
    file.key(Key::Space);
    assert_eq!(executable(&file), Some(false), "two states only");
    let theirs = exec_page(false, true, false);
    assert!(executable(&theirs) == Some(true) && !enabled_of(&theirs, EXECUTABLE));
    let folder = exec_page(true, true, true);
    assert!(executable(&folder) == Some(false) && !enabled_of(&folder, EXECUTABLE));
    assert!(set_page(false).0.item(EXECUTABLE).is_none(), "a set has none");
    let rect = |p: &Form| p.item(EXECUTABLE).unwrap().rect;
    assert_eq!(rect(&file), Rect::new(94, 366, 13, 13), "under Read-only");
    assert_eq!(rect(&folder), Rect::new(94, 324, 13, 13), "under Hidden");
}

#[test]
fn read_only_and_hidden_grey_where_this_user_cannot_change_them() {
    let grey = |read_only, hidden| {
        let fixed = Fixed { read_only, hidden };
        let one = Facts { fixed, ..facts(false) };
        let set = SetFacts { fixed, ..set_facts(true) };
        [rows(&one), set_rows(&set)].map(|rows| {
            let page = general_page(&rows, "a.txt", None, None).0;
            (enabled_of(&page, READ_ONLY), enabled_of(&page, HIDDEN))
        })
    };
    assert_eq!(grey(false, false), [(true, true); 2]);
    assert_eq!(grey(true, false), [(false, true); 2]);
    assert_eq!(grey(false, true), [(true, false); 2]);
}

use crate::pins::fnv_in;

#[test]
fn the_executable_box_draws_in_each_look() {
    use crate::interface::Interface;
    let t = text();
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::theme::Theme { access_keys: true, ..crate::interfaces::theme_for(look) };
        for enabled in [true, false] {
            let page = exec_page(false, true, enabled);
            let height = 478;
            let mut c = Canvas::new(SHEET_W as u32, height as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            crate::controls::form::draw(&mut c, &t, &theme.paint(), &page, false, px());
            let r = page.item(EXECUTABLE).unwrap().rect;
            let area = Rect::new(r.x - 2, r.y - 2, 90, r.height + 4);
            got.push((format!("{look:?} enabled={enabled}"), fnv_in(&c, area)));
        }
    }
    for pair in got.chunks(2) {
        assert_ne!(pair[0].1, pair[1].1, "{}: greyed differs", pair[0].0);
    }
    crate::pins::check("controls/filesheet_executable", &got);
}

#[test]
fn hidden_stands_for_the_leading_dot() {
    assert_eq!(shown_name(".notes.txt", ".txt", true), "notes");
    assert_eq!(shown_name("notes.txt", ".txt", false), "notes");
}

#[test]
fn advanced_attributes_opens_with_greyed_boxes_and_ok_as_the_default() {
    for subject in [Subject::File, Subject::Folder] {
        let f = advanced_form(subject, None, None, &text(), px(), TextUnits::ONE);
        for id in ["adv_archive", "adv_index", "adv_compress", "adv_encrypt"] {
            let check = f.item(id).map(|i| &i.control);
            assert!(matches!(check, Some(Control::Check { enabled: false, checked: false, .. })));
        }
        assert_eq!(f.default_button().map(|i| f.items[i].id), Some(ADV_OK));
    }
}

fn bin_facts() -> BinFacts {
    BinFacts {
        type_name: "Rich Text Document".into(),
        origin: "Desktop".into(),
        size: "4.00 KB".into(),
        deleted: Some("Monday, September 14, 2026, 3:43:39 PM".into()),
        created: Some("Monday, September 14, 2026, 3:43:34 PM".into()),
        read_only: false,
        hidden: false,
    }
}

#[test]
fn a_bin_items_page_has_a_plain_name_and_greyed_boxes() {
    let page = bin_page(&bin_facts(), "New Rich Text Document", None);
    assert_eq!(label_of(&page, NAME), "New Rich Text Document");
    for id in [READ_ONLY, HIDDEN, "archive", "compress", "encrypt"] {
        assert!(!enabled_of(&page, id), "{id} is greyed");
    }
}

#[test]
fn a_bin_item_without_a_date_drops_the_row() {
    let facts = BinFacts { deleted: None, ..bin_facts() };
    let page = bin_page(&facts, "x", None);
    assert!(page.item("l_deleted").is_none());
    assert_eq!(page.item("l_made").map(|i| i.rect.y), Some(189));
}

#[test]
fn a_bin_items_page_fits_its_text() {
    let date = "Wednesday, September 30, 2026, 12:00:00 PM";
    let facts = BinFacts {
        type_name: "Encapsulated PostScript image with a TIFF preview".into(),
        origin: "Quarterly reports for the northern region (final drafts, 2026)".into(),
        size: "1.23 MB".into(),
        deleted: Some(date.into()),
        created: Some(date.into()),
        ..bin_facts()
    };
    let unbroken = BinFacts {
        origin: "Quarterly_reports_for_the_northern_region-final_drafts".into(),
        ..facts.clone()
    };
    let over = crate::interfaces::form_overflows(|_, _, _| {
        [("bin item", &facts), ("bin item, origin without spaces", &unbroken)]
            .map(|(name, facts)| {
                let page = bin_page(facts, "Quarterly report 2026.odt", None);
                let sheet = crate::controls::propsheet::PropSheet::new(
                    &["General"],
                    vec![page],
                    (SHEET_W, BIN_SHEET_H),
                );
                (name.into(), sheet.pages[0].clone())
            })
            .into()
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_bin_item_sheet() {
    let theme = Theme::default();
    let t = text();
    let page = bin_page(&bin_facts(), "New Rich Text Document", None);
    let sheet = crate::controls::propsheet::PropSheet::new(
        &["General"],
        vec![page],
        (SHEET_W, BIN_SHEET_H),
    );
    let mut c = Canvas::new(SHEET_W as u32, BIN_SHEET_H as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    crate::controls::propsheet::draw(
        &mut c,
        &t,
        &classic_paint(&theme.colors, 1),
        &sheet,
        true,
        px(),
    );
    crate::raster::write_preview(&c, "filesheet-bin.png");
}

#[test]
fn a_blue_advanced_group_title_inks_like_a_group_box() {
    let t = text();
    crate::pins::fonts();
    let blue = crate::interfaces::theme_for(crate::interface::Interface::Blue);
    let cs = &blue.colors;
    let f = advanced_form(Subject::File, None, None, &t, px(), TextUnits::ONE);
    let (w, h) = advanced_size(Subject::File);
    let mut c = Canvas::new(w as u32, h as u32);
    c.fill_rect(c.bounds(), cs.button_face);
    crate::controls::form::draw(&mut c, &t, &blue.paint(), &f, false, px());
    let title = f.item("adv_t0").unwrap().rect;
    let count = |ink: u32| {
        (title.y..title.bottom())
            .flat_map(|y| (title.x..title.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) == ink)
            .count()
    };
    let label = crate::blue::Variant::Blue.scheme().inks.group_label.argb();
    assert!(count(label) > 0, "the title inks the group box label");
    assert_eq!(count(cs.button_text.argb()), 0, "no black in the title");
}

fn sums_done() -> SumsState {
    SumsState::Done {
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        md5: "900150983cd24fb0d6963f7d28e17f72".into(),
    }
}

fn enabled_of(page: &Form, id: &str) -> bool {
    match &page.item(id).unwrap().control {
        Control::Button { enabled, .. }
        | Control::Check { enabled, .. }
        | Control::Edit { enabled, .. }
        | Control::Label { enabled, .. } => *enabled,
        Control::HotKey(h) => h.enabled,
        Control::Combo(c) => c.enabled,
        other => panic!("{id} is {other:?}"),
    }
}

#[test]
fn alt_c_and_alt_p_copy_the_two_sums() {
    use crate::controls::form::Event;
    let mut page = checksums_page();
    show_sums(&mut page, &sums_done());
    assert_eq!(page.key(Key::Access('c')), Event::Pressed(SUMS_COPY_SHA256));
    assert_eq!(page.key(Key::Access('p')), Event::Pressed(SUMS_COPY_MD5));
}

#[test]
fn the_checksums_page_greys_copy_until_done_and_calculate_while_working() {
    let mut page = checksums_page();
    assert!(enabled_of(&page, SUMS_CALCULATE));
    assert!(!enabled_of(&page, SUMS_COPY_SHA256) && !enabled_of(&page, SUMS_COPY_MD5));
    page.focus_id(SUMS_CALCULATE);
    show_sums(&mut page, &SumsState::Working(42));
    assert_eq!(label_of(&page, "sums_status"), "Calculating... 42%");
    assert!(!enabled_of(&page, SUMS_CALCULATE));
    assert_eq!(
        page.focus(),
        page.index_of(SUMS_COMPARE),
        "focus leaves the greyed Calculate for Compare with"
    );
    show_sums(&mut page, &sums_done());
    assert_eq!(label_of(&page, "sums_status"), "");
    assert!(enabled_of(&page, SUMS_COPY_SHA256) && enabled_of(&page, SUMS_COPY_MD5));
    assert!(!enabled_of(&page, SUMS_CALCULATE), "nothing left to calculate");
    let Some(Control::Lines(sha)) = page.item("sums_sha").map(|i| &i.control) else {
        panic!("the SHA-256 is a note");
    };
    assert_eq!(
        sha,
        &["ba7816bf8f01cfea414140de5dae2223", "b00361a396177a9cb410ff61f20015ad"],
        "a SHA-256 splits into two lines of 32 digits"
    );
    show_sums(&mut page, &SumsState::Failed("Cannot read the file.".into()));
    assert_eq!(label_of(&page, "sums_status"), "Cannot read the file.");
    assert!(enabled_of(&page, SUMS_CALCULATE), "a failed read can be tried again");
}

#[test]
fn the_checksums_values_fit_the_page() {
    let t = text();
    crate::pins::fonts();
    let mut page = checksums_page();
    show_sums(&mut page, &sums_done());
    show_verdict(&mut page, "Not a SHA-256 or MD5 hash");
    page.lay_out_notes(&t, 1, px());
    assert_eq!(page.overflows(&t, px()), [], "nothing runs past its rect");
}

/// `pages` gives each page's name and size for a look and a scale.
fn pin_pages(pin: &str, pages: impl Fn(&Theme, i32) -> Vec<(&'static str, Form, (i32, i32))>) {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = Theme { access_keys: true, ..crate::interfaces::theme_for(look) };
        for s in [1, 2] {
            for (name, page, size) in pages(&theme, s) {
                got.push((format!("{look:?} {name} {s}"), hash_form(&theme, &page, size, s)));
            }
        }
    }
    crate::pins::check(pin, &got);
}

#[test]
fn the_pages_are_drawn_as_pinned() {
    let values = ["Report", "", "Ann", "", "q3", "first\nsecond"].map(String::from);
    pin_pages("controls/filesheet_pages", |theme, _| {
        let t = TextRenderer::load(&theme.fonts);
        let own = |name, (page, h): (Form, i32)| (name, page, (SHEET_W, h));
        let summary = summary_page(Some(&values), &PhotoFacts::default());
        let symlink = shortcut_page(&symlink_facts(), None);
        let bin = bin_page(&bin_facts(), "New Rich Text Document", None);
        let advanced = |name, subject| {
            let form = advanced_form(subject, None, None, &t, theme.fonts.size_px, TextUnits::ONE);
            (name, form, advanced_size(subject))
        };
        vec![
            own("file", page(false)),
            own("folder", page(true)),
            own("set of files", set_page(false)),
            own("set with a folder", set_page(true)),
            own("summary", (summary, SUMMARY_SHEET_H)),
            own("shortcut", (shortcut_page(&shortcut_facts(), None), SHORTCUT_SHEET_H)),
            own("symlink", (symlink, SHORTCUT_SHEET_H)),
            own("web document", (web_page(&web_facts(), None), SHORTCUT_SHEET_H)),
            own("sharing", (sharing_page(None, None), FOLDER_SHEET_H)),
            own("compatibility", (compat_page(), COMPAT_SHEET_H)),
            own("bin item", (bin, BIN_SHEET_H)),
            advanced("advanced, a file", Subject::File),
            advanced("advanced, a folder", Subject::Folder),
        ]
    });
}

#[test]
fn the_checksums_page_pins_in_each_look_at_scale_1_and_2() {
    pin_pages("checksums_page", |_, _| {
        let mut done = checksums_page();
        show_sums(&mut done, &sums_done());
        show_verdict(&mut done, "Matches SHA-256");
        let mut working = checksums_page();
        show_sums(&mut working, &SumsState::Working(42));
        let size = (SHEET_W, FOLDER_SHEET_H);
        vec![("done", done, size), ("working", working, size)]
    });
}

#[test]
fn choose_picture_and_restore_default_follow_the_picture_shown() {
    let mut sheet = crate::controls::propsheet::PropSheet::new(
        &["General", "Customize"],
        vec![Form::new(Vec::new()), customize_page()],
        (SHEET_W, FOLDER_SHEET_H),
    );
    let page = |s: &crate::controls::propsheet::PropSheet| s.pages[1].clone();
    let focus = |p: &Form| p.focus().map(|i| p.items[i].id);
    assert_eq!(focus(&page(&sheet)), Some(CHANGE_ICON));
    assert!(!enabled_of(&page(&sheet), CHOOSE_PICTURE), "greyed until a host turns it on");
    set_picture_buttons(&mut sheet, true, false);
    assert!(enabled_of(&page(&sheet), CHOOSE_PICTURE));
    assert!(!enabled_of(&page(&sheet), RESTORE_PICTURE), "no picture to restore");
    set_picture_buttons(&mut sheet, true, true);
    sheet.pages[1].focus_id(RESTORE_PICTURE);
    assert!(enabled_of(&page(&sheet), RESTORE_PICTURE));
    set_picture_buttons(&mut sheet, true, false);
    assert_eq!(focus(&page(&sheet)), Some(CHOOSE_PICTURE), "it leaves the greyed Restore Default");
}

#[test]
fn the_customize_page_with_a_picture_pins_in_each_look_at_scale_1_and_2() {
    use crate::theme::Color;
    pin_pages("customize_page", |_, s| {
        let mut picture = Canvas::new((PREVIEW_PX * s) as u32, (72 * s) as u32);
        picture.fill_rect(picture.bounds(), Color::rgb(40, 120, 200));
        picture.fill_rect(Rect::new(0, 40 * s, PREVIEW_PX * s, 32 * s), Color::rgb(230, 200, 90));
        let mut page = customize_page();
        page.set_enabled(CHOOSE_PICTURE, true);
        page.set_enabled(RESTORE_PICTURE, true);
        page.set_picture(CUSTOM_PREVIEW, picture);
        vec![("", page, (SHEET_W, FOLDER_SHEET_H))]
    });
}

fn drive_facts() -> DriveFacts {
    DriveFacts {
        type_name: "Local Disk".into(),
        file_system: "btrfs".into(),
        used: "12.3 GB (13,207,024,435 bytes)".into(),
        free: "47.6 GB (51,110,054,707 bytes)".into(),
        capacity: "59.9 GB (64,317,079,142 bytes)".into(),
        space: (13_207_024_435, 64_317_079_142),
        device: "/dev/nvme0n1p2".into(),
        eject: false,
        label: None,
    }
}

#[test]
fn a_drives_page_holds_its_space_and_nothing_to_change() {
    let page = drive_page(&drive_facts(), "Local Disk (/)", None);
    assert_eq!(label_of(&page, "v_device"), "/dev/nvme0n1p2");
    assert!(page.item(EJECT).is_none(), "a fixed disk has no Eject");
    assert_eq!(label_of(&page, "v_fs"), "btrfs");
    assert_eq!(label_of(&page, "v_capacity"), "59.9 GB (64,317,079,142 bytes)");
    assert!(
        (page.items.iter()).all(|i| matches!(
            i.control,
            Control::Label { .. }
                | Control::Picture { .. }
                | Control::Separator
                | Control::Pie { .. }
                | Control::PieKey(_)
        )),
        "no field, box or button"
    );
    let sizeless = DriveFacts { space: (0, 0), ..drive_facts() };
    let page = drive_page(&sizeless, "Local Disk (/)", None);
    assert!(page.item("pie").is_none() && page.item("k_used").is_none());

    let stick = DriveFacts { eject: true, ..drive_facts() };
    let page = drive_page(&stick, "USB Drive", None);
    assert_eq!(label_of(&page, NAME), "USB Drive");
    assert!(enabled_of(&page, EJECT));
    assert_eq!(page.focus(), None, "the sheet starts on OK, not on Eject");
}

#[test]
fn a_drive_that_takes_a_label_holds_it_in_a_field() {
    let facts = DriveFacts { label: Some("KINGSTON".into()), ..drive_facts() };
    let page = drive_page(&facts, "USB Drive (KINGSTON)", None);
    let name = page.item(NAME).expect("the name row");
    let Control::Edit { edit, .. } = &name.control else {
        panic!("the name row is a field");
    };
    assert_eq!(edit.selection(), 0..8, "the label opens selected");
    assert_eq!(name.rect, Rect::new(63, 44, 276, 23));
    assert_eq!(typed_name(&page), "KINGSTON");

    let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
    let mut t = crate::access::Tree::window("", (400, 400));
    page.access(&mut t, crate::access::ROOT, &text, 11);
    let (_, field) = t
        .nodes()
        .find(|(_, n)| n.role() == crate::access::accesskit::Role::TextInput)
        .expect("the label field");
    assert_eq!(field.label(), Some(tr!("filesheet-name-field").as_str()));
}

#[test]
fn a_drives_page_pins_in_each_look_at_scale_1_and_2() {
    pin_pages("drive_page", |_, _| {
        let page = drive_page(&drive_facts(), "Local Disk (/)", None);
        vec![("", page, (SHEET_W, DRIVE_SHEET_H))]
    });
}

#[test]
fn the_wrapped_question_rows_keep_the_language_they_were_wrapped_in() {
    use crate::fontfallback::Lang::Ja;
    let stub = TextRenderer::cjk_stub(9, 12);
    let ja = stub.pinned(Some(Ja));
    let lang = |f: &Form, id: &str| f.item(id).expect(id).lang;
    let f = attr_form("set read-only", Subject::Folder, ja, 11, TextUnits::ONE);
    assert_eq!(lang(&f, "attr_q0"), Some(Ja));
    let adv = advanced_form(Subject::Folder, None, None, ja, 11, TextUnits::ONE);
    assert_eq!(lang(&adv, "adv_l1"), Some(Ja));
    assert_eq!(lang(&adv, "adv_l0"), None, "a whole line shows its own language");
}
