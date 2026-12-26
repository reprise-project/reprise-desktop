use super::*;
use crate::pages::system::{NOTIFICATION_SOUND, SOUND_THEME_NOTE};
use crate::permissions::{Kind, PermissionAnswer};
use repriseaudio::sounds::Event;
use reprisebus::airplane;
use reprisekit::controls::form;

#[test]
fn a_sound_page_without_a_sound_theme_says_none_is_installed() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let want = Settings::default();
    assert_eq!(want.sound_theme, "freedesktop");
    let mut s = registry::sheet(
        &want,
        &registry::Sources {
            themes: &Themes::default(),
            layouts: &[],
            models: &[],
            system_layout: &system_layout(None, None),
        },
    );
    let p = Page::Sound;
    let id = "sound_theme";
    assert_eq!(rows(&s, p, id), (vec!["(None installed)".into()], 0));
    assert!(!enabled_on(&s, p, id));
    assert!(!enabled_on(&s, p, "sound_theme_label"));
    let events_live = |s: &PropSheet| {
        let page = &s.pages[p.index()];
        match &page.item(SOUND_EVENT_LIST).unwrap().control {
            Control::ListBox { list, .. } => list.enabled && page.can_focus(SOUND_EVENT_LIST),
            c => panic!("the events are a list box, not {c:?}"),
        }
    };
    let page = &s.pages[p.index()];
    assert!(!events_live(&s) && !play_lit(page) && !event_rows(page).1.contains(&false));
    assert_eq!(
        lines(&s, p, SOUND_THEME_NOTE),
        ["No sound theme is installed. Install sound-theme-freedesktop to hear event sounds."]
    );
    let shown = |s: &PropSheet, id: &str| {
        let page = &s.pages[p.index()];
        page.lay_out_notes(&text, 1, px);
        page.flowed(page.item(id).unwrap())
    };
    let missing = shown(&s, "sound_events_group").y;

    let themes = sound_themes();
    let page = &mut s.pages[p.index()];
    page.refill_lists(&sound(Area::MIN, &themes));
    show_sound_themes(page, true);
    write_form(page, &want);
    assert_eq!(rows(&s, p, id), (themes.clone(), 0));
    assert!(enabled_on(&s, p, id));
    assert!(lines(&s, p, SOUND_THEME_NOTE).is_empty());
    assert!(events_live(&s));
    let installed = shown(&s, "sound_events_group").y;
    assert_eq!(
        installed,
        rect(&s, p, "sound_events_group").y - 26,
        "the empty note gives back both its rows"
    );
    assert!(installed < missing, "the note's rows show while it is filled");
}

