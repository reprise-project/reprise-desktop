//! Sound, Notifications, Startup, Remote Desktop, Privacy, Advanced and Backup.

use super::{
    ADD, AUDIO_DEVICES, Area, BACKUP_EXPORT, BACKUP_FROM_DESKTOP, BACKUP_IMPORT, BACKUP_STATUS,
    DEBUG_IN_CAPTURES, DEBUG_OVERLAY, EDIT_FILE, FORGET, GX, OPTION_LIST, PASSWORD_PROMPTS,
    PERMISSIONS_NOTE, PRIVACY_LOCATION, PROMPTS_ROW, REMOVE, SHM_GPU_COPY, SHM_GPU_COPY_WHY,
    THUMBNAILERS, THUMBS, THUMBS_CLEAR, THUMBS_CLEARED, THUMBS_MB, X, X11_NATIVE_SCALE, button,
    choice, combo, combo_of, edit, ends_track, field, grey_choices, group, list, permissions,
    radio, spin, time,
};
use crate::model::Label;
use crate::model::{
    FRAME_RATES, GLASS_NOTIFY_STYLES, LOCK_GRACES, REMOTE_ENCODERS, REMOTE_QUALITIES, Shortcut,
    encoder_text, keys_for,
};
use crate::{clipaccess, notifypage};
use repriseaudio::sounds::{Event, EventSounds};
use reprisebus::remote::{Client, Refused, Status, Stopped};
use repriseconf::ThumbnailCache;
use repriseconf::recording::Codec;
use repriseconf::remote::EncoderChoice;
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{Control, Form, Item, Memo};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::raster::Rect;
use reprisekit::trackbar::TrackBar;
use reprisekit::{ioerr, tr};
use std::io;

const OPTION_LIST_W: i32 = 106;

