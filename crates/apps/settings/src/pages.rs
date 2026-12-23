//! The pages of the Reprise Settings sheet: pure geometry and the binding
//! between a control and its [`Settings`](crate::model::Settings) field. Nothing here reads a file or
//! talks to a compositor. Which pages exist, and their order, is `registry`'s.
//!
//! Each page is built for an [`Area`]: at its smallest, a 398x528 client with
//! its page at (6, 28, 386, 464), so the content column runs x 20..378 and
//! starts 16 px below the page's top edge; a larger window widens the column
//! and lengthens the page. The sheet moves every page right of its list.

use reprisefs::props::short_size;
use reprisefs::thumbnails::Cleared;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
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

pub use appearance::{SMOOTH_W, effects, fonts_and_icons, night_light, smooth_w, text_size_note};
pub use bind::{
    fill_layouts, follow, key_labels, keys_of, layout_selection, read_one, show_keys,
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
    draw_list, fill_list, fill_permissions, fill_shortcuts, fit_list_columns,
    fit_permission_columns, fit_shortcut_columns, new_list, new_permission_list, new_shortcut_list,
    show_permissions_loading,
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

/// The client every page is built for at [`Area::MIN`]; the sheet puts each page right of its list ([`PropSheet::on_page`]).
pub const CLIENT: (i32, i32) = (398, 528);

/// The page list's width at 100%: the widest page name and heading fit beside the scrollbar in
/// every look.
pub const LIST_W: i32 = 152;
/// The sheet's left edge to the page's: the list, then the sheet's margin.
pub const LIST_ADVANCE: i32 = LIST_W + pagelist::ADVANCE - pagelist::WIDTH;

/// The Cursor page's preview and the combo row standing for an empty `[cursor] theme`.
pub const CURSOR_PREVIEW: &str = "cursor_preview";
pub fn cursor_default_row() -> String {
    tr!("pages-cursor-default-row")
}

const CURSOR_FIXED_ROWS: &Choices = &[("", cursor_default_row)];

pub fn gtk_auto_row() -> String {
    tr!("pages-gtk-auto-row")
}

/// The GTK theme combo's first rows: "auto", then "reprise", the theme generated from the look in force.
const GTK_FIXED_ROWS: &Choices = &[
    (TOOLKIT_AUTO, gtk_auto_row),
    (TOOLKIT_REPRISE, reprise_toolkit_row),
];

/// The night light trackbar's range and step, in kelvin: warmest on the left.
const KELVIN_MIN: i64 = 2500;
const KELVIN_MAX: i64 = 6500;
const KELVIN_STEP: i64 = 100;
const KELVIN_STEPS: usize = ((KELVIN_MAX - KELVIN_MIN) / KELVIN_STEP) as usize + 1;

/// The SlowKeys delay trackbar: 0.3 to 2.0 s in tenths, shortest on the left.
const DELAY_MIN: i64 = 3;
const DELAY_MAX: i64 = 20;
const DELAY_STEPS: usize = (DELAY_MAX - DELAY_MIN) as usize + 1;

/// The BounceKeys delay trackbar: 0.1 to 2.0 s in tenths, shortest on the left.
const BOUNCE_DELAY: Steps = Steps {
    first: 1,
    step: 1,
    count: 20,
};

/// The MouseKeys top speed trackbar: 100 to 2000 pixels a second in steps of 100, slowest on the left.
const MK_SPEED: Steps = Steps {
    first: 100,
    step: 100,
    count: 20,
};
/// The MouseKeys acceleration trackbar: 5 s down to none in half seconds (tenths in `Settings`), quickest on the right.
const MK_ACCEL: Steps = Steps {
    first: 50,
    step: -5,
    count: 11,
};

/// The double-click speed trackbar: 900 down to 200 ms in steps of 50, slowest on the left.
const DOUBLE_CLICK: Steps = Steps {
    first: 900,
    step: -50,
    count: 15,
};

/// A trackbar whose position `p` stands for `first + p * step`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Steps {
    first: i64,
    step: i64,
    count: usize,
}

impl Steps {
    fn pos(self, v: i64) -> usize {
        let p = (v - self.first + self.step / 2) / self.step;
        p.clamp(0, self.count as i64 - 1) as usize
    }