/// `service-login` and `dialog-warning` light Log on, Error box and Warning box.
fn two_sound_theme(tag: &str) -> repriseaudio::sounds::EventSounds {
    let root = std::env::temp_dir()
        .join(format!("reprise-settings-event-sounds-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for f in ["deep/stereo/service-login.oga", "deep/stereo/dialog-warning.oga"] {
        let path = root.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let have = repriseaudio::sounds::event_sounds(std::slice::from_ref(&root), "deep");
    std::fs::remove_dir_all(&root).unwrap();
    have
}

fn event_rows(page: &form::Form) -> (Vec<String>, Vec<bool>) {
    match &page.item(SOUND_EVENT_LIST).unwrap().control {
        Control::ListBox { list, .. } => (list.items.clone(), list.greyed.clone()),
        c => panic!("the events are a list box, not {c:?}"),
    }
}

fn play_lit(page: &form::Form) -> bool {
    match &page.item(SOUND_PLAY).unwrap().control {
        Control::Button { enabled, .. } => *enabled,
        c => panic!("Play is a button, not {c:?}"),
    }
}

fn select_event(page: &mut form::Form, e: Event) {
    if let Some(Control::ListBox { list, .. }) =
        page.item_mut(SOUND_EVENT_LIST).map(|i| &mut i.control)
    {
        list.selected = Some(e as usize);
    }
}

#[test]
fn the_sound_page_lists_every_desktop_event_in_order() {
    let page = sound(Area::MIN, &sound_themes());
    let (items, _) = event_rows(&page);
    assert_eq!(
        items,
        [
            "Log on",
            "Log off",
            "Notification",
            "Error box",
            "Warning box",
            "Program bell",
            "Device connected",
            "Device disconnected",
            "Empty Recycle Bin",
            "Screenshot",
            "Power plugged in",
            "Power unplugged",
        ]
    );
    assert_eq!(items.len(), Event::ALL.len());
    let list = page.item(SOUND_EVENT_LIST).unwrap();
    assert_eq!(list.name.as_deref(), Some("Events"));
    match &page.item(SOUND_PLAY).unwrap().control {
        Control::Button { label, .. } => assert_eq!(label, "&Play"),
        c => panic!("Play is a button, not {c:?}"),
    }
}

#[test]
fn an_event_the_picked_theme_lacks_is_greyed() {
    let have = two_sound_theme("greyed");
    let mut page = sound(Area::MIN, &["deep".into()]);
    show_sound_events(&mut page, Some(&have));
    let lit: Vec<usize> =
        (event_rows(&page).1.iter().enumerate()).filter(|(_, g)| !**g).map(|(i, _)| i).collect();
    assert_eq!(lit, [Event::Login, Event::Error, Event::Warning].map(|e| e as usize));
    assert!(!play_lit(&page), "nothing selected");
    select_event(&mut page, Event::TrashEmpty);
    show_sound_events(&mut page, Some(&have));
    assert!(!play_lit(&page), "a greyed event has nothing to play");
    select_event(&mut page, Event::Error);
    show_sound_events(&mut page, Some(&have));
    assert!(play_lit(&page));

    show_sound_events(&mut page, None);
    assert_eq!(
        event_rows(&page).1,
        vec![true; Event::ALL.len()],
        "a theme that is not installed greys every event"
    );
    assert!(!play_lit(&page));
}

#[test]
fn the_sound_theme_group_pins() {
    let have = two_sound_theme("pins");
    let mut page = sound(Area::MIN, &["deep".into()]);
    show_sound_themes(&mut page, true);
    select_event(&mut page, Event::Login);
    show_sound_events(&mut page, Some(&have));
    let group = |page: &form::Form| page.item("sound_theme_group").unwrap().rect;
    let picked = group(&page);
    let mut none = sound(Area::MIN, &[]);
    show_sound_themes(&mut none, false);
    let missing = group(&none);
    check_rows(
        "sound_theme_group",
        &["picked", "none installed"],
        &[row_pins(&page, picked), row_pins(&none, missing)],
    );
}

#[test]
fn sound_opens_sounds_and_audio_devices() {
    let s = built();
    let p = Page::Sound;
    assert_eq!(
        lines(&s, p, "audio_devices_note"),
        ["To pick speakers and microphones or set each program's volume, open Audio Devices."]
    );
    assert_eq!(program_for(AUDIO_DEVICES), Some(("reprise-sound.desktop", &[][..])));
    assert_eq!(
        program_for(RD_PASSWORD_ACCOUNTS),
        Some(("reprise-accounts.desktop", &["--remote-password"][..]))
    );
    assert_eq!(program_for(EDIT_FILE), None);
}

#[test]
fn the_sound_header_is_the_note_and_its_button() {
    reprisekit::pins::fonts();
    let wide = Area { w: 700, ..Area::MIN };
    let page = |a: Area| sound(a, &sound_themes());
    let button = |a: Area| page(a).item(AUDIO_DEVICES).unwrap().rect;
    let header = |a: Area| Rect::new(X, 44, a.w, button(a).bottom() - 44);
    check_rows(
        "sound_header",
        &["smallest", "wide"],
        &[row_pins(&page(Area::MIN), header(Area::MIN)), row_pins(&page(wide), header(wide))],
    );
}

#[test]
fn quiet_hours_tick_to_both_times_and_untick_to_none() {
    let mut s = built();
    let mut got = Settings::default();
    assert!(got.quiet_hours.is_empty() && got.auto_dnd);
    tick(&mut s, &mut got, Page::Notifications, notifypage::QUIET, true);
    assert_eq!(got.quiet_hours, ["22:00", "07:00"]);
    tick(&mut s, &mut got, Page::Notifications, notifypage::QUIET, false);
    assert_eq!(got.quiet_hours, Vec::<String>::new());
    tick(&mut s, &mut got, Page::Notifications, notifypage::AUTO_DND, false);
    assert!(!got.auto_dnd);
}

#[test]
fn quiet_hours_show_the_file_and_a_time_change_writes_its_end() {
    let mut got =
        Settings { quiet_hours: vec!["23:15".into(), "06:30".into()], ..Settings::default() };
    let mut s = with(&got);
    let p = Page::Notifications;
    assert_eq!(s.pages[p.index()].checked(notifypage::QUIET), Some(true));
    let to = notifypage::QUIET_TIMES[3];
    if let Some(Control::Time(t)) = s.pages[p.index()].item_mut(to).map(|i| &mut i.control) {
        assert_eq!((t.h, t.m), (6, 30));
        t.set(8, 0, 0);
    }
    read_one(&s, to, &mut got);
    assert_eq!(got.quiet_hours, ["23:15", "08:00"]);
}

#[test]
fn the_program_switches_pin_their_pixels_in_every_look() {
    let s = Settings { notify_no_sounds: vec!["chat".into()], ..Settings::default() };
    let mut f = notifications(Area::MIN);
    let programs = notifypage::programs(
        &[("mail".into(), "Mail".into()), ("chat".into(), "Chat".into())],
        &s,
        |_| None,
    );
    notifypage::fill(&mut f, &programs, &s);
    let row = Rect::new(20, 272, 358, 144);
    let none = row_pins(&f, row);
    if let Some(form::Control::ListBox { list, .. }) =
        f.item_mut(notifypage::PROGRAMS).map(|i| &mut i.control)
    {
        list.selected = Some(1);
    }
    notifypage::fill(&mut f, &programs, &s);
    let chat = row_pins(&f, row);
    check_rows("notify_programs", &["nothing picked", "Chat picked"], &[none, chat]);
}

/// Notifications play from the theme too, so it stays lit with the bell off.
#[test]
fn the_bell_and_the_sound_theme_write_their_keys() {
    let root = std::env::temp_dir().join(format!("reprise-settings-sounds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for f in ["ocean/index.theme", "deep/stereo/bell.oga"] {
        let path = root.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }
    let themes = repriseaudio::sounds::themes(std::slice::from_ref(&root));
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(themes, ["deep", "ocean"]);

    let want = Settings { sound_theme: "gone".into(), ..Settings::default() };
    let mut s = registry::sheet(
        &want,
        &registry::Sources {
            themes: &Themes { sounds: themes.clone(), ..Themes::default() },
            layouts: &[],
            models: &[],
            system_layout: &system_layout(None, None),
        },
    );
    let p = Page::Sound;
    let id = "sound_theme";
    assert_eq!(rows(&s, p, id), (vec!["deep".into(), "ocean".into(), "gone".into()], 2));
    assert_eq!(s.pages[p.index()].checked("bell"), Some(true));
    assert_eq!(s.pages[p.index()].checked("sound_events"), Some(true));

    let mut got = want.clone();
    pick(&mut s, &mut got, p, id, 1);
    assert_eq!(got.sound_theme, "ocean");
    tick(&mut s, &mut got, p, "bell", false);
    assert!(!got.bell);
    tick(&mut s, &mut got, p, "sound_events", false);
    assert!(!got.sound_events);
    tick(&mut s, &mut got, Page::Notifications, NOTIFICATION_SOUND, false);
    assert!(!got.notification_sound);
    for id in ["sound_theme_label", id] {
        assert!(enabled_on(&s, p, id), "{id} stays lit");
    }
    assert_eq!(
        got,
        Settings {
            notification_sound: false,
            sound_theme: "ocean".into(),
            bell: false,
            sound_events: false,
            ..want
        }
    );
}

#[test]
fn each_turn_off_command_shows_whole_in_its_field() {
    use reprisekit::interface::Interface;
    let (s, d) = (built(), Settings::default());
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 150, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let text = TextRenderer::load(&theme.fonts);
            for (id, cmd) in [
                ("standby", &d.standby),
                ("poweroff", &d.poweroff),
                ("reboot", &d.reboot),
                ("hibernate", &d.hibernate),
            ] {
                let r = theme.text.rect(rect(&s, Page::Advanced, id));
                let mut c = Canvas::new(r.right() as u32, r.bottom() as u32);
                let inner = reprisekit::look::widgets::draw_edit_field(
                    &mut c,
                    &theme.paint(),
                    r,
                    theme.colors.window,
                    false,
                    reprisekit::look::widgets::Interaction::Idle,
                );
                assert!(
                    text.measure(cmd, false, theme.fonts.size_px) <= inner.width,
                    "{cmd} shows whole in {id} under {i:?} at {pct}%"
                );
            }
        }
    }
}

#[test]
fn the_two_lists_of_privacy_share_the_extra_height_and_give_way_in_a_short_window() {
    let heights = |a: Area| {
        let page = privacy(a);
        let clip = page.item(crate::clipaccess::LIST).unwrap().rect;
        let end = page.item("sharing_group").unwrap().rect.bottom();
        (permissions(a).height, clip.height, end)
    };
    assert_eq!(heights(Area::MIN), (85, 38, 478));
    assert_eq!(heights(Area { dh: 41, ..Area::MIN }), (85 + 20, 38 + 21, 478 + 41));
    let cut = |foot| heights(Area { foot, ..Area::MIN });
    assert_eq!(cut(10), (66, 38, 459), "a little short takes a row from the answers");
    assert_eq!(cut(0), (85, 38, 478), "one that scrolls keeps their rows");
}

#[test]
fn the_password_prompts_dialog_pins_its_pixels_in_every_look_at_both_scales() {
    use crate::promptsdlg::{CLIENT, PROGRAMS, PromptsDialog};
    let entry = "[Desktop Entry]\nType=Application\nName=KDE Wallet Service\nExec=ksecretd\n";
    let apps =
        || vec![reprisefs::apps::parse_desktop(entry, &"w.desktop".parse().unwrap()).unwrap()];
    let listed = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let dialog = Rect::new(0, 0, CLIENT.0, CLIENT.1);
    let both = |f: &Form| [row_pins_at(f, dialog, 1), row_pins_at(f, dialog, 2)];
    let mut rows = both(&PromptsDialog::new(&listed(&["ksecretd", "kiod6"]), apps()).form).to_vec();
    let mut d = PromptsDialog::new(&listed(&["ksecretd", "/opt/vault/bin/vault-ask"]), apps());
    if let Some(Control::ListBox { list, .. }) = d.form.item_mut(PROGRAMS).map(|i| &mut i.control) {
        list.selected = Some(1);
    }
    d.event(form::Event::Changed(PROGRAMS));
    rows.extend(both(&d.form));
    assert_ne!(rows[0], rows[2], "the two lists draw apart");
    check_rows(
        "password_prompts_dialog",
        &["default x1", "default x2", "own list picked x1", "own list picked x2"],
        &rows,
    );
}

fn thumbs_mb(s: &PropSheet) -> &UpDown {
    match &s.pages[Page::Advanced.index()].item(THUMBS_MB).unwrap().control {
        Control::UpDown(u) => u,
        _ => panic!("{THUMBS_MB} is an up-down"),
    }
}

#[test]
fn the_gpu_copy_check_greys_where_it_cannot_run_unless_ticked() {
    use reprisefs::gpucopy::Blocker;
    let mut s = built();
    let page = &mut s.pages[Page::Advanced.index()];
    let why = |page: &Form| match &page.item(SHM_GPU_COPY_WHY).unwrap().control {
        Control::Label { text, .. } => text.clone(),
        _ => panic!("a label"),
    };
    show_gpu_copy(page, false, Ok(()));
    assert!(enabled(page, SHM_GPU_COPY));
    assert_eq!(why(page), "");
    for (blocker, text) in [
        (Blocker::NotIntel, "Needs an Intel integrated graphics card."),
        (Blocker::OldKernel, "Needs Linux 6.13 or later."),
        (Blocker::NoDevice, "Needs read and write access to /dev/udmabuf."),
    ] {
        show_gpu_copy(page, false, Err(blocker));
        assert!(!enabled(page, SHM_GPU_COPY), "{blocker:?} greys it");
        assert_eq!(why(page), text);
        show_gpu_copy(page, true, Err(blocker));
        assert!(enabled(page, SHM_GPU_COPY), "a ticked check stays clearable under {blocker:?}");
        assert_eq!(why(page), text, "the reason shows while it is ticked too");
    }
}

#[test]
fn the_thumbnail_cache_size_keeps_to_the_range_the_cache_reads() {
    let mut got = crate::model::load("[thumbnail_cache]\nmax_mb = 9000\n");
    let mut s = with(&got);
    let u = thumbs_mb(&s);
    assert_eq!((u.min, u.max), (1, 4096));
    assert_eq!(u.value(), 4096, "shown clamped");
    assert_eq!(got.thumbnail_max_mb, 9000, "left in the file until touched");
    spin_to(&mut s.pages[Page::Advanced.index()], THUMBS_MB, 0);
    read_one(&s, THUMBS_MB, &mut got);
    assert_eq!(got.thumbnail_max_mb, 1);
    s = with(&Settings::default());
    assert_eq!(thumbs_mb(&s).value(), 512, "the cache's default");
}

#[test]
fn clear_greys_while_it_runs_then_says_what_went() {
    let mut s = built();
    let page = &mut s.pages[Page::Advanced.index()];
    let clear_lit = |page: &Form| {
        matches!(page.item(THUMBS_CLEAR).unwrap().control, Control::Button { enabled: true, .. })
    };
    let line = |page: &Form| match &page.item(THUMBS_CLEARED).unwrap().control {
        Control::Label { text, .. } => text.clone(),
        _ => panic!("a label"),
    };
    assert!(clear_lit(page));
    assert_eq!(line(page), "");
    show_clearing(page, Clearing::Running);
    assert!(!clear_lit(page));
    assert_eq!(line(page), "Clearing...");
    let done = |files, bytes| Clearing::Done(Cleared { files, bytes });
    show_clearing(page, done(214, 1_384_448));
    assert!(clear_lit(page));
    assert_eq!(line(page), "Removed 214 files, 1.33 MB.");
    show_clearing(page, done(1, 900));
    assert_eq!(line(page), "Removed 1 file, 900 bytes.");
    show_clearing(page, done(0, 0));
    assert_eq!(line(page), "Nothing to remove.");
    show_clearing(page, Clearing::Failed);
    assert!(clear_lit(page));
    assert_eq!(line(page), "Couldn't clear the thumbnails.");
}

#[test]
fn the_clear_row_pixels() {
    reprisekit::pins::fonts();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let mut page = advanced(Area::MIN);
    let line = page.item(THUMBS_CLEARED).unwrap().rect;
    let widest = Clearing::Done(Cleared { files: 99_999, bytes: 999 << 30 });
    for state in [widest, Clearing::Failed] {
        let line_text = cleared_text(state);
        assert!(text.measure(&line_text, false, px) <= line.width, "{line_text}");
    }
    let clear = page.item(THUMBS_CLEAR).unwrap().rect;
    let row = Rect::new(line.x, line.y, line.width, clear.bottom() - line.y);
    let hash = |page: &Form| {
        let mut c = Canvas::new(row.right() as u32 + 8, row.bottom() as u32 + 8);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), page, false, px);
        reprisekit::pins::fnv_in(&c, row)
    };
    let idle = hash(&page);
    show_clearing(&mut page, Clearing::Running);
    let clearing = hash(&page);
    show_clearing(&mut page, Clearing::Done(Cleared { files: 214, bytes: 1_384_448 }));
    let done = hash(&page);
    let got = [("idle".into(), idle), ("clearing".into(), clearing), ("done".into(), done)];
    pin("thumbs_clear_row", &got);
}

