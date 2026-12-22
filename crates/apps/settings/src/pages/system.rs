//! Sound, Notifications, Startup, Remote Desktop, Privacy, Advanced and Backup.

use super::{
    ADD, AUDIO_DEVICES, Area, BACKUP_EXPORT, BACKUP_FROM_DESKTOP, BACKUP_IMPORT, BACKUP_STATUS,
    DEBUG_IN_CAPTURES, DEBUG_OVERLAY, EDIT_FILE, FORGET, GX, PASSWORD_PROMPTS, PRIVACY_LOCATION,
    PROMPTS_ROW, REMOVE, SHM_GPU_COPY, SHM_GPU_COPY_WHY, THUMBNAILERS, THUMBS, THUMBS_CLEAR,
    THUMBS_CLEARED, THUMBS_MB, THUMBS_SIZE, X, X11_NATIVE_SCALE, button, choice, combo, combo_of,
    edit, ends_track, field, grey_choices, group, list, permissions, radio, spin, time,
};
use crate::model::Label;
use crate::model::{
    FRAME_RATES, GLASS_NOTIFY_STYLES, LOCK_GRACES, REMOTE_ENCODERS, REMOTE_QUALITIES, Shortcut,
    keys_for,
};
use crate::{clipaccess, notifypage};
use repriseaudio::sounds::{Event, EventSounds};
use reprisebus::remote::{Client, Refused, Status};
use repriseconf::ThumbnailCache;
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{Control, Form, Item, Memo};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::raster::Rect;
use reprisekit::tr;
use reprisekit::trackbar::TrackBar;

/// The task manager, the switches with no page of their own, the Turn Off commands, the low
/// disk space warning, the thumbnail cache, the debug overlay, GPU copies of windows, X11
/// programs at the screen's scale and the config file itself. The terminal is picked on Default
/// Programs. Nothing on the page grows with its height.
pub fn advanced(a: Area) -> Form {
    let gw = a.gw();
    let mut items = Vec::new();
    items.extend(field(
        "task_manager_label",
        "task_manager",
        X,
        44,
        a.w,
        &tr!("pages-system-task-manager-empty-runs-task-manager"),
    ));
    items.push(Item::check(
        "restart_notice",
        X,
        90,
        &tr!("pages-system-tell-me-when-an-update-needs"),
    ));

    let half = (gw - 8) / 2;
    let command = |label_id, id, x, y, text: &str| field(label_id, id, x, y, half, text);
    let right = GX + half + 8;
    items.push(group(
        a,
        "turnoff_group",
        112,
        95,
        &tr!("pages-system-turn-off-computer"),
    ));
    items.extend(command(
        "standby_label",
        "standby",
        GX,
        128,
        &tr!("pages-system-stand-by"),
    ));
    items.extend(command(
        "poweroff_label",
        "poweroff",
        right,
        128,
        &tr!("pages-system-turn-off"),
    ));
    items.extend(command(
        "reboot_label",
        "reboot",
        GX,
        166,
        &tr!("pages-system-restart"),
    ));
    items.extend(command(
        "hibernate_label",
        "hibernate",
        right,
        166,
        &tr!("pages-system-hibernate"),
    ));

    items.push(group(
        a,
        "storage_group",
        213,
        66,
        &tr!("pages-system-low-disk-space"),
    ));
    items.extend(spin(
        "low_space_label",
        "low_space_percent",
        GX,
        235,
        114,
        &tr!("pages-system-warn-below"),
        (0, repriseconf::LOW_SPACE_MAX.into()),
    ));
    items.push(Item::label_at(
        "low_space_units",
        GX + 174,
        235,
        gw - 174,
        &tr!("pages-system-free"),
    ));
    items.push(Item::label_at(
        "low_space_note",
        GX,
        255,
        gw,
        &tr!("pages-system-for-the-disks-of-your-home"),
    ));

    items.push(group(
        a,
        "thumbs_group",
        287,
        92,
        &tr!("pages-system-thumbnails"),
    ));
    items.push(Item::check(
        THUMBS,
        GX,
        309,
        &tr!("pages-system-keep-thumbnails-of-pictures"),
    ));
    let cleared_x = GX + 184;
    items.push(Item::value_at(
        THUMBS_CLEARED,
        cleared_x,
        309,
        a.gright() - cleared_x,
        "",
    ));
    let mb = ThumbnailCache::MAX_MB;
    items.extend(
        spin(
            THUMBS_SIZE[0],
            THUMBS_MB,
            GX,
            333,
            40,
            &tr!("pages-system-size"),
            (*mb.start() as i32, *mb.end() as i32),
        )
        .map(Item::under_check),
    );
    items.push(
        Item::label_at(THUMBS_SIZE[2], GX + 98, 333, 20, &tr!("pages-system-mb")).under_check(),
    );
    items.push(button(
        THUMBS_CLEAR,
        a.gright() - BUTTON_W,
        327,
        &tr!("pages-system-clear"),
    ));
    items.push(Item::check(
        THUMBNAILERS,
        GX,
        357,
        &tr!("pages-system-make-thumbnails-of-documents-and-videos"),
    ));

    items.push(Item::check(
        DEBUG_OVERLAY,
        X,
        387,
        &tr!("pages-system-show-a-debug-overlay-frame-rate"),
    ));
    items.push(
        Item::check(
            DEBUG_IN_CAPTURES,
            X,
            403,
            &tr!("pages-system-show-it-in-screenshots-and-screen"),
        )
        .under_check(),
    );
    items.push(Item::check(
        SHM_GPU_COPY,
        X,
        419,
        &tr!("pages-system-copy-windows-on-the-graphics-card"),
    ));
    items.push(Item::label_at(SHM_GPU_COPY_WHY, X + 18, 435, a.w - 18, ""));
    items.push(Item::check(
        X11_NATIVE_SCALE,
        X,
        451,
        &tr!("pages-system-draw-x11-programs-sharp"),
    ));

    items.push(Item::new(
        "note",
        Rect::new(X, 466, a.w - BUTTON_W - 8, 2 * LINE_H),
        Control::Lines(vec![tr!("pages-system-keys-no-page-sets-are-edited")]),
    ));
    items.push(button(
        EDIT_FILE,
        a.right() - BUTTON_W,
        466,
        &tr!("pages-system-edit-file"),
    ));
    Form::new(items)
}