pub fn advanced(a: Area) -> Form {
    let gw = a.gw();
    let mut items = Vec::new();
    items.extend(field(
        "task_manager_label",
        "task_manager",
        X,
        44,
        a.w,
        &tr!("label-advanced-task_manager"),
    ));
    items.push(Item::check("restart_notice", X, 90, &tr!("label-advanced-restart_notice")));

    let half = (gw - 8) / 2;
    let command = |label_id, id, x, y, text: &str| field(label_id, id, x, y, half, text);
    let right = GX + half + 8;
    items.push(group(a, "turnoff_group", 112, 95, &tr!("pages-system-turn-off-computer")));
    items.extend(command("standby_label", "standby", GX, 128, &tr!("label-advanced-standby")));
    items.extend(command(
        "poweroff_label",
        "poweroff",
        right,
        128,
        &tr!("label-advanced-poweroff"),
    ));
    items.extend(command("reboot_label", "reboot", GX, 166, &tr!("label-advanced-reboot")));
    items.extend(command(
        "hibernate_label",
        "hibernate",
        right,
        166,
        &tr!("label-advanced-hibernate"),
    ));

    items.push(group(a, "storage_group", 213, 66, &tr!("pages-system-low-disk-space")));
    items.extend(spin(
        "low_space_label",
        "low_space_percent",
        GX,
        235,
        114,
        &tr!("label-advanced-low_space_percent"),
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

    items.push(group(a, "thumbs_group", 287, 92, &tr!("pages-system-thumbnails")));
    items.push(Item::check(THUMBS, GX, 309, &tr!("label-advanced-thumbnail_cache")));
    let cleared_x = GX + 184;
    items.push(Item::value_at(THUMBS_CLEARED, cleared_x, 309, a.gright() - cleared_x, ""));
    let mb = ThumbnailCache::MAX_MB;
    items.extend(
        spin(
            "thumbnail_size_label",
            THUMBS_MB,
            GX,
            333,
            40,
            &tr!("label-advanced-thumbnail_max_mb"),
            (*mb.start() as i32, *mb.end() as i32),
        )
        .map(Item::under_check),
    );
    items.push(
        Item::label_at("thumbnail_size_units", GX + 98, 333, 20, &tr!("pages-system-mb"))
            .belongs_to(THUMBS_MB)
            .under_check(),
    );
    items.push(button(
        THUMBS_CLEAR,
        a.gright() - BUTTON_W,
        327,
        &tr!("label-advanced-thumbnail_clear"),
    ));
    items.push(Item::check(THUMBNAILERS, GX, 357, &tr!("label-advanced-external_thumbnailers")));

    items.push(Item::check(DEBUG_OVERLAY, X, 387, &tr!("label-advanced-debug_overlay")));
    items.push(
        Item::check(DEBUG_IN_CAPTURES, X, 403, &tr!("label-advanced-debug_overlay_in_captures"))
            .under_check(),
    );
    items.push(Item::check(SHM_GPU_COPY, X, 419, &tr!("label-advanced-shm_gpu_copy")));
    items.push(Item::label_at(SHM_GPU_COPY_WHY, X + 18, 435, a.w - 18, ""));
    items.push(Item::check(X11_NATIVE_SCALE, X, 451, &tr!("label-advanced-xwayland_native_scale")));

    let list_x = a.right() - BUTTON_W - BUTTON_GAP - OPTION_LIST_W;
    items.push(Item::new(
        "note",
        Rect::new(X, 471, list_x - X - 8, LINE_H),
        Control::Lines(vec![tr!("pages-system-more-options")]),
    ));
    let list = tr!("label-advanced-option_list");
    items.push(Item::button_at(OPTION_LIST, list_x, 466, OPTION_LIST_W, &list, true));
    items.push(button(EDIT_FILE, a.right() - BUTTON_W, 466, &tr!("label-advanced-edit_file")));
    Form::new(items)
}

pub(super) const CLIPBOARD_HISTORY: &str = "clipboard_history";
pub(super) const TERMINAL_APPS: [&str; 2] = ["terminal_apps_label", "clipboard_terminal_apps"];
pub(super) const SESSION_EXCLUDE: [&str; 2] = ["session_exclude_label", "session_exclude"];

pub(super) fn clipboard_label(binds: &[Shortcut]) -> String {
    match keys_for(binds, "clipboard-history") {
        Some(k) => {
            tr!("pages-system-clipboard-history-keys", keys = reprisekit::text::escape_mnemonic(&k))
        }
        None => tr!("label-privacy-clipboard_history"),
    }
}

const PROMPTS_W: i32 = 132;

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
        Item::check(PRIVACY_LOCATION, GX, 66, &tr!("label-privacy-privacy_location")),
        button(FORGET, a.gright() - BUTTON_W, 61, &tr!("label-privacy-permission_forget")),
        Item::new(
            PERMISSIONS_NOTE,
            Rect::new(GX, prompts_y, a.gw() - PROMPTS_W - 8, 2 * LINE_H),
            Control::Lines(Vec::new()),
        )
        .live(),
        Item::button(
            PASSWORD_PROMPTS,
            Rect::new(a.gright() - PROMPTS_W, prompts_y, PROMPTS_W, BUTTON_H),
            &tr!("label-privacy-password_prompts"),
            true,
            false,
        ),
        group(
            a,
            "clip_access_group",
            clip_y,
            clip_end - clip_y,
            &tr!("label-privacy-clipboard_apps"),
        ),
        Item::new(
            "clip_access_note",
            Rect::new(GX, clip_y + 22, a.gw(), 2 * LINE_H),
            Control::Lines(vec![tr!("pages-system-a-ticked-program-can-read-and")]),
        ),
        Item::new(
            clipaccess::LIST,
            Rect::new(GX, list_y, a.gw(), list_h),
            Control::ListBox { list: ListBox::new(Vec::new(), None), icons: Vec::new() },
        )
        .named(tr!("label-privacy-clipboard_apps")),
        group(a, "history_group", y, 88, &tr!("pages-system-history")),
        Item::check("recent_files", GX, y + 22, &tr!("label-privacy-recent_files")),
        Item::check(CLIPBOARD_HISTORY, GX, y + 44, &clipboard_label(&[])),
        Item::label_at(
            TERMINAL_APPS[0],
            GX,
            y + 64,
            158,
            &tr!(
                "label-privacy-clipboard_terminal_apps",
                keys = reprisekit::keycap::shown_chord("Ctrl+Shift+V")
            ),
        )
        .under_check(),
        edit(TERMINAL_APPS[1], GX + 162, y + 60, a.gw() - 180).under_check(),
        group(a, "sharing_group", y + 98, 48, &tr!("pages-system-screen-sharing")),
        Item::check("capture_border", GX, y + 120, &tr!("label-privacy-capture_border")),
    ])
}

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
            Control::Lines(vec![tr!("pages-system-not-included-the-programs-a-session")]),
        ),
        button(BACKUP_EXPORT, X, buttons_y, &tr!("label-backup-backup_export")),
        button(
            BACKUP_IMPORT,
            X + BUTTON_W + BUTTON_GAP,
            buttons_y,
            &tr!("label-backup-backup_import"),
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
            &tr!("label-backup-backup_from_desktop"),
            true,
        ),
    ])
}

