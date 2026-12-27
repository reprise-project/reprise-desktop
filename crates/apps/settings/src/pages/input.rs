//! Keyboard, Shortcuts, Mouse, Touchpad, Cursor, Text and Keys and Pointer and Alerts.

use super::{
    Area, BOUNCE_DELAY, CURSOR_FIXED_ROWS, CURSOR_PREVIEW, DOUBLE_CLICK, GX, KB_ADD, KB_CAPS,
    KB_COMPOSE, KB_DOWN, KB_LATIN_NOTE, KB_LAYOUTS, KB_MODEL, KB_OPTIONS_NOTE, KB_REMOVE,
    KB_SWITCH_NOTE, KB_UP, MK_ACCEL, MK_SPEED, POINTER_SPEED, SC_ADD, SC_EDIT, SC_OVERLAY_MS,
    SC_REMOVE, SCROLL_SPEED, SLOW_DELAY, X, button, choice, edit, ends_track, group, shortcuts,
    spin, theme_combo, updown,
};
use crate::model::{
    ATTENTION_FLASH_MAX, CAPS_LOCK, CLICK_METHODS, COMPOSE_KEY, CURSOR_SIZES, GESTURE_FINGERS,
    TEXT_SIZES, VISUAL_BELLS,
};
use reprisefs::xkb::{MAX_LAYOUTS, Model};
use reprisekit::art::icons::{self, Icon};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::combo::{COMBO_H, Combo, ListItem};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::listbox::ListBox;
use reprisekit::keycap::shown_chord;
use reprisekit::pointer::{Click, DoubleClick};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::theme::TextUnits;
use reprisekit::trackbar::{self, TrackBar};
use reprisekit::{kit_tr, tr};

const LAYOUTS_Y: i32 = 62;

const BUTTON_PITCH: i32 = BUTTON_H + 4;
/// How far Move Down and [`KB_LATIN_NOTE`] push the rows under them.
const BUTTON_ROW: i32 = BUTTON_PITCH + LINE_H;
const NUM_LOCK_ROW: i32 = 22;

fn layouts(a: Area) -> Rect {
    Rect::new(
        GX + 84,
        LAYOUTS_Y,
        a.gw() - 84 - BUTTON_W - 6,
        MAX_LAYOUTS as i32 * reprisekit::controls::listbox::ROW_H + 4,
    )
}

