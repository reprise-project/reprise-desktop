//! The pages of the Reprise Settings sheet: geometry and the binding between a control and its
//! [`Settings`](crate::model::Settings) field. Nothing here reads a file or talks to a compositor.
//! Which pages exist, and their order, is `registry`'s.
//!
//! Each page is built for an [`Area`] of its own coordinates; the sheet moves it right of the page
//! list.

use reprisefs::props::short_size;
use reprisefs::thumbnails::Cleared;
use reprisekit::classic::widgets::BUTTON_H;
use reprisekit::controls::combo;
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::pagelist;
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::controls::timefield::TimeField;
use reprisekit::controls::updown::{self, UpDown};
use reprisekit::raster::Rect;
use reprisekit::trackbar::{self, TrackBar};

use crate::model::{Choices, Label, TOOLKIT_AUTO, TOOLKIT_REPRISE, reprise_toolkit_row};
use reprisekit::tr;

mod appearance;
mod bind;
mod desktop;
mod input;
mod lists;
mod login;
mod network;
mod system;
mod thunderbolt;

pub use appearance::{effects, fonts_and_icons, night_light, text_size_note};
pub use bind::{
    fill_layouts, follow, key_labels, keys_of, layout_selection, minutes, read_one, show_keys,
    system_layout, write, write_form, write_forms,
};
#[cfg(test)]
pub(crate) use desktop::follow_bar_size;
pub use desktop::{
    FORGET_FRAMES, search, show_contents, show_events, show_snap_preview, switcher, taskbar,
    virtual_desktops, window_behavior,
};
#[cfg(test)]
pub use input::click_test_standin;
pub use input::{
    CLICK_TEST, CLICK_TEST_PX, ClickTest, POINTER_SIZE_NOTE, cursor, fit_preview, keyboard, mouse,
    pointer_and_alerts, preview_size, shortcuts_page, text_and_keys, touchpad,
};
pub use lists::{
    draw_list, fill_list, fill_permissions, fill_shortcuts, fit_list, new_list,
    new_permission_list, new_shortcut_list, show_permissions_loading,
};
#[cfg(test)]
pub use login::LOGIN_OTHER_MANAGER;
pub use login::{
    AutoUser, LOGIN_BACKGROUND, LOGIN_BROWSE, LOGIN_INTERFACE, LOGIN_PORT, LOGIN_PRINT,
    LOGIN_REMOTE, LOGIN_RESET_DISPLAYS, LOGIN_SCHEME, LOGIN_SHOW_USERS, LOGIN_USE_DISPLAYS,
    Picture as LoginPicture, Prints, follow_login, login_manager, read_login,
    read_login_background, show_login, show_other_manager,
};
pub use network::{AIRPLANE, grey_proxy, is_proxy, network, read_proxy, show_airplane, show_proxy};
#[cfg(test)]
pub use network::{
    PROXY_AUTO, PROXY_HOSTS, PROXY_IGNORE, PROXY_MANUAL, PROXY_NONE, PROXY_PAC, PROXY_PORTS,
};
pub use system::{
    Logins, MANAGED_NOTE, RD_PASSWORD_ACCOUNTS, REMOTE_ALLOW, REMOTE_DISCONNECT, REMOTE_PORT,
    REMOTE_PRINT, REMOTE_REGENERATE, SOUND_PLAY, advanced, backup, managed, notifications, privacy,
    remote_desktop, selected_client, selected_sound_event, show_logins, show_remote,
    show_remote_stopped, show_sound_events, show_sound_themes, sound, startup,
};
#[cfg(test)]
pub use system::{SOUND_EVENT_LIST, print_text, shown_print};
pub use thunderbolt::{
    TB_AUTHORIZE, TB_FORGET, TB_LIST, selected as selected_device, show_thunderbolt, thunderbolt,
};

/// The client every page is built for at [`Area::MIN`].
pub const CLIENT: (i32, i32) = (398, 528);

/// The page list's width at 100%: the widest page name and heading fit beside the scrollbar in
/// every look.
pub const LIST_W: i32 = 152;
pub const LIST_ADVANCE: i32 = LIST_W + pagelist::ADVANCE - pagelist::WIDTH;

pub const CURSOR_PREVIEW: &str = "cursor_preview";
pub fn cursor_default_row() -> String {
    tr!("pages-cursor-default-row")
}

const CURSOR_FIXED_ROWS: &Choices = &[("", cursor_default_row)];

pub fn gtk_auto_row() -> String {
    tr!("pages-gtk-auto-row")
}