const FROM_DESKTOP_W: i32 = 150;

/// The button sits at the column's left, so it shows wherever the page does, scrolled sideways or
/// not. With no theme installed the list is greyed over a note naming the package that brings one.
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
            Control::Lines(vec![tr!("pages-system-to-pick-speakers-and-microphones-or")]),
        ),
        Item::button_at(AUDIO_DEVICES, X, button_y, 110, &tr!("label-sound-audio_devices"), true),
        group(
            a,
            "sound_theme_group",
            80 + dy,
            theme_end - (80 + dy),
            &tr!("pages-system-sound-theme"),
        ),
        Item::label_at(SOUND_CONTROLS[0], GX, 106 + dy, 80, &tr!("label-sound-sound_theme")),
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
        )
        .belongs_to(SOUND_EVENT_LIST),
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
        .named(tr!("label-sound-sound_event_list")),
        button(SOUND_PLAY, a.gright() - BUTTON_W, events_y, &tr!("label-sound-sound_play")),
        group(a, "sound_events_group", 142 + below, 72, &tr!("pages-system-play-sounds")),
        Item::check(BELL, GX, 164 + below, &tr!("label-sound-bell")),
        Item::check(SOUND_EVENTS, GX, 188 + below, &tr!("label-sound-sound_events")),
        group(a, "volume_group", 224 + below, 74, &tr!("pages-system-volume")),
        Item::check(ALLOW_BOOST, GX, 246 + below, &tr!("label-sound-allow_boost")),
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

/// `have` is None when the picked theme is not installed, which greys every row.
pub fn show_sound_events(page: &mut Form, have: Option<&EventSounds>) {
    let mut playable = false;
    if let Some(list) = page.list_mut(SOUND_EVENT_LIST) {
        list.greyed = match have {
            Some(have) => have.iter().map(Option::is_none).collect(),
            None => vec![true; Event::ALL.len()],
        };
        playable = list.selected.is_some_and(|i| list.greyed.get(i) == Some(&false));
    }
    page.set_enabled(SOUND_PLAY, playable);
}

pub fn selected_sound_event(page: &Form) -> Option<Event> {
    let list = page.list(SOUND_EVENT_LIST)?;
    Event::ALL.get(list.selected?).copied()
}

pub fn show_sound_themes(page: &mut Form, installed: bool) {
    for id in SOUND_CONTROLS.into_iter().chain([SOUND_EVENT_LIST]) {
        page.set_enabled(id, installed);
    }
    if !installed && let Some(c) = page.combo_mut(SOUND_CONTROLS[1]) {
        c.select_or_add(Some(0), "");
    }
    let missing = match installed {
        true => Vec::new(),
        false => vec![tr!("pages-system-sound-theme-missing", package = "sound-theme-freedesktop")],
    };
    page.set_lines(SOUND_THEME_NOTE, &missing);
}