#[test]
fn the_location_check_and_the_permission_list() {
    let mut s = built();
    let mut got = Settings::default();
    assert!(got.location, "programs may ask by default");
    tick(&mut s, &mut got, Page::Privacy, PRIVACY_LOCATION, false);
    assert!(!got.location);
    let mut lv = new_permission_list();
    reprisekit::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    fit_list(&mut lv, 0, permissions(Area::MIN), &theme, &text);
    let widths: Vec<i32> = lv.columns.iter().map(|c| c.width).collect();
    assert_eq!(widths, [106, 156, 52]);
    fill_permissions(
        &mut lv,
        &[
            ("Maps".into(), "Location".into(), true),
            ("org.example.Weather".into(), "Run in background".into(), false),
        ],
    );
    let cells: Vec<&[String]> = lv.rows.iter().map(|r| r.cells.as_slice()).collect();
    assert_eq!(
        cells,
        [
            ["Maps", "Location", "Allowed"].map(String::from).as_slice(),
            ["org.example.Weather", "Run in background", "Denied"].map(String::from).as_slice(),
        ]
    );
}

#[test]
fn every_permission_name_fits_its_column() {
    reprisekit::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let prompts = PermissionAnswer {
        app: String::new(),
        kind: Kind::RemoteDesktop,
        allow: true,
        prompts: true,
        ids: Vec::new(),
    };
    let names: Vec<String> =
        (Kind::ALL.iter().map(|k| k.label())).chain([prompts.label()]).collect();
    for pct in [100, 200] {
        let t = Theme::default().with_form_text(pct);
        for name in &names {
            let w = listview::cell_width(name, &text, t.fonts.size_px, t.text);
            let room = PERMISSION_COLUMNS[1].1;
            assert!(w <= room, "{name} takes {w} of {room} px at {pct}%");
        }
    }
}

#[test]
fn a_startup_list_that_scrolls_draws_only_the_vertical_bar() {
    use reprisekit::interface::Interface;
    let text = TextRenderer::load(&FontConfig::default());
    let entries: Vec<Entry> = (0..30)
        .map(|i| Entry {
            id: format!("item{i}"),
            name: format!("Item {i}"),
            exec: format!("/usr/bin/item{i} --tray"),
            exec_line: format!("/usr/bin/item{i} --tray"),
            hidden: false,
            only_show_in: Vec::new(),
            not_show_in: Vec::new(),
            try_exec: None,
            path: None,
            terminal: false,
            under_systemd: false,
            user: true,
            stand_in: false,
        })
        .collect();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 150, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let cm = theme.controls();
            let r = theme.text.rect(list(Area::MIN));
            let mut lv = new_list();
            fill_list(&mut lv, &entries, &Default::default(), &[true; 30]);
            fit_list(&mut lv, 1, r, &theme, &text);
            let lay = listview::layout(&lv, r, &cm);
            let at = format!("{i:?} {pct}%");
            assert!(lay.hscroll.is_none(), "{at}: no horizontal bar");
            let bar = lay.scrollbar.expect("a vertical bar");
            assert_eq!(bar.right(), r.right() - 2, "{at}");
            let mut c = Canvas::new((r.right() + 2) as u32, (r.bottom() + 2) as u32);
            draw_list(&mut c, &text, &theme, &lv, r, theme.fonts.size_px, 1);
            let window = theme.colors.window.argb();
            assert_eq!(
                c.get(lay.body.x + lay.body.width / 2, r.bottom() - 3),
                window,
                "{at}: the last row runs down to the frame"
            );
            assert_ne!(
                c.get(bar.x + bar.width / 2, bar.bottom() - 3 * theme.text.small()),
                window,
                "{at}: the bar"
            );
        }
    }
}