const GTK_FIXED_ROWS: &Choices =
    &[(TOOLKIT_AUTO, gtk_auto_row), (TOOLKIT_REPRISE, reprise_toolkit_row)];

/// In kelvin.
const KELVIN: Steps = Steps { first: 2500, step: 100, count: 41 };

/// In tenths of a second.
const SLOW_DELAY: Steps = Steps { first: 3, step: 1, count: 18 };

/// In tenths of a second.
const BOUNCE_DELAY: Steps = Steps { first: 1, step: 1, count: 20 };

/// In pixels a second.
const MK_SPEED: Steps = Steps { first: 100, step: 100, count: 20 };
/// In tenths of a second.
const MK_ACCEL: Steps = Steps { first: 50, step: -5, count: 11 };

/// In milliseconds, slowest on the left.
const DOUBLE_CLICK: Steps = Steps { first: 900, step: -50, count: 15 };

/// A trackbar whose position `p` stands for `first + p * step`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Steps {
    first: i64,
    step: i64,
    count: usize,
}

impl Steps {
    /// A percent slider that starts at `first`.
    const fn percent_from(first: i64) -> Steps {
        Steps { first, step: 1, count: 101 }
    }

    fn pos(self, v: i64) -> usize {
        let p = (v - self.first + self.step / 2) / self.step;
        p.clamp(0, self.count as i64 - 1) as usize
    }

    fn value(self, pos: usize) -> i64 {
        self.first + pos as i64 * self.step
    }
}

/// In tenths.
const POINTER_SPEED: Steps = Steps { first: -10, step: 1, count: 21 };

pub(crate) fn speed_text(tenths: i64) -> String {
    tr!(
        "pages-bind-speed",
        step = POINTER_SPEED.pos(tenths) as i64 + 1,
        steps = POINTER_SPEED.count as i64
    )
}

/// In tenths.
const SCROLL_SPEED: Steps = Steps { first: 2, step: 2, count: 20 };

pub(crate) const X: i32 = 20;
pub(crate) const GX: i32 = X + 12;
pub(crate) const GROUP_GAP: i32 = 19;
const EDIT_H: i32 = 20;
/// The widest a combo grows to with the column; one built wider keeps its width.
pub(crate) const COMBO_MAX: i32 = 360;
pub(crate) const TRACK_MAX: i32 = 300;

/// What a page fills. At [`Area::MIN`] it sits as in a [`CLIENT`] sized sheet; a larger area widens
/// what holds content (up to [`COMBO_MAX`], [`TRACK_MAX`] and [`Area::W_MAX`]) and gives the extra
/// height `dh` to the page's list or preview. Check boxes, radios, buttons and up-downs keep their
/// size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub w: i32,
    /// Width past [`Area::W_MAX`]. Rows stay in the capped column; the Display page's arrangement
    /// well takes it.
    pub room: i32,
    pub dh: i32,
    /// What of [`FOOT`] shows.
    pub foot: i32,
}

/// The height a page at [`Area::MIN`] leaves free under its last row, which a long list may take. A
/// window shorter than the sheet cuts it off first.
pub const FOOT: i32 = 34;

impl Area {
    pub const MIN: Area = Area { w: 358, room: 0, dh: 0, foot: FOOT };

    pub const W_MAX: i32 = 720;

    /// `size` includes the list, which takes `advance` ([`PropSheet::list_advance`]).
    pub fn of_size(size: (i32, i32), advance: i32) -> Area {
        let w = size.0 - advance - (CLIENT.0 - Area::MIN.w);
        Area {
            w: w.clamp(Area::MIN.w, Area::W_MAX),
            room: (w - Area::W_MAX).max(0),
            dh: (size.1 - CLIENT.1).max(0),
            foot: FOOT,
        }
    }

    pub fn of(sheet: &PropSheet) -> Area {
        Area::shown(sheet, sheet.shown())
    }

    /// The area while only `shown` of `sheet` shows. A sheet cut short loses [`FOOT`] first and
    /// gives the scrollbar its room, so no page scrolls sideways for the bar. One cut narrow too
    /// keeps [`Area::MIN`], as its pages scroll sideways anyway.
    pub fn shown(sheet: &PropSheet, shown: (i32, i32)) -> Area {
        let advance = sheet.list_advance();
        let a = Area::of_size(sheet.size, advance);
        if shown.1 >= sheet.size.1 {
            return a;
        }
        let bar = sheet.page_bar_len();
        let narrowest = match shown.0 < sheet.size.0 {
            true => Area::MIN.w,
            false => Area::MIN.w - bar,
        };
        let w = sheet.size.0 - bar - advance - (CLIENT.0 - Area::MIN.w);
        Area {
            w: w.clamp(narrowest, Area::W_MAX),
            room: (w - Area::W_MAX).max(0),
            foot: (FOOT - (sheet.size.1 - shown.1)).max(0),
            ..a
        }
    }