pub fn notifications(a: Area) -> Form {
    let mut items = vec![
        group(a, "balloons_group", 44, 92, &tr!("pages-system-balloons")),
        Item::check(NOTIFICATION_SOUND, GX, 66, &tr!("label-notifications-notification_sound")),
        Item::label_at(
            "notify_style_label",
            GX,
            92,
            84,
            &tr!("label-notifications-glass_notification_style"),
        )
        .belongs_to("glass_notification_style"),
        choice("glass_notification_style", GX + 88, 88, 120, GLASS_NOTIFY_STYLES),
        Item::label_at(
            notifypage::STYLE_NOTE,
            GX,
            114,
            a.gw(),
            &tr!("pages-system-only-glass-draws-balloons-in-a"),
        ),
        group(a, "dnd_group", 146, 116, &tr!("pages-system-do-not-disturb")),
        Item::check(notifypage::AUTO_DND, GX, 168, &tr!("label-notifications-auto_dnd")),
        Item::check(notifypage::QUIET, GX, 192, &tr!("label-notifications-quiet_hours")),
    ];
    let [from_label, from, to_label, to] = notifypage::QUIET_TIMES;
    let times = time(from_label, from, GX, 216, 36, &tr!("label-notifications-quiet_from"))
        .into_iter()
        .chain(time(to_label, to, GX + 132, 216, 24, &tr!("label-notifications-quiet_to")));
    items.extend(times.map(Item::under_check));
    items.extend([
        Item::label_at(
            "quiet_note",
            GX,
            242,
            a.gw(),
            &tr!("pages-system-held-balloons-show-afterwards-critical-ones"),
        ),
        group(a, "notify_group", 272, 144 + a.dh, &tr!("label-notifications-notify_programs")),
        Item::new(
            notifypage::PROGRAMS,
            Rect::new(GX, 292, a.gw(), notifypage::ROWS as i32 * listbox::ROW_H + 4 + a.dh),
            Control::ListBox { list: ListBox::new(Vec::new(), None), icons: Vec::new() },
        )
        .named(tr!("label-notifications-notify_programs")),
        Item::check(
            notifypage::BALLOONS,
            GX,
            389 + a.dh,
            &tr!("label-notifications-notify_balloons"),
        )
        .enabled(false),
        Item::check(
            notifypage::SOUNDS,
            GX + 140,
            389 + a.dh,
            &tr!("label-notifications-notify_sounds"),
        )
        .enabled(false),
    ]);
    Form::new(items)
}

pub(super) const NOTIFICATION_SOUND: &str = "notification_sound";
pub(super) const BELL: &str = "bell";
pub(super) const SOUND_EVENTS: &str = "sound_events";
pub(super) const ALLOW_BOOST: &str = "allow_boost";

pub(super) const SOUND_CONTROLS: [&str; 2] = ["sound_theme_label", "sound_theme"];
pub(super) const SOUND_THEME_NOTE: &str = "sound_theme_note";
pub const SOUND_EVENT_LIST: &str = "sound_event_list";
pub const SOUND_PLAY: &str = "sound_play";

/// The host draws the autostart list over the page and routes the pointer to it.
pub fn startup(a: Area) -> Form {
    let list = list(a);
    let (y, dh) = (list.bottom() + 8, a.dh);
    Form::new(vec![
        button(ADD, list.right() - 2 * BUTTON_W - BUTTON_GAP, y, &tr!("label-startup-add")),
        button(REMOVE, list.right() - BUTTON_W, y, &tr!("label-startup-remove")),
        group(a, "session_group", 343 + dh, 92, &tr!("pages-system-session")),
        Item::check("session_restore", GX, 365 + dh, &tr!("label-startup-session_restore")),
        Item::label_at(SESSION_EXCLUDE[0], GX, 389 + dh, 90, &tr!("label-startup-session_exclude"))
            .under_check(),
        edit(SESSION_EXCLUDE[1], GX + 94, 385 + dh, a.gw() - 112).under_check(),
        Item::check(
            "session_end_processes",
            GX,
            413 + dh,
            &tr!("label-startup-session_end_processes"),
        ),
    ])
}

