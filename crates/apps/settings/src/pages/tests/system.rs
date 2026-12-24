use super::*;
use crate::pages::system::{NOTIFICATION_SOUND, SOUND_THEME_NOTE};
use crate::permissions::{Kind, PermissionAnswer};
use repriseaudio::sounds::Event;
use reprisebus::airplane;

/// The Audio Devices button keeps to the column's left under its note, so a page scrolled
/// sideways still shows it; the groups follow it down. The theme group holds two rows for the
/// note a page without a sound theme shows, which gives back the rows it does not draw.
#[test]
fn the_sound_page_geometry() {
    let s = built();
    let p = Page::Sound;
    assert_eq!(
        rect(&s, p, "audio_devices_note"),
        Rect::new(20, 44, 358, 26)
    );
    assert_eq!(rect(&s, p, AUDIO_DEVICES), Rect::new(20, 76, 110, 23));
    assert_eq!(rect(&s, p, "sound_theme_label"), Rect::new(GX, 135, 80, 13));
    assert_eq!(rect(&s, p, "sound_theme"), Rect::new(116, 131, 200, 21));
    assert_eq!(rect(&s, p, SOUND_THEME_NOTE), Rect::new(GX, 157, 334, 26));
    assert_eq!(
        rect(&s, p, "sound_events_label"),
        Rect::new(GX, 187, 334, 13)
    );
    assert_eq!(rect(&s, p, SOUND_EVENT_LIST), Rect::new(GX, 203, 253, 72));
    assert_eq!(rect(&s, p, SOUND_PLAY), Rect::new(291, 203, 75, 23));
    assert_eq!(
        rect(&s, p, "sound_theme_group"),
        Rect::new(20, 109, 358, 176)
    );
    assert_eq!(
        rect(&s, p, "sound_events_group"),
        Rect::new(20, 295, 358, 72)
    );
    assert_eq!(rect(&s, p, "bell"), Rect::new(GX, 317, 13, 13));
    assert_eq!(rect(&s, p, "sound_events"), Rect::new(GX, 341, 13, 13));
    assert_eq!(rect(&s, p, "volume_group"), Rect::new(20, 377, 358, 74));
    assert_eq!(rect(&s, p, "allow_boost"), Rect::new(GX, 399, 13, 13));
    assert_eq!(rect(&s, p, "allow_boost_note").y, 419);
    inside_page(&s, p);
}

/// With no sound theme installed the list greys on its one "(None installed)" row, adds no
/// row for the configured theme, and the note names the package; once themes are read the list
/// lights with the configured theme picked, the note empties and the groups under it move up.
#[test]
fn a_sound_page_without_a_sound_theme_says_none_is_installed() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let want = Settings::default();
    assert_eq!(want.sound_theme, "freedesktop");
    let mut s = registry::sheet(
        &want,
        &registry::Sources {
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
        },
    );
    let p = Page::Sound;
    let id = "sound_theme";
    assert_eq!(rows(&s, p, id), (vec!["(None installed)".into()], 0));
    assert!(!enabled_on(&s, p, id));
    assert!(!enabled_on(&s, p, "sound_theme_label"));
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
    let installed = shown(&s, "sound_events_group").y;
    assert_eq!(
        installed,
        rect(&s, p, "sound_events_group").y - 26,
        "the empty note gives back both its rows"
    );
    assert!(
        installed < missing,
        "the note's rows show while it is filled"
    );
}