pub fn keyboard(a: Area, models: &[Model]) -> Form {
    let mut items = vec![group(
        a,
        "keyboard_group",
        44,
        210 + NUM_LOCK_ROW + HINT_ROW + BUTTON_ROW,
        &tr!("pages-input-keyboard"),
    )];
    items.push(Item::label_at(
        "layouts_label",
        GX,
        LAYOUTS_Y + 4,
        80,
        &tr!("label-keyboard-kb_layouts"),
    ));
    items.push(Item::new(
        KB_LAYOUTS,
        layouts(a),
        Control::ListBox { list: ListBox::default(), icons: Vec::new() },
    ));
    let bx = a.gright() - BUTTON_W;
    items.push(button(KB_ADD, bx, LAYOUTS_Y, &tr!("label-keyboard-kb_add")));
    items.push(button(KB_REMOVE, bx, LAYOUTS_Y + BUTTON_PITCH, &tr!("label-keyboard-kb_remove")));
    items.push(button(KB_UP, bx, LAYOUTS_Y + 2 * BUTTON_PITCH, &tr!("label-keyboard-kb_up")));
    items.push(button(KB_DOWN, bx, LAYOUTS_Y + 3 * BUTTON_PITCH, &tr!("label-keyboard-kb_down")));
    let list = layouts(a);
    items.push(Item::label_at(KB_SWITCH_NOTE, list.x, list.bottom() + 5, list.width, ""));
    let below = LAYOUTS_Y + 3 * BUTTON_PITCH + BUTTON_H + 1;
    items.push(
        Item::new(KB_LATIN_NOTE, Rect::new(GX, below, a.gw(), LINE_H), Control::Lines(Vec::new()))
            .shrinks()
            .live(),
    );
    items.push(Item::check(
        "layout_per_window",
        GX + 84,
        146 + BUTTON_ROW,
        &tr!("label-keyboard-layout_per_window"),
    ));
    let (x1, x2) = (GX + 84, GX + 182 + a.dw() / 2);
    items.push(Item::label_at(
        "compose_label",
        GX,
        170 + BUTTON_ROW,
        80,
        &tr!("label-keyboard-kb_compose"),
    ));
    items.push(choice(KB_COMPOSE, x1, 166 + BUTTON_ROW, 90 + a.dw() / 2, COMPOSE_KEY.rows));
    items.push(Item::label_at(
        "caps_label",
        x2,
        170 + BUTTON_ROW,
        56,
        &tr!("label-keyboard-kb_caps"),
    ));
    items.push(choice(KB_CAPS, x2 + 60, 166 + BUTTON_ROW, a.gright() - x2 - 60, CAPS_LOCK.rows));
    items.push(Item::label_at(
        "model_label",
        GX,
        196 + BUTTON_ROW,
        80,
        &tr!("label-keyboard-kb_model"),
    ));
    let mut model = Combo::with_items(model_rows(models), 0, 8);
    model.elide = true;
    items.push(Item::new(
        KB_MODEL,
        Rect::new(x1, 192 + BUTTON_ROW, 90 + a.dw() / 2, COMBO_H),
        Control::Combo(model),
    ));
    items.push(Item::label_at(
        "options_label",
        x2,
        196 + BUTTON_ROW,
        56,
        &tr!("label-keyboard-kb_options"),
    ));
    items.push(edit("kb_options", x2 + 60, 192 + BUTTON_ROW, a.gright() - x2 - 60));
    items.push(Item::new(
        KB_OPTIONS_NOTE,
        Rect::new(GX, 218 + BUTTON_ROW, a.gw(), LINE_H),
        Control::Lines(vec![tr!("pages-input-options-hint")]),
    ));
    let y = 222 + HINT_ROW + BUTTON_ROW;
    items.extend(spin(
        "rate_label",
        "repeat_rate",
        GX,
        y,
        80,
        &tr!("label-keyboard-repeat_rate"),
        (0, repriseconf::config::REPEAT_RATE_MAX),
    ));
    items.push(Item::label_at(
        "rate_units",
        GX + 140,
        y,
        50,
        &tr!("pages-input-per-second-0-is-off"),
    ));
    items.extend(spin(
        "delay_label",
        "repeat_delay",
        GX + 196,
        y,
        40,
        &tr!("label-keyboard-repeat_delay"),
        (0, 9999),
    ));
    items.push(Item::label_at("delay_units", GX + 296, y, 20, &tr!("units-ms")));
    let y = 246 + HINT_ROW + BUTTON_ROW;
    items.push(Item::check("num_lock", GX, y, &tr!("label-keyboard-num_lock")));
    let y = y + 16 + NUM_LOCK_ROW;
    items.push(group(a, "osd_group", y, 60, &tr!("pages-input-on-screen-display")));
    items.push(Item::check("osd_caps_lock", GX, y + 18, &tr!("label-keyboard-osd_caps_lock")));
    items.push(Item::check(
        "osd_num_lock",
        GX + a.gw() / 2,
        y + 18,
        &tr!("label-keyboard-osd_num_lock"),
    ));
    items.push(Item::check("osd_layout", GX, y + 38, &tr!("label-keyboard-osd_layout")));
    let y = y + 68;
    items.push(group(a, "osk_group", y, 40, &tr!("pages-input-on-screen-keyboard")));
    items.push(Item::new(
        "osk_note",
        Rect::new(GX, y + 18, a.gw(), LINE_H),
        Control::Lines(vec![tr!("pages-input-osk-note")]),
    ));
    Form::new(items)
}