fn prints() -> crate::pages::Prints {
    crate::pages::Prints { fingerprint: "3F:9A:01".into(), thumbprint: "3f9a01".into() }
}

fn serving(clients: Vec<reprisebus::remote::Client>) -> reprisebus::remote::Status {
    reprisebus::remote::Status {
        listening: "0.0.0.0:3389".into(),
        port_error: None,
        clients,
        encoder: "vaapi".into(),
        encoders: vec!["vaapi".into(), "software".into(), "none".into()],
        fingerprint: "3F:9A:0C:51:E2:7B:44:D8:19:A6:5E:C0:2D:93:7F:B1:08:6C:E4:5A:21:DF:90:3B:C7:12:6E:A8:F5:04:9D:B3".into(),
        thumbprint: "3f9a0c51e27b44d819a65ec02d937fb1086ce45a".into(),
        locked: false,
        last_refused: None,
    }
}

fn client() -> reprisebus::remote::Client {
    reprisebus::remote::Client {
        address: "192.168.1.30:51234".into(),
        user: "user".into(),
        since: 1_762_000_000,
    }
}

const REMOTE_GREYED: [&str; 23] = [
    "status",
    "encoder",
    "port_label",
    "port",
    "quality_label",
    "quality_speed",
    "quality",
    "quality_sharp",
    "quality_value",
    "frame_rate_label",
    "frame_rate",
    "video_encoder_label",
    "video_encoder",
    "remote_sound",
    "remote_lock",
    "remote_border",
    "remote_screen_label",
    "remote_screen_show",
    "remote_screen_lock",
    "print",
    "fingerprint",
    "regenerate",
    "disconnect",
];

#[test]
fn the_remote_desktop_pages_sign_in_note_names_the_last_refused_client_and_why() {
    use reprisebus::remote::{Refusal, Refused};
    let mut s = built();
    let p = Page::RemoteDesktop;
    let at = 1_762_000_000;
    let when = reprisefs::listing::date_text(at as i64, reprisefs::locale::is_12h());
    let show_from = |s: &mut PropSheet, address: &str, why, on| {
        let status = reprisebus::remote::Status {
            last_refused: Some(Refused { address: address.into(), at, why }),
            ..serving(Vec::new())
        };
        let page = &mut s.pages[p.index()];
        show_remote(page, Some(&status), on, None, None, None);
    };
    let show = |s: &mut PropSheet, why, on| show_from(s, "192.0.2.7", why, on);
    let note = ["Clients sign in with TLS security and your login password."];
    assert_eq!(lines(&s, p, "sign_in_note"), note, "none yet");
    show(&mut s, Refusal::Nla, true);
    assert_eq!(
        lines(&s, p, "sign_in_note"),
        [format!(
            "192.0.2.7 was refused on {when}: it asked for NLA, and clients sign in with TLS security."
        )]
    );
    show(&mut s, Refusal::Other, true);
    let unknown = lines(&s, p, "sign_in_note");
    assert!(unknown[0].ends_with(": the server gave no reason."));
    let reasons = [
        Refusal::Nla,
        Refusal::WrongPassword,
        Refusal::OtherUser,
        Refusal::NoPassword,
        Refusal::NotAllowed,
        Refusal::BackedOff,
        Refusal::Paused,
        Refusal::Full,
        Refusal::LoggingIn,
        Refusal::TimedOut,
    ];
    reprisekit::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let mut said = Vec::new();
    for why in reasons {
        show_from(&mut s, "fd12:3456:789a:bcde:f012:3456:789a:bcde", why, true);
        let line = lines(&s, p, "sign_in_note").remove(0);
        let rows = reprisekit::text::wrap(&text, &line, 358, px).len();
        assert!(rows <= 2, "{line:?} fits the note's two rows, not {rows}");
        said.push(line);
    }
    said.sort();
    said.dedup();
    assert_eq!(said.len(), reasons.len(), "each reason worded: {said:?}");
    assert!(!said.contains(&unknown[0]), "none falls to the unknown wording");
    show(&mut s, Refusal::Nla, false);
    assert_eq!(lines(&s, p, "sign_in_note"), note, "how to sign in while off");
    assert_eq!(rect(&s, p, "sign_in_note"), Rect::new(20, 461, 358, 26));
}

#[test]
fn the_video_line_words_what_the_server_codes_with() {
    use crate::pages::system::ENCODER;
    for (encoder, line) in [
        ("probing", "Video: Finding an H.264 encoder"),
        ("none", "Video: RemoteFX"),
        ("none-works", "Video: RemoteFX (no H.264 encoder)"),
        ("software", "Video: Software H.264"),
        ("vaapi nvenc", "Video: VA-API H.264 (NVENC unavailable)"),
        ("vulkan software", "Video: Vulkan H.264 (x264 unavailable)"),
    ] {
        let status = reprisebus::remote::Status { encoder: encoder.into(), ..serving(Vec::new()) };
        let page = remote_desktop(Area::MIN, Some(&status), true, None);
        let Some(Control::Label { text, .. }) = page.item(ENCODER).map(|i| &i.control) else {
            panic!("the video line");
        };
        assert_eq!(text, line);
    }
}

#[test]
fn the_encoder_in_use_keeps_clear_of_the_sound_check_box() {
    use crate::pages::system::{ENCODER, REMOTE_SOUND};
    let status = reprisebus::remote::Status { encoder: "software".into(), ..serving(Vec::new()) };
    let prints = Prints::default();
    let close = reprisekit::interfaces::overflows(|_, theme, text| {
        let px = theme.fonts.size_px;
        let check_label = theme.look.controls_at_100().grown(theme.text).check_label;
        let gap = theme.text.len(4);
        let mut close = Vec::new();
        for machine in [None, Some(&prints)] {
            let page = remote_desktop(Area::MIN, Some(&status), true, machine);
            page.drawn_with(&theme.paint());
            page.overflows(text, px);
            let Some(Control::Check { label, .. }) = page.item(REMOTE_SOUND).map(|i| &i.control)
            else {
                panic!("the sound check box");
            };
            let label = reprisekit::text::split_mnemonic(label).0;
            let check = page.rect(REMOTE_SOUND).unwrap();
            let ends = check.x + check_label + text.measure(&label, false, px);
            let line = page.rect(ENCODER).unwrap();
            let rows_meet = line.y < check.bottom() && check.y < line.bottom();
            if rows_meet && line.x < ends + gap {
                close.push(("Remote Desktop".into(), ENCODER, ends + gap - line.x));
            }
        }
        close
    });
    assert!(close.is_empty(), "{}", close.join("\n"));
}

fn encoders_lit(page: &Form) -> Vec<bool> {
    match &page.item("video_encoder").unwrap().control {
        Control::Combo(c) => c.items.iter().map(|i| !i.greyed).collect(),
        _ => panic!("the encoder is a drop-down"),
    }
}

#[test]
fn unavailable_encoders_are_greyed() {
    let software_only = reprisebus::remote::Status {
        encoders: vec!["software".into(), "none".into()],
        ..serving(Vec::new())
    };
    let mut page = remote_desktop(Area::MIN, Some(&software_only), true, None);
    assert_eq!(
        encoders_lit(&page),
        [true, false, false, false, true, true],
        "Automatic, Software and None"
    );
    show_remote(&mut page, None, true, None, None, None);
    assert_eq!(
        encoders_lit(&page),
        [true, false, false, false, false, false],
        "only Automatic while the server does not answer"
    );
    assert_eq!(
        encoders_lit(&remote_desktop(Area::MIN, Some(&software_only), false, None)),
        [true, false, false, false, false, false],
        "only Automatic while it is off"
    );
}