pub(super) const CLIPBOARD_HISTORY: &str = "clipboard_history";
/// The label and edit of `[clipboard] terminal_apps`, greyed with the history off.
pub(super) const TERMINAL_APPS: [&str; 2] = ["terminal_apps_label", "clipboard_terminal_apps"];
/// The label and edit of `[session] exclude`, greyed with session restore off.
pub(super) const SESSION_EXCLUDE: [&str; 2] = ["session_exclude_label", "session_exclude"];

/// The clipboard history check's label, naming the keys that open the history.
pub(super) fn clipboard_label(binds: &[Shortcut]) -> String {
    match keys_for(binds, "clipboard-history") {
        Some(k) => tr!(
            "pages-system-clipboard-history-keys",
            keys = reprisekit::text::escape_mnemonic(&k)
        ),
        None => tr!("pages-system-keep-a-clipboard-history"),
    }
}

/// The width of the Privacy page's Password Prompts....
const PROMPTS_W: i32 = 132;

/// The App Permissions group (the location check with Forget across from it, the answers list
/// the host draws at [`permissions`] and Password Prompts... under it), the Clipboard Access
/// list, the histories and the shared-screen border. The lists share `dh`.
pub fn privacy(a: Area) -> Form {
    let prompts_y = permissions(a).bottom() + PROMPTS_ROW - BUTTON_H;
    let permissions_end = prompts_y + BUTTON_H + 10;
    let clip_y = permissions_end + 10;
    let list_y = clip_y + 22 + 2 * LINE_H + 4;
    let list_h = clipaccess::ROWS as i32 * listbox::ROW_H + 4 + a.dh - a.dh / 2;
    let clip_end = list_y + list_h + 10;
    let y = clip_end + 10;
    Form::new(vec![
        group(
            a,
            "permissions_group",
            44,
            permissions_end - 44,
            &tr!("pages-system-app-permissions"),
        ),
        Item::check(
            PRIVACY_LOCATION,
            GX,
            66,
            &tr!("pages-system-let-programs-ask-for-your-location"),
        ),
        button(
            FORGET,
            a.gright() - BUTTON_W,
            61,
            &tr!("pages-system-forget"),
        ),
        Item::button(
            PASSWORD_PROMPTS,
            Rect::new(a.gright() - PROMPTS_W, prompts_y, PROMPTS_W, BUTTON_H),
            &tr!("pages-system-password-prompts"),
            true,
            false,
        ),
        group(
            a,
            "clip_access_group",
            clip_y,
            clip_end - clip_y,
            &tr!("pages-system-clipboard-access"),
        ),
        Item::new(
            "clip_access_note",
            Rect::new(GX, clip_y + 22, a.gw(), 2 * LINE_H),
            Control::Lines(vec![tr!("pages-system-a-ticked-program-can-read-and")]),
        ),
        Item::new(
            clipaccess::LIST,
            Rect::new(GX, list_y, a.gw(), list_h),
            Control::ListBox {
                list: ListBox::new(Vec::new(), None),
                icons: Vec::new(),
            },
        )
        .named(tr!("pages-system-clipboard-access")),
        group(a, "history_group", y, 88, &tr!("pages-system-history")),
        Item::check(
            "recent_files",
            GX,
            y + 22,
            &tr!("pages-system-show-recently-used-files-in-menus"),
        ),
        Item::check(CLIPBOARD_HISTORY, GX, y + 44, &clipboard_label(&[])),
        Item::label_at(
            TERMINAL_APPS[0],
            GX,
            y + 64,
            158,
            &tr!(
                "pages-system-paste-with-ctrl-shift-v-into",
                keys = reprisekit::keycap::shown_chord("Ctrl+Shift+V")
            ),
        )
        .under_check(),
        edit(TERMINAL_APPS[1], GX + 162, y + 60, a.gw() - 180).under_check(),
        group(
            a,
            "sharing_group",
            y + 98,
            48,
            &tr!("pages-system-screen-sharing"),
        ),
        Item::check(
            "capture_border",
            GX,
            y + 120,
            &tr!("pages-system-show-a-red-border-around-what"),
        ),
    ])
}

/// What Export and Import carry, one line per [`ENTRIES`](crate::backup::ENTRIES) row, what they
/// leave out, the two buttons, the row opening an import from another desktop, and the line
/// saying what the last Export or Import did.
pub fn backup(a: Area) -> Form {
    let entries = crate::backup::ENTRIES;
    let list_h = LINE_H * entries.len() as i32;
    let note_y = 66 + list_h + 10;
    let buttons_y = note_y + 3 * LINE_H + 10;
    let desktop_y = buttons_y + BUTTON_H + 14;
    let status_y = desktop_y + 2 * LINE_H + 14;
    let desktop_x = a.right() - FROM_DESKTOP_W;
    Form::new(vec![
        Item::label_at(
            "backup_intro",
            X,
            44,
            a.w,
            &tr!("pages-system-export-saves-these-in-one-file"),
        ),
        Item::new(
            "backup_list",
            Rect::new(GX, 66, a.w - 12, list_h),
            Control::Lines(entries.iter().map(|e| (e.what)()).collect()),
        ),
        Item::new(
            "backup_left_out",
            Rect::new(X, note_y, a.w, 3 * LINE_H),
            Control::Lines(vec![tr!(
                "pages-system-not-included-the-programs-a-session"
            )]),
        ),
        button(BACKUP_EXPORT, X, buttons_y, &tr!("pages-system-export")),
        button(
            BACKUP_IMPORT,
            X + BUTTON_W + BUTTON_GAP,
            buttons_y,
            &tr!("pages-system-import"),
        ),
        Item::new(
            BACKUP_STATUS,
            Rect::new(X, status_y, a.w, 2 * LINE_H),
            Control::Lines(Vec::new()),
        ),
        Item::lines(
            "backup_desktop_label",
            Rect::new(X, desktop_y + 1, desktop_x - X - 6, 2 * LINE_H),
            &[
                &tr!("pages-system-coming-from-gnome-or-plasma"),
                &tr!("pages-system-bring-its-settings-over"),
            ],
        ),
        Item::button_at(
            BACKUP_FROM_DESKTOP,
            desktop_x,
            desktop_y,
            FROM_DESKTOP_W,
            &tr!("pages-system-from-another-desktop"),
            true,
        ),
    ])
}