    fn value(self, pos: usize) -> i64 {
        self.first + pos as i64 * self.step
    }
}

const SPEED_STEPS: usize = 21;

/// A pointer speed in tenths as the config writes it, -1.0 to 1.0, as its trackbar's step out
/// of [`SPEED_STEPS`]: "11 of 21" at 0.0.
pub(crate) fn speed_text(tenths: i64) -> String {
    let last = SPEED_STEPS as i64 - 1;
    tr!(
        "pages-bind-speed",
        step = (tenths + last / 2).clamp(0, last) + 1,
        steps = SPEED_STEPS as i64
    )
}

/// The scroll speed trackbars: 0.2 to 4.0 in steps of 0.2 (tenths in `Settings`), slowest on the left.
const SCROLL_SPEED: Steps = Steps {
    first: 2,
    step: 2,
    count: 20,
};

pub(crate) const X: i32 = 20;
pub(crate) const GX: i32 = X + 12;
/// The room between a control and the heading of a group box under it.
pub(crate) const GROUP_GAP: i32 = 19;
const EDIT_H: i32 = 20;
/// The widest a combo grows to with the column; one built wider keeps its width.
pub(crate) const COMBO_MAX: i32 = 360;
pub(crate) const TRACK_MAX: i32 = 300;

/// What a page fills: its content column's width and how much taller than
/// [`CLIENT`]'s the page is. At [`Area::MIN`] each page sits as in a
/// [`CLIENT`] sized sheet; a larger area gives extra width to what holds
/// content (fields, lists, combos up to [`COMBO_MAX`], trackbars up to
/// [`TRACK_MAX`], group boxes), moves what keeps to the right edge, and gives
/// extra height to a page's list or preview. Check boxes, radios, buttons and
/// up-downs keep their size. The column grows no wider than [`Area::W_MAX`], so
/// a wide window leaves the room past it empty and buttons stay by their lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub w: i32,
    /// How much wider than [`Area::W_MAX`] the page is; rows stay in the capped column, and a
    /// page's own picture (the Display page's arrangement well) may take it.
    pub room: i32,
    pub dh: i32,
    /// What of [`FOOT`] shows: all of it unless a window shorter than the sheet cuts it off.
    pub foot: i32,
}

/// The height a page at [`Area::MIN`] leaves free under its last row, which a long list may take
/// ([`shortcuts`], the File types list) while the window shows it. A window shorter than the
/// sheet cuts it off first, so such a page still ends where the others do.
pub const FOOT: i32 = 34;

impl Area {
    /// The smallest area, a [`CLIENT`] sized sheet's: the column runs x 20..378.
    pub const MIN: Area = Area {
        w: 358,
        room: 0,
        dh: 0,
        foot: FOOT,
    };

    /// The widest column.
    pub const W_MAX: i32 = 720;

    /// The area of a list sheet of client `size` (the list included) whose list takes
    /// `advance` ([`PropSheet::list_advance`]), from [`Area::MIN`] to [`Area::W_MAX`] wide.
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

    /// The area of `sheet` showing `shown` of it: one cut short scrolls its pages down, so they
    /// leave the scrollbar room (taken from the room past [`Area::W_MAX`] first, then from
    /// [`Area::MIN`]) and none scrolls sideways for it, and loses [`FOOT`] first. A sheet cut
    /// narrow too keeps [`Area::MIN`], since its pages scroll sideways anyway.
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

    /// The list sheet whose pages fill this area beside a list taking `advance`.
    pub fn sheet_size(self, advance: i32) -> (i32, i32) {
        (
            self.w + self.room + CLIENT.0 - Area::MIN.w + advance,
            CLIENT.1 + self.dh,
        )
    }

    pub fn dw(self) -> i32 {
        self.w - Area::MIN.w
    }

    /// How far narrower than [`Area::MIN`] the column is ([`Area::shown`]): what a control built
    /// to end at the smallest column's right edge gives up.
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

    /// A combo built `w` wide at [`Area::MIN`], grown with the column up to [`COMBO_MAX`].
    pub fn combo(self, w: i32) -> i32 {
        (w + self.dw()).min(COMBO_MAX.max(w))
    }

    /// A trackbar built `w` wide at [`Area::MIN`], grown with the column up to [`TRACK_MAX`].
    pub fn track(self, w: i32) -> i32 {
        (w + self.dw()).min(TRACK_MAX.max(w))
    }
}