/// Acted on at once rather than through Apply.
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
pub(super) const REMOTE_BORDER: &str = "remote_border";
pub(super) const REMOTE_SCREEN_SHOW: &str = "remote_screen_show";
pub(super) const REMOTE_SCREEN_LOCK: &str = "remote_screen_lock";
/// Says why the Lock radio is greyed; empty while no external locker is set.
pub(super) const REMOTE_SCREEN_NOTE: &str = "remote_screen_note";
pub(super) const REMOTE_SECOND_JOIN: &str = "second_client_join";
pub(super) const REMOTE_SECOND_REPLACE: &str = "second_client_replace";
/// Stands in for [`REMOTE_ALLOW`] while the login manager runs remote logins: the link to its page.
pub const MANAGED_NOTE: &str = "managed_note";
/// Whether remote logins are on and where a client connects ([`show_logins`]).
const MANAGED_STATE: &str = "managed_state";
pub(super) fn locker_note() -> String {
    tr!("pages-system-lock-mode-is-off-while-an")
}
pub const REMOTE_PRINT: &str = "print";
/// The print [`REMOTE_PRINT`] picks, in a read-only block, so it can be selected and copied.
const REMOTE_FINGERPRINT: &str = "fingerprint";
/// Each is also the print's access name.
const PRINTS: [(u8, Label); 2] =
    [(0, || tr!("label-remote-desktop-fingerprint")), (1, || tr!("pages-system-sha-1-thumbprint"))];
const PRINT_W: i32 = 120;
/// A SHA-256 print's 32 pairs fill three rows of [`PRINT_PAIRS`].
const PRINT_ROWS: i32 = 3;
const PRINT_PAIRS: usize = 11;
/// The rows, the sunken edge, and slack for the line pitch rounding up at larger text.
const PRINT_H: i32 = PRINT_ROWS * LINE_H + 6;
pub const REMOTE_REGENERATE: &str = "regenerate";
const CLIENTS: &str = "clients";
pub const REMOTE_DISCONNECT: &str = "disconnect";
/// Opens User Accounts on your Remote Desktop password, on a [`managed`] page.
pub const RD_PASSWORD_ACCOUNTS: &str = "rd_password_accounts";
const RD_PASSWORD_Y: i32 = 81;
const ACCOUNTS_W: i32 = 110;