const FROM_DESKTOP_W: i32 = 150;

/// The button that opens Sounds and Audio Devices under the note that leads to it, the sound
/// theme picked from `sound_themes` with its events and Play, the bell, event sounds and the
/// volume's reach. The button sits at the column's left, so it shows wherever the page does,
/// scrolled sideways or not; a note rewrapped to more lines moves it and the rest down. With no
/// theme installed the list is greyed on a "(None installed)" row over a note naming the
/// package that brings one.
pub fn sound(a: Area, sound_themes: &[String]) -> Form {
    let button_y = 44 + 2 * LINE_H + 6;
    let dy = button_y + BUTTON_H + 10 - 80;
    let note_h = 2 * LINE_H;
    let events_y = 148 + dy + note_h;
    let events_h = 4 * listbox::ROW_H + 4;
    let theme_end = events_y + events_h + 10;
    let below = theme_end + 10 - 142;
    let none = [tr!("pages-system-sound-theme-none-installed")];
    let rows = match sound_themes {
        [] => &none[..],
        themes => themes,
    };
    let mut page = Form::new(vec![
        Item::new(
            "audio_devices_note",
            Rect::new(X, 44, a.w, 2 * LINE_H),
            Control::Lines(vec![tr!(
                "pages-system-to-pick-speakers-and-microphones-or"
            )]),
        ),
        Item::button_at(
            AUDIO_DEVICES,
            X,
            button_y,
            110,
            &tr!("pages-system-audio-devices"),
            true,
        ),
        group(
            a,
            "sound_theme_group",
            80 + dy,
            theme_end - (80 + dy),
            &tr!("pages-system-sound-theme"),
        ),
        Item::label_at(
            SOUND_CONTROLS[0],
            GX,
            106 + dy,
            80,
            &tr!("pages-system-sound-theme-2"),
        ),
        combo(SOUND_CONTROLS[1], GX + 84, 102 + dy, a.combo(200), rows, 8),
        Item::new(
            SOUND_THEME_NOTE,
            Rect::new(GX, 128 + dy, a.gw(), note_h),
            Control::Lines(Vec::new()),
        )
        .shrinks(),
        Item::label_at(
            "sound_events_label",
            GX,
            events_y - 16,
            a.gw(),
            &tr!("pages-system-sound-events"),
        ),
        Item::new(
            SOUND_EVENT_LIST,
            Rect::new(GX, events_y, a.gw() - BUTTON_W - 6, events_h),
            Control::ListBox {
                list: ListBox {
                    greyed_unavailable: true,
                    ..ListBox::new(Event::ALL.map(event_name).to_vec(), None)
                },
                icons: Vec::new(),
            },
        )
        .named(tr!("pages-system-sound-events-list")),
        button(
            SOUND_PLAY,
            a.gright() - BUTTON_W,
            events_y,
            &tr!("pages-system-sound-play"),
        ),
        group(
            a,
            "sound_events_group",
            142 + below,
            72,
            &tr!("pages-system-play-sounds"),
        ),
        Item::check(
            BELL,
            GX,
            164 + below,
            &tr!("pages-system-play-a-sound-when-a-program"),
        ),
        Item::check(
            SOUND_EVENTS,
            GX,
            188 + below,
            &tr!("pages-system-play-sounds-for-desktop-events"),
        ),
        group(
            a,
            "volume_group",
            224 + below,
            74,
            &tr!("pages-system-volume"),
        ),
        Item::check(
            ALLOW_BOOST,
            GX,
            246 + below,
            &tr!("pages-system-allow-volume-above-100"),
        ),
        Item::label_at(
            "allow_boost_note",
            GX + 18,
            266 + below,
            a.gw() - 18,
            &tr!("pages-system-sliders-and-the-volume-keys-go"),
        ),
    ]);
    show_sound_themes(&mut page, !sound_themes.is_empty());
    show_sound_events(&mut page, None);
    page
}

/// An event's row on the Sound page.
fn event_name(e: Event) -> String {
    match e {
        Event::Login => tr!("pages-system-sound-event-login"),
        Event::Logout => tr!("pages-system-sound-event-logout"),
        Event::Notification => tr!("pages-system-sound-event-notification"),
        Event::Error => tr!("pages-system-sound-event-error"),
        Event::Warning => tr!("pages-system-sound-event-warning"),
        Event::Bell => tr!("pages-system-sound-event-bell"),
        Event::DeviceAdded => tr!("pages-system-sound-event-device-added"),
        Event::DeviceRemoved => tr!("pages-system-sound-event-device-removed"),
        Event::TrashEmpty => tr!("pages-system-sound-event-trash-empty"),
        Event::ScreenCapture => tr!("pages-system-sound-event-screen-capture"),
        Event::PowerPlug => tr!("pages-system-sound-event-power-plug"),
        Event::PowerUnplug => tr!("pages-system-sound-event-power-unplug"),
    }
}