pub const EDIT_FILE: &str = "edit_file";
/// The Sound page's button that opens Sounds and Audio Devices.
pub const AUDIO_DEVICES: &str = "audio_devices";

/// Each page button that starts a program, with the program's desktop entry id and the
/// arguments it adds.
pub const PROGRAM_BUTTONS: [(&str, &str, &[&str]); 3] = [
    (AUDIO_DEVICES, "reprise-sound.desktop", &[]),
    (BACKUP_FROM_DESKTOP, "reprise-import.desktop", &[]),
    (
        RD_PASSWORD_ACCOUNTS,
        "reprise-accounts.desktop",
        &["--remote-password"],
    ),
];

/// The desktop entry id and arguments of the program page button `id` opens, if it opens one.
pub fn program_for(id: &str) -> Option<(&'static str, &'static [&'static str])> {
    PROGRAM_BUTTONS
        .iter()
        .find(|(button, ..)| *button == id)
        .map(|(_, program, args)| (*program, *args))
}

/// The Backup page's buttons and the line saying what the last Export or Import did.
pub const BACKUP_EXPORT: &str = "backup_export";
pub const BACKUP_IMPORT: &str = "backup_import";
pub const BACKUP_STATUS: &str = "backup_status";
/// The Backup page's button that opens Import from Another Desktop.
pub const BACKUP_FROM_DESKTOP: &str = "backup_from_desktop";
/// The Taskbar page's Customize... beside the tray overflow box; the compositor opens the tray's Customize dialog.
pub const TRAY_CUSTOMIZE: &str = "taskbar_tray_customize";
/// The Fonts and Icons page's Browse... buttons beside the Family and Second dialog font boxes.
pub const FONT_BROWSE: &str = "font_browse";
pub const SHELL_DLG_BROWSE: &str = "shell_dlg_browse";
pub const ADD: &str = "add";
pub const REMOVE: &str = "remove";

/// The Startup page's autostart list: 14 rows under its header at
/// [`Area::MIN`], more with extra page height; the rest scroll, so Command
/// takes what the other columns and the scrollbar leave ([`fit_list_columns`]).
pub fn list(a: Area) -> Rect {
    Rect::new(X, 44, a.w, 259 + a.dh)
}
pub const COLUMNS: [(Label, i32); 3] = [
    (|| tr!("pages-startup-item"), 164),
    (|| tr!("pages-command"), 114),
    (|| tr!("pages-location"), 60),
];

/// The Privacy page's App Permissions list, under the location check and Forget and over
/// Password Prompts.... It takes half the page's extra height; rows past its foot scroll, so
/// Program takes what the other columns and the scrollbar leave ([`fit_permission_columns`]).
/// The button's row lives in the page's [`FOOT`], so a window cut a little shorter than the sheet
/// takes it from the list. One that shows no foot scrolls every page, and the list keeps its rows.
pub fn permissions(a: Area) -> Rect {
    let cut = match a.foot {
        0 => 0,
        foot => (PROMPTS_ROW - foot).max(0),
    };
    Rect::new(GX, 88, a.gw(), 85 - cut + a.dh / 2)
}

/// Password Prompts... under the App Permissions list, and the gap over it.
pub(crate) const PROMPTS_ROW: i32 = 6 + BUTTON_H;
pub const PERMISSION_COLUMNS: [(Label, i32); 3] = [
    (|| tr!("pages-program"), 106),
    (|| tr!("pages-permission"), 156),
    (|| tr!("pages-answer"), 52),
];
pub const PRIVACY_LOCATION: &str = "privacy_location";
/// The Advanced page's debug overlay check and the one indented under it, greyed while the overlay is off.
pub const DEBUG_OVERLAY: &str = "debug_overlay";
pub const DEBUG_IN_CAPTURES: &str = "debug_overlay_in_captures";
/// The Advanced page's check for `[display] shm_gpu_copy`, greyed while off where the copies
/// can't run, and the line under it saying why.
pub const SHM_GPU_COPY: &str = "shm_gpu_copy";
pub const SHM_GPU_COPY_WHY: &str = "shm_gpu_copy_why";
/// The Advanced page's check for `[display] xwayland_native_scale`.
pub const X11_NATIVE_SCALE: &str = "xwayland_native_scale";
pub const FORGET: &str = "permission_forget";
/// The Privacy page's button opening the Password Prompts dialog ([`crate::promptsdlg`]).
pub const PASSWORD_PROMPTS: &str = "password_prompts";
pub const WATER: &str = "wallpaper_water";
pub const WATER_STYLE: &str = "water_style";
/// The Advanced page's thumbnail cache check, its size row (greyed while the cache is off),
/// Clear, which removes the thumbnails Reprise kept, and the line saying what Clear removed.
pub const THUMBS: &str = "thumbnail_cache";
pub const THUMBS_MB: &str = "thumbnail_max_mb";
const THUMBS_SIZE: [&str; 3] = ["thumbnail_size_label", THUMBS_MB, "thumbnail_size_units"];
pub const THUMBS_CLEAR: &str = "thumbnail_clear";
/// The Advanced page's check for thumbnails from the installed thumbnailers.
pub const THUMBNAILERS: &str = "external_thumbnailers";
pub const THUMBS_CLEARED: &str = "thumbnail_cleared";

/// Where the Advanced page's Clear is: running, or ended with what it removed or without a
/// result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clearing {
    Running,
    Done(Cleared),
    Failed,
}