/// What greys with the switch off. New Certificate and Disconnect, set apart from these, also need
/// the server answering.
const REMOTE_CONTROLS: [&str; 17] = [
    REMOTE_STATUS,
    ENCODER,
    REMOTE_PORT,
    REMOTE_QUALITY,
    REMOTE_FRAME_RATE,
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

/// The rows over the fingerprint's are taller on a [`managed`] page.
const MANAGED_DY: i32 = 12;
const SECOND_CLIENT_X: i32 = X + 182;
const LOCK_GRACE_W: i32 = 96;
const ENCODER_X: i32 = X + 224;
const ENCODER_W: i32 = Area::MIN.w - (ENCODER_X - X);

/// Laid out for the login manager when `machine` is given; the host follows the server with
/// [`show_remote`].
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
            &tr!("label-remote-desktop-port"),
            (1024, 65535),
        )
    };
    let mut items = Vec::new();
    if machine.is_some() {
        items.push(Item::label_at(MANAGED_STATE, X, 43, a.w, ""));
        items.push(Item::link_at(
            MANAGED_NOTE,
            X,
            61,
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
                &tr!("label-remote-desktop-rd_password_accounts"),
                true,
            ),
        ]);
    } else {
        items.push(Item::check(REMOTE_ALLOW, X, 44, &tr!("label-remote-desktop-allow")));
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
    items.extend(print_items(REMOTE_PRINT, REMOTE_FINGERPRINT, (X, 98 + dy), a.right()));
    items.push(Item::button_at(
        REMOTE_REGENERATE,
        X,
        98 + dy + PRINT_H - BUTTON_H,
        PRINT_W,
        &tr!("label-remote-desktop-regenerate"),
        true,
    ));
    items.push(
        Item::label_at("quality_label", X, 147 + dy, 200, &tr!("pages-system-picture-quality"))
            .belongs_to(REMOTE_QUALITY),
    );
    let (left, right) = ((REMOTE_QUALITIES[0].1)(), (REMOTE_QUALITIES[2].1)());
    items.extend(ends_track(
        a,
        ["quality_speed", REMOTE_QUALITY, "quality_sharp", QUALITY_VALUE],
        Some(&tr!("label-remote-desktop-quality")),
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
            &tr!("label-remote-desktop-frame_rate"),
        )
        .belongs_to(REMOTE_FRAME_RATE),
        choice(REMOTE_FRAME_RATE, X, 217 + dy, 160, FRAME_RATES),
        Item::label_at(
            "video_encoder_label",
            ENCODER_X,
            201 + dy,
            ENCODER_W - a.under_min(),
            &tr!("label-remote-desktop-video_encoder"),
        )
        .belongs_to(REMOTE_ENCODER),
        choice(REMOTE_ENCODER, ENCODER_X, 217 + dy, ENCODER_W - a.under_min(), REMOTE_ENCODERS),
        Item::check(REMOTE_SOUND, X, 244 + dy, &tr!("label-remote-desktop-remote_sound")),
        Item::label_at(ENCODER, ENCODER_X, 263 + dy, a.right() - ENCODER_X, ""),
        Item::label_at("clients_label", X, 263 + dy, 200, &tr!("label-remote-desktop-clients")),
        Item::new(
            CLIENTS,
            Rect::new(X, 279 + dy, a.w - BUTTON_W - 6, 2 * listbox::ROW_H + 4),
            Control::ListBox { list: ListBox::new(Vec::new(), None), icons: Vec::new() },
        ),
        button(
            REMOTE_DISCONNECT,
            a.right() - BUTTON_W,
            279 + dy,
            &tr!("label-remote-desktop-disconnect"),
        ),
        Item::check(REMOTE_LOCK_ON_LEAVE, X, 323 + dy, &tr!("label-remote-desktop-remote_lock")),
    ]);
    let grace_x = a.right() - LOCK_GRACE_W;
    items.extend([
        Item::label_at(
            "lock_grace_label",
            X,
            344 + dy,
            grace_x - 6 - X - 18,
            &tr!("label-remote-desktop-lock_grace"),
        )
        .belongs_to(REMOTE_LOCK_GRACE)
        .under_check(),
        choice(REMOTE_LOCK_GRACE, grace_x, 340 + dy, LOCK_GRACE_W, LOCK_GRACES),
        Item::check(REMOTE_BORDER, X, 366 + dy, &tr!("label-remote-desktop-remote_border")),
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
            &tr!("label-remote-desktop-remote_screen_show"),
        ),
        radio(
            REMOTE_SCREEN_LOCK,
            "remote_screen",
            X + 80,
            403 + dy,
            &tr!("label-remote-desktop-remote_screen_lock"),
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
            &tr!("label-remote-desktop-second_client_join"),
        ),
        radio(
            REMOTE_SECOND_REPLACE,
            "second_client",
            SECOND_CLIENT_X + 70,
            439 + dy,
            &tr!("label-remote-desktop-second_client_replace"),
        ),
    ]);
    if machine.is_none() {
        items.push(Item::lines(SIGN_IN_NOTE, Rect::new(X, 461, a.w, 2 * LINE_H), &[]));
    }
    let mut page = Form::new(items);
    show_remote(&mut page, status, enabled, None, None, machine);
    page
}

/// The block reaches `right`; [`show_print`] fills it.
pub(super) fn print_items(
    combo: &'static str,
    block: &'static str,
    at: (i32, i32),
    right: i32,
) -> [Item; 2] {
    let block_x = at.0 + PRINT_W + 6;
    [
        combo_of(combo, at.0, at.1, PRINT_W, &PRINTS).named(tr!("label-remote-desktop-print")),
        Item::new(
            block,
            Rect::new(block_x, at.1, right - block_x, PRINT_H),
            Control::Memo(Box::new(print_block())),
        )
        .named(PRINTS[0].1()),
    ]
}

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

/// Its rows copy as one line.
fn print_block() -> Memo {
    let mut m = Memo::block("");
    m.edit.set_soft_breaks(true);
    m
}