/// Grey each event the picked theme plays nothing for (`have`: None when that theme is not
/// installed, which greys every row), and Play unless the selected event has a sound.
pub fn show_sound_events(page: &mut Form, have: Option<&EventSounds>) {
    let mut playable = false;
    if let Some(Control::ListBox { list, .. }) =
        page.item_mut(SOUND_EVENT_LIST).map(|i| &mut i.control)
    {
        list.greyed = match have {
            Some(have) => have.iter().map(Option::is_none).collect(),
            None => vec![true; Event::ALL.len()],
        };
        playable = list
            .selected
            .is_some_and(|i| list.greyed.get(i) == Some(&false));
    }
    page.set_enabled(SOUND_PLAY, playable);
}

/// The event selected in the Sound page's list.
pub fn selected_sound_event(page: &Form) -> Option<Event> {
    let Control::ListBox { list, .. } = &page.item(SOUND_EVENT_LIST)?.control else {
        return None;
    };
    Event::ALL.get(list.selected?).copied()
}

/// The sound theme list and the events live when a theme is `installed`, else greyed, the theme
/// list on its one row with the note naming the package that brings a theme.
pub fn show_sound_themes(page: &mut Form, installed: bool) {
    for id in SOUND_CONTROLS.into_iter().chain(SOUND_EVENTS_CONTROLS) {
        page.set_enabled(id, installed);
    }
    if !installed
        && let Some(Control::Combo(c)) = page.item_mut(SOUND_CONTROLS[1]).map(|i| &mut i.control)
    {
        c.select_or_add(Some(0), "");
    }
    let missing = match installed {
        true => Vec::new(),
        false => vec![tr!(
            "pages-system-sound-theme-missing",
            package = "sound-theme-freedesktop"
        )],
    };
    page.set_lines(SOUND_THEME_NOTE, &missing);
}

/// The notification sound and balloon style, Do Not Disturb's triggers, then each program's
/// switches ([`notifypage`]). The program list takes the page's extra height.
pub fn notifications(a: Area) -> Form {
    let mut items = vec![
        group(a, "balloons_group", 44, 92, &tr!("pages-system-balloons")),
        Item::check(
            NOTIFICATION_SOUND,
            GX,
            66,
            &tr!("pages-system-play-a-sound-for-notifications"),
        ),
        Item::label_at(
            "notify_style_label",
            GX,
            92,
            84,
            &tr!("pages-system-balloon-style"),
        ),
        choice(
            "glass_notification_style",
            GX + 88,
            88,
            120,
            GLASS_NOTIFY_STYLES,
        ),
        Item::label_at(
            notifypage::STYLE_NOTE,
            GX,
            114,
            a.gw(),
            &tr!("pages-system-only-glass-draws-balloons-in-a"),
        ),
        group(
            a,
            "dnd_group",
            146,
            116,
            &tr!("pages-system-do-not-disturb"),
        ),
        Item::check(
            notifypage::AUTO_DND,
            GX,
            168,
            &tr!("pages-system-hold-balloons-during-full-screen-and"),
        ),
        Item::check(
            notifypage::QUIET,
            GX,
            192,
            &tr!("pages-system-hold-balloons-during-quiet-hours"),
        ),
    ];
    let [from_label, from, to_label, to] = notifypage::QUIET_TIMES;
    let times = time(from_label, from, GX, 216, 36, &tr!("pages-system-from"))
        .into_iter()
        .chain(time(
            to_label,
            to,
            GX + 132,
            216,
            24,
            &tr!("pages-system-to"),
        ));
    items.extend(times.map(Item::under_check));
    items.extend([
        Item::label_at(
            "quiet_note",
            GX,
            242,
            a.gw(),
            &tr!("pages-system-held-balloons-show-afterwards-critical-ones"),
        ),
        group(
            a,
            "notify_group",
            272,
            144 + a.dh,
            &tr!("pages-system-program-notifications"),
        ),
        Item::new(
            notifypage::PROGRAMS,
            Rect::new(
                GX,
                292,
                a.gw(),
                notifypage::ROWS as i32 * listbox::ROW_H + 4 + a.dh,
            ),
            Control::ListBox {
                list: ListBox::new(Vec::new(), None),
                icons: Vec::new(),
            },
        )
        .named(tr!("pages-system-program-notifications")),
        Item::check(
            notifypage::BALLOONS,
            GX,
            389 + a.dh,
            &tr!("pages-system-show-balloons"),
        )
        .enabled(false),
        Item::check(
            notifypage::SOUNDS,
            GX + 140,
            389 + a.dh,
            &tr!("pages-system-play-sounds-2"),
        )
        .enabled(false),
    ]);
    Form::new(items)
}

pub(super) const NOTIFICATION_SOUND: &str = "notification_sound";
pub(super) const BELL: &str = "bell";
pub(super) const SOUND_EVENTS: &str = "sound_events";
pub(super) const ALLOW_BOOST: &str = "allow_boost";

/// The sound theme's label and combo.
pub(super) const SOUND_CONTROLS: [&str; 2] = ["sound_theme_label", "sound_theme"];
/// The events' label and list.
const SOUND_EVENTS_CONTROLS: [&str; 2] = ["sound_events_label", SOUND_EVENT_LIST];
pub(super) const SOUND_THEME_NOTE: &str = "sound_theme_note";
pub const SOUND_EVENT_LIST: &str = "sound_event_list";
pub const SOUND_PLAY: &str = "sound_play";

/// The Startup page: the autostart list (a [`ListView`](reprisekit::controls::listview::ListView) the host draws over
/// the page and routes the pointer to, see `main.rs`), its two buttons, and
/// the Session group: what the next login gets back of this one, and what Log
/// Off ends. The list takes the page's extra height.
pub fn startup(a: Area) -> Form {
    let list = list(a);
    let (y, dh) = (list.bottom() + 8, a.dh);
    Form::new(vec![
        button(
            ADD,
            list.right() - 2 * BUTTON_W - BUTTON_GAP,
            y,
            &tr!("pages-system-add"),
        ),
        button(
            REMOVE,
            list.right() - BUTTON_W,
            y,
            &tr!("pages-system-remove"),
        ),
        group(
            a,
            "session_group",
            343 + dh,
            92,
            &tr!("pages-system-session"),
        ),
        Item::check(
            "session_restore",
            GX,
            365 + dh,
            &tr!("pages-system-reopen-the-programs-that-were-open"),
        ),
        Item::label_at(
            SESSION_EXCLUDE[0],
            GX,
            389 + dh,
            90,
            &tr!("pages-system-except-app-ids"),
        )
        .under_check(),
        edit(SESSION_EXCLUDE[1], GX + 94, 385 + dh, a.gw() - 112).under_check(),
        Item::check(
            "session_end_processes",
            GX,
            413 + dh,
            &tr!("pages-system-end-the-programs-still-running-when"),
        ),
    ])
}