/// Clear is greyed while a clear runs, and the line beside it says so; once it ends, the line
/// says what it removed.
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
            tr!(
                "pages-removed-many",
                files = files.to_string(),
                size = short_size(bytes)
            )
        }
    }
}

/// The Shortcuts page's list, inside its group box under the shortcut sheet's row, taking the
/// page's [`FOOT`] and any extra page height; rows past its height scroll, so Action takes what
/// the scrollbar leaves ([`fit_shortcut_columns`]; 194 px beside a 16 px bar).
pub fn shortcuts(a: Area) -> Rect {
    Rect::new(GX, 80, a.gw(), 334 + a.foot + a.dh)
}
pub const SHORTCUT_COLUMNS: [(Label, i32); 2] =
    [(|| tr!("pages-keys"), 120), (|| tr!("pages-action"), 194)];
/// The Super-hold delay, the tab stop before the Shortcuts list.
pub const SC_OVERLAY_MS: &str = "shortcut_overlay_ms";
pub const SC_ADD: &str = "sc_add";
pub const SC_EDIT: &str = "sc_edit";
pub const SC_REMOVE: &str = "sc_remove";

pub const KB_LAYOUTS: &str = "kb_layouts";
pub const KB_ADD: &str = "kb_add";
pub const KB_REMOVE: &str = "kb_remove";
pub const KB_UP: &str = "kb_up";
pub const KB_DOWN: &str = "kb_down";
/// The Compose key and Caps Lock drop-downs, each editing its part of `[keyboard] options`.
pub const KB_COMPOSE: &str = "kb_compose";
pub const KB_CAPS: &str = "kb_caps";
/// The line under the xkb options: what they are, or which layouts use the Compose key otherwise.
pub const KB_OPTIONS_NOTE: &str = "options_hint";
/// The keyboard model combo, its rows standing for `[keyboard] model` codes.
pub const KB_MODEL: &str = "kb_model";
/// The note under the Layouts list naming the keys that switch layouts ([`show_keys`]).
pub const KB_SWITCH_NOTE: &str = "kb_switch_note";

pub(crate) fn edit(id: &'static str, x: i32, y: i32, w: i32) -> Item {
    Item::edit(id, Rect::new(x, y, w, EDIT_H), "", true)
}

/// A label above its edit field: the label's baseline row, then the field 16 px under it.
fn field(
    label_id: &'static str,
    id: &'static str,
    x: i32,
    y: i32,
    w: i32,
    text: &str,
) -> [Item; 2] {
    [
        Item::label_at(label_id, x, y, w, text),
        edit(id, x, y + 16, w),
    ]
}

pub(crate) fn updown(id: &'static str, x: i32, y: i32, min: i32, max: i32) -> Item {
    updown_w(id, x, y, updown::WIDTH, min, max)
}

/// An up-down `w` px wide, for a field narrower than [`updown::WIDTH`] beside its label.
pub(crate) fn updown_w(id: &'static str, x: i32, y: i32, w: i32, min: i32, max: i32) -> Item {
    Item::new(
        id,
        Rect::new(x, y, w, updown::HEIGHT),
        Control::UpDown(UpDown::new(min, min, max)),
    )
}