/// Each row but the last ends on its colon, so the rows joined read the print again.
fn print_rows(print: &str) -> String {
    let pairs: Vec<&str> = print.split(':').collect();
    let rows: Vec<String> = pairs.chunks(PRINT_PAIRS).map(|r| r.join(":")).collect();
    rows.join(":\n")
}

#[cfg(test)]
pub fn shown_print(page: &Form) -> String {
    print_text(page, REMOTE_FINGERPRINT)
}

#[cfg(test)]
pub fn print_text(page: &Form, block: &str) -> String {
    match page.control(block) {
        Some(Control::Memo(m)) => m.edit.text(),
        _ => String::new(),
    }
}

/// Whether `page` was built for the login manager's remote logins.
pub fn managed(page: &Form) -> bool {
    page.item(MANAGED_NOTE).is_some()
}

/// `encoder` is the server's value: a state, or an encoder and the chosen one it stands in for.
fn video_line(encoder: &str) -> String {
    let (state, chosen) = encoder.split_once(' ').unwrap_or((encoder, "auto"));
    let [using, chosen] =
        [state, chosen].map(|e| EncoderChoice::named(e).unwrap_or(EncoderChoice::Auto));
    let encoder = encoder_text(using, chosen, Codec::H264);
    tr!("pages-system-video", state = state, encoder = encoder)
}

/// In place, so an open drop-down survives an unchanged poll. `machine` (on a [`managed`] page)
/// lights it whatever the unit says. Clients keep `keep` picked.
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
    // On a managed page the login manager's port is used.
    page.set_enabled(REMOTE_PORT, enabled && machine.is_none());
    let line = match machine {
        Some(_) => String::new(),
        None => remote_status(status, enabled, address),
    };
    page.set_text(REMOTE_STATUS, &line);
    let shown = status.filter(|_| on);
    page.set_text(ENCODER, &shown.map_or(String::new(), |s| video_line(&s.encoder)));
    let refused = shown.and_then(|s| s.last_refused.as_ref());
    let sign_in = match refused {
        Some(refused) => vec![refused_text(refused)],
        None => vec![tr!("pages-system-clients-sign-in-with-tls"), tr!("pages-remote-advice")],
    };
    page.set_lines(SIGN_IN_NOTE, &sign_in);
    let offered: Vec<&str> =
        shown.map_or(Vec::new(), |s| s.encoders.iter().map(String::as_str).collect());
    grey_choices(page, REMOTE_ENCODER, &offered, &["auto"]);
    let own = shown.map(|s| super::Prints {
        fingerprint: s.fingerprint.clone(),
        thumbprint: s.thumbprint.clone(),
    });
    let prints = machine.cloned().or(own).unwrap_or_default();
    show_print(page, REMOTE_PRINT, REMOTE_FINGERPRINT, &prints);
    let clients = shown.map_or(&[][..], |s| s.clients.as_slice());
    let note = match clients {
        [] => tr!("pages-system-turning-this-on-or-off-takes"),
        _ => tr!("pages-system-off-or-new-port"),
    };
    page.set_text(REMOTE_NOTE, &note);
    let items: Vec<String> = clients.iter().map(|c| client_address(&c.address, clients)).collect();
    let detail: Vec<String> = clients
        .iter()
        .map(|c| {
            let since = reprisefs::listing::date_text(c.since as i64, reprisefs::locale::is_12h());
            tr!("pages-system-client-since", user = c.user.to_string(), since = since)
        })
        .collect();
    let mut picked = false;
    if let Some(list) = page.list_mut(CLIENTS) {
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

/// In lock mode the session is locked from the start, so the check box greys. Reads the radios
/// [`follow_screen`] set.
pub(super) fn follow_lock(page: &mut Form) {
    let radio = |id| match page.control(id) {
        Some(Control::Radio { checked, enabled, .. }) => (*checked, *enabled),
        _ => (false, false),
    };
    let on = radio(REMOTE_SCREEN_SHOW).1;
    let lock_mode = radio(REMOTE_SCREEN_LOCK) == (true, true);
    page.set_enabled(REMOTE_LOCK_ON_LEAVE, on && !lock_mode);
    let lit = matches!(
        page.control(REMOTE_LOCK_ON_LEAVE),
        Some(Control::Check { checked: true, enabled: true, .. })
    );
    page.set_enabled(REMOTE_LOCK_GRACE, lit);
}

pub(super) fn follow_screen(page: &mut Form) {
    let lit = page.enabled(REMOTE_SCREEN_SHOW) == Some(true);
    let held = matches!(
        page.control(REMOTE_SCREEN_NOTE),
        Some(Control::Label { text, .. }) if text == &locker_note()
    );
    page.set_enabled(REMOTE_SCREEN_LOCK, lit && !held);
}

pub fn selected_client<'a>(page: &Form, status: Option<&'a Status>) -> Option<&'a str> {
    let list = page.list(CLIENTS)?;
    let client = status?.clients.get(list.selected?)?;
    Some(client.address.as_str())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Logins {
    pub enabled: bool,
    pub port: u16,
    pub running: bool,
}