#[test]
fn an_unknown_quality_shows_balanced() {
    let got = crate::model::load("[remote_desktop]\nquality = \"ultra\"\n");
    let s = with(&got);
    let page = &s.pages[Page::RemoteDesktop.index()];
    assert_eq!(page.track_pos("quality"), Some(1));
    assert!(
        matches!(
            &page.item("quality_value").unwrap().control,
            Control::Label { text, .. } if text == "Balanced"
        ),
        "the name above the trackbar is Balanced"
    );
}

#[test]
fn allow_reflects_the_unit() {
    let off = remote_desktop(Area::MIN, None, false, None);
    assert_eq!(off.checked("allow"), Some(false));
    assert!(enabled(&off, "allow"), "the check box itself stays lit");
    assert!(enabled(&off, "allow_note"), "the note under the check box stays lit");
    for id in REMOTE_GREYED {
        assert!(!enabled(&off, id), "{id} greys while remote connections are off");
    }
    let Control::Label { text, .. } = &off.item("status").unwrap().control else {
        panic!("the status is a label");
    };
    assert_eq!(text, "Off");

    let on = remote_desktop(Area::MIN, Some(&serving(vec![client()])), true, None);
    assert_eq!(on.checked("allow"), Some(true));
    for id in REMOTE_GREYED {
        assert!(enabled(&on, id), "{id} is lit while the server runs");
    }
}

#[test]
fn the_print_block_shows_the_thumbprint_once_sha1_is_picked() {
    let s = serving(Vec::new());
    let mut page = remote_desktop(Area::MIN, Some(&s), true, None);
    assert_eq!(
        shown_print(&page),
        "3F:9A:0C:51:E2:7B:44:D8:19:A6:5E:\n\
         C0:2D:93:7F:B1:08:6C:E4:5A:21:DF:\n\
         90:3B:C7:12:6E:A8:F5:04:9D:B3",
        "eleven pairs a row, each row but the last ending on its colon"
    );
    assert_eq!(
        page.item("fingerprint").unwrap().name.as_deref(),
        Some("SHA-256 fingerprint"),
        "the block's value carries the print"
    );
    page.set_combo("print", 1);
    show_remote(&mut page, Some(&s), true, None, None, None);
    assert_eq!(shown_print(&page), s.thumbprint);
    assert_eq!(page.item("fingerprint").unwrap().name.as_deref(), Some("SHA-1 thumbprint"));
    let machine = prints();
    show_remote(&mut page, Some(&s), true, None, None, Some(&machine));
    assert_eq!(shown_print(&page), machine.thumbprint, "the login manager's");
    show_remote(&mut page, None, false, None, None, None);
    assert_eq!(shown_print(&page), "");
    assert_eq!(page.item("fingerprint").unwrap().name.as_deref(), Some("SHA-1 thumbprint"));
}

#[test]
fn copying_the_print_block_gives_the_print_on_one_line() {
    let s = serving(Vec::new());
    let mut page = remote_desktop(Area::MIN, Some(&s), true, None);
    page.focus_id("fingerprint");
    page.key(form::Key::Edit(reprisekit::textedit::EditKey::SelectAll));
    assert_eq!(page.focused_edit().and_then(|e| e.copy_text()), Some(s.fingerprint.clone()));
}

#[test]
fn the_print_block_shows_a_whole_sha256_print_without_scrollbars_at_every_text_size() {
    let page = remote_desktop(Area::MIN, Some(&serving(Vec::new())), true, None);
    shows_the_whole_print(page.item("fingerprint").unwrap());
    let mut page = login_manager(Area::MIN);
    let prints = Prints { fingerprint: serving(Vec::new()).fingerprint, thumbprint: String::new() };
    show_login(&mut page, &Default::default(), &[], Some(&prints), Default::default());
    shows_the_whole_print(page.item("login_fingerprint").unwrap());
}

fn shows_the_whole_print(it: &Item) {
    use reprisekit::interface::Interface;
    let Control::Memo(memo) = &it.control else {
        panic!("the print is a memo");
    };
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 125, 150, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let text = TextRenderer::load(&theme.fonts);
            let m = memo.metrics(px, &theme.controls(), u);
            let lay =
                reprisekit::controls::multiedit::layout(&text, &m, &memo.edit, u.rect(it.rect), 1);
            assert_eq!(
                (lay.rows >= 3, lay.vscroll, lay.hscroll),
                (true, None, None),
                "three rows and no bar under {i:?} at {pct}%"
            );
        }
    }
}

#[test]
fn the_status_line_says_where_the_server_listens() {
    let s = serving(Vec::new());
    assert_eq!(crate::pages::system::remote_status(None, false, None), "Off");
    assert_eq!(
        crate::pages::system::remote_status(Some(&s), false, None),
        "Off",
        "a disabled unit is off whatever still answers"
    );
    assert_eq!(crate::pages::system::remote_status(None, true, None), "Not answering");
    assert_eq!(
        crate::pages::system::remote_status(Some(&s), true, Some("192.168.1.20")),
        "Listening on port 3389 at 192.168.1.20"
    );
    assert_eq!(crate::pages::system::remote_status(Some(&s), true, None), "Listening on port 3389");
    reprisekit::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    const EACCES: i32 = 13;
    const EADDRINUSE: i32 = 98;
    for (listening, port, errno, want) in [
        ("", 3389, EADDRINUSE, "Another program uses port 3389. Close it or choose another port."),
        ("", 443, EACCES, "Port 443 is for the system's own services. Choose 1024 or above."),
        (
            "[::]:3389",
            13390,
            EADDRINUSE,
            "Still listening on port 3389. Another program uses port 13390.",
        ),
        (
            "[::]:3389",
            443,
            EACCES,
            "Still listening on port 3389. Port 443 is for the system's services.",
        ),
    ] {
        let failed = reprisebus::remote::Status {
            listening: listening.into(),
            port_error: Some(reprisebus::remote::PortError { port, errno }),
            ..s.clone()
        };
        let line = crate::pages::system::remote_status(Some(&failed), true, Some("192.168.1.20"));
        assert_eq!(line, want);
        let rows = reprisekit::text::wrap(&text, &line, Area::MIN.w - 18, px).len();
        assert_eq!(rows, 1, "{line:?} fits its row");
    }
}

#[test]
fn disconnect_greys_without_a_client() {
    let idle = remote_desktop(Area::MIN, Some(&serving(Vec::new())), true, None);
    assert!(!enabled(&idle, "disconnect"));
    assert!(enabled(&idle, "regenerate"));
    let busy = remote_desktop(Area::MIN, Some(&serving(vec![client()])), true, None);
    assert!(enabled(&busy, "disconnect"));
    let Control::ListBox { list, .. } = &busy.item("clients").unwrap().control else {
        panic!("the clients are a list box");
    };
    assert_eq!(list.items, ["192.168.1.30"], "the address without its port");
    assert!(list.detail[0].starts_with("user, since "), "{:?}", list.detail);
    let silent = remote_desktop(Area::MIN, None, true, None);
    for id in ["disconnect", "regenerate"] {
        assert!(!enabled(&silent, id), "{id} greys while the server does not answer");
    }
    assert!(enabled(&silent, "port"), "the settings stay lit");
}

fn viewer(address: &str) -> reprisebus::remote::Client {
    reprisebus::remote::Client { address: address.into(), ..client() }
}

#[test]
fn two_viewers_from_one_ip_are_listed_with_their_ports() {
    let page = remote_desktop(
        Area::MIN,
        Some(&serving(vec![
            viewer("192.168.1.30:51234"),
            viewer("192.168.1.30:51240"),
            viewer("192.168.1.31:40100"),
        ])),
        true,
        None,
    );
    let Control::ListBox { list, .. } = &page.item("clients").unwrap().control else {
        panic!("the clients are a list box");
    };
    assert_eq!(list.items, ["192.168.1.30:51234", "192.168.1.30:51240", "192.168.1.31"]);
}