/// A theme with two sounds under a temp root: `service-login` and `dialog-warning` light Log on,
/// Error box and Warning box. `tag` keeps each test's root its own.
fn two_sound_theme(tag: &str) -> repriseaudio::sounds::EventSounds {
    let root = std::env::temp_dir().join(format!(
        "reprise-settings-event-sounds-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    for f in [
        "deep/stereo/service-login.oga",
        "deep/stereo/dialog-warning.oga",
    ] {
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

/// An event the picked theme plays nothing for greys, and Play lights only on a lit event.
#[test]
fn an_event_the_picked_theme_lacks_is_greyed() {
    let have = two_sound_theme("greyed");
    let mut page = sound(Area::MIN, &["deep".into()]);
    show_sound_events(&mut page, Some(&have));
    let lit: Vec<usize> = (event_rows(&page).1.iter().enumerate())
        .filter(|(_, g)| !**g)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(
        lit,
        [Event::Login, Event::Error, Event::Warning].map(|e| e as usize)
    );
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

/// With no sound theme installed the events and Play are greyed until a theme is read.
#[test]
fn a_sound_page_without_a_sound_theme_greys_its_events() {
    let page = sound(Area::MIN, &[]);
    assert_eq!(event_rows(&page).1, vec![true; Event::ALL.len()]);
    assert!(!play_lit(&page));
}

#[test]
fn the_sound_events_grey_with_the_theme_list_while_no_theme_is_installed() {
    let mut page = sound(Area::MIN, &[]);
    let live = |page: &form::Form| match &page.item(SOUND_EVENT_LIST).unwrap().control {
        Control::ListBox { list, .. } => list.enabled,
        c => panic!("the events are a list box, not {c:?}"),
    };
    assert!(!live(&page), "no theme installed greys the events");
    assert!(!page.can_focus(SOUND_EVENT_LIST));
    show_sound_themes(&mut page, true);
    assert!(live(&page), "a theme read makes them live");
    assert!(page.can_focus(SOUND_EVENT_LIST));
}

/// The theme group: its combo, the event list with a lit and a greyed row, and Play.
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
    assert_eq!(
        program_for(AUDIO_DEVICES),
        Some(("reprise-sound.desktop", &[][..]))
    );
    assert_eq!(
        program_for(RD_PASSWORD_ACCOUNTS),
        Some(("reprise-accounts.desktop", &["--remote-password"][..]))
    );
    assert_eq!(program_for(EDIT_FILE), None);
}

/// The note runs the column's width and holds two lines; its button follows under it.
#[test]
fn the_sound_header_is_the_note_and_its_button() {
    reprisekit::pins::fonts();
    let wide = Area {
        w: 700,
        ..Area::MIN
    };
    let page = |a: Area| sound(a, &sound_themes());
    let button = |a: Area| page(a).item(AUDIO_DEVICES).unwrap().rect;
    let header = |a: Area| Rect::new(X, 44, a.w, button(a).bottom() - 44);
    check_rows(
        "sound_header",
        &["smallest", "wide"],
        &[
            row_pins(&page(Area::MIN), header(Area::MIN)),
            row_pins(&page(wide), header(wide)),
        ],
    );
}

#[test]
fn notifications_gather_on_their_own_page() {
    for id in [NOTIFICATION_SOUND, notifypage::PROGRAMS] {
        assert_moved(id, Page::Sound, Page::Notifications);
    }
    assert_moved(
        "glass_notification_style",
        Page::Appearance,
        Page::Notifications,
    );
    for i in ["classic", "glass"] {
        assert_eq!(
            keys_on(&under(i), Page::Notifications),
            [
                "glass.notification_style",
                "notifications.sound",
                "notifications.no_balloons",
                "notifications.no_sounds",
                "notifications.quiet_hours",
                "notifications.auto_dnd"
            ],
            "{i}"
        );
    }
    assert_eq!(
        keys_on(&built(), Page::Sound),
        [
            "sounds.theme",
            "sounds.bell",
            "sounds.events",
            "sounds.allow_boost"
        ]
    );
    for k in ["balloons", "do not disturb", "dnd", "quiet hours", "popups"] {
        assert!(
            Page::Notifications.keywords().contains(&k.to_string()),
            "{k}"
        );
    }
    assert_eq!(Page::named("notifications"), Some(Page::Notifications));
}

#[test]
fn the_notifications_page_geometry() {
    let s = built();
    let p = Page::Notifications;
    assert_eq!(rect(&s, p, "balloons_group"), Rect::new(20, 44, 358, 92));
    assert_eq!(rect(&s, p, NOTIFICATION_SOUND), Rect::new(GX, 66, 13, 13));
    assert_eq!(
        rect(&s, p, "glass_notification_style"),
        Rect::new(GX + 88, 88, 120, 21)
    );
    assert_eq!(
        rect(&s, p, notifypage::STYLE_NOTE),
        Rect::new(GX, 114, 334, 13)
    );
    assert_eq!(rect(&s, p, "dnd_group"), Rect::new(20, 146, 358, 116));
    assert_eq!(
        rect(&s, p, notifypage::AUTO_DND),
        Rect::new(GX, 168, 13, 13)
    );
    assert_eq!(rect(&s, p, notifypage::QUIET), Rect::new(GX, 192, 13, 13));
    assert_eq!(rect(&s, p, "quiet_from").y, 212);
    assert_eq!(rect(&s, p, "notify_group"), Rect::new(20, 272, 358, 144));
    assert_eq!(
        rect(&s, p, notifypage::PROGRAMS),
        Rect::new(GX, 292, 334, 89)
    );
    assert_eq!(
        rect(&s, p, notifypage::BALLOONS),
        Rect::new(GX, 389, 13, 13)
    );
    assert_eq!(
        rect(&s, p, notifypage::SOUNDS),
        Rect::new(GX + 140, 389, 13, 13)
    );
    inside_page(&s, p);
}

#[test]
fn quiet_hours_tick_to_both_times_and_untick_to_none() {
    let mut s = built();
    let mut got = Settings::default();
    assert!(got.quiet_hours.is_empty() && got.auto_dnd);
    follow(&mut s, &got);
    for id in notifypage::QUIET_TIMES {
        assert!(
            !enabled_on(&s, Page::Notifications, id),
            "{id} greyed while off"
        );
    }
    tick(
        &mut s,
        &mut got,
        Page::Notifications,
        notifypage::QUIET,
        true,
    );
    assert_eq!(got.quiet_hours, ["22:00", "07:00"]);
    for id in notifypage::QUIET_TIMES {
        assert!(enabled_on(&s, Page::Notifications, id), "{id} lit while on");
    }
    tick(
        &mut s,
        &mut got,
        Page::Notifications,
        notifypage::QUIET,
        false,
    );
    assert_eq!(got.quiet_hours, Vec::<String>::new());
    tick(
        &mut s,
        &mut got,
        Page::Notifications,
        notifypage::AUTO_DND,
        false,
    );
    assert!(!got.auto_dnd);
}

#[test]
fn quiet_hours_show_the_file_and_a_time_change_writes_its_end() {
    let mut got = Settings {
        quiet_hours: vec!["23:15".into(), "06:30".into()],
        ..Settings::default()
    };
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
fn the_notification_style_greys_with_a_note_outside_glass() {
    let classic = under("classic");
    let p = Page::Notifications;
    assert!(!enabled_on(&classic, p, "glass_notification_style"));
    assert_eq!(
        lines(&classic, p, notifypage::STYLE_NOTE),
        ["Only Glass draws notifications in a style."]
    );
    let glass = under("glass");
    assert!(enabled_on(&glass, p, "glass_notification_style"));
    assert_eq!(
        lines(&glass, p, notifypage::STYLE_NOTE),
        [""],
        "live, it says nothing"
    );
}

#[test]
fn the_program_switches_pin_their_pixels_in_every_look() {
    let s = Settings {
        notify_no_sounds: vec!["chat".into()],
        ..Settings::default()
    };
    let mut f = notifications(Area::MIN);
    let programs = notifypage::programs(
        &[
            ("mail".into(), "Mail".into()),
            ("chat".into(), "Chat".into()),
        ],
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
    check_rows(
        "notify_programs",
        &["nothing picked", "Chat picked"],
        &[none, chat],
    );
}

/// The theme combo keeps a configured theme that is missing and stays lit with the bell off:
/// notifications play from it too.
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

    let want = Settings {
        sound_theme: "gone".into(),
        ..Settings::default()
    };
    let mut s = registry::sheet(
        &want,
        &registry::Sources {
            icon_themes: &[],
            gtk_themes: &[],
            qt_tools: false,
            cursor_themes: &[],
            sound_themes: &themes,
            layouts: &[],
            models: &[],
            system_layout: &system_layout(None, None),
            heads: &[],
            smooth_w: SMOOTH_W,
        },
    );
    let p = Page::Sound;
    let id = "sound_theme";
    assert_eq!(
        rows(&s, p, id),
        (vec!["deep".into(), "ocean".into(), "gone".into()], 2)
    );
    assert_eq!(s.pages[p.index()].checked("bell"), Some(true));
    assert_eq!(s.pages[p.index()].checked("sound_events"), Some(true));

    let mut got = want.clone();
    pick(&mut s, &mut got, p, id, 1);
    assert_eq!(got.sound_theme, "ocean");
    tick(&mut s, &mut got, p, "bell", false);
    assert!(!got.bell);
    tick(&mut s, &mut got, p, "sound_events", false);
    assert!(!got.sound_events);
    tick(
        &mut s,
        &mut got,
        Page::Notifications,
        NOTIFICATION_SOUND,
        false,
    );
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
fn advanced_groups_what_has_no_other_page() {
    assert_moved("restart_notice", Page::Startup, Page::Advanced);
    let s = built();
    let mut k = keys_on(&s, Page::Advanced);
    k.sort();
    assert_eq!(
        k,
        [
            ".task_manager",
            "debug.overlay",
            "debug.overlay_in_captures",
            "display.shm_gpu_copy",
            "display.xwayland_native_scale",
            "power.hibernate",
            "power.poweroff",
            "power.reboot",
            "power.standby",
            "storage.low_space_percent",
            "thumbnail_cache.enabled",
            "thumbnail_cache.external_thumbnailers",
            "thumbnail_cache.max_mb",
            "updates.restart_notice",
        ]
    );
    let p = Page::Advanced;
    assert_eq!(rect(&s, p, "task_manager"), Rect::new(20, 60, 358, 20));
    assert_eq!(rect(&s, p, "restart_notice"), Rect::new(20, 90, 13, 13));
    assert_eq!(rect(&s, p, "turnoff_group"), Rect::new(20, 112, 358, 95));
    assert_eq!(rect(&s, p, "standby"), Rect::new(32, 144, 163, 20));
    assert_eq!(rect(&s, p, "poweroff"), Rect::new(203, 144, 163, 20));
    assert_eq!(rect(&s, p, "reboot"), Rect::new(32, 182, 163, 20));
    assert_eq!(rect(&s, p, "hibernate"), Rect::new(203, 182, 163, 20));
    let d = Settings::default();
    use reprisekit::interface::Interface;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 150, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let text = TextRenderer::load(&theme.fonts);
            for (label, id, cmd) in [
                ("standby_label", "standby", &d.standby),
                ("poweroff_label", "poweroff", &d.poweroff),
                ("reboot_label", "reboot", &d.reboot),
                ("hibernate_label", "hibernate", &d.hibernate),
            ] {
                let words = lines(&s, p, label)[0].replace('&', "");
                assert!(
                    text.measure(&words, false, px) <= u.len(rect(&s, p, label).width),
                    "{words} fits its label under {i:?} at {pct}%"
                );
                let r = u.rect(rect(&s, p, id));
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
                    text.measure(cmd, false, px) <= inner.width,
                    "{cmd} shows whole in {id} under {i:?} at {pct}%"
                );
            }
        }
    }
    assert_eq!(rect(&s, p, "storage_group"), Rect::new(20, 213, 358, 66));
    assert_eq!(
        rect(&s, p, "low_space_percent"),
        Rect::new(150, 231, 50, 20)
    );
    assert_eq!(rect(&s, p, "low_space_note").y, 255);
    assert_eq!(rect(&s, p, "thumbs_group"), Rect::new(20, 287, 358, 92));
    assert_eq!(rect(&s, p, THUMBS), Rect::new(GX, 309, 13, 13));
    assert_eq!(rect(&s, p, THUMBS_CLEARED).y, 309);
    assert_eq!(rect(&s, p, THUMBS_CLEAR), Rect::new(291, 327, 75, 23));
    let mb = rect(&s, p, THUMBS_MB);
    assert_eq!(mb.y, 329);
    let units = rect(&s, p, THUMBS_SIZE[2]);
    assert_eq!((units.x, units.y), (mb.right() + 4, 333));
    assert_eq!(rect(&s, p, THUMBNAILERS), Rect::new(GX, 357, 13, 13));
    assert_eq!(rect(&s, p, DEBUG_OVERLAY), Rect::new(20, 387, 13, 13));
    assert_eq!(rect(&s, p, DEBUG_IN_CAPTURES), Rect::new(38, 403, 13, 13));
    assert_eq!(rect(&s, p, SHM_GPU_COPY), Rect::new(20, 419, 13, 13));
    assert_eq!(rect(&s, p, SHM_GPU_COPY_WHY).y, 435);
    assert_eq!(rect(&s, p, X11_NATIVE_SCALE), Rect::new(20, 451, 13, 13));
    assert_eq!(rect(&s, p, "note"), Rect::new(20, 466, 275, 26));
    assert_eq!(rect(&s, p, EDIT_FILE), Rect::new(303, 466, 75, 23));
    inside_page(&s, p);
}

#[test]
fn privacy_holds_app_permissions_history_and_the_sharing_border() {
    for id in [
        PRIVACY_LOCATION,
        FORGET,
        "recent_files",
        "clipboard_history",
        "capture_border",
    ] {
        assert_moved(id, Page::Advanced, Page::Privacy);
    }
    assert_eq!(
        keys_on(&built(), Page::Privacy),
        [
            "clipboard.history",
            "clipboard.trusted_apps",
            "clipboard.terminal_apps",
            "focus.prompts",
            "privacy.recent_files",
            "privacy.location",
            "privacy.capture_border"
        ]
    );
    for k in [
        "location",
        "clipboard",
        "recent files",
        "history",
        "screen sharing",
        "share",
        "remote control",
        "password prompts",
        "wallet",
    ] {
        assert!(Page::Privacy.find(k).is_some(), "{k}");
        assert!(Page::Privacy.keywords().contains(&k.to_string()), "{k}");
        assert!(!Page::Advanced.keywords().contains(&k.to_string()), "{k}");
    }
    let s = built();
    let p = Page::Privacy;
    assert_eq!(
        rect(&s, p, "permissions_group"),
        Rect::new(20, 44, 358, 168)
    );
    assert_eq!(rect(&s, p, PRIVACY_LOCATION), Rect::new(GX, 66, 13, 13));
    assert_eq!(
        permissions(Area::MIN),
        Rect::new(GX, 88, 334, 85),
        "three answer rows under the header"
    );
    assert_eq!(rect(&s, p, FORGET), Rect::new(291, 61, 75, 23));
    assert_eq!(
        rect(&s, p, PASSWORD_PROMPTS),
        Rect::new(234, 179, 132, 23),
        "under the answers, flush with them"
    );
    assert_eq!(
        rect(&s, p, "clip_access_group"),
        Rect::new(20, 222, 358, 100)
    );
    assert_eq!(rect(&s, p, "clip_access_note"), Rect::new(GX, 244, 334, 26));
    assert_eq!(
        rect(&s, p, crate::clipaccess::LIST),
        Rect::new(GX, 274, 334, 38)
    );
    assert_eq!(rect(&s, p, "history_group"), Rect::new(20, 332, 358, 88));
    assert_eq!(rect(&s, p, "clipboard_history"), Rect::new(GX, 376, 13, 13));
    assert_eq!(
        rect(&s, p, "clipboard_terminal_apps"),
        Rect::new(GX + 180, 392, 154, 20)
    );
    assert_eq!(rect(&s, p, "sharing_group"), Rect::new(20, 430, 358, 48));
    assert_eq!(rect(&s, p, "capture_border"), Rect::new(GX, 452, 13, 13));
    let tall = Area {
        dh: 41,
        ..Area::MIN
    };
    let clip = privacy(tall).item(crate::clipaccess::LIST).unwrap().rect;
    assert_eq!(
        (permissions(tall).height, clip.height),
        (85 + 20, 38 + 21),
        "the two lists share the extra height"
    );
    assert_eq!(
        privacy(tall).item(PASSWORD_PROMPTS).unwrap().rect.y,
        179 + 20,
        "under the grown answers"
    );
    assert_eq!(
        privacy(tall).item("sharing_group").unwrap().rect.bottom(),
        478 + 41
    );
    let cut = |foot: i32| {
        let a = Area { foot, ..Area::MIN };
        let end = privacy(a).item("sharing_group").unwrap().rect.bottom();
        (permissions(a).height, end)
    };
    assert_eq!(
        cut(10),
        (66, 459),
        "a window cut a little short takes the button's row from the answers"
    );
    assert_eq!(cut(0), (85, 478), "one that scrolls keeps their rows");
    assert_eq!(PERMISSION_COLUMNS[2].0(), "Answer");
    inside_page(&s, p);
}

/// The Password Prompts dialog on the default list, and on a list of its own with a row picked,
/// at scale 1 and 2.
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
        &[
            "default x1",
            "default x2",
            "own list picked x1",
            "own list picked x2",
        ],
        &rows,
    );
}