/// The Remote Desktop page's switch, acted on at once rather than through Apply.
pub const REMOTE_ALLOW: &str = "allow";
const REMOTE_NOTE: &str = "allow_note";
const REMOTE_STATUS: &str = "status";
/// How clients sign in, or the last client the server turned away and why.
const SIGN_IN_NOTE: &str = "sign_in_note";
pub(super) const ENCODER: &str = "encoder";
pub const REMOTE_PORT: &str = "port";
pub(super) const REMOTE_QUALITY: &str = "quality";
pub(super) const QUALITY_VALUE: &str = "quality_value";
pub(super) const REMOTE_FRAME_RATE: &str = "frame_rate";
pub(super) const REMOTE_ENCODER: &str = "video_encoder";
pub(super) const REMOTE_SOUND: &str = "remote_sound";
pub(super) const REMOTE_LOCK_ON_LEAVE: &str = "remote_lock";
pub(super) const REMOTE_LOCK_GRACE: &str = "lock_grace";
/// What greys with the lock check box off.
const LOCK_GRACE_CONTROLS: [&str; 2] = ["lock_grace_label", REMOTE_LOCK_GRACE];
pub(super) const REMOTE_BORDER: &str = "remote_border";
pub(super) const REMOTE_SCREEN_SHOW: &str = "remote_screen_show";
pub(super) const REMOTE_SCREEN_LOCK: &str = "remote_screen_lock";
/// Says why the Lock radio is greyed; empty while no external locker is set.
pub(super) const REMOTE_SCREEN_NOTE: &str = "remote_screen_note";
pub(super) const REMOTE_SECOND_JOIN: &str = "second_client_join";
pub(super) const REMOTE_SECOND_REPLACE: &str = "second_client_replace";
/// Stands in for [`REMOTE_ALLOW`] while the login manager runs remote logins: the link to its page.
pub const MANAGED_NOTE: &str = "managed_note";
/// Over [`MANAGED_NOTE`], whether remote logins are on and where a client connects
/// ([`show_logins`]).
const MANAGED_STATE: &str = "managed_state";
pub(super) fn locker_note() -> String {
    tr!("pages-system-lock-mode-is-off-while-an")
}
/// Which print of the certificate [`REMOTE_FINGERPRINT`] shows, a row of [`PRINTS`].
pub const REMOTE_PRINT: &str = "print";
/// The certificate's print [`REMOTE_PRINT`] picks, beside it: a read-only block of
/// [`PRINT_ROWS`] rows ([`print_rows`]), so it reads whole and can be selected and copied.
const REMOTE_FINGERPRINT: &str = "fingerprint";
/// [`REMOTE_PRINT`]'s rows, each also the print's access name.
const PRINTS: [(u8, Label); 2] = [
    (0, || tr!("pages-system-sha-256-fingerprint")),
    (1, || tr!("pages-system-sha-1-thumbprint")),
];
const PRINT_W: i32 = 120;
/// A SHA-256 print's 32 pairs fill three rows of [`PRINT_PAIRS`].
const PRINT_ROWS: i32 = 3;
const PRINT_PAIRS: usize = 11;
/// The print block's height: its rows, the sunken edge, and slack for the line pitch rounding
/// up at larger text. New Certificate stands under the combo, its bottom on the block's.
const PRINT_H: i32 = PRINT_ROWS * LINE_H + 6;
pub const REMOTE_REGENERATE: &str = "regenerate";
const CLIENTS: &str = "clients";
pub const REMOTE_DISCONNECT: &str = "disconnect";
/// Opens User Accounts on your Remote Desktop password, on a [`managed`] page.
pub const RD_PASSWORD_ACCOUNTS: &str = "rd_password_accounts";
/// Top of the Remote Desktop password row on a [`managed`] page.
const RD_PASSWORD_Y: i32 = 70;
const ACCOUNTS_W: i32 = 110;

/// What greys with the switch off; New Certificate and Disconnect also need the server answering.
const REMOTE_CONTROLS: [&str; 24] = [
    REMOTE_STATUS,
    ENCODER,
    "port_label",
    REMOTE_PORT,
    "quality_label",
    "quality_speed",
    REMOTE_QUALITY,
    "quality_sharp",
    QUALITY_VALUE,
    "frame_rate_label",
    REMOTE_FRAME_RATE,
    "video_encoder_label",
    REMOTE_ENCODER,
    REMOTE_SOUND,
    REMOTE_LOCK_ON_LEAVE,
    REMOTE_BORDER,
    "remote_screen_label",
    REMOTE_SCREEN_SHOW,
    REMOTE_SCREEN_LOCK,
    REMOTE_PRINT,
    REMOTE_FINGERPRINT,
    "second_client_label",
    REMOTE_SECOND_JOIN,
    REMOTE_SECOND_REPLACE,
];

/// What greys while the login manager's port is used.
const PORT_CONTROLS: [&str; 2] = ["port_label", REMOTE_PORT];

/// How much higher the rows from the fingerprint's down sit on a [`managed`] page, whose rows over
/// them are shorter than the Allow rows.
const MANAGED_DY: i32 = -3;
/// Where the second client's radios start, right of their label.
const SECOND_CLIENT_X: i32 = X + 182;
const LOCK_GRACE_W: i32 = 96;
/// Where the encoder's column starts, right of the frame rate's: its label and combo, and on the
/// row of the Connected computers label, the line naming the encoder in use.
const ENCODER_X: i32 = X + 224;
const ENCODER_W: i32 = Area::MIN.w - (ENCODER_X - X);