fn pick_client(page: &mut Form, row: usize) {
    let Some(Control::ListBox { list, .. }) = page.item_mut("clients").map(|i| &mut i.control)
    else {
        panic!("the clients are a list box");
    };
    assert!(list.select(row, 2));
}

fn client_row(page: &Form) -> Option<usize> {
    match &page.item("clients").unwrap().control {
        Control::ListBox { list, .. } => list.selected,
        _ => panic!("the clients are a list box"),
    }
}

#[test]
fn the_selection_follows_its_address_when_a_row_above_goes_or_comes() {
    let three = serving(vec![
        viewer("192.168.1.30:51234"),
        viewer("192.168.1.30:51240"),
        viewer("192.168.1.31:40100"),
    ]);
    let mut page = remote_desktop(Area::MIN, Some(&three), true, None);
    assert_eq!(client_row(&page), Some(0), "the first row unless one is picked");
    pick_client(&mut page, 2);
    let keep = selected_client(&page, Some(&three)).map(str::to_owned);
    assert_eq!(keep.as_deref(), Some("192.168.1.31:40100"));
    let left = serving(vec![viewer("192.168.1.30:51240"), viewer("192.168.1.31:40100")]);
    show_remote(&mut page, Some(&left), true, None, keep.as_deref(), None);
    assert_eq!(client_row(&page), Some(1), "the picked client is row 1");
    assert_eq!(selected_client(&page, Some(&left)), Some("192.168.1.31:40100"));
    show_remote(&mut page, Some(&three), true, None, keep.as_deref(), None);
    assert_eq!(client_row(&page), Some(2), "and row 2 again when one comes above");
    assert!(enabled(&page, "disconnect"));
    show_remote(&mut page, Some(&serving(Vec::new())), true, None, keep.as_deref(), None);
    assert_eq!(client_row(&page), None);
    assert!(!enabled(&page, "disconnect"));
}

#[test]
fn disconnect_names_the_selected_viewer() {
    let two = serving(vec![viewer("192.168.1.30:51234"), viewer("192.168.1.31:40100")]);
    let mut page = remote_desktop(Area::MIN, Some(&two), true, None);
    assert_eq!(
        crate::remotehost::disconnect(&page, Some(&two)),
        Some(crate::remotehost::Act::Disconnect("192.168.1.30:51234".into()))
    );
    pick_client(&mut page, 1);
    assert_eq!(
        crate::remotehost::disconnect(&page, Some(&two)),
        Some(crate::remotehost::Act::Disconnect("192.168.1.31:40100".into()))
    );
}

#[test]
fn port_quality_frame_rate_and_encoder_round_trip_through_apply() {
    let mut got = crate::model::load("");
    let base = got.clone();
    let mut s = with(&got);
    let p = Page::RemoteDesktop;
    let page = &mut s.pages[p.index()];
    if let Some(Control::UpDown(u)) = page.item_mut("port").map(|i| &mut i.control) {
        assert_eq!((u.min, u.max, u.value()), (1024, 65535, 3389));
        u.set(3390);
    }
    page.set_track("quality", 2);
    read_one(&s, "port", &mut got);
    read_one(&s, "quality", &mut got);
    pick(&mut s, &mut got, p, "frame_rate", 0);
    pick(&mut s, &mut got, p, "video_encoder", 4);
    assert!(
        matches!(
            &s.pages[p.index()].item("quality_value").unwrap().control,
            Control::Label { text, .. } if text == "Sharp"
        ),
        "the trackbar's stop is named above it"
    );
    let out = crate::model::save("", &got, &base).expect("parses");
    let rd = repriseconf::config::Config::parse(&out).unwrap().remote_desktop;
    assert_eq!(
        (rd.port, rd.quality, rd.frame_rate, rd.encoder),
        (
            3390,
            repriseconf::remote::Quality::Sharp,
            30,
            repriseconf::remote::EncoderChoice::Software
        )
    );
    let back = crate::model::load(&out);
    let shown = with(&back);
    let page = &shown.pages[p.index()];
    assert_eq!(page.track_pos("quality"), Some(2));
    assert_eq!(page.combo_selected("frame_rate"), Some(0));
    assert_eq!(page.combo_selected("video_encoder"), Some(4));
}

#[test]
fn a_wait_before_locking_that_the_list_lacks_shows_after_it() {
    let s = with(&crate::model::load("[remote_desktop]\nlock_grace_s = 15\n"));
    let (rows, picked) = rows(&s, Page::RemoteDesktop, "lock_grace");
    assert_eq!((rows.len(), picked, rows[4].as_str()), (5, 4, "15"));
}

#[test]
fn the_wait_before_locking_greys_with_the_lock_check_box_off() {
    let show = "[remote_desktop]\nlaptop_screen = \"show\"\n";
    let mut s = with(&crate::model::load(show));
    let p = Page::RemoteDesktop;
    let mut want = crate::model::load(show);
    let status = serving(Vec::new());
    show_remote(&mut s.pages[p.index()], Some(&status), true, None, None, None);
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(enabled_on(&s, p, id), "{id} is lit with the lock on");
    }
    s.pages[p.index()].set_check("remote_lock", false);
    read_one(&s, "remote_lock", &mut want);
    crate::pages::follow(&mut s, &want);
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(!enabled_on(&s, p, id), "{id} greys with the lock off");
    }
    show_remote(&mut s.pages[p.index()], Some(&status), true, None, None, None);
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(!enabled_on(&s, p, id), "{id} stays grey as the server's state is shown");
    }
    s.pages[p.index()].set_check("remote_lock", true);
    show_remote(&mut s.pages[p.index()], None, false, None, None, None);
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(!enabled_on(&s, p, id), "{id} greys with remote connections off");
    }
}

#[test]
fn the_lock_radio_greys_with_a_note_while_a_locker_is_set() {
    let note = "Lock mode is off while an external screen locker is set.";
    let locker = crate::model::load("[power]\nlocker = \"swaylock\"\n");
    let mut s = with(&locker);
    let p = Page::RemoteDesktop;
    let status = serving(Vec::new());
    show_remote(&mut s.pages[p.index()], Some(&status), true, None, None, None);
    assert!(enabled_on(&s, p, "remote_screen_show"), "Stays on is lit");
    assert!(!enabled_on(&s, p, "remote_screen_lock"), "the Lock radio greys while a locker is set");
    assert_eq!(lines(&s, p, "remote_screen_note"), [note]);
    assert!(enabled_on(&s, p, "remote_screen_note"), "its note says why, so it stays lit");
    for power_locker in ["", "  "] {
        follow(&mut s, &Settings { power_locker: power_locker.into(), ..Settings::default() });
        assert!(enabled_on(&s, p, "remote_screen_lock"), "lit for {power_locker:?}");
        assert_eq!(lines(&s, p, "remote_screen_note"), [""], "no note then");
    }
    crate::pages::follow(&mut s, &locker);
    show_remote(&mut s.pages[p.index()], Some(&status), true, None, None, None);
    assert!(
        !enabled_on(&s, p, "remote_screen_lock"),
        "it stays grey as the server's state is shown"
    );
}

#[test]
fn the_lock_on_leave_settings_grey_in_lock_mode() {
    let mut s = with(&crate::model::load(""));
    let p = Page::RemoteDesktop;
    let status = serving(Vec::new());
    let shown = |s: &mut PropSheet| {
        show_remote(&mut s.pages[p.index()], Some(&status), true, None, None, None)
    };
    let lit = |s: &PropSheet| {
        ["remote_lock", "lock_grace_label", "lock_grace"].map(|id| enabled_on(s, p, id))
    };
    shown(&mut s);
    assert_eq!(lit(&s), [false; 3], "grey in lock mode, the default");
    let mut want = crate::model::load("");
    let page = &mut s.pages[p.index()];
    page.set_check("remote_screen_show", true);
    page.set_check("remote_screen_lock", false);
    read_one(&s, "remote_screen_show", &mut want);
    read_one(&s, "remote_screen_lock", &mut want);
    crate::pages::follow(&mut s, &want);
    assert_eq!(lit(&s), [true; 3], "lit once Stays on is picked");
    shown(&mut s);
    assert_eq!(lit(&s), [true; 3], "still lit as the server's state is shown");

    let locker = crate::model::load("[power]\nlocker = \"swaylock\"\n");
    let mut s = with(&locker);
    shown(&mut s);
    assert_eq!(lit(&s), [true; 3], "lit with Locks picked while a locker keeps lock mode off");
}