pub fn shortcuts_page(a: Area) -> Form {
    // The Shortcuts list is a `ListView` the host draws over the page; the page carries its buttons only.
    let mut items =
        vec![group(a, "shortcuts_group", 44, 404 + a.foot + a.dh, &tr!("pages-input-shortcuts"))];
    items.push(Item::check(
        "shortcut_overlay",
        GX,
        62,
        &tr!("label-shortcuts-shortcut_overlay", super_key = shown_chord("Super")),
    ));
    let (min, max) = repriseconf::config::ShortcutOverlay::DELAY_MS.into_inner();
    items.push(updown(SC_OVERLAY_MS, GX + 218, 58, min as i32, max as i32));
    items.push(Item::label_at("shortcut_overlay_ms_units", GX + 272, 62, 20, &tr!("units-ms")));
    let y = shortcuts(a).bottom() + 4;
    let r = shortcuts(a).right();
    items.push(button(
        SC_ADD,
        r - 3 * BUTTON_W - 2 * BUTTON_GAP,
        y,
        &tr!("label-shortcuts-sc_add"),
    ));
    items.push(button(SC_EDIT, r - 2 * BUTTON_W - BUTTON_GAP, y, &tr!("label-shortcuts-sc_edit")));
    items.push(button(SC_REMOVE, r - BUTTON_W, y, &tr!("label-shortcuts-sc_remove")));
    Form::new(items)
}