/// The Remote Desktop page as `status` and `enabled` (the server's unit) leave it, laid out for
/// the login manager when `machine` is given; the host follows the server with [`show_remote`].
pub fn remote_desktop(
    a: Area,
    status: Option<&Status>,
    enabled: bool,
    machine: Option<&super::Prints>,
) -> Form {
    let port = |y| {
        spin(
            "port_label",
            REMOTE_PORT,
            a.right() - 86,
            y,
            32,
            &tr!("pages-system-port"),
            (1024, 65535),
        )
    };
    let mut items = Vec::new();
    if machine.is_some() {
        items.push(Item::label_at(MANAGED_STATE, X, 43, a.w, ""));
        items.push(Item::link_at(
            MANAGED_NOTE,
            X,
            56,
            a.w,
            &tr!(
                "pages-system-remote-logins-are-set-on-the",
                page = crate::registry::Page::LoginManager.label().to_string()
            ),
        ));
        let button_x = a.right() - ACCOUNTS_W;
        items.extend([
            Item::lines(
                "rd_password_label",
                Rect::new(X, RD_PASSWORD_Y - 1, button_x - X - 6, 2 * LINE_H),
                &[&tr!("pages-system-your-remote-desktop-password-is-set")],
            ),
            Item::button_at(
                RD_PASSWORD_ACCOUNTS,
                button_x,
                RD_PASSWORD_Y,
                ACCOUNTS_W,
                &tr!("pages-system-user-accounts"),
                true,
            ),
        ]);
    } else {
        items.push(Item::check(
            REMOTE_ALLOW,
            X,
            44,
            &tr!("pages-system-allow-remote-connections-to-this-computer"),
        ));
        items.extend(port(44));
        items.extend([
            Item::label_at(
                REMOTE_NOTE,
                X,
                64,
                a.w - 18,
                &tr!("pages-system-turning-this-on-or-off-takes"),
            )
            .under_check(),
            Item::label_at(REMOTE_STATUS, X, 80, a.w - 18, "").under_check(),
        ]);
    }
    let dy = match machine {
        Some(_) => MANAGED_DY,
        None => 0,
    };
    items.extend(print_items(
        REMOTE_PRINT,
        REMOTE_FINGERPRINT,
        (X, 98 + dy),
        a.right(),
    ));
    items.push(Item::button_at(
        REMOTE_REGENERATE,
        X,
        98 + dy + PRINT_H - BUTTON_H,
        PRINT_W,
        &tr!("pages-system-new-certificate"),
        true,
    ));
    items.push(Item::label_at(
        "quality_label",
        X,
        147 + dy,
        200,
        &tr!("pages-system-picture-quality"),
    ));
    let (left, right) = ((REMOTE_QUALITIES[0].1)(), (REMOTE_QUALITIES[2].1)());
    items.extend(ends_track(
        a,
        [
            "quality_speed",
            REMOTE_QUALITY,
            "quality_sharp",
            QUALITY_VALUE,
        ],
        Some(&tr!("pages-system-picture-quality-2")),
        174 + dy,
        27,
        (&left, &right),
        X,
        TrackBar::new(1, REMOTE_QUALITIES.len()),
    ));
    items.extend([
        Item::label_at(
            "frame_rate_label",
            X,
            201 + dy,
            160,
            &tr!("pages-system-frame-rate"),
        ),
        combo_of(REMOTE_FRAME_RATE, X, 217 + dy, 160, FRAME_RATES),
        Item::label_at(
            "video_encoder_label",
            ENCODER_X,
            201 + dy,
            ENCODER_W - a.under_min(),
            &tr!("pages-system-video-encoder"),
        ),
        combo_of(
            REMOTE_ENCODER,
            ENCODER_X,
            217 + dy,
            ENCODER_W - a.under_min(),
            REMOTE_ENCODERS,
        ),
        Item::check(
            REMOTE_SOUND,
            X,
            244 + dy,
            &tr!("pages-system-play-sound-on-the-remote-computer"),
        ),
        Item::label_at(ENCODER, ENCODER_X, 263 + dy, a.right() - ENCODER_X, ""),
        Item::label_at(
            "clients_label",
            X,
            263 + dy,
            200,
            &tr!("pages-system-connected-computers"),
        ),
        Item::new(
            CLIENTS,
            Rect::new(X, 279 + dy, a.w - BUTTON_W - 6, 2 * listbox::ROW_H + 4),
            Control::ListBox {
                list: ListBox::new(Vec::new(), None),
                icons: Vec::new(),
            },
        ),
        button(
            REMOTE_DISCONNECT,
            a.right() - BUTTON_W,
            279 + dy,
            &tr!("pages-system-disconnect"),
        ),
        Item::check(
            REMOTE_LOCK_ON_LEAVE,
            X,
            323 + dy,
            &tr!("pages-system-lock-this-computer-when-the-last"),
        ),
    ]);
    let grace_x = a.right() - LOCK_GRACE_W;
    items.extend([
        Item::label_at(
            "lock_grace_label",
            X,
            344 + dy,
            grace_x - 6 - X - 18,
            &tr!("pages-system-wait-before-locking-on-a-screen"),
        )
        .under_check(),
        combo_of(
            REMOTE_LOCK_GRACE,
            grace_x,
            340 + dy,
            LOCK_GRACE_W,
            LOCK_GRACES,
        ),
        Item::check(
            REMOTE_BORDER,
            X,
            366 + dy,
            &tr!("pages-system-show-a-red-border-while-a"),
        ),
        Item::label_at(
            "remote_screen_label",
            X,
            385 + dy,
            a.w,
            &tr!("pages-system-while-connected-this-computers-screen"),
        ),
        radio(
            REMOTE_SCREEN_SHOW,
            "remote_screen",
            X,
            403 + dy,
            &tr!("pages-system-stays-on"),
        ),
        radio(
            REMOTE_SCREEN_LOCK,
            "remote_screen",
            X + 80,
            403 + dy,
            &tr!("pages-system-locks-and-fits-the-remote-window"),
        ),
        Item::label_at(REMOTE_SCREEN_NOTE, X + 18, 421 + dy, a.w - 18, ""),
        Item::label_at(
            "second_client_label",
            X,
            439 + dy,
            SECOND_CLIENT_X - X - 6,
            &tr!("pages-system-when-another-client-connects"),
        ),
        radio(
            REMOTE_SECOND_JOIN,
            "second_client",
            SECOND_CLIENT_X,
            439 + dy,
            &tr!("pages-system-join-it"),
        ),
        radio(
            REMOTE_SECOND_REPLACE,
            "second_client",
            SECOND_CLIENT_X + 70,
            439 + dy,
            &tr!("pages-system-replace-it"),
        ),
    ]);
    if machine.is_none() {
        items.push(Item::lines(
            SIGN_IN_NOTE,
            Rect::new(X, 461, a.w, 2 * LINE_H),
            &[&tr!("pages-system-clients-sign-in-with-tls")],
        ));
    }
    let mut page = Form::new(items);
    show_remote(&mut page, status, enabled, None, None, machine);
    page
}