#[test]
fn the_remote_desktop_page_pixels() {
    reprisekit::pins::fonts();
    let theme = Theme { access_keys: true, ..Theme::default() };
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let mut s = built();
    let (dx, dy) = s.page_offset();
    let page = &mut s.pages[Page::RemoteDesktop.index()];
    show_remote(page, Some(&serving(vec![client()])), true, Some("192.168.1.20"), None, None);
    // The local time zone writes the time; the pins hold one.
    if let Some(Control::ListBox { list, .. }) = page.item_mut("clients").map(|i| &mut i.control) {
        list.detail = vec!["user, since 11/1/2026 12:26".into()];
    }
    let area = Rect::new(dx + 20, dy + 44, 358, 431);
    let mut c = Canvas::new(area.right() as u32, area.bottom() as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    form::draw(&mut c, &text, &theme.paint(), page, false, px);
    let h = reprisekit::pins::fnv(&c.copy_rect(area));
    pin("remote_desktop_page", &[("client selected".into(), h)]);
}

#[test]
fn the_variable_refresh_rate_row_pins_its_pixels_in_every_look_at_both_scales() {
    use crate::displaypage::{Display, VRR, VRR_ROWS, page, test_head};
    let pins = |d: &Display| {
        let f = page(d, Area::MIN);
        let combo = f.item(VRR).expect("the VRR combo is on the page").rect;
        let row = Rect::new(20, combo.y - 2, 358, 25);
        [row_pins_at(&f, row, 1), row_pins_at(&f, row, 2)]
    };
    let mut d = Display::with_heads(vec![test_head("DP-1")]);
    let mut rows = Vec::new();
    for (_, p) in VRR_ROWS {
        d.set_vrr(p);
        rows.extend(pins(&d));
    }
    let mut none = test_head("DP-1");
    none.adaptive_sync = repriseapp::heads::AdaptiveSync::Unsupported;
    rows.extend(pins(&Display::with_heads(vec![none])));
    let x1: Vec<_> = rows.iter().step_by(2).collect();
    for (i, r) in x1.iter().enumerate() {
        assert!(!x1[..i].contains(r), "state {i} draws apart from the ones before");
    }
    check_rows(
        "variable_refresh_rate_row",
        &[
            "off x1",
            "off x2",
            "on x1",
            "on x2",
            "full-screen windows only x1",
            "full-screen windows only x2",
            "no VRR x1",
            "no VRR x2",
        ],
        &rows,
    );
}

#[test]
fn the_remote_logins_group_pins_its_pixels_in_every_look() {
    let mut f = login_manager(Area::MIN);
    let row = f.item("login_remote_group").unwrap().rect;
    let off = row_pins(&f, row);
    let mut c = repriselogin::machine::MachineConfig::default();
    c.remote.enabled = true;
    show_login(&mut f, &c, &[], Some(&prints()), Default::default());
    let on = row_pins(&f, row);
    check_rows("remote_logins_group", &["off", "on"], &[off, on]);
}

#[test]
fn the_login_screen_group_pins_its_pixels_in_every_look() {
    let mut f = login_manager(Area::MIN);
    let row = f.item("login_screen_group").unwrap().rect;
    let unset = row_pins(&f, row);
    let mut c = repriselogin::machine::MachineConfig::default();
    c.login.interface = Some(repriselogin::Interface::Blue);
    c.login.color_scheme = Some("Olive Green".into());
    c.login.show_users = false;
    c.login.animation = false;
    c.login.autologin_user = Some("anna".into());
    c.login.background =
        Some(repriselogin::machine::Background::Builtin("reprise:tarn/dusk".into()));
    c.outputs = ["DP-1", "eDP-1"].map(repriselogin::machine::LoginOutput::named).into();
    let anna = AutoUser::new("anna".into(), "");
    show_login(&mut f, &c, &[anna], None, Default::default());
    let set = row_pins(&f, row);
    check_rows("login_screen_group", &["defaults", "set"], &[unset, set]);
}

#[test]
fn the_screens_line_names_an_output_the_login_screen_runs_at_100_percent() {
    use repriselogin::machine::{LoginMode, LoginOutput};
    let screens_of = |outputs: &[(&str, u8)]| {
        let mut f = login_manager(Area::MIN);
        let output = |&(name, quarters): &(&str, u8)| LoginOutput {
            mode: Some(LoginMode { width: 1920, height: 1080, refresh_mhz: None }),
            quarters,
            ..LoginOutput::named(name)
        };
        let c = repriselogin::machine::MachineConfig {
            outputs: outputs.iter().map(output).collect(),
            ..Default::default()
        };
        show_login(&mut f, &c, &[], None, Default::default());
        match &f.item(crate::pages::login::LOGIN_SCREENS).unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!("the Screens line is a label"),
        }
    };
    let screens = |quarters: u8| screens_of(&[("Virtual-1", quarters)]);
    assert_eq!(screens(8), "The login screen will use 100% on Virtual-1.");
    assert_eq!(
        screens_of(&[("HDMI-A-1", 8), ("DP-1", 8)]),
        "The login screen will use 100% on HDMI-A-1 and 1 more."
    );
    assert_eq!(
        screens_of(&[("HDMI-A-1", 8), ("DP-1", 4), ("DP-2", 8), ("DP-3", 8)]),
        "The login screen will use 100% on HDMI-A-1 and 2 more."
    );
    assert_eq!(screens(5), "Screens: 1, from your display settings");
    assert_eq!(screens(4), "Screens: 1, from your display settings");
}

#[test]
fn the_remote_desktop_page_under_the_login_manager_pins_its_pixels_in_every_look() {
    let machine = prints();
    let mut page = remote_desktop(Area::MIN, None, false, Some(&machine));
    show_remote(&mut page, None, false, None, None, Some(&machine));
    let logins = crate::pages::Logins { enabled: true, port: 3389, running: true };
    crate::pages::show_logins(&mut page, Some(logins), Some("192.168.100.200"));
    let row = Rect::new(20, 44, 358, 441);
    check_rows("remote_desktop_under_login_manager", &["page"], &[row_pins(&page, row)]);
}

fn manual_proxy() -> reprisefs::proxy::Proxy {
    use reprisefs::proxy::{Mode, Proxy, Server};
    Proxy {
        mode: Mode::Manual,
        servers: [
            Server { host: "proxy.lan".into(), port: "3128".into() },
            Server::default(),
            Server::default(),
            Server { host: "socks.lan".into(), port: "1080".into() },
        ],
        ..Proxy::default()
    }
}

#[test]
fn the_proxy_rows_show_and_read_back_and_grey_the_modes_not_picked() {
    let mut page = network(Area::MIN);
    assert_eq!(page.checked(PROXY_NONE), Some(true));
    assert!(!enabled(&page, PROXY_HOSTS[0]));
    assert!(!enabled(&page, PROXY_PAC));
    let p = manual_proxy();
    show_proxy(&mut page, &p);
    assert!(enabled(&page, PROXY_HOSTS[0]));
    assert!(enabled(&page, PROXY_IGNORE));
    assert!(!enabled(&page, PROXY_PAC));
    assert_eq!(read_proxy(&mut page), p);
    page.set_check(PROXY_MANUAL, false);
    page.set_check(PROXY_AUTO, true);
    let auto = read_proxy(&mut page);
    assert_eq!(auto.mode, reprisefs::proxy::Mode::Auto);
    assert!(enabled(&page, PROXY_PAC), "picking a radio lights its rows");
    assert!(!enabled(&page, PROXY_PORTS[0]));
}