fn thumbs_mb(s: &PropSheet) -> &UpDown {
    match &s.pages[Page::Advanced.index()]
        .item(THUMBS_MB)
        .unwrap()
        .control
    {
        Control::UpDown(u) => u,
        _ => panic!("{THUMBS_MB} is an up-down"),
    }
}

#[test]
fn the_thumbnail_cache_row_reads_and_writes_its_keys() {
    let mut got = crate::model::load("[thumbnail_cache]\nenabled = false\nmax_mb = 64\n");
    let mut s = with(&got);
    let p = Page::Advanced;
    assert_eq!(thumbs_mb(&s).value(), 64);
    for id in THUMBS_SIZE {
        assert!(!enabled_on(&s, p, id), "{id} greyed with the cache off");
    }
    let base = got.clone();
    tick(&mut s, &mut got, p, THUMBS, true);
    for id in THUMBS_SIZE {
        assert!(enabled_on(&s, p, id), "{id} lit with the cache on");
    }
    if let Some(Control::UpDown(u)) = s.pages[p.index()]
        .item_mut(THUMBS_MB)
        .map(|i| &mut i.control)
    {
        u.set(128);
    }
    read_one(&s, THUMBS_MB, &mut got);
    let text = "[thumbnail_cache]\nenabled = false\nmax_mb = 64\n";
    let out = crate::model::save(text, &got, &base).expect("parses");
    assert_eq!(
        out, "[thumbnail_cache]\nmax_mb = 128\n",
        "on is the default, so its key goes"
    );
    let back = crate::model::load(&out);
    assert_eq!((back.thumbnail_cache, back.thumbnail_max_mb), (true, 128));
}

#[test]
fn the_thumbnailers_check_writes_external_thumbnailers() {
    let mut got = crate::model::load("");
    let mut s = with(&got);
    let p = Page::Advanced;
    assert!(got.external_thumbnailers, "on unless set");
    let base = got.clone();
    tick(&mut s, &mut got, p, THUMBNAILERS, false);
    let out = crate::model::save("", &got, &base).expect("parses");
    assert_eq!(out, "[thumbnail_cache]\nexternal_thumbnailers = false\n");
    assert!(!crate::model::load(&out).external_thumbnailers);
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
        (
            Blocker::NotIntel,
            "Needs an Intel integrated graphics card.",
        ),
        (Blocker::OldKernel, "Needs Linux 6.13 or later."),
        (
            Blocker::NoDevice,
            "Needs read and write access to /dev/udmabuf.",
        ),
    ] {
        show_gpu_copy(page, false, Err(blocker));
        assert!(!enabled(page, SHM_GPU_COPY), "{blocker:?} greys it");
        assert_eq!(why(page), text);
        show_gpu_copy(page, true, Err(blocker));
        assert!(
            enabled(page, SHM_GPU_COPY),
            "a ticked check stays clearable under {blocker:?}"
        );
        assert_eq!(why(page), text, "the reason shows while it is ticked too");
    }
}

#[test]
fn the_gpu_copy_check_writes_shm_gpu_copy() {
    let mut got = crate::model::load("");
    let mut s = with(&got);
    assert!(!got.shm_gpu_copy, "off unless set");
    let base = got.clone();
    tick(&mut s, &mut got, Page::Advanced, SHM_GPU_COPY, true);
    let out = crate::model::save("", &got, &base).expect("parses");
    assert_eq!(out, "[display]\nshm_gpu_copy = true\n");
    assert!(crate::model::load(&out).shm_gpu_copy);
}