/// The items span 62 px from `y`. `ids` are the label, Slow, the trackbar, Fast, the speed and the
/// check; `name` is the trackbar's to a reader.
fn motion(a: Area, y: i32, ids: [&'static str; 6], name: &str) -> Vec<Item> {
    let [label_id, slow_id, track_id, fast_id, value_id, check_id] = ids;
    let mut items = vec![
        Item::label_at(label_id, GX, y, 200, &tr!("pages-input-select-a-pointer-speed"))
            .belongs_to(track_id),
    ];
    items.extend(ends_track(
        a,
        [slow_id, track_id, fast_id, value_id],
        Some(name),
        y + 21,
        21,
        (&tr!("pages-input-slow"), &tr!("pages-input-fast")),
        GX,
        TrackBar::new(POINTER_SPEED.count / 2, POINTER_SPEED.count),
    ));
    items.push(Item::check(check_id, GX, y + 49, &tr!("label-mouse-mouse_accel")));
    items
}

/// `ids` are the label, Slow, the trackbar, Fast and the percent.
fn scroll_speed(a: Area, y: i32, ids: [&'static str; 5]) -> Vec<Item> {
    let [label_id, slow_id, track_id, fast_id, value_id] = ids;
    let mut items = vec![
        Item::label_at(label_id, GX, y, 200, &tr!("pages-input-scroll-speed-2"))
            .belongs_to(track_id),
    ];
    items.extend(ends_track(
        a,
        [slow_id, track_id, fast_id, value_id],
        Some(&tr!("label-mouse-mouse_scroll_speed")),
        y + 27,
        27,
        (&tr!("pages-input-slow"), &tr!("pages-input-fast")),
        GX,
        TrackBar::new(0, SCROLL_SPEED.count),
    ));
    items
}

pub const CLICK_TEST: &str = "click_test";
const CLICK_TEST_Y: i32 = 120;
/// At 100% text; it grows with the text.
pub const CLICK_TEST_PX: i32 = 32;
const TEST_DY: i32 = 38;

/// A double click at the speed the slider shows opens or closes the folder.
#[derive(Debug, Default)]
pub struct ClickTest {
    /// Keyed by whether the press was on the folder.
    pairs: DoubleClick<bool>,
    open: bool,
    /// The side, scale and state of the folder on the page.
    shown: Option<(i32, i32, bool)>,
}

impl ClickTest {
    /// True when the press completes a double click on the folder.
    pub fn press(&mut self, on_folder: bool, at: Click) -> bool {
        let double = self.pairs.press(on_folder, at) && on_folder;
        self.open ^= double;
        double
    }

    pub fn due(&self, px: i32, scale: i32) -> bool {
        self.shown != Some((px, scale, self.open))
    }

    /// `get` gives a theme icon by name at `px`; a theme without the folder shows Reprise's own.
    /// One without a distinct open folder shows its folder holding a page.
    pub fn show(
        &mut self,
        page: &mut Form,
        px: i32,
        scale: i32,
        mut get: impl FnMut(&str) -> Option<Canvas>,
    ) {
        let icon = match get("folder") {
            Some(closed) if self.open => ["folder-open", "folder-drag-accept"]
                .into_iter()
                .filter_map(&mut get)
                .find(|open| *open != closed)
                .unwrap_or_else(|| holding_a_page(closed)),
            Some(closed) => closed,
            None => click_test_standin(self.open, px, scale),
        };
        page.set_picture(CLICK_TEST, icon);
        if let Some(it) = page.item_mut(CLICK_TEST) {
            it.name = Some(click_test_name(self.open));
        }
        self.shown = Some((px, scale, self.open));
    }
}

fn holding_a_page(folder: Canvas) -> Canvas {
    let s = folder.scale();
    let (w, h) = folder.device_size();
    let mut c = Canvas::new(w, h);
    c.pixels = folder.pixels;
    let page = icons::page((w / 2) as i32);
    c.blit_over((w / 4) as i32, 0, &page);
    c.at_scale(s)
}

fn click_test_name(open: bool) -> String {
    let state = if open { "open" } else { "closed" };
    tr!("pages-input-test-folder", state = state)
}

pub fn click_test_standin(open: bool, px: i32, s: i32) -> Canvas {
    let icon: &'static Icon = match open {
        true => &icons::FOLDER_PAGE,
        false => &icons::FOLDER_32,
    };
    icons::sized(&[icon], px * s).at_scale(s)
}

pub fn mouse(a: Area) -> Form {
    let mut items = vec![group(a, "mouse_group", 44, 200 + TEST_DY, &tr!("pages-input-mouse"))];
    items.push(Item::label_at(
        "double_click_label",
        GX,
        68,
        200,
        &tr!("pages-input-double-click-speed"),
    ));
    items.extend(ends_track(
        a,
        ["double_click_slow", "double_click_ms", "double_click_fast", "double_click_value"],
        Some(&tr!("label-mouse-double_click_ms")),
        95,
        27,
        (&tr!("pages-input-slow"), &tr!("pages-input-fast")),
        GX,
        TrackBar::new(0, DOUBLE_CLICK.count),
    ));
    let side = CLICK_TEST_PX;
    items.push(
        Item::picture(
            CLICK_TEST,
            Rect::new(GX, CLICK_TEST_Y, side, side),
            Some(click_test_standin(false, side, 1)),
        )
        .named(click_test_name(false))
        .grows(),
    );
    items.push(Item::label_at(
        "click_test_note",
        GX + side + 8,
        CLICK_TEST_Y + (side - LINE_H) / 2,
        a.gw() - side - 8,
        &tr!("pages-input-double-click-the-folder"),
    ));
    items.extend(motion(
        a,
        120 + TEST_DY,
        [
            "mouse_speed_label",
            "mouse_slow",
            "mouse_speed",
            "mouse_fast",
            "mouse_speed_value",
            "mouse_accel",
        ],
        &tr!("label-mouse-mouse_speed"),
    ));
    items.push(Item::check("mouse_middle", GX, 191 + TEST_DY, &tr!("label-mouse-mouse_middle")));
    items.push(Item::check(
        "mouse_left_handed",
        GX,
        213 + TEST_DY,
        &tr!("label-mouse-mouse_left_handed"),
    ));
    items.push(group(a, "wheel_group", 254 + TEST_DY, 106, &tr!("pages-input-wheel")));
    items.extend(scroll_speed(
        a,
        278 + TEST_DY,
        [
            "mouse_scroll_label",
            "mouse_scroll_slow",
            "mouse_scroll_speed",
            "mouse_scroll_fast",
            "mouse_scroll_value",
        ],
    ));
    items.push(Item::check("mouse_natural", GX, 330 + TEST_DY, &tr!("label-mouse-mouse_natural")));
    Form::new(items)
}

pub fn touchpad(a: Area) -> Form {
    let x2 = GX + a.gw() / 2;
    let mut items = vec![
        group(a, "touchpad_group", 44, 144, &tr!("pages-input-touchpad")),
        Item::check("touchpad_enabled", GX, 66, &tr!("label-touchpad-touchpad_enabled")),
        Item::check("gestures_enabled", x2, 66, &tr!("label-touchpad-gestures_enabled")),
        choice("gesture_fingers", x2 + 88, 62, 78, GESTURE_FINGERS)
            .named(tr!("label-touchpad-gesture_fingers")),
        Item::check("disable_with_mouse", GX, 88, &tr!("label-touchpad-disable_with_mouse")),
    ];
    items.extend(motion(
        a,
        114,
        [
            "touchpad_speed_label",
            "touchpad_slow",
            "touchpad_speed",
            "touchpad_fast",
            "touchpad_speed_value",
            "touchpad_accel",
        ],
        &tr!("label-touchpad-touchpad_speed"),
    ));
    items.push(Item::check(
        "disable_while_typing",
        x2,
        163,
        &tr!("label-touchpad-disable_while_typing"),
    ));

    items.push(group(a, "clicking_group", 194, 121, &tr!("pages-input-clicking")));
    items.push(Item::check("tap_to_click", GX, 216, &tr!("label-touchpad-tap_to_click")));
    items.push(Item::check(
        "two_finger_tap_right_click",
        GX,
        238,
        &tr!("label-touchpad-two_finger_tap_right_click"),
    ));
    items.push(Item::check("touchpad_left_handed", GX, 260, &tr!("label-mouse-mouse_left_handed")));
    items.push(
        Item::label_at("click_method_label", GX, 286, 90, &tr!("label-touchpad-click_method"))
            .belongs_to("click_method"),
    );
    items.push(choice("click_method", GX + 94, 282, 150, CLICK_METHODS));

    items.push(group(a, "touchpad_scroll_group", 321, 123, &tr!("pages-input-scrolling")));
    items.push(Item::check("two_finger_scroll", GX, 343, &tr!("label-touchpad-two_finger_scroll")));
    items.extend(scroll_speed(
        a,
        367,
        [
            "touchpad_scroll_label",
            "touchpad_scroll_slow",
            "touchpad_scroll_speed",
            "touchpad_scroll_fast",
            "touchpad_scroll_value",
        ],
    ));
    items.push(Item::check("touchpad_natural", GX, 419, &tr!("label-touchpad-touchpad_natural")));
    Form::new(items)
}

/// The host draws the pointers into `CURSOR_PREVIEW`.
pub fn cursor(a: Area, cursor_themes: &[String]) -> Form {
    Form::new(vec![
        group(a, "cursor_group", 44, 84 + HINT_ROW, &tr!("pages-input-pointer-theme")),
        Item::label_at("cursor_theme_label", GX, 66, 56, &tr!("label-cursor-cursor_theme")),
        theme_combo(
            "cursor_theme",
            (GX + 60, 62, a.combo(Area::MIN.gw() - 60)),
            CURSOR_FIXED_ROWS,
            cursor_themes,
        ),
        Item::label_at("cursor_size_label", GX, 96, 56, &tr!("label-cursor-cursor_size")),
        choice("cursor_size", GX + 60, 92, 110, CURSOR_SIZES),
        Item::label_at("cursor_note", GX, 120, a.gw(), &tr!("pages-input-pointer-restart")),
        group(
            a,
            "cursor_preview_group",
            138 + HINT_ROW,
            208 + PREVIEW_GROUP_PAD + a.dh,
            &tr!("pages-input-preview"),
        ),
        Item::new(
            CURSOR_PREVIEW,
            preview(a),
            Control::Picture { canvas: None, frame: 2, sharp: None },
        )
        .grows(),
    ])
}

const PREVIEW_GROUP_PAD: i32 = 34;

fn preview(a: Area) -> Rect {
    Rect::new(GX, 160 + HINT_ROW, a.gw(), 208 + a.dh)
}

/// Grown with the text by `u`.
pub fn preview_size(a: Area, u: TextUnits) -> (u32, u32) {
    let r = preview(a);
    (u.len(r.width - 4) as u32, u.len(r.height - 4) as u32)
}

/// Cuts the preview and its group to rows `rows` px tall, never past [`preview_size`]. Returns the
/// inside's new size.
pub fn fit_preview(page: &mut Form, a: Area, u: TextUnits, rows: u32) -> (u32, u32) {
    const FRAME: i32 = 4;
    let full = preview(a);
    let h = (u.design(rows as i32) + FRAME).min(full.height);
    if let Some(it) = page.item_mut(CURSOR_PREVIEW) {
        it.rect.height = h;
    }
    if let Some(it) = page.item_mut("cursor_preview_group") {
        it.rect.height = h + PREVIEW_GROUP_PAD;
    }
    (u.len(full.width - FRAME) as u32, u.len(h - FRAME) as u32)
}

const HINT_ROW: i32 = 18;

/// A description two models share, in any case, names the code too.
fn model_rows(models: &[Model]) -> Vec<ListItem> {
    let shown = |m: &Model| match m.description.is_empty() {
        true => m.name.clone(),
        false => m.description.clone(),
    };
    let mut models: Vec<(String, String, &Model)> = (models.iter())
        .map(|m| {
            let text = shown(m);
            (text.to_lowercase(), text, m)
        })
        .collect();
    models.sort_by(|(a, _, m), (b, _, n)| (a, &m.name).cmp(&(b, &n.name)));
    let shared = |i: usize| {
        let key = &models[i].0;
        (i > 0 && models[i - 1].0 == *key) || models.get(i + 1).is_some_and(|n| n.0 == *key)
    };
    let row = |text: String, value: &str| ListItem {
        value: Some(value.to_string()),
        ..ListItem::new(text)
    };
    let rows = (models.iter().enumerate()).map(|(i, (_, text, m))| match shared(i) {
        true => row(
            tr!("pages-input-model-with-code", model = text.as_str(), code = m.name.as_str()),
            &m.name,
        ),
        false => row(text.clone(), &m.name),
    });
    std::iter::once(row(tr!("pages-input-model-default"), "")).chain(rows).collect()
}

pub const POINTER_SIZE_NOTE: &str = "pointer_size_note";

pub fn text_and_keys(a: Area) -> Form {
    let gw = a.gw();
    let note = |id, y, text: &str| Item::label_at(id, GX, y, gw, text);
    let mut items = vec![
        Item::label_at("text_size_label", X, 48, 70, &tr!("label-text-and-keys-text_size")),
        choice("text_size", X + 74, 44, 80, TEXT_SIZES),
        Item::label_at("text_size_note", X + 162, 48, a.w - 162, &kit_tr!("text-size-restart")),
    ];
    items.push(group(a, "sticky_group", 72, 99, &tr!("pages-input-stickykeys")));
    items.push(note(
        "sticky_note",
        90,
        &tr!(
            "pages-input-shift-ctrl-alt-and-the-super",
            shift = shown_chord("Shift"),
            ctrl = shown_chord("Ctrl"),
            alt = shown_chord("Alt"),
            super_key = shown_chord("Super")
        ),
    ));
    items.push(Item::check("sticky_keys", GX, 109, &tr!("label-text-and-keys-sticky_keys")));
    items.push(Item::check("sticky_lock", GX, 131, &tr!("label-text-and-keys-sticky_lock")));
    items.push(Item::check(
        "sticky_two_keys_off",
        GX,
        153,
        &tr!("label-text-and-keys-sticky_two_keys_off"),
    ));
    items.extend(delay_group(
        a,
        175,
        ["slow_group", "slow_keys", "slow_delay_label"],
        [
            &tr!("pages-input-slowkeys"),
            &tr!("label-text-and-keys-slow_keys"),
            &tr!("label-text-and-keys-slow_keys_delay"),
        ],
        Some(("slow_note", &tr!("pages-input-a-key-counts-only-once-it"))),
        ["slow_short", "slow_keys_delay", "slow_long", "slow_delay_value"],
        TrackBar::new(0, SLOW_DELAY.count),
    ));
    items.extend(delay_group(
        a,
        289,
        ["bounce_group", "bounce_keys", "bounce_delay_label"],
        [
            &tr!("pages-input-bouncekeys"),
            &tr!("label-text-and-keys-bounce_keys"),
            &tr!("label-text-and-keys-bounce_keys_delay"),
        ],
        None,
        ["bounce_short", "bounce_keys_delay", "bounce_long", "bounce_delay_value"],
        TrackBar::new(0, BOUNCE_DELAY.count),
    ));
    items.push(group(a, "shortcuts_group", 382, 85, &tr!("pages-input-shortcuts")));
    items.push(Item::check("key_shortcuts", GX, 400, &tr!("label-text-and-keys-key_shortcuts")));
    items.push(
        Item::new(
            "shortcuts_note",
            Rect::new(GX, 417, gw - 18, 2 * LINE_H),
            Control::Lines(vec![tr!(
                "pages-input-key-aid-shortcuts",
                alt = shown_chord("Alt"),
                shift = shown_chord("Shift"),
                num_lock = shown_chord("Num Lock")
            )]),
        )
        .under_check(),
    );
    items.push(Item::check(
        "high_contrast_shortcut",
        GX,
        449,
        &tr!("label-text-and-keys-high_contrast_shortcut", keys = shown_chord("Super+Alt+H")),
    ));
    Form::new(items)
}

/// 89 px tall, 110 with a note. `ids` and `texts` are the group, check box and label; `track` are
/// the row's ids as [`ends_track`] takes them.
fn delay_group(
    a: Area,
    y: i32,
    ids: [&'static str; 3],
    texts: [&str; 3],
    note: Option<(&'static str, &str)>,
    track: [&'static str; 4],
    bar: TrackBar,
) -> Vec<Item> {
    let [group_id, check_id, label_id] = ids;
    let [title, check, label] = texts;
    let dy = if note.is_some() { 21 } else { 0 };
    let mut items = vec![group(a, group_id, y, 89 + dy, title)];
    if let Some((id, text)) = note {
        items.push(Item::label_at(id, GX, y + 18, a.gw(), text));
    }
    items.push(Item::check(check_id, GX, y + 18 + dy, check));
    items.push(Item::label_at(label_id, GX, y + 40 + dy, 200, label).belongs_to(track[1]));
    let [value, shorter, bar, longer] = ends_track(
        a,
        track,
        None,
        y + 62 + dy,
        22,
        (&tr!("pages-input-shorter"), &tr!("pages-input-longer")),
        GX,
        bar,
    );
    items.extend([bar, value, shorter, longer]);
    items
}

pub fn pointer_and_alerts(a: Area) -> Form {
    let gw = a.gw();
    let mut items = vec![
        group(a, "mouse_keys_group", 44, 120, &tr!("pages-input-mousekeys")),
        Item::check("mouse_keys", GX, 62, &tr!("label-pointer-and-alerts-mouse_keys")),
        Item::check(
            "mouse_keys_num_lock",
            GX,
            84,
            &tr!("label-pointer-and-alerts-mouse_keys_num_lock"),
        ),
    ];
    items.extend(mouse_keys_track(
        a,
        110,
        ["mk_speed_label", "mk_speed_slow", "mouse_keys_speed", "mk_speed_fast"],
        &tr!("pages-input-speed"),
        &tr!("label-pointer-and-alerts-mouse_keys_speed"),
        MK_SPEED.count,
    ));
    items.extend(mouse_keys_track(
        a,
        138,
        ["mk_accel_label", "mk_accel_slow", "mouse_keys_acceleration", "mk_accel_fast"],
        &tr!("pages-input-acceleration"),
        &tr!("label-pointer-and-alerts-mouse_keys_acceleration"),
        MK_ACCEL.count,
    ));
    items.extend([
        group(a, "locate_group", 170, 62, &tr!("pages-input-pointer-location")),
        Item::check("locate_pointer", GX, 188, &tr!("label-pointer-and-alerts-locate_pointer")),
        Item::label_at(
            "locate_note",
            GX,
            208,
            gw,
            &tr!("pages-input-rings-grow-round-the-pointer-wherever"),
        ),
        group(a, "visual_group", 238, 134, &tr!("pages-input-visual-alerts")),
        Item::label_at("visual_note", GX, 256, gw, &tr!("pages-input-for-when-the-bell-cant-be")),
        Item::label_at(
            "visual_bell_label",
            GX,
            278,
            110,
            &tr!("label-pointer-and-alerts-visual_bell"),
        ),
        choice("visual_bell", GX + 114, 274, 150, VISUAL_BELLS),
        Item::label_at(
            "visual_sound_note",
            GX,
            300,
            gw,
            &tr!("pages-input-the-sound-page-sets-whether-the"),
        ),
    ]);
    items.extend(spin(
        "attention_flash_label",
        "taskbar_attention_flash",
        GX,
        328,
        206,
        &tr!("label-pointer-and-alerts-taskbar_attention_flash"),
        (0, ATTENTION_FLASH_MAX as i32),
    ));
    items.extend([
        Item::label_at("attention_flash_units", GX + 264, 328, gw - 264, &tr!("units-seconds")),
        Item::label_at(
            "attention_flash_note",
            GX,
            350,
            gw,
            &tr!("pages-input-then-it-stays-lit-until-you"),
        ),
        Item::link_at(
            POINTER_SIZE_NOTE,
            X,
            382,
            a.w,
            &tr!(
                "pages-input-pointer-size-note",
                page = crate::registry::Page::Cursor.label().to_string()
            ),
        ),
    ]);
    Form::new(items)
}

/// `ids` are the label, Slow, the trackbar and Fast; `name` is the trackbar's to a reader.
fn mouse_keys_track(
    a: Area,
    y: i32,
    ids: [&'static str; 4],
    label: &str,
    name: &str,
    count: usize,
) -> [Item; 4] {
    let [label_id, slow_id, track_id, fast_id] = ids;
    let track = Rect::new(GX + 116, y - 6, a.track(Area::MIN.gw() - 150), trackbar::HEIGHT);
    [
        Item::label_at(label_id, GX, y, 80, label).belongs_to(track_id),
        Item::label_at(slow_id, GX + 84, y, 30, &tr!("pages-input-slow")).belongs_to(track_id),
        Item::new(track_id, track, Control::TrackBar(TrackBar::new(0, count))).named(name),
        Item::label_at(fast_id, track.right() + 4, y, 30, &tr!("pages-input-fast"))
            .belongs_to(track_id),
    ]
}