#[test]
fn the_proxy_rows_pin_their_pixels_in_every_look() {
    let rows = Rect::new(20, 104, 358, 330);
    let mut page = network(Area::MIN);
    show_proxy(&mut page, &manual_proxy());
    let manual = row_pins(&page, rows);
    show_proxy(
        &mut page,
        &reprisefs::proxy::Proxy {
            mode: reprisefs::proxy::Mode::Auto,
            pac: "http://wpad.lan/wpad.dat".into(),
            ..reprisefs::proxy::Proxy::default()
        },
    );
    let auto = row_pins(&page, rows);
    check_rows("proxy_rows", &["manual", "automatic"], &[manual, auto]);
}

fn status(page: &Form) -> &str {
    match &page.item("airplane_status").unwrap().control {
        Control::Label { text, .. } => text,
        c => panic!("the status is a label, not {c:?}"),
    }
}

#[test]
fn airplane_mode_greys_until_read_and_without_a_radio() {
    let mut page = network(Area::MIN);
    assert!(!enabled(&page, AIRPLANE), "greyed until the radios are read");
    show_airplane(&mut page, Some(airplane::Mode::On), false);
    assert_eq!(page.checked(AIRPLANE), Some(true));
    assert!(enabled(&page, AIRPLANE));
    assert_eq!(status(&page), "");
    show_airplane(&mut page, Some(airplane::Mode::Killed), false);
    assert_eq!(page.checked(AIRPLANE), Some(true));
    assert!(!enabled(&page, AIRPLANE), "greyed under a hardware kill");
    assert!(enabled(&page, "airplane_note"));
    assert_eq!(status(&page), "Turned off by a hardware switch");
    show_airplane(&mut page, Some(airplane::Mode::Off), true);
    assert_eq!(page.checked(AIRPLANE), Some(false));
    assert!(!enabled(&page, AIRPLANE), "greyed while a change runs");
    show_airplane(&mut page, None, false);
    assert!(!enabled(&page, AIRPLANE));
    assert!(!enabled(&page, "airplane_note"));
    assert_eq!(status(&page), "This computer has no radio to turn off.");
}

#[test]
fn the_airplane_mode_rows_pin_their_pixels_in_every_look() {
    let row = Rect::new(20, 40, 358, 56);
    let mut page = network(Area::MIN);
    show_airplane(&mut page, Some(airplane::Mode::On), false);
    let on = row_pins(&page, row);
    show_airplane(&mut page, None, false);
    let none = row_pins(&page, row);
    show_airplane(&mut page, Some(airplane::Mode::Killed), false);
    let killed = row_pins(&page, row);
    check_rows("airplane_mode_rows", &["on", "no radio", "hardware kill"], &[on, none, killed]);
}

#[test]
fn the_region_pages_system_group_pins_its_pixels_in_every_look() {
    use crate::regionpage::{System, page, show_system};
    let locales = vec![
        ("de_DE.UTF-8".to_string(), "Deutsch (Deutschland)".to_string()),
        ("en_US.UTF-8".into(), "English (United States)".into()),
    ];
    let want = reprisefs::region::Choice { language: "de_DE.UTF-8".into(), formats: None };
    let read =
        |may_set| System::Read { locale: vec![("LANG".into(), "en_US.UTF-8".into())], may_set };
    let mut f = page(Area::MIN);
    let group = f.item("region_system_group").unwrap().rect;
    let mut pins = Vec::new();
    for system in [read(true), read(false), System::Unread] {
        show_system(&mut f, &system, &locales, Some(&want), false);
        pins.push(row_pins(&f, group));
    }
    check_rows("region_system_group", &["lit", "ask an administrator", "no localed"], &pins);
}

#[test]
fn the_region_page_names_how_to_add_a_locale_above_the_system_group() {
    let s = built();
    let p = Page::RegionLanguage;
    let f = &s.pages[p.index()];
    let note = f.item("region_add_locale_note").expect("the note");
    let Control::Lines(lines) = &note.control else {
        panic!("the note is lines");
    };
    assert!(lines[0].contains("add a language"), "{lines:?}");
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let rows = f.note_rows(note.id, &text, note.rect.width, px).unwrap();
    assert_eq!(
        note.rect.height,
        rows as i32 * reprisekit::classic::widgets::LINE_H,
        "the note is built as tall as the {rows} rows it wraps to"
    );
    let group = f.item("region_system_group").unwrap().rect;
    assert!(note.rect.bottom() <= group.y, "the note's rows stay clear of {group:?}");
    inside_page(&s, p);
}

#[test]
fn an_app_id_list_drops_its_empty_entries() {
    let mut s = with(&Settings::default());
    let mut got = Settings::default();
    for id in ["clipboard_terminal_apps", "session_exclude"] {
        let form = s.pages.iter_mut().find_map(|f| f.item_mut(id)).unwrap();
        if let Control::Edit { edit, .. } = &mut form.control {
            *edit = reprisekit::textedit::TextEdit::new("foot, , kitty,".to_string(), false);
        }
        read_one(&s, id, &mut got);
    }
    assert_eq!(got.clipboard_terminal_apps, ["foot", "kitty"]);
    assert_eq!(got.session_exclude, ["foot", "kitty"]);
}

#[test]
fn the_session_exclude_terminal_apps_and_attention_flash_rows_pin_their_pixels() {
    let s =
        Settings { session_exclude: vec!["foot".into(), "steam*".into()], ..Settings::default() };
    let both = |f: &Form, row: Rect| [row_pins_at(f, row, 1), row_pins_at(f, row, 2)];
    let mut rows = Vec::new();
    for (mut f, row, ids) in [
        (
            startup(Area::MIN),
            Rect::new(20, 381, 358, 28),
            ["session_exclude_label", "session_exclude"],
        ),
        (
            privacy(Area::MIN),
            Rect::new(20, 388, 358, 28),
            ["terminal_apps_label", "clipboard_terminal_apps"],
        ),
    ] {
        write_form(&mut f, &s);
        rows.extend(both(&f, row));
        for id in ids {
            f.set_enabled(id, false);
        }
        rows.extend(both(&f, row));
    }
    let mut f = pointer_and_alerts(Area::MIN);
    let row = Rect::new(20, 320, 358, 46);
    write_form(&mut f, &s);
    rows.extend(both(&f, row));
    spin_to(&mut f, "taskbar_attention_flash", 0);
    rows.extend(both(&f, row));
    let x1: Vec<_> = rows.iter().step_by(2).collect();
    for (i, r) in x1.iter().enumerate() {
        assert!(!x1[..i].contains(r), "state {i} draws apart from the ones before");
    }
    check_rows(
        "config_only_rows",
        &[
            "session exclude x1",
            "session exclude x2",
            "session exclude greyed x1",
            "session exclude greyed x2",
            "terminal apps x1",
            "terminal apps x2",
            "terminal apps greyed x1",
            "terminal apps greyed x2",
            "attention flash 30 x1",
            "attention flash 30 x2",
            "attention flash 0 x1",
            "attention flash 0 x2",
        ],
        &rows,
    );
}

#[test]
fn the_turn_off_group_pins_its_pixels_in_every_look() {
    let pins = [group_pins(&built(), Page::Advanced, "turnoff_group")];
    check_rows("turnoff_group", &["default"], &pins);
}

#[test]
fn the_startup_columns_leave_the_scrollbar_its_room() {
    let cm = reprisekit::controls::metrics::ControlMetrics::CLASSIC;
    let lay = listview::layout(&new_list(), list(Area::MIN), &cm);
    assert_eq!(COLUMNS.iter().map(|c| c.1).sum::<i32>(), lay.header.width - cm.scroll);
}