/// Nothing while the machine settings cannot be read.
pub fn show_logins(page: &mut Form, logins: Option<Logins>, address: Option<&str>) {
    let line = match (logins, address) {
        (None, _) => String::new(),
        (Some(Logins { enabled: false, .. }), _) => tr!("pages-system-logins-off"),
        (Some(Logins { running: false, .. }), _) => tr!("pages-system-logins-not-running"),
        (Some(Logins { port, .. }), Some(at)) => {
            tr!("pages-system-logins-on-at", at = at.to_string(), port = port.to_string())
        }
        (Some(Logins { port, .. }), None) => {
            tr!("pages-system-logins-on", port = port.to_string())
        }
    };
    page.set_text(MANAGED_STATE, &line);
}

/// For a unit that failed, in place of "Not answering".
pub fn show_remote_stopped(page: &mut Form, why: Stopped) {
    let (why, status) = match why {
        Stopped::Library => ("library", 0),
        Stopped::Status(status) => ("status", status),
        Stopped::Crashing => ("crashing", 0),
    };
    let line = tr!("pages-system-not-running", why = why, status = status.to_string());
    page.set_text(REMOTE_STATUS, &line);
}

pub(super) fn remote_status(
    status: Option<&Status>,
    enabled: bool,
    address: Option<&str>,
) -> String {
    let Some(s) = status.filter(|_| enabled) else {
        return if enabled { tr!("pages-system-not-answering") } else { tr!("displaypage-off") };
    };
    let port = s.listening.rsplit_once(':').map_or("", |(_, p)| p);
    if let Some(e) = s.port_error {
        let (wanted, error) = (e.port.to_string(), io::Error::from_raw_os_error(e.errno));
        let why = match error.kind() {
            io::ErrorKind::AddrInUse => "in-use",
            io::ErrorKind::PermissionDenied => "denied",
            _ => "other",
        };
        let reason = ioerr::why(&error);
        return match port {
            "" => tr!("pages-system-not-listening", why = why, port = wanted, reason = reason),
            old => tr!(
                "pages-system-still-listening",
                why = why,
                old = old.to_string(),
                port = wanted,
                reason = reason
            ),
        };
    }
    match address {
        Some(at) => tr!("pages-system-listening-at", port = port.to_string(), at = at.to_string()),
        None => tr!("pages-system-listening", port = port.to_string()),
    }
}

/// "192.0.2.7 was refused on 12/16/2026 23:05: the password was wrong."
fn refused_text(r: &Refused) -> String {
    let when = reprisefs::listing::date_text(r.at as i64, reprisefs::locale::is_12h());
    tr!("pages-system-last-refused", address = r.address.clone(), when = when, why = r.why.name())
}

/// Without its port unless another of `clients` has the same IP.
fn client_address(address: &str, clients: &[Client]) -> String {
    let ip = |a: &str| a.parse::<std::net::SocketAddr>().ok().map(|a| a.ip());
    let Some(own) = ip(address) else {
        return address.to_string();
    };
    let shared = clients.iter().filter(|c| ip(&c.address) == Some(own)).count() > 1;
    if shared { address.to_string() } else { own.to_string() }
}