#[test]
fn the_x11_scale_check_writes_xwayland_native_scale() {
    let mut got = crate::model::load("");
    let mut s = with(&got);
    assert!(!got.xwayland_native_scale, "off unless set");
    let base = got.clone();
    tick(&mut s, &mut got, Page::Advanced, X11_NATIVE_SCALE, true);
    let out = crate::model::save("", &got, &base).expect("parses");
    assert_eq!(out, "[display]\nxwayland_native_scale = true\n");
    assert!(crate::model::load(&out).xwayland_native_scale);
}

#[test]
fn the_thumbnail_cache_size_keeps_to_the_range_the_cache_reads() {
    let mut got = crate::model::load("[thumbnail_cache]\nmax_mb = 9000\n");
    let mut s = with(&got);
    let u = thumbs_mb(&s);
    assert_eq!((u.min, u.max), (1, 4096));
    assert_eq!(u.value(), 4096, "shown clamped");
    assert_eq!(got.thumbnail_max_mb, 9000, "left in the file until touched");
    if let Some(Control::UpDown(u)) = s.pages[Page::Advanced.index()]
        .item_mut(THUMBS_MB)
        .map(|i| &mut i.control)
    {
        u.set(0);
    }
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
        matches!(
            page.item(THUMBS_CLEAR).unwrap().control,
            Control::Button { enabled: true, .. }
        )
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

/// The Clear row idle, clearing and done, Classic at 100%; every result line fits.
#[test]
fn the_clear_row_pixels() {
    reprisekit::pins::fonts();
    let theme = Theme {
        access_keys: true,
        ..Theme::default()
    };
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let mut page = advanced(Area::MIN);
    let line = page.item(THUMBS_CLEARED).unwrap().rect;
    let widest = Clearing::Done(Cleared {
        files: 99_999,
        bytes: 999 << 30,
    });
    for state in [widest, Clearing::Failed] {
        let line_text = cleared_text(state);
        assert!(
            text.measure(&line_text, false, px) <= line.width,
            "{line_text}"
        );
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
    show_clearing(
        &mut page,
        Clearing::Done(Cleared {
            files: 214,
            bytes: 1_384_448,
        }),
    );
    let done = hash(&page);
    let got = [
        ("idle".into(), idle),
        ("clearing".into(), clearing),
        ("done".into(), done),
    ];
    pin("thumbs_clear_row", &got);
}

#[test]
fn the_debug_overlay_checks() {
    let mut got = Settings::default();
    let mut s = with(&got);
    let p = Page::Advanced;
    assert!(
        !enabled_on(&s, p, DEBUG_IN_CAPTURES),
        "greyed with the overlay off"
    );
    tick(&mut s, &mut got, p, DEBUG_OVERLAY, true);
    assert!(got.debug_overlay);
    assert!(enabled_on(&s, p, DEBUG_IN_CAPTURES));
    tick(&mut s, &mut got, p, DEBUG_IN_CAPTURES, true);
    assert!(got.debug_overlay_in_captures);
}

#[test]
fn the_location_check_and_the_permission_list() {
    let mut s = built();
    let mut got = Settings::default();
    assert!(got.location, "programs may ask by default");
    tick(&mut s, &mut got, Page::Privacy, PRIVACY_LOCATION, false);
    assert!(!got.location);
    let mut lv = new_permission_list();
    fit_permission_columns(
        &mut lv,
        &reprisekit::controls::metrics::ControlMetrics::CLASSIC,
        permissions(Area::MIN),
    );
    let widths: Vec<i32> = lv.columns.iter().map(|c| c.width).collect();
    assert_eq!(widths, [106, 156, 52]);
    fill_permissions(
        &mut lv,
        &[
            ("Maps".into(), "Location".into(), true),
            (
                "org.example.Weather".into(),
                "Run in background".into(),
                false,
            ),
        ],
    );
    let cells: Vec<&[String]> = lv.rows.iter().map(|r| r.cells.as_slice()).collect();
    assert_eq!(
        cells,
        [
            ["Maps", "Location", "Allowed"].map(String::from).as_slice(),
            ["org.example.Weather", "Run in background", "Denied"]
                .map(String::from)
                .as_slice(),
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
    let names: Vec<String> = (Kind::ALL.iter().map(|k| k.label()))
        .chain([prompts.label()])
        .collect();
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
fn the_startup_page_geometry() {
    let s = built();
    let p = Page::Startup;
    assert_eq!(rect(&s, p, ADD), Rect::new(222, 311, 75, 23));
    assert_eq!(rect(&s, p, REMOVE), Rect::new(303, 311, 75, 23));
    assert_eq!(rect(&s, p, "session_group"), Rect::new(20, 343, 358, 92));
    assert_eq!(rect(&s, p, "session_restore"), Rect::new(32, 365, 13, 13));
    assert_eq!(rect(&s, p, "session_exclude"), Rect::new(144, 385, 222, 20));
    assert_eq!(
        rect(&s, p, "session_end_processes"),
        Rect::new(32, 413, 13, 13)
    );
    inside_page(&s, p);

    assert_eq!(list(Area::MIN), Rect::new(20, 44, 358, 259));
    let lv = new_list();
    let lay = listview::layout(
        &lv,
        list(Area::MIN),
        &reprisekit::controls::metrics::ControlMetrics::CLASSIC,
    );
    assert_eq!(lay.header, Rect::new(22, 46, 354, listview::HEADER_H));
    assert_eq!(lay.rows, 14, "14 rows of 17 px under the header");
    assert_eq!(
        COLUMNS.iter().map(|c| c.1).sum::<i32>(),
        lay.header.width - 16,
        "the columns leave the 16 px bar its room"
    );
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
            fit_list_columns(&mut lv, &cm, r);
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

#[test]
fn the_saver_stands_beside_the_monitor_and_the_lock_group_under_them() {
    let s = built();
    let p = Page::ScreenSaverLock;
    assert_eq!(
        rect(&s, p, crate::saverpage::MONITOR),
        Rect::new(20, 44, 191, 168)
    );
    assert_eq!(rect(&s, p, "saver_label"), Rect::new(219, 44, 159, 13));
    assert_eq!(
        rect(&s, p, crate::saverpage::SAVER),
        Rect::new(219, 60, 159, 21)
    );
    assert_eq!(
        rect(&s, p, crate::saverpage::SETTINGS),
        Rect::new(219, 89, 75, 23)
    );
    assert_eq!(
        rect(&s, p, crate::saverpage::PREVIEW),
        Rect::new(303, 89, 75, 23)
    );
    assert_eq!(
        rect(&s, p, crate::saverpage::WAIT),
        Rect::new(263, 122, 50, 20)
    );
    assert_eq!(rect(&s, p, "wait_units"), Rect::new(319, 126, 59, 13));
    assert_eq!(rect(&s, p, "lock_group"), Rect::new(20, 222, 358, 166));
    assert_eq!(rect(&s, p, "lock_after"), Rect::new(150, 240, 50, 20));
    assert_eq!(rect(&s, p, "lock_units"), Rect::new(206, 244, 160, 13));
    assert_eq!(rect(&s, p, "lock_fade"), Rect::new(150, 264, 50, 20));
    assert_eq!(rect(&s, p, "lock_on_sleep"), Rect::new(32, 290, 13, 13));
    assert_eq!(rect(&s, p, "away_label"), Rect::new(32, 312, 334, 13));
    assert_eq!(rect(&s, p, "away_device"), Rect::new(32, 328, 150, 21));
    assert_eq!(rect(&s, p, "away_after_s"), Rect::new(236, 328, 50, 20));
    assert_eq!(rect(&s, p, "lock_media_label"), Rect::new(32, 360, 90, 13));
    assert_eq!(rect(&s, p, "lock_media"), Rect::new(122, 356, 170, 21));
    assert_eq!(rect(&s, p, "away_units"), Rect::new(292, 332, 60, 13));
    inside_page(&s, p);
}

#[test]
fn the_backup_page_geometry() {
    let s = built();
    let p = Page::Backup;
    assert_eq!(rect(&s, p, "backup_intro"), Rect::new(20, 44, 358, 13));
    assert_eq!(rect(&s, p, "backup_list"), Rect::new(GX, 66, 346, 117));
    assert_eq!(rect(&s, p, "backup_left_out"), Rect::new(20, 193, 358, 39));
    assert_eq!(rect(&s, p, BACKUP_EXPORT), Rect::new(20, 242, 75, 23));
    assert_eq!(rect(&s, p, BACKUP_IMPORT), Rect::new(101, 242, 75, 23));
    assert_eq!(
        rect(&s, p, BACKUP_FROM_DESKTOP),
        Rect::new(228, 279, 150, 23)
    );
    assert_eq!(rect(&s, p, BACKUP_STATUS), Rect::new(20, 319, 358, 26));
    inside_page(&s, p);
}

/// Every line of the Backup page fits its rect in the dialog font; a note wraps within its rect's
/// rows.
#[test]
fn the_backup_page_lines_fit() {
    reprisekit::pins::fonts();
    let text = TextRenderer::load(&FontConfig::default());
    let px = Theme::default().fonts.size_px;
    let page = backup(Area::MIN);
    for it in &page.items {
        let lines = match &it.control {
            Control::Lines(l) => wrapped(text.dialog(page.font), l, it.rect, px),
            Control::Label { text, .. } => vec![text.clone()],
            _ => continue,
        };
        for line in lines {
            assert!(
                text.measure(&line, false, px) <= it.rect.width,
                "{}: {line}",
                it.id
            );
        }
    }
}

fn prints() -> crate::pages::Prints {
    crate::pages::Prints {
        fingerprint: "3F:9A:01".into(),
        thumbprint: "3f9a01".into(),
    }
}

fn serving(clients: Vec<reprisebus::remote::Client>) -> reprisebus::remote::Status {
    reprisebus::remote::Status {
        listening: "0.0.0.0:3389".into(),
        clients,
        encoder: "VA-API H.264".into(),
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

/// Everything under the check box that greys with it.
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
            last_refused: Some(Refused {
                address: address.into(),
                at,
                why,
            }),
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
    assert!(
        !said.contains(&unknown[0]),
        "none falls to the unknown wording"
    );
    show(&mut s, Refusal::Nla, false);
    assert_eq!(
        lines(&s, p, "sign_in_note"),
        note,
        "how to sign in while off"
    );
    assert_eq!(rect(&s, p, "sign_in_note"), Rect::new(20, 461, 358, 26));
}

#[test]
fn the_remote_desktop_page_geometry() {
    let s = built();
    let p = Page::RemoteDesktop;
    assert_eq!(rect(&s, p, "allow"), Rect::new(20, 44, 13, 13));
    assert_eq!(rect(&s, p, "port_label"), Rect::new(292, 44, 32, 13));
    assert_eq!(rect(&s, p, "port"), Rect::new(328, 40, 50, 20));
    assert_eq!(rect(&s, p, "allow_note"), Rect::new(38, 64, 340, 13));
    assert_eq!(rect(&s, p, "status"), Rect::new(38, 80, 340, 13));
    assert_eq!(rect(&s, p, "print"), Rect::new(20, 98, 120, combo::COMBO_H));
    assert_eq!(
        rect(&s, p, "fingerprint"),
        Rect::new(146, 98, 232, 45),
        "three rows beside the combo"
    );
    assert_eq!(
        rect(&s, p, "regenerate"),
        Rect::new(20, 120, 120, 23),
        "under the combo, level with the block's bottom"
    );
    assert_eq!(rect(&s, p, "quality_label"), Rect::new(20, 147, 200, 13));
    assert_eq!(rect(&s, p, "quality_speed"), Rect::new(20, 174, 44, 13));
    assert_eq!(rect(&s, p, "quality"), Rect::new(66, 168, 262, 26));
    assert_eq!(rect(&s, p, "quality_sharp"), Rect::new(334, 174, 44, 13));
    assert_eq!(rect(&s, p, "quality_value"), Rect::new(298, 147, 80, 13));
    assert_eq!(rect(&s, p, "frame_rate_label"), Rect::new(20, 201, 160, 13));
    assert_eq!(
        rect(&s, p, "frame_rate"),
        Rect::new(20, 217, 160, combo::COMBO_H)
    );
    assert_eq!(
        rect(&s, p, "video_encoder_label"),
        Rect::new(244, 201, 134, 13)
    );
    assert_eq!(
        rect(&s, p, "video_encoder"),
        Rect::new(244, 217, 134, combo::COMBO_H)
    );
    assert_eq!(rect(&s, p, "remote_sound"), Rect::new(20, 244, 13, 13));
    assert_eq!(
        rect(&s, p, "encoder"),
        Rect::new(244, 263, 134, 13),
        "the encoder in use shows beside the Connected computers label"
    );
    assert_eq!(rect(&s, p, "clients_label"), Rect::new(20, 263, 200, 13));
    assert_eq!(
        rect(&s, p, "clients"),
        Rect::new(20, 279, 277, 38),
        "two rows"
    );
    assert_eq!(rect(&s, p, "disconnect"), Rect::new(303, 279, 75, 23));
    assert_eq!(rect(&s, p, "remote_lock"), Rect::new(20, 323, 13, 13));
    assert_eq!(rect(&s, p, "lock_grace_label"), Rect::new(38, 344, 238, 13));
    assert_eq!(
        rect(&s, p, "lock_grace"),
        Rect::new(282, 340, 96, combo::COMBO_H)
    );
    assert_eq!(rect(&s, p, "remote_border"), Rect::new(20, 366, 13, 13));
    assert_eq!(
        rect(&s, p, "remote_screen_label"),
        Rect::new(20, 385, 358, 13)
    );
    assert_eq!(
        rect(&s, p, "remote_screen_show"),
        Rect::new(20, 403, 12, 12)
    );
    assert_eq!(
        rect(&s, p, "remote_screen_lock"),
        Rect::new(100, 403, 12, 12)
    );
    assert_eq!(
        rect(&s, p, "remote_screen_note"),
        Rect::new(38, 421, 340, 13)
    );
    assert_eq!(
        rect(&s, p, "second_client_label"),
        Rect::new(20, 439, 176, 13)
    );
    assert_eq!(
        rect(&s, p, "second_client_join"),
        Rect::new(202, 439, 12, 12)
    );
    assert_eq!(
        rect(&s, p, "second_client_replace"),
        Rect::new(272, 439, 12, 12),
        "the page ends by 452"
    );
    inside_page(&s, p);
    let page = &s.pages[p.index()];
    assert_eq!(
        rows(&s, p, "frame_rate"),
        (
            vec![
                "30 frames per second".into(),
                "60 frames per second".into(),
                "120 frames per second".into(),
                "144 frames per second".into(),
            ],
            1
        ),
        "60 unless set"
    );
    assert_eq!(page.track_pos("quality"), Some(1), "balanced unless set");
    assert_eq!(
        rows(&s, p, "video_encoder"),
        (
            vec![
                "Automatic".into(),
                "Hardware, VA-API".into(),
                "Hardware, NVENC".into(),
                "Hardware, Vulkan".into(),
                "Software (x264)".into(),
                "None (RemoteFX)".into(),
            ],
            0
        ),
        "automatic unless set"
    );
    assert_eq!(
        rows(&s, p, "lock_grace"),
        (
            vec![
                "Don't wait".into(),
                "5 seconds".into(),
                "10 seconds".into(),
                "30 seconds".into(),
            ],
            1
        ),
        "5 seconds unless set"
    );
}

#[test]
fn the_remote_switch_says_it_acts_at_once() {
    let s = built();
    let p = Page::RemoteDesktop;
    assert_eq!(
        lines(&s, p, "allow_note"),
        ["Turning this on or off takes effect at once."]
    );
}

/// The line naming the encoder in use keeps clear of the sound check box's whole label at every
/// text size, in each look and face, with the server running and under the login manager.
#[test]
fn the_encoder_in_use_keeps_clear_of_the_sound_check_box() {
    use crate::pages::system::{ENCODER, REMOTE_SOUND};
    let status = reprisebus::remote::Status {
        encoder: "Software H.264".into(),
        ..serving(Vec::new())
    };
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

/// The encoder rows lit, top to bottom.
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
        encoders_lit(&remote_desktop(
            Area::MIN,
            Some(&software_only),
            false,
            None
        )),
        [true, false, false, false, false, false],
        "only Automatic while it is off"
    );
}

/// Alt+A stays Apply's: an access key takes the page's first match, and the sheet's buttons
/// come after the page's controls.
#[test]
fn no_remote_desktop_control_shares_an_access_key_with_the_sheet_buttons() {
    let s = built();
    let items = &s.pages[Page::RemoteDesktop.index()].items;
    let key = |c: &Control| match c {
        Control::Label { text, .. } => reprisekit::text::access_key(text),
        Control::Check { label, .. }
        | Control::Radio { label, .. }
        | Control::Button { label, .. } => reprisekit::text::access_key(label),
        _ => None,
    };
    let sheet = [propsheet::OK, propsheet::CANCEL, propsheet::APPLY];
    let buttons: Vec<char> = items
        .iter()
        .filter(|it| sheet.contains(&it.id))
        .filter_map(|it| key(&it.control))
        .collect();
    assert_eq!(buttons, ['a'], "Apply carries the sheet's one access key");
    for it in items.iter().filter(|it| !sheet.contains(&it.id)) {
        if let Some(k) = key(&it.control) {
            assert!(!buttons.contains(&k), "{} takes Alt+{k}", it.id);
        }
    }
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
    assert!(
        enabled(&off, "allow_note"),
        "the note under the check box stays lit"
    );
    for id in REMOTE_GREYED {
        assert!(
            !enabled(&off, id),
            "{id} greys while remote connections are off"
        );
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
    assert_eq!(
        page.item("fingerprint").unwrap().name.as_deref(),
        Some("SHA-1 thumbprint")
    );
    let machine = prints();
    show_remote(&mut page, Some(&s), true, None, None, Some(&machine));
    assert_eq!(
        shown_print(&page),
        machine.thumbprint,
        "the login manager's"
    );
    show_remote(&mut page, None, false, None, None, None);
    assert_eq!(shown_print(&page), "");
    assert_eq!(
        page.item("fingerprint").unwrap().name.as_deref(),
        Some("SHA-1 thumbprint")
    );
}

#[test]
fn copying_the_print_block_gives_the_print_on_one_line() {
    let s = serving(Vec::new());
    let mut page = remote_desktop(Area::MIN, Some(&s), true, None);
    page.focus_id("fingerprint");
    page.key(form::Key::Edit(reprisekit::textedit::EditKey::SelectAll));
    assert_eq!(
        page.focused_edit().and_then(|e| e.copy_text()),
        Some(s.fingerprint.clone())
    );
}

#[test]
fn the_print_block_shows_a_whole_sha256_print_without_scrollbars_at_every_text_size() {
    let page = remote_desktop(Area::MIN, Some(&serving(Vec::new())), true, None);
    shows_the_whole_print(page.item("fingerprint").unwrap());
    let mut page = login_manager(Area::MIN);
    let prints = Prints {
        fingerprint: serving(Vec::new()).fingerprint,
        thumbprint: String::new(),
    };
    show_login(
        &mut page,
        &Default::default(),
        &[],
        Some(&prints),
        Default::default(),
    );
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
    assert_eq!(
        crate::pages::system::remote_status(None, false, None),
        "Off"
    );
    assert_eq!(
        crate::pages::system::remote_status(Some(&s), false, None),
        "Off",
        "a disabled unit is off whatever still answers"
    );
    assert_eq!(
        crate::pages::system::remote_status(None, true, None),
        "Not answering"
    );
    assert_eq!(
        crate::pages::system::remote_status(Some(&s), true, Some("192.168.1.20")),
        "Listening on port 3389 at 192.168.1.20"
    );
    assert_eq!(
        crate::pages::system::remote_status(Some(&s), true, None),
        "Listening on port 3389"
    );
    let failed = reprisebus::remote::Status {
        listening: "error: Address already in use (os error 98)".into(),
        ..s
    };
    assert_eq!(
        crate::pages::system::remote_status(Some(&failed), true, Some("192.168.1.20")),
        "Not listening: Address already in use (os error 98)"
    );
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
    assert!(
        list.detail[0].starts_with("user, since "),
        "{:?}",
        list.detail
    );
    let silent = remote_desktop(Area::MIN, None, true, None);
    for id in ["disconnect", "regenerate"] {
        assert!(
            !enabled(&silent, id),
            "{id} greys while the server does not answer"
        );
    }
    assert!(enabled(&silent, "port"), "the settings stay lit");
}

fn viewer(address: &str) -> reprisebus::remote::Client {
    reprisebus::remote::Client {
        address: address.into(),
        ..client()
    }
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
    assert_eq!(
        list.items,
        ["192.168.1.30:51234", "192.168.1.30:51240", "192.168.1.31"]
    );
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
fn the_selection_follows_its_address_when_a_row_above_goes() {
    let three = serving(vec![
        viewer("192.168.1.30:51234"),
        viewer("192.168.1.30:51240"),
        viewer("192.168.1.31:40100"),
    ]);
    let mut page = remote_desktop(Area::MIN, Some(&three), true, None);
    assert_eq!(
        client_row(&page),
        Some(0),
        "the first row unless one is picked"
    );
    pick_client(&mut page, 2);
    let keep = selected_client(&page, Some(&three)).map(str::to_owned);
    assert_eq!(keep.as_deref(), Some("192.168.1.31:40100"));
    let left = serving(vec![
        viewer("192.168.1.30:51240"),
        viewer("192.168.1.31:40100"),
    ]);
    show_remote(&mut page, Some(&left), true, None, keep.as_deref(), None);
    assert_eq!(client_row(&page), Some(1), "the picked client is row 1");
    assert_eq!(
        selected_client(&page, Some(&left)),
        Some("192.168.1.31:40100")
    );
    assert!(enabled(&page, "disconnect"));
    show_remote(
        &mut page,
        Some(&serving(Vec::new())),
        true,
        None,
        keep.as_deref(),
        None,
    );
    assert_eq!(client_row(&page), None);
    assert!(!enabled(&page, "disconnect"));
}

#[test]
fn the_selection_follows_its_address_when_a_row_comes_above() {
    let two = serving(vec![
        viewer("192.168.1.30:51240"),
        viewer("192.168.1.31:40100"),
    ]);
    let mut page = remote_desktop(Area::MIN, Some(&two), true, None);
    pick_client(&mut page, 1);
    let keep = selected_client(&page, Some(&two)).map(str::to_owned);
    let three = serving(vec![
        viewer("192.168.1.30:51234"),
        viewer("192.168.1.30:51240"),
        viewer("192.168.1.31:40100"),
    ]);
    show_remote(&mut page, Some(&three), true, None, keep.as_deref(), None);
    assert_eq!(client_row(&page), Some(2), "the picked client is row 2");
    assert_eq!(
        selected_client(&page, Some(&three)),
        Some("192.168.1.31:40100")
    );
}

#[test]
fn disconnect_names_the_selected_viewer() {
    let two = serving(vec![
        viewer("192.168.1.30:51234"),
        viewer("192.168.1.31:40100"),
    ]);
    let mut page = remote_desktop(Area::MIN, Some(&two), true, None);
    assert_eq!(
        crate::remotehost::disconnect(&page, Some(&two)),
        Some(crate::remotehost::Act::Disconnect(
            "192.168.1.30:51234".into()
        ))
    );
    pick_client(&mut page, 1);
    assert_eq!(
        crate::remotehost::disconnect(&page, Some(&two)),
        Some(crate::remotehost::Act::Disconnect(
            "192.168.1.31:40100".into()
        ))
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
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    let table = doc["remote_desktop"]
        .as_table()
        .expect("the section")
        .to_string();
    let rd = repriseconf::remote::from_table(&table.parse().unwrap());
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
fn sound_on_the_remote_computer_round_trips_through_apply() {
    let mut got = crate::model::load("");
    let base = got.clone();
    let mut s = with(&got);
    let p = Page::RemoteDesktop;
    let page = &mut s.pages[p.index()];
    assert_eq!(page.checked("remote_sound"), Some(true), "on unless set");
    page.set_check("remote_sound", false);
    read_one(&s, "remote_sound", &mut got);
    let out = crate::model::save("", &got, &base).expect("parses");
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    let table = doc["remote_desktop"].as_table().expect("the section");
    let rd = repriseconf::remote::from_table(&table.to_string().parse().unwrap());
    assert!(!rd.sound, "sound = false is written");
    let back = with(&crate::model::load(&out));
    assert_eq!(back.pages[p.index()].checked("remote_sound"), Some(false));
}

#[test]
fn locking_when_the_last_remote_computer_leaves_round_trips_through_apply() {
    let mut got = crate::model::load("");
    let base = got.clone();
    let mut s = with(&got);
    let p = Page::RemoteDesktop;
    let page = &mut s.pages[p.index()];
    assert_eq!(page.checked("remote_lock"), Some(true), "on unless set");
    page.set_check("remote_lock", false);
    read_one(&s, "remote_lock", &mut got);
    let out = crate::model::save("", &got, &base).expect("parses");
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    let table = doc["remote_desktop"].as_table().expect("the section");
    let rd = repriseconf::remote::from_table(&table.to_string().parse().unwrap());
    assert!(!rd.lock_on_leave, "lock_on_leave = false is written");
    let back = with(&crate::model::load(&out));
    assert_eq!(back.pages[p.index()].checked("remote_lock"), Some(false));
}

#[test]
fn the_wait_before_locking_round_trips_through_apply() {
    let mut got = crate::model::load("");
    let base = got.clone();
    let mut s = with(&got);
    let p = Page::RemoteDesktop;
    s.pages[p.index()].set_combo("lock_grace", 0);
    read_one(&s, "lock_grace", &mut got);
    let out = crate::model::save("", &got, &base).expect("parses");
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    let table = doc["remote_desktop"].as_table().expect("the section");
    let rd = repriseconf::remote::from_table(&table.to_string().parse().unwrap());
    assert_eq!(rd.lock_grace_s, 0, "Don't wait writes lock_grace_s = 0");
    let back = with(&crate::model::load(&out));
    assert_eq!(back.pages[p.index()].combo_selected("lock_grace"), Some(0));
    let other = with(&crate::model::load("[remote_desktop]\nlock_grace_s = 15\n"));
    assert_eq!(
        rows(&other, p, "lock_grace"),
        (
            vec![
                "Don't wait".into(),
                "5 seconds".into(),
                "10 seconds".into(),
                "30 seconds".into(),
                "15".into(),
            ],
            4
        ),
        "a value the list lacks shows after it"
    );
}

#[test]
fn the_wait_before_locking_greys_with_the_lock_check_box_off() {
    let show = "[remote_desktop]\nlaptop_screen = \"show\"\n";
    let mut s = with(&crate::model::load(show));
    let p = Page::RemoteDesktop;
    let mut want = crate::model::load(show);
    let status = serving(Vec::new());
    show_remote(
        &mut s.pages[p.index()],
        Some(&status),
        true,
        None,
        None,
        None,
    );
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(enabled_on(&s, p, id), "{id} is lit with the lock on");
    }
    s.pages[p.index()].set_check("remote_lock", false);
    read_one(&s, "remote_lock", &mut want);
    crate::pages::follow(&mut s, &want);
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(!enabled_on(&s, p, id), "{id} greys with the lock off");
    }
    show_remote(
        &mut s.pages[p.index()],
        Some(&status),
        true,
        None,
        None,
        None,
    );
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(
            !enabled_on(&s, p, id),
            "{id} stays grey as the server's state is shown"
        );
    }
    s.pages[p.index()].set_check("remote_lock", true);
    show_remote(&mut s.pages[p.index()], None, false, None, None, None);
    for id in ["lock_grace_label", "lock_grace"] {
        assert!(
            !enabled_on(&s, p, id),
            "{id} greys with remote connections off"
        );
    }
}

#[test]
fn the_remote_desktop_border_round_trips_through_apply() {
    let mut got = crate::model::load("");
    let base = got.clone();
    let mut s = with(&got);
    let p = Page::RemoteDesktop;
    let page = &mut s.pages[p.index()];
    assert_eq!(page.checked("remote_border"), Some(false), "off unless set");
    page.set_check("remote_border", true);
    read_one(&s, "remote_border", &mut got);
    let out = crate::model::save("", &got, &base).expect("parses");
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    let table = doc["remote_desktop"].as_table().expect("the section");
    let rd = repriseconf::remote::from_table(&table.to_string().parse().unwrap());
    assert!(rd.capture_border, "capture_border = true is written");
    let back = with(&crate::model::load(&out));
    assert_eq!(back.pages[p.index()].checked("remote_border"), Some(true));
}

#[test]
fn the_laptop_screen_radios_round_trip_through_apply() {
    let mut got = crate::model::load("");
    let base = got.clone();
    let mut s = with(&got);
    let p = Page::RemoteDesktop;
    let page = &mut s.pages[p.index()];
    assert_eq!(
        page.checked("remote_screen_lock"),
        Some(true),
        "lock unless set"
    );
    assert_eq!(page.checked("remote_screen_show"), Some(false));
    page.set_check("remote_screen_show", true);
    page.set_check("remote_screen_lock", false);
    read_one(&s, "remote_screen_show", &mut got);
    read_one(&s, "remote_screen_lock", &mut got);
    let out = crate::model::save("", &got, &base).expect("parses");
    let doc: toml_edit::DocumentMut = out.parse().unwrap();
    let table = doc["remote_desktop"].as_table().expect("the section");
    let rd = repriseconf::remote::from_table(&table.to_string().parse().unwrap());
    assert_eq!(
        rd.laptop_screen,
        repriseconf::remote::LaptopScreen::Show,
        "laptop_screen = \"show\" is written"
    );
    let back = with(&crate::model::load(&out));
    assert_eq!(
        back.pages[p.index()].checked("remote_screen_show"),
        Some(true)
    );
    assert_eq!(
        back.pages[p.index()].checked("remote_screen_lock"),
        Some(false)
    );
}

#[test]
fn the_lock_radio_greys_with_a_note_while_a_locker_is_set() {
    let note = "Lock mode is off while an external screen locker is set.";
    let locker = crate::model::load("[power]\nlocker = \"swaylock\"\n");
    let mut s = with(&locker);
    let p = Page::RemoteDesktop;
    let status = serving(Vec::new());
    show_remote(
        &mut s.pages[p.index()],
        Some(&status),
        true,
        None,
        None,
        None,
    );
    assert!(enabled_on(&s, p, "remote_screen_show"), "Stays on is lit");
    assert!(
        !enabled_on(&s, p, "remote_screen_lock"),
        "the Lock radio greys while a locker is set"
    );
    assert_eq!(lines(&s, p, "remote_screen_note"), [note]);
    assert!(
        enabled_on(&s, p, "remote_screen_note"),
        "its note says why, so it stays lit"
    );
    let none = crate::model::load("");
    crate::pages::follow(&mut s, &none);
    assert!(
        enabled_on(&s, p, "remote_screen_lock"),
        "lit with no other locker"
    );
    assert_eq!(lines(&s, p, "remote_screen_note"), [""], "no note then");
    crate::pages::follow(&mut s, &locker);
    show_remote(
        &mut s.pages[p.index()],
        Some(&status),
        true,
        None,
        None,
        None,
    );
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
        show_remote(
            &mut s.pages[p.index()],
            Some(&status),
            true,
            None,
            None,
            None,
        )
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
    assert_eq!(
        lit(&s),
        [true; 3],
        "still lit as the server's state is shown"
    );

    let locker = crate::model::load("[power]\nlocker = \"swaylock\"\n");
    let mut s = with(&locker);
    shown(&mut s);
    assert_eq!(
        lit(&s),
        [true; 3],
        "lit with Locks picked while a locker keeps lock mode off"
    );
}

#[test]
fn a_blank_locker_leaves_the_lock_radio_lit() {
    let blank = crate::model::load("[power]\nlocker = \"  \"\n");
    let mut s = with(&blank);
    let p = Page::RemoteDesktop;
    show_remote(
        &mut s.pages[p.index()],
        Some(&serving(Vec::new())),
        true,
        None,
        None,
        None,
    );
    assert!(
        enabled_on(&s, p, "remote_screen_lock"),
        "a whitespace-only locker leaves the Lock radio lit"
    );
    assert_eq!(lines(&s, p, "remote_screen_note"), [""], "no note then");
}

/// The page with one client, selected, and the defaults in its settings, Classic at 100%.
#[test]
fn the_remote_desktop_page_pixels() {
    reprisekit::pins::fonts();
    let theme = Theme {
        access_keys: true,
        ..Theme::default()
    };
    let text = TextRenderer::load(&FontConfig::default());
    let px = theme.fonts.size_px;
    let mut s = built();
    let (dx, dy) = s.page_offset();
    let page = &mut s.pages[Page::RemoteDesktop.index()];
    show_remote(
        page,
        Some(&serving(vec![client()])),
        true,
        Some("192.168.1.20"),
        None,
        None,
    );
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
fn variable_refresh_rate_words_find_display() {
    for word in ["vrr", "adaptive sync", "freesync"] {
        assert!(Page::Display.find(word).is_some(), "{word}");
    }
}

/// The Display page's Variable refresh rate row under each policy, and greyed on an output
/// without VRR.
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
        assert!(
            !x1[..i].contains(r),
            "state {i} draws apart from the ones before"
        );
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

/// The Remote Logins group: off with the front not running, then on with its fingerprint.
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

/// The Login Screen group with the defaults, then Blue in Olive Green, no user list, no
/// animation, an automatic logon, a built-in background and two screens.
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
    c.login.background = Some(repriselogin::machine::Background::Builtin(
        "reprise:tarn/dusk".into(),
    ));
    c.outputs = ["DP-1", "eDP-1"]
        .map(repriselogin::machine::LoginOutput::named)
        .into();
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
            mode: Some(LoginMode {
                width: 1920,
                height: 1080,
                refresh_mhz: None,
            }),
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

/// The Remote Desktop page while the login manager runs remote logins, with its fingerprint
/// and the row that sends you to User Accounts for your Remote Desktop password.
#[test]
fn the_remote_desktop_page_under_the_login_manager_pins_its_pixels_in_every_look() {
    let machine = prints();
    let mut page = remote_desktop(Area::MIN, None, false, Some(&machine));
    show_remote(&mut page, None, false, None, None, Some(&machine));
    let logins = crate::pages::Logins {
        enabled: true,
        port: 3389,
        running: true,
    };
    crate::pages::show_logins(&mut page, Some(logins), Some("192.168.100.200"));
    let row = Rect::new(20, 44, 358, 441);
    check_rows(
        "remote_desktop_under_login_manager",
        &["page"],
        &[row_pins(&page, row)],
    );
}

#[test]
fn the_network_page_geometry() {
    let s = built();
    let p = Page::Network;
    assert_eq!(rect(&s, p, AIRPLANE), Rect::new(20, 44, 13, 13));
    assert_eq!(rect(&s, p, "airplane_note").y, 64);
    assert_eq!(rect(&s, p, "airplane_status").y, 80);
    assert_eq!(rect(&s, p, "proxy"), Rect::new(20, 108, 358, 282));
    assert_eq!(rect(&s, p, PROXY_NONE), Rect::new(GX, 130, 12, 12));
    assert_eq!(rect(&s, p, PROXY_MANUAL), Rect::new(GX, 152, 12, 12));
    assert_eq!(rect(&s, p, "proxy_http_label"), Rect::new(50, 180, 64, 13));
    assert_eq!(rect(&s, p, PROXY_HOSTS[0]), Rect::new(118, 176, 156, 20));
    assert_eq!(rect(&s, p, PROXY_PORTS[0]), Rect::new(316, 176, 50, 20));
    assert_eq!(rect(&s, p, PROXY_HOSTS[3]).y, 254);
    assert_eq!(rect(&s, p, PROXY_IGNORE), Rect::new(50, 300, 316, 20));
    assert_eq!(rect(&s, p, PROXY_AUTO), Rect::new(GX, 332, 12, 12));
    assert_eq!(rect(&s, p, PROXY_PAC), Rect::new(118, 358, 248, 20));
    assert_eq!(rect(&s, p, "proxy_note").y, 400);
    inside_page(&s, p);
}

fn manual_proxy() -> reprisefs::proxy::Proxy {
    use reprisefs::proxy::{Mode, Proxy, Server};
    Proxy {
        mode: Mode::Manual,
        servers: [
            Server {
                host: "proxy.lan".into(),
                port: "3128".into(),
            },
            Server::default(),
            Server::default(),
            Server {
                host: "socks.lan".into(),
                port: "1080".into(),
            },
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
    assert!(
        !enabled(&page, AIRPLANE),
        "greyed until the radios are read"
    );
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
    check_rows(
        "airplane_mode_rows",
        &["on", "no radio", "hardware kill"],
        &[on, none, killed],
    );
}

#[test]
fn the_region_pages_system_group_pins_its_pixels_in_every_look() {
    use crate::regionpage::{System, page, show_system};
    let locales = vec![
        (
            "de_DE.UTF-8".to_string(),
            "Deutsch (Deutschland)".to_string(),
        ),
        ("en_US.UTF-8".into(), "English (United States)".into()),
    ];
    let want = reprisefs::region::Choice {
        language: "de_DE.UTF-8".into(),
        formats: None,
    };
    let read = |may_set| System::Read {
        locale: vec![("LANG".into(), "en_US.UTF-8".into())],
        may_set,
    };
    let mut f = page(Area::MIN);
    let group = f.item("region_system_group").unwrap().rect;
    let mut pins = Vec::new();
    for system in [read(true), read(false), System::Unread] {
        show_system(&mut f, &system, &locales, Some(&want), false);
        pins.push(row_pins(&f, group));
    }
    check_rows(
        "region_system_group",
        &["lit", "ask an administrator", "no localed"],
        &pins,
    );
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
    assert!(
        note.rect.bottom() <= group.y,
        "the note's rows stay clear of {group:?}"
    );
    inside_page(&s, p);
}

#[test]
fn session_exclude_terminal_apps_and_attention_flash_write_their_keys() {
    let want = Settings {
        session_exclude: vec!["foot".into(), "steam*".into()],
        clipboard_terminal_apps: vec!["st".into()],
        taskbar_attention_flash: 0,
        ..Settings::default()
    };
    let text = crate::model::save("", &want, &Settings::default()).unwrap();
    for line in [
        "exclude = [\"foot\", \"steam*\"]",
        "terminal_apps = [\"st\"]",
        "attention_flash = 0",
    ] {
        assert!(text.contains(line), "{line} in\n{text}");
    }
    let back = crate::model::load(&text);
    assert_eq!(
        (
            &back.session_exclude,
            &back.clipboard_terminal_apps,
            back.taskbar_attention_flash
        ),
        (&want.session_exclude, &want.clipboard_terminal_apps, 0)
    );
    let defaults = crate::model::save("", &Settings::default(), &want).unwrap();
    assert!(
        defaults.trim().is_empty(),
        "defaults write nothing:\n{defaults}"
    );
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
fn session_exclude_greys_with_restore_off_and_terminal_apps_with_the_history_off() {
    let on = with(&Settings::default());
    assert!(enabled_on(&on, Page::Startup, "session_exclude"));
    assert!(enabled_on(&on, Page::Privacy, "clipboard_terminal_apps"));
    let off = with(&Settings {
        session_restore: false,
        clipboard_history: false,
        ..Settings::default()
    });
    for (page, ids) in [
        (Page::Startup, ["session_exclude_label", "session_exclude"]),
        (
            Page::Privacy,
            ["terminal_apps_label", "clipboard_terminal_apps"],
        ),
    ] {
        for id in ids {
            assert!(!enabled_on(&off, page, id), "{id} greys");
        }
    }
}

/// Each row filled and greyed (attention flash at 30 and 0 s), at scale 1 and 2.
#[test]
fn the_session_exclude_terminal_apps_and_attention_flash_rows_pin_their_pixels() {
    let s = Settings {
        session_exclude: vec!["foot".into(), "steam*".into()],
        ..Settings::default()
    };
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
    if let Some(Control::UpDown(u)) = f
        .item_mut("taskbar_attention_flash")
        .map(|i| &mut i.control)
    {
        u.set(0);
    }
    rows.extend(both(&f, row));
    let x1: Vec<_> = rows.iter().step_by(2).collect();
    for (i, r) in x1.iter().enumerate() {
        assert!(
            !x1[..i].contains(r),
            "state {i} draws apart from the ones before"
        );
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

/// The Turn Off group, each label 16 px over its half-width field.
#[test]
fn the_turn_off_group_pins_its_pixels_in_every_look() {
    let pins = [group_pins(&built(), Page::Advanced, "turnoff_group")];
    check_rows("turnoff_group", &["default"], &pins);
}