/// The combo picking which print of a certificate shows, at `at`, and beside it the block that
/// shows it, reaching `right`; filled with [`show_print`].
pub(super) fn print_items(
    combo: &'static str,
    block: &'static str,
    at: (i32, i32),
    right: i32,
) -> [Item; 2] {
    let block_x = at.0 + PRINT_W + 6;
    [
        combo_of(combo, at.0, at.1, PRINT_W, &PRINTS).named(tr!("pages-system-certificate")),
        Item::new(
            block,
            Rect::new(block_x, at.1, right - block_x, PRINT_H),
            Control::Memo(Box::new(print_block())),
        )
        .named(PRINTS[0].1()),
    ]
}

/// Show in `block` the one of `prints` that `combo` picks.
pub(super) fn show_print(page: &mut Form, combo: &str, block: &str, prints: &super::Prints) {
    let sha1 = page.combo_selected(combo) == Some(1);
    let print = match sha1 {
        true => &prints.thumbprint,
        false => &prints.fingerprint,
    };
    if let Some(it) = page.item_mut(block) {
        if let Control::Memo(m) = &mut it.control {
            m.show_text(&print_rows(print));
        }
        it.name = Some(PRINTS[usize::from(sha1)].1());
    }
}

/// The read-only block the print shows in, its rows copied as one line.
fn print_block() -> Memo {
    let mut m = Memo::block("");
    m.edit.set_soft_breaks(true);
    m
}

/// `print`'s pairs in rows of [`PRINT_PAIRS`], each row but the last ending on its colon, so the
/// rows joined read the print again.
fn print_rows(print: &str) -> String {
    let pairs: Vec<&str> = print.split(':').collect();
    let rows: Vec<String> = pairs.chunks(PRINT_PAIRS).map(|r| r.join(":")).collect();
    rows.join(":\n")
}

/// The text of the Remote Desktop page's print block, its rows joined by line breaks.
#[cfg(test)]
pub fn shown_print(page: &Form) -> String {
    print_text(page, REMOTE_FINGERPRINT)
}

#[cfg(test)]
pub fn print_text(page: &Form, block: &str) -> String {
    match page.item(block).map(|it| &it.control) {
        Some(Control::Memo(m)) => m.edit.text(),
        _ => String::new(),
    }
}

/// Whether `page` was built for the login manager's remote logins.
pub fn managed(page: &Form) -> bool {
    page.item(MANAGED_NOTE).is_some()
}

/// Put the server's state on the page in place, so an open drop-down survives an unchanged poll;
/// `machine` (on a [`managed`] page) lights it whatever the unit says. Clients keep `keep` picked.
pub fn show_remote(
    page: &mut Form,
    status: Option<&Status>,
    enabled: bool,
    address: Option<&str>,
    keep: Option<&str>,
    machine: Option<&super::Prints>,
) {
    let on = enabled || machine.is_some();
    page.set_check(REMOTE_ALLOW, enabled);
    page.set_enabled(REMOTE_ALLOW, true);
    for id in REMOTE_CONTROLS {
        page.set_enabled(id, on);
    }
    for id in PORT_CONTROLS {
        page.set_enabled(id, enabled && machine.is_none());
    }
    let line = match machine {
        Some(_) => String::new(),
        None => remote_status(status, enabled, address),
    };
    page.set_text(REMOTE_STATUS, &line);
    let shown = status.filter(|_| on);
    let encoder = shown.map_or(String::new(), |s| {
        tr!("pages-system-video", encoder = s.encoder.to_string())
    });
    page.set_text(ENCODER, &encoder);
    let refused = shown.and_then(|s| s.last_refused.as_ref());
    let sign_in = refused.map_or_else(
        || tr!("pages-system-clients-sign-in-with-tls"),
        refused_text,
    );
    page.set_text(SIGN_IN_NOTE, &sign_in);
    let offered: Vec<&str> = shown.map_or(Vec::new(), |s| {
        s.encoders.iter().map(String::as_str).collect()
    });
    grey_choices(page, REMOTE_ENCODER, REMOTE_ENCODERS, &offered, &["auto"]);
    let own = shown.map(|s| super::Prints {
        fingerprint: s.fingerprint.clone(),
        thumbprint: s.thumbprint.clone(),
    });
    let prints = machine.cloned().or(own).unwrap_or_default();
    show_print(page, REMOTE_PRINT, REMOTE_FINGERPRINT, &prints);
    let clients = shown.map_or(&[][..], |s| s.clients.as_slice());
    let items: Vec<String> = clients
        .iter()
        .map(|c| client_address(&c.address, clients))
        .collect();
    let detail: Vec<String> = clients
        .iter()
        .map(|c| {
            let since = reprisefs::listing::date_text(c.since as i64, reprisefs::locale::is_12h());
            tr!(
                "pages-system-client-since",
                user = c.user.to_string(),
                since = since
            )
        })
        .collect();
    let mut picked = false;
    if let Some(Control::ListBox { list, .. }) = page.item_mut(CLIENTS).map(|i| &mut i.control) {
        if list.items != items || list.detail != detail {
            let kept = keep.and_then(|a| clients.iter().position(|c| c.address == a));
            let first = (!clients.is_empty()).then_some(0);
            *list = ListBox::new(items, kept.or(first));
            list.detail = detail;
        }
        picked = list.selected.is_some();
    }
    page.set_enabled(REMOTE_REGENERATE, shown.is_some() && machine.is_none());
    page.set_enabled(REMOTE_DISCONNECT, picked);
    follow_screen(page);
    follow_lock(page);
}