/// A label and the up-down it names, the field 4 px above the label's row so they line up on their text.
pub(crate) fn spin(
    label_id: &'static str,
    id: &'static str,
    x: i32,
    y: i32,
    w: i32,
    text: &str,
    range: (i32, i32),
) -> [Item; 2] {
    [
        Item::label_at(label_id, x, y, w, text),
        updown(id, x + w + 4, y - 4, range.0, range.1),
    ]
}

fn combo(id: &'static str, x: i32, y: i32, w: i32, items: &[String], rows: usize) -> Item {
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    Item::combo(id, x, y, w, &refs, rows)
}

pub(crate) fn choice(id: &'static str, x: i32, y: i32, w: i32, choices: &Choices) -> Item {
    combo_of(id, x, y, w, choices)
}

/// A combo with a row for each of `rows`, labelled in the language in force.
pub(crate) fn combo_of<T>(id: &'static str, x: i32, y: i32, w: i32, rows: &[(T, Label)]) -> Item {
    let texts: Vec<String> = rows.iter().map(|r| (r.1)()).collect();
    let labels: Vec<&str> = texts.iter().map(String::as_str).collect();
    Item::combo(id, x, y, w, &labels, rows.len())
}

/// Grey each row of combo `id`, built from `choices`, whose value is in neither `offered` nor
/// `always`.
pub(crate) fn grey_choices(
    page: &mut Form,
    id: &str,
    choices: &Choices,
    offered: &[&str],
    always: &[&str],
) {
    if let Some(Control::Combo(c)) = page.item_mut(id).map(|i| &mut i.control) {
        for (item, (value, _)) in c.items.iter_mut().zip(choices) {
            item.greyed = !offered.contains(value) && !always.contains(value);
        }
    }
}

pub(crate) fn group(a: Area, id: &'static str, y: i32, h: i32, title: &str) -> Item {
    Item::group(id, Rect::new(X, y, a.w, h), title)
}

pub(crate) fn button(id: &'static str, x: i32, y: i32, text: &str) -> Item {
    Item::button(id, Rect::new(x, y, BUTTON_W, BUTTON_H), text, true, false)
}

pub(crate) fn radio(id: &'static str, group: &'static str, x: i32, y: i32, text: &str) -> Item {
    Item::radio(id, x, y, text, group)
}

/// A label and the hours-and-minutes field it names, the field 4 px above the label's row.
fn time(label_id: &'static str, id: &'static str, x: i32, y: i32, w: i32, text: &str) -> [Item; 2] {
    [
        Item::label_at(label_id, x, y, w, text),
        time_edit(id, x + w + 4, y - 4, 70),
    ]
}

/// An hours and minutes field `w` wide at (`x`, `y`).
pub fn time_edit(id: &'static str, x: i32, y: i32, w: i32) -> Item {
    Item::new(
        id,
        Rect::new(x, y, w, EDIT_H),
        Control::Time(TimeField::hm(0, 0, false)),
    )
}

/// A trackbar `name` between 44 px `ends` labels on row `y`, across a column from `x` ([`GX`] in a
/// group, [`X`] on the page) to as far in from the right, growing up to [`TRACK_MAX`]; its value
/// sits right-aligned `value_dy` above. Returns the value, left label, trackbar and right label.
/// Without a name, the caller puts the trackbar right after the caption that names it.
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
    // At `Area::MIN` the bar stops 50 px short of the column's right, where the 44 px right label starts 6 px later.
    let w = a.track(Area::MIN.right() - (x - X) - 50 - track_x);
    let track = Rect::new(track_x, y - 6, w, trackbar::HEIGHT);
    let right = track.right() + 6;
    let mut bar = Item::new(track_id, track, Control::TrackBar(bar)).valued_by(value_id);
    bar.name = name.map(str::to_owned);
    [
        Item::value_at(value_id, right + 44 - 80, y - value_dy, 80, ""),
        Item::label_at(left_id, x, y, 44, ends.0),
        bar,
        Item::label_at(right_id, right, y, 44, ends.1),
    ]
}

#[cfg(test)]
mod tests;