    pub fn sheet_size(self, advance: i32) -> (i32, i32) {
        (self.w + self.room + CLIENT.0 - Area::MIN.w + advance, CLIENT.1 + self.dh)
    }

    pub fn dw(self) -> i32 {
        self.w - Area::MIN.w
    }

    pub fn under_min(self) -> i32 {
        (Area::MIN.w - self.w).max(0)
    }

    pub fn gw(self) -> i32 {
        self.w - 24
    }

    pub fn right(self) -> i32 {
        X + self.w
    }

    pub fn gright(self) -> i32 {
        GX + self.gw()
    }

    /// `w` is the width at [`Area::MIN`].
    pub fn combo(self, w: i32) -> i32 {
        (w + self.dw()).min(COMBO_MAX.max(w))
    }

    /// `w` is the width at [`Area::MIN`].
    pub fn track(self, w: i32) -> i32 {
        (w + self.dw()).min(TRACK_MAX.max(w))
    }
}

pub const EDIT_FILE: &str = "edit_file";
/// Greyed while config.example.toml is not installed.
pub const OPTION_LIST: &str = "option_list";
pub const AUDIO_DEVICES: &str = "audio_devices";
pub const FOLDER_OPTIONS: &str = "folder_options";
pub const BIN_PROPERTIES: &str = "bin_properties";

/// A button's or link's id, desktop entry id, arguments.
pub const PROGRAM_BUTTONS: [(&str, &str, &[&str]); 6] = [
    (crate::saverpage::POWER_NOTE, "reprise-power.desktop", &[]),
    (AUDIO_DEVICES, "reprise-sound.desktop", &[]),
    (BACKUP_FROM_DESKTOP, "reprise-import.desktop", &[]),
    (RD_PASSWORD_ACCOUNTS, "reprise-accounts.desktop", &["--remote-password"]),
    (FOLDER_OPTIONS, "reprise-explorer.desktop", &["--folder-options"]),
    (BIN_PROPERTIES, "reprise-explorer.desktop", &["--bin-properties"]),
];