/// Grey the lock check box in lock mode, where the session is locked from the start, and the
/// lock's wait unless the check box is ticked and lit. Reads the radios [`follow_screen`] set.
pub(super) fn follow_lock(page: &mut Form) {
    let radio = |id| match page.item(id).map(|i| &i.control) {
        Some(Control::Radio {
            checked, enabled, ..
        }) => (*checked, *enabled),
        _ => (false, false),
    };
    let on = radio(REMOTE_SCREEN_SHOW).1;
    let lock_mode = radio(REMOTE_SCREEN_LOCK) == (true, true);
    page.set_enabled(REMOTE_LOCK_ON_LEAVE, on && !lock_mode);
    let lit = matches!(
        page.item(REMOTE_LOCK_ON_LEAVE).map(|i| &i.control),
        Some(Control::Check {
            checked: true,
            enabled: true,
            ..
        })
    );
    for id in LOCK_GRACE_CONTROLS {
        page.set_enabled(id, lit);
    }
}

/// Grey the Lock radio while the Stays on radio is greyed or [`REMOTE_SCREEN_NOTE`] shows
/// [`locker_note()`].
pub(super) fn follow_screen(page: &mut Form) {
    let lit = matches!(
        page.item(REMOTE_SCREEN_SHOW).map(|i| &i.control),
        Some(Control::Radio { enabled: true, .. })
    );
    let held = matches!(
        page.item(REMOTE_SCREEN_NOTE).map(|i| &i.control),
        Some(Control::Label { text, .. }) if text == &locker_note()
    );
    page.set_enabled(REMOTE_SCREEN_LOCK, lit && !held);
}

/// The address of the client selected on the page, as `status` lists it.
pub fn selected_client<'a>(page: &Form, status: Option<&'a Status>) -> Option<&'a str> {
    let Control::ListBox { list, .. } = &page.item(CLIENTS)?.control else {
        return None;
    };
    let client = status?.clients.get(list.selected?)?;
    Some(client.address.as_str())
}

/// The login manager's remote logins, for a [`managed`] page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Logins {
    pub enabled: bool,
    pub port: u16,
    /// Whether its server runs.
    pub running: bool,
}

/// Say on a [`managed`] page whether remote logins are on and where a client connects; nothing
/// while the machine settings cannot be read.
pub fn show_logins(page: &mut Form, logins: Option<Logins>, address: Option<&str>) {
    let line = match (logins, address) {
        (None, _) => String::new(),
        (Some(Logins { enabled: false, .. }), _) => tr!("pages-system-logins-off"),
        (Some(Logins { running: false, .. }), _) => tr!("pages-system-logins-not-running"),
        (Some(Logins { port, .. }), Some(at)) => tr!(
            "pages-system-logins-on-at",
            at = at.to_string(),
            port = port.to_string()
        ),
        (Some(Logins { port, .. }), None) => {
            tr!("pages-system-logins-on", port = port.to_string())
        }
    };
    page.set_text(MANAGED_STATE, &line);
}

/// The status line of a server whose unit failed, `why` it stopped, in place of "Not answering".
pub fn show_remote_stopped(page: &mut Form, why: &str) {
    page.set_text(
        REMOTE_STATUS,
        &tr!("pages-system-not-running", why = why.to_string()),
    );
}

/// The status line: off, not answering, listening on its port at `address`, or why it cannot listen.
pub(super) fn remote_status(
    status: Option<&Status>,
    enabled: bool,
    address: Option<&str>,
) -> String {
    let Some(s) = status.filter(|_| enabled) else {
        return if enabled {
            tr!("pages-system-not-answering")
        } else {
            tr!("pages-system-off")
        };
    };
    if let Some(why) = s.listening.strip_prefix("error: ") {
        return tr!("pages-system-not-listening", why = why.to_string());
    }
    let port = s.listening.rsplit_once(':').map_or("", |(_, p)| p);
    match address {
        Some(at) => tr!(
            "pages-system-listening-at",
            port = port.to_string(),
            at = at.to_string()
        ),
        None => tr!("pages-system-listening", port = port.to_string()),
    }
}

/// "192.0.2.7 was refused on 12/16/2026 23:05: the password was wrong."
fn refused_text(r: &Refused) -> String {
    let when = reprisefs::listing::date_text(r.at as i64, reprisefs::locale::is_12h());
    tr!(
        "pages-system-last-refused",
        address = r.address.clone(),
        when = when,
        why = r.why.name()
    )
}

/// A client's address, without its port unless another of `clients` has the same IP.
fn client_address(address: &str, clients: &[Client]) -> String {
    let ip = |a: &str| a.parse::<std::net::SocketAddr>().ok().map(|a| a.ip());
    let Some(own) = ip(address) else {
        return address.to_string();
    };
    let shared = clients
        .iter()
        .filter(|c| ip(&c.address) == Some(own))
        .count()
        > 1;
    if shared {
        address.to_string()
    } else {
        own.to_string()
    }
}