pub fn program_for(id: &str) -> Option<(&'static str, &'static [&'static str])> {
    PROGRAM_BUTTONS
        .iter()
        .find(|(button, ..)| *button == id)
        .map(|(_, program, args)| (*program, *args))
}

pub const BACKUP_EXPORT: &str = "backup_export";
pub const BACKUP_IMPORT: &str = "backup_import";
pub const BACKUP_STATUS: &str = "backup_status";
pub const BACKUP_FROM_DESKTOP: &str = "backup_from_desktop";
/// The compositor opens the tray's Customize dialog.
pub const TRAY_CUSTOMIZE: &str = "taskbar_tray_customize";
pub const FONT_BROWSE: &str = "font_browse";
pub const SHELL_DLG_BROWSE: &str = "shell_dlg_browse";
pub const ADD: &str = "add";
pub const REMOVE: &str = "remove";

pub fn list(a: Area) -> Rect {
    Rect::new(X, 44, a.w, 259 + a.dh)
}
pub const COLUMNS: [(Label, i32); 3] = [
    (|| tr!("pages-startup-item"), 164),
    (|| tr!("pages-command"), 114),
    (|| tr!("pages-location"), 60),
];

/// Takes half the page's extra height. The Password Prompts... row lies in the page's [`FOOT`], so
/// a window cut a little shorter than the sheet takes it from the list. With no foot left every
/// page scrolls, and the list keeps its rows.
pub fn permissions(a: Area) -> Rect {
    let cut = match a.foot {
        0 => 0,
        foot => (PROMPTS_ROW - foot).max(0),
    };
    Rect::new(GX, 88, a.gw(), 85 - cut + a.dh / 2)
}

/// The button and the gap over it.
pub(crate) const PROMPTS_ROW: i32 = 6 + BUTTON_H;
pub const PERMISSION_COLUMNS: [(Label, i32); 3] = [
    (|| tr!("pages-program"), 106),
    (|| tr!("pages-permission"), 156),
    (|| tr!("pages-answer"), 52),
];
pub const PRIVACY_LOCATION: &str = "privacy_location";
pub const DEBUG_OVERLAY: &str = "debug_overlay";
pub const DEBUG_IN_CAPTURES: &str = "debug_overlay_in_captures";
/// Greyed while off where the copies can't run; the line under it says why.
pub const SHM_GPU_COPY: &str = "shm_gpu_copy";
pub const SHM_GPU_COPY_WHY: &str = "shm_gpu_copy_why";
pub const X11_NATIVE_SCALE: &str = "xwayland_native_scale";
pub const FORGET: &str = "permission_forget";
/// Under the list of permissions: says when it is not whole.
pub const PERMISSIONS_NOTE: &str = "permissions_note";
pub const PASSWORD_PROMPTS: &str = "password_prompts";
pub const WATER: &str = "wallpaper_water";
pub const WATER_STYLE: &str = "water_style";
pub const THUMBS: &str = "thumbnail_cache";
pub const THUMBS_MB: &str = "thumbnail_max_mb";
pub const THUMBS_CLEAR: &str = "thumbnail_clear";
pub const THUMBNAILERS: &str = "external_thumbnailers";
pub const THUMBS_CLEARED: &str = "thumbnail_cleared";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clearing {
    Running,
    Done(Cleared),
    Failed,
}

pub fn show_clearing(page: &mut Form, state: Clearing) {
    page.set_enabled(THUMBS_CLEAR, state != Clearing::Running);
    page.set_text(THUMBS_CLEARED, &cleared_text(state));
}

fn cleared_text(state: Clearing) -> String {
    match state {
        Clearing::Running => tr!("pages-clearing"),
        Clearing::Failed => tr!("pages-couldnt-clear-the-thumbnails"),
        Clearing::Done(Cleared { files: 0, .. }) => tr!("pages-nothing-to-remove"),
        Clearing::Done(Cleared { files: 1, bytes }) => {
            tr!("pages-removed-one", size = short_size(bytes))
        }
        Clearing::Done(Cleared { files, bytes }) => {
            tr!("pages-removed-many", files = files, size = short_size(bytes))
        }
    }
}

pub fn shortcuts(a: Area) -> Rect {
    Rect::new(GX, 80, a.gw(), 334 + a.foot + a.dh)
}
pub const SHORTCUT_COLUMNS: [(Label, i32); 2] =
    [(|| tr!("pages-keys"), 120), (|| tr!("pages-action"), 194)];
pub const SC_OVERLAY_MS: &str = "shortcut_overlay_ms";
pub const SC_ADD: &str = "sc_add";
pub const SC_EDIT: &str = "sc_edit";
pub const SC_REMOVE: &str = "sc_remove";

pub const KB_LAYOUTS: &str = "kb_layouts";
pub const KB_ADD: &str = "kb_add";
pub const KB_REMOVE: &str = "kb_remove";
pub const KB_UP: &str = "kb_up";
pub const KB_DOWN: &str = "kb_down";
/// Each edits its part of `[keyboard] options`.
pub const KB_COMPOSE: &str = "kb_compose";
pub const KB_CAPS: &str = "kb_caps";
/// What the options are, or which layouts use the Compose key otherwise.
pub const KB_OPTIONS_NOTE: &str = "options_hint";
pub const KB_MODEL: &str = "kb_model";
/// Filled by [`show_keys`].
pub const KB_SWITCH_NOTE: &str = "kb_switch_note";
/// Empty while one of the layouts types Latin letters.
pub const KB_LATIN_NOTE: &str = "kb_latin_note";

pub(crate) fn edit(id: &'static str, x: i32, y: i32, w: i32) -> Item {
    Item::edit(id, Rect::new(x, y, w, EDIT_H), "", true)
}

fn field(
    label_id: &'static str,
    id: &'static str,
    x: i32,
    y: i32,
    w: i32,
    text: &str,
) -> [Item; 2] {
    [Item::label_at(label_id, x, y, w, text).belongs_to(id), edit(id, x, y + 16, w)]
}

pub(crate) fn updown(id: &'static str, x: i32, y: i32, min: i32, max: i32) -> Item {
    updown_w(id, x, y, updown::WIDTH, min, max)
}

/// For a field narrower than [`updown::WIDTH`].
pub(crate) fn updown_w(id: &'static str, x: i32, y: i32, w: i32, min: i32, max: i32) -> Item {
    Item::new(id, Rect::new(x, y, w, updown::HEIGHT), Control::UpDown(UpDown::new(min, min, max)))
}

/// The field sits 4 px above the label's row, so they line up on their text.
pub(crate) fn spin(
    label_id: &'static str,
    id: &'static str,
    x: i32,
    y: i32,
    w: i32,
    text: &str,
    range: (i32, i32),
) -> [Item; 2] {
    let label = Item::label_at(label_id, x, y, w, text).belongs_to(id);
    [label, updown(id, x + w + 4, y - 4, range.0, range.1)]
}

fn combo(id: &'static str, x: i32, y: i32, w: i32, items: &[String], rows: usize) -> Item {
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    Item::combo(id, x, y, w, &refs, rows)
}

/// A setting's combo: each row stands for its value.
pub(crate) fn choice<T: ToString>(
    id: &'static str,
    x: i32,
    y: i32,
    w: i32,
    rows: &[(T, Label)],
) -> Item {
    let mut item = combo_of(id, x, y, w, rows);
    if let Control::Combo(c) = &mut item.control {
        for (row, (value, _)) in c.items.iter_mut().zip(rows) {
            row.value = Some(value.to_string());
        }
    }
    item
}

/// `fixed`'s rows, then one for each of `themes`.
fn theme_combo(
    id: &'static str,
    (x, y, w): (i32, i32, i32),
    fixed: &Choices,
    themes: &[String],
) -> Item {
    let mut item = choice(id, x, y, w, fixed);
    if let Control::Combo(c) = &mut item.control {
        c.items.extend(themes.iter().map(combo::ListItem::new));
        c.rows = 8;
    }
    item
}

pub(crate) fn combo_of<T>(id: &'static str, x: i32, y: i32, w: i32, rows: &[(T, Label)]) -> Item {
    let texts: Vec<String> = rows.iter().map(|r| (r.1)()).collect();
    let labels: Vec<&str> = texts.iter().map(String::as_str).collect();
    Item::combo(id, x, y, w, &labels, rows.len())
}

pub(crate) fn grey_choices(page: &mut Form, id: &str, offered: &[&str], always: &[&str]) {
    if let Some(c) = page.combo_mut(id) {
        for item in &mut c.items {
            let value = item.stands_for();
            item.greyed = !offered.contains(&value) && !always.contains(&value);
        }
    }
}

pub(crate) fn group(a: Area, id: &'static str, y: i32, h: i32, title: &str) -> Item {
    Item::group(id, Rect::new(X, y, a.w, h), title)
}

pub(crate) fn button(id: &'static str, x: i32, y: i32, text: &str) -> Item {
    Item::push_button(id, x, y, text)
}

pub(crate) fn radio(id: &'static str, group: &'static str, x: i32, y: i32, text: &str) -> Item {
    Item::radio(id, x, y, text, group)
}

/// The field sits 4 px above the label's row, so they line up on their text.
fn time(label_id: &'static str, id: &'static str, x: i32, y: i32, w: i32, text: &str) -> [Item; 2] {
    [Item::label_at(label_id, x, y, w, text).belongs_to(id), time_edit(id, x + w + 4, y - 4, 70)]
}

pub fn time_edit(id: &'static str, x: i32, y: i32, w: i32) -> Item {
    Item::new(id, Rect::new(x, y, w, EDIT_H), Control::Time(TimeField::hm(0, 0, false)))
}

/// Returns the value, left label, trackbar and right label. `x` is [`GX`] in a group, [`X`] on the
/// page. Without a name, the caller puts the trackbar right after the caption that names it.
#[allow(clippy::too_many_arguments)]
fn ends_track(
    a: Area,
    ids: [&'static str; 4],
    name: Option<&str>,
    y: i32,
    value_dy: i32,
    ends: (&str, &str),
    x: i32,
    bar: TrackBar,
) -> [Item; 4] {
    let [left_id, track_id, right_id, value_id] = ids;
    let track_x = x + 46;
    // The bar stops 50 px short of the column's right: 6 px, then the 44 px right label.
    let w = a.track(Area::MIN.right() - (x - X) - 50 - track_x);
    let track = Rect::new(track_x, y - 6, w, trackbar::HEIGHT);
    let right = track.right() + 6;
    let mut bar = Item::new(track_id, track, Control::TrackBar(bar)).valued_by(value_id);
    bar.name = name.map(str::to_owned);
    [
        Item::value_at(value_id, right + 44 - 80, y - value_dy, 80, "").belongs_to(track_id),
        Item::label_at(left_id, x, y, 44, ends.0).belongs_to(track_id),
        bar,
        Item::label_at(right_id, right, y, 44, ends.1).belongs_to(track_id),
    ]
}

#[cfg(test)]
mod tests;
