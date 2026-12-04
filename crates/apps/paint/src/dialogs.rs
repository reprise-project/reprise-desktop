//! Attributes, Resize and Skew, Flip and Rotate, the effects, the text toolbar, About and the
//! prompts.

use super::*;
use crate::bitmap::skewed_size;
use repriseapp::asks::Answer;
use repriseapp::picture::{Effect, Filter, resize_bytes};
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::combo::Combo;
use reprisekit::controls::form::{CHECK, Control, Item};
use reprisekit::controls::msgbox;
use std::time::Instant;

/// The largest side a picture may be given, in pixels.
pub const MAX_SIDE: i32 = 16384;

const OK: &str = "ok";
const CANCEL: &str = "cancel";
const WIDTH: &str = "width";
const HEIGHT: &str = "height";
const RESIZE_H: &str = "resize-h";
const RESIZE_V: &str = "resize-v";
const SKEW_H: &str = "skew-h";
const SKEW_V: &str = "skew-v";
const RESIZE_H_UNIT: &str = "resize-h-unit";
const RESIZE_V_UNIT: &str = "resize-v-unit";
const BY_PERCENT: &str = "by-percent";
const BY_PIXELS: &str = "by-pixels";
const KEEP_RATIO: &str = "keep-ratio";
const FILTER: &str = "filter";
/// The filter Resize and Skew starts on: smooth, for photos.
const FIRST_FILTER: Filter = Filter::Bicubic;
const BRIGHTNESS: &str = "brightness";
const CONTRAST: &str = "contrast";
const RADIUS: &str = "radius";
const AMOUNT: &str = "amount";
const HUE: &str = "hue";
const FLIPS: [&str; 5] = ["flip-h", "flip-v", "rot-90", "rot-180", "rot-270"];
const FAMILY: &str = "family";
const SIZE: &str = "size";
const BOLD: &str = "bold";
const ITALIC: &str = "italic";
const UNDERLINE: &str = "underline";

pub const FONTS_CLIENT: (i32, i32) = (410, 36);

/// An effect dialog's Preview check box.
pub(crate) const PREVIEW: &str = "preview";
/// The note beside it that the picture is too large to preview.
pub(crate) const PREVIEW_OFF: &str = "preview-off";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Attributes,
    Stretch,
    Flip,
    Effect(Fx),
}

/// The effects that ask for settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fx {
    Brightness,
    Blur,
    Sharpen,
    Hue,
}

impl Fx {
    fn fields(self) -> i32 {
        match self {
            Fx::Brightness | Fx::Sharpen => 2,
            Fx::Blur | Fx::Hue => 1,
        }
    }

    /// The Preview check box's top: a row under the last field.
    fn preview_y(self) -> i32 {
        14 + 30 * self.fields()
    }
}

impl Kind {
    pub fn title(self) -> String {
        match self {
            Kind::Attributes => tr!("title-attributes"),
            Kind::Stretch => tr!("title-stretch"),
            Kind::Flip => tr!("title-flip"),
            Kind::Effect(Fx::Brightness) => tr!("title-brightness"),
            Kind::Effect(Fx::Blur) => tr!("title-blur"),
            Kind::Effect(Fx::Sharpen) => tr!("title-sharpen"),
            Kind::Effect(Fx::Hue) => tr!("title-hue"),
        }
    }

    pub fn client(self) -> (i32, i32) {
        match self {
            Kind::Attributes => (230, 80),
            Kind::Stretch => (270, 284),
            Kind::Flip => (270, 170),
            Kind::Effect(fx) => (356, (fx.preview_y() + CHECK + 9).max(SIDE_BUTTONS_H)),
        }
    }
}

fn edit(id: &'static str, x: i32, y: i32, w: i32, value: &str) -> Item {
    Item::edit(id, Rect::new(x, y, w, 20), value, true)
}

/// The height OK and Cancel take down the right edge, margins included.
const SIDE_BUTTONS_H: i32 = 8 + BUTTON_H + 6 + BUTTON_H + 8;

/// OK and Cancel down the right edge (`side`) or along the bottom (`bottom`).
fn buttons(client: (i32, i32), side: bool) -> [Item; 2] {
    let (w, h) = client;
    let (ok, cancel) = if side {
        ((w - BUTTON_W - 8, 8), (w - BUTTON_W - 8, 8 + BUTTON_H + 6))
    } else {
        (
            (w - 2 * BUTTON_W - 14, h - BUTTON_H - 8),
            (w - BUTTON_W - 8, h - BUTTON_H - 8),
        )
    };
    [
        Item::button(
            OK,
            Rect::new(ok.0, ok.1, BUTTON_W, BUTTON_H),
            &reprisekit::kit_tr!("ok"),
            true,
            true,
        ),
        Item::button(
            CANCEL,
            Rect::new(cancel.0, cancel.1, BUTTON_W, BUTTON_H),
            &reprisekit::kit_tr!("cancel"),
            true,
            false,
        ),
    ]
}

pub fn attributes_form(w: i32, h: i32) -> Form {
    let mut items = vec![
        Item::label_at("width-label", 10, 15, 56, &tr!("attr-width")),
        edit(WIDTH, 68, 12, 60, &w.to_string()),
        Item::label_at("height-label", 10, 45, 56, &tr!("attr-height")),
        edit(HEIGHT, 68, 42, 60, &h.to_string()),
    ];
    items.extend(buttons(Kind::Attributes.client(), true));
    Form::new(items)
}

pub fn stretch_form() -> Form {
    let rows = |y: i32, ids: [&'static str; 6], labels: [String; 2], value: &str, unit: &str| {
        [
            Item::label_at(ids[2], 22, y + 3, 84, &labels[0]),
            edit(ids[0], 110, y, 50, value),
            Item::label_at(ids[4], 166, y + 3, 80, unit),
            Item::label_at(ids[3], 22, y + 31, 84, &labels[1]),
            edit(ids[1], 110, y + 28, 50, value),
            Item::label_at(ids[5], 166, y + 31, 80, unit),
        ]
    };
    let mut items = vec![
        Item::group("resize", Rect::new(8, 6, 254, 152), &tr!("stretch-resize")),
        Item::label_at("by-label", 22, 27, 40, &tr!("stretch-by")),
        Item::radio(BY_PERCENT, 64, 26, &tr!("stretch-by-percentage"), "by").checked(true),
        Item::radio(BY_PIXELS, 164, 26, &tr!("stretch-by-pixels"), "by"),
    ];
    items.extend(rows(
        50,
        [
            RESIZE_H,
            RESIZE_V,
            "resize-h-label",
            "resize-v-label",
            RESIZE_H_UNIT,
            RESIZE_V_UNIT,
        ],
        [tr!("stretch-horizontal"), tr!("stretch-vertical")],
        "100",
        &tr!("stretch-percent"),
    ));
    items.push(Item::check(KEEP_RATIO, 22, 106, &tr!("stretch-keep-ratio")).checked(true));
    let filters = Filter::ALL.map(|f| match f {
        Filter::Nearest => tr!("filter-nearest"),
        Filter::Bilinear => tr!("filter-bilinear"),
        Filter::Bicubic => tr!("filter-bicubic"),
        Filter::Lanczos3 => tr!("filter-lanczos"),
    });
    let filters = filters.each_ref().map(String::as_str);
    items.push(Item::label_at(
        "filter-label",
        22,
        131,
        84,
        &tr!("stretch-filter"),
    ));
    let first = Filter::ALL.iter().position(|f| *f == FIRST_FILTER);
    items.push(Item::new(
        FILTER,
        Rect::new(110, 128, 136, reprisekit::controls::combo::COMBO_H),
        Control::Combo(Combo::new(&filters, first.unwrap_or(0), filters.len())),
    ));
    items.push(Item::group(
        "skew",
        Rect::new(8, 166, 254, 80),
        &tr!("stretch-skew"),
    ));
    items.extend(rows(
        186,
        [SKEW_H, SKEW_V, "skew-h-label", "skew-v-label", "", ""],
        [tr!("stretch-skew-horizontal"), tr!("stretch-skew-vertical")],
        "0",
        &tr!("stretch-degrees"),
    ));
    items.extend(buttons(Kind::Stretch.client(), false));
    Form::new(items)
}

/// `side` scaled by `num / den`, rounded, at least 1.
/// The largest percentage Resize takes.
const MOST_PERCENT: i32 = 500;
/// The largest number a Resize field is read as, so [`scaled`] cannot overflow.
const MOST_TYPED: i64 = MAX_SIDE as i64 * MOST_PERCENT as i64;

fn scaled(side: i64, num: i64, den: i64) -> i64 {
    ((side * num + den / 2) / den.max(1)).max(1)
}

/// Resize's fields after field `id` changed, for a `w` x `h` picture. By converts both fields to
/// its unit; with Maintain aspect ratio on, the side not typed follows the one typed (Vertical
/// follows Horizontal when the box is ticked).
pub(crate) fn stretch_follow(f: &mut Form, id: &str, (w, h): (i32, i32)) {
    let (w, h) = (i64::from(w.max(1)), i64::from(h.max(1)));
    let pixels = f.checked(BY_PIXELS) == Some(true);
    let value = |f: &Form, id: &str| {
        let n = f.edit_text(id).trim().parse::<i64>().ok();
        n.filter(|&n| n > 0).map(|n| n.min(MOST_TYPED))
    };
    match id {
        BY_PERCENT | BY_PIXELS => {
            for (field, side) in [(RESIZE_H, w), (RESIZE_V, h)] {
                let now = match (pixels, value(f, field)) {
                    (true, Some(pct)) => scaled(side, pct, 100),
                    (false, Some(px)) => scaled(px, 100, side).min(MOST_PERCENT.into()),
                    (true, None) => side,
                    (false, None) => 100,
                };
                f.show_edit_text(field, &now.to_string());
            }
            let unit = match pixels {
                true => tr!("stretch-pixels"),
                false => tr!("stretch-percent"),
            };
            f.set_text(RESIZE_H_UNIT, &unit);
            f.set_text(RESIZE_V_UNIT, &unit);
        }
        KEEP_RATIO | RESIZE_H | RESIZE_V if f.checked(KEEP_RATIO) == Some(true) => {
            let (from, to, (a, b)) = match id {
                RESIZE_V => (RESIZE_V, RESIZE_H, (w, h)),
                _ => (RESIZE_H, RESIZE_V, (h, w)),
            };
            if let Some(n) = value(f, from) {
                let follows = match pixels {
                    true => scaled(n, a, b),
                    false => n,
                };
                f.show_edit_text(to, &follows.to_string());
            }
        }
        _ => {}
    }
}

pub fn flip_form() -> Form {
    let labels = [
        tr!("flip-horizontal"),
        tr!("flip-vertical"),
        tr!("rotate-90"),
        tr!("rotate-180"),
        tr!("rotate-270"),
    ];
    let mut items = vec![Item::group(
        "flips",
        Rect::new(8, 6, 254, 124),
        &tr!("flip-group"),
    )];
    for (i, (id, label)) in FLIPS.iter().zip(labels).enumerate() {
        items.push(Item::radio(id, 22, 26 + 20 * i as i32, &label, "flip").checked(i == 0));
    }
    items.extend(buttons(Kind::Flip.client(), false));
    Form::new(items)
}

/// The values an effect's fields take, and the unit [`effect_form`] names them in.
const PERCENT: (i32, i32) = (-100, 100);
const RADIUS_RANGE: (i32, i32) = (1, 100);
const AMOUNT_RANGE: (i32, i32) = (0, 500);
const DEGREES: (i32, i32) = (-360, 360);

/// An effect field: its id, label, first value, unit and range.
type Field = (&'static str, String, i32, &'static str, (i32, i32));

/// An effect's fields, one row each with its range and unit, then the Preview check box, with OK
/// and Cancel down the right edge.
pub fn effect_form(fx: Fx) -> Form {
    let fields: Vec<Field> = match fx {
        Fx::Brightness => vec![
            (BRIGHTNESS, tr!("effect-brightness"), 0, "percent", PERCENT),
            (CONTRAST, tr!("effect-contrast"), 0, "percent", PERCENT),
        ],
        Fx::Blur => vec![(RADIUS, tr!("effect-radius"), 2, "pixels", RADIUS_RANGE)],
        Fx::Sharpen => vec![
            (RADIUS, tr!("effect-radius"), 2, "pixels", RADIUS_RANGE),
            (AMOUNT, tr!("effect-amount"), 100, "percent", AMOUNT_RANGE),
        ],
        Fx::Hue => vec![(HUE, tr!("effect-hue"), 0, "degrees", DEGREES)],
    };
    let mut items = Vec::new();
    for (i, (id, label, value, unit, (lo, hi))) in fields.into_iter().enumerate() {
        let y = 12 + 30 * i as i32;
        let range = tr!("effect-range", unit = unit, lo = lo, hi = hi);
        items.push(Item::label_at("", 10, y + 3, 70, &label));
        items.push(edit(id, 84, y, 50, &value.to_string()));
        items.push(Item::label_at("", 140, y + 3, 128, &range));
    }
    let y = fx.preview_y();
    items.push(Item::check(PREVIEW, 10, y, &tr!("effect-preview")).checked(true));
    items.push(Item::label_at(PREVIEW_OFF, 96, y, 172, ""));
    items.extend(buttons(Kind::Effect(fx).client(), true));
    Form::new(items)
}

/// What a dialog's OK does to the picture.
enum Change {
    Picture(Bitmap),
    Effect(Effect),
    /// Worked out on the effects worker, as an effect is.
    Stretch(effects::Work),
}

/// A whole number in `lo..=hi`, else the message asking for one.
fn ranged(f: &Form, id: &str, (lo, hi): (i32, i32)) -> Result<i32, String> {
    number(f, id, lo, hi).ok_or_else(|| tr!("bad-number", lo = lo, hi = hi))
}

/// The effect an effect dialog's fields ask for.
fn effect(fx: Fx, f: &Form) -> Result<Effect, String> {
    Ok(match fx {
        Fx::Brightness => Effect::BrightnessContrast {
            brightness: ranged(f, BRIGHTNESS, PERCENT)?,
            contrast: ranged(f, CONTRAST, PERCENT)?,
        },
        Fx::Blur => Effect::Blur {
            radius: ranged(f, RADIUS, RADIUS_RANGE)? as u32,
        },
        Fx::Sharpen => Effect::Sharpen {
            radius: ranged(f, RADIUS, RADIUS_RANGE)? as u32,
            amount: ranged(f, AMOUNT, AMOUNT_RANGE)? as u32,
        },
        Fx::Hue => Effect::HueShift {
            degrees: ranged(f, HUE, DEGREES)?,
        },
    })
}

pub fn fonts_form(families: &[String], font: &textbox::Font) -> Form {
    let names: Vec<&str> = families.iter().map(String::as_str).collect();
    let at = families.iter().position(|f| *f == font.family).unwrap_or(0);
    let sizes: Vec<String> = textbox::SIZES.iter().map(u32::to_string).collect();
    let sizes: Vec<&str> = sizes.iter().map(String::as_str).collect();
    let size_at = textbox::SIZES
        .iter()
        .position(|&s| s == font.px)
        .unwrap_or(0);
    Form::new(vec![
        Item::new(
            FAMILY,
            Rect::new(8, 7, 160, reprisekit::controls::combo::COMBO_H),
            Control::Combo(Combo::new(&names, at, 12)),
        ),
        Item::new(
            SIZE,
            Rect::new(174, 7, 48, reprisekit::controls::combo::COMBO_H),
            Control::Combo(Combo::new(&sizes, size_at, 12)),
        ),
        Item::check(BOLD, 230, 10, &tr!("fonts-bold")).checked(font.bold),
        Item::check(ITALIC, 280, 10, &tr!("fonts-italic")).checked(font.italic),
        Item::check(UNDERLINE, 334, 10, &tr!("fonts-underline")).checked(font.underline),
    ])
}

/// A whole number in `lo..=hi`.
fn number(f: &Form, id: &str, lo: i32, hi: i32) -> Option<i32> {
    f.edit_text(id)
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|n| (lo..=hi).contains(n))
}

impl Paint {
    pub(crate) fn error(&mut self, text: String) {
        let b = MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text,
                icon: self.warn_icon.clone(),
                buttons: vec![reprisekit::kit_tr!("ok")],
                default: 0,
                min_text_h: None,
                min_w: 0,
                max_w: repriseapp::dialog_max_w(),
            },
        )
        .sounding(repriseapp::sound::Event::Warning);
        self.prompt.ask(b, Prompt::Error);
    }

    pub(crate) fn ask(&mut self, text: String, buttons: Vec<String>, default: usize, then: Prompt) {
        let b = MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text,
                icon: self.warn_icon.clone(),
                buttons,
                default,
                min_text_h: None,
                min_w: 0,
                max_w: repriseapp::dialog_max_w(),
            },
        )
        .sounding(repriseapp::sound::Event::Warning);
        self.prompt.ask(b, then);
    }

    pub(crate) fn prompt_event(&mut self, win: WinId, ev: Event) -> Reply {
        match (self.prompt).event(win, &ev, &self.dialog_text, &self.forms) {
            Answer::Closed(what, answer) => self.answered(what, answer),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    pub(crate) fn open_dialog(&mut self, kind: Kind) {
        self.commit_text();
        if let Kind::Effect(_) = kind {
            self.doc.settle();
        } else {
            self.doc.finish();
        }
        let f = match kind {
            Kind::Attributes => attributes_form(self.doc.img.w, self.doc.img.h),
            Kind::Stretch => stretch_form(),
            Kind::Flip => flip_form(),
            Kind::Effect(fx) => effect_form(fx),
        };
        let first = match kind {
            Kind::Effect(fx) => effect(fx, &f).ok(),
            _ => None,
        };
        self.dialog = Some((kind, f));
        if let Some(e) = first
            && self.previews(e)
        {
            self.preview_effect(e);
        }
    }

    /// The effect an open effect dialog's fields hold, `None` while one holds no valid value.
    pub(crate) fn dialog_effect(&self) -> Option<Effect> {
        match &self.dialog {
            Some((Kind::Effect(fx), f)) => effect(*fx, f).ok(),
            _ => None,
        }
    }

    /// Closes the dialog; an effect's preview is taken back.
    pub(crate) fn close_dialog(&mut self) {
        if let Some((Kind::Effect(_), _)) = self.dialog.take() {
            self.take_back_effect();
        }
    }

    pub(crate) fn dialog_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::CloseRequest {
            self.close_dialog();
            return Reply::redraw_all();
        }
        let Some((kind, f)) = &mut self.dialog else {
            return Reply::none();
        };
        let kind = *kind;
        if ev == Event::Tick {
            let e = self.dialog_effect();
            return Reply {
                tick: self.effect_tick(e, Instant::now()),
                ..Reply::none()
            };
        }
        match repriseapp::keys::form_input(f, &ev, ctx) {
            Some(form::Event::Cancel | form::Event::Pressed(CANCEL)) => {
                self.close_dialog();
                Reply::redraw_all()
            }
            Some(form::Event::Default | form::Event::Pressed(OK)) => {
                if self.apply(kind) {
                    self.dialog = None;
                    self.hold_scroll(ctx);
                }
                Reply::redraw_all()
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(form::Event::Changed(id)) if kind == Kind::Stretch => {
                stretch_follow(f, id, (self.doc.img.w, self.doc.img.h));
                Reply::redraw()
            }
            Some(form::Event::Changed(_)) if matches!(kind, Kind::Effect(_)) => {
                let e = self.dialog_effect();
                Reply {
                    tick: self.effect_changed(e, Instant::now()),
                    ..Reply::redraw_all()
                }
            }
            Some(_) => Reply::redraw(),
        }
    }

    /// The dialog's OK: the picture changed as one step, with a paste that landed while the
    /// dialog was up laid down first. False when a field is out of range, the result would pass
    /// [`MAX_SIDE`] or memory, or an effect or a resize keeps the dialog up until its worker
    /// lands.
    fn apply(&mut self, kind: Kind) -> bool {
        if !matches!(kind, Kind::Effect(_)) {
            self.doc.finish();
        }
        let Some((_, f)) = &self.dialog else {
            return false;
        };
        let img = &self.doc.img;
        let bad_size = |max: i32| tr!("bad-size", max = max);
        let out = match kind {
            Kind::Attributes => {
                match (
                    number(f, WIDTH, 1, MAX_SIDE),
                    number(f, HEIGHT, 1, MAX_SIDE),
                ) {
                    (Some(w), Some(h)) => {
                        Ok(Change::Picture(img.with_size(w, h, self.doc.secondary)))
                    }
                    _ => Err(bad_size(MAX_SIDE)),
                }
            }
            Kind::Stretch => {
                let pixels = f.checked(BY_PIXELS) == Some(true);
                let most = if pixels { MAX_SIDE } else { MOST_PERCENT };
                let fields = (
                    number(f, RESIZE_H, 1, most),
                    number(f, RESIZE_V, 1, most),
                    number(f, SKEW_H, -89, 89),
                    number(f, SKEW_V, -89, 89),
                );
                match fields {
                    (Some(rh), Some(rv), Some(sh), Some(sv)) => {
                        let side = |n: i32, typed: i32| match pixels {
                            true => typed,
                            false => {
                                scaled(n.into(), typed.into(), 100).min(MAX_SIDE.into()) as i32
                            }
                        };
                        let (w, h) = (side(img.w, rh), side(img.h, rv));
                        let filter = Filter::ALL[f.combo_selected(FILTER).unwrap_or(0)];
                        let (grown_w, grown_h) = skewed_size(w, h, sh, sv);
                        let sides = |w: i32, h: i32| (w as u32, h as u32);
                        let px = |w: i64, h: i64| w as u64 * h as u64;
                        // Beside the resize's own: the worker's copy and RGBA of the picture,
                        // the resized picture and the skewed one.
                        let bytes = resize_bytes(sides(img.w, img.h), sides(w, h), filter)
                            + 8 * px(img.w.into(), img.h.into())
                            + 4 * px(w.into(), h.into())
                            + 4 * px(grown_w, grown_h);
                        if grown_w > MAX_SIDE.into() || grown_h > MAX_SIDE.into() {
                            Err(tr!("too-large", max = MAX_SIDE))
                        } else if bytes > effects::MEMORY_CAP {
                            Err(tr!("resize-too-large"))
                        } else {
                            Ok(Change::Stretch(effects::Work::Stretch {
                                size: (w, h),
                                filter,
                                skew: (sh, sv),
                                bg: self.doc.secondary,
                            }))
                        }
                    }
                    _ => Err(bad_size(most)),
                }
            }
            Kind::Flip => {
                let pick = FLIPS.iter().position(|id| f.checked(id) == Some(true));
                Ok(Change::Picture(match pick {
                    Some(1) => img.flipped_v(),
                    Some(2) => img.rotated(1),
                    Some(3) => img.rotated(2),
                    Some(4) => img.rotated(3),
                    _ => img.flipped_h(),
                }))
            }
            Kind::Effect(fx) => effect(fx, f).map(Change::Effect),
        };
        match out {
            Ok(Change::Picture(img)) => {
                self.doc.replace(img);
                true
            }
            Ok(Change::Effect(e)) => {
                self.keep_effect(e);
                false
            }
            Ok(Change::Stretch(work)) => {
                self.keep_stretch(work);
                false
            }
            Err(text) => {
                self.error(text);
                false
            }
        }
    }

    pub(crate) fn open_fonts(&mut self) {
        if self.families.is_empty() {
            self.families = reprisekit::text::families();
        }
        if !self.families.contains(&self.text.font.family)
            && let Some(first) = self.families.first()
        {
            self.text.font.family = first.clone();
        }
        self.fonts = Some(fonts_form(&self.families, &self.text.font));
    }

    pub(crate) fn fonts_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::CloseRequest {
            self.fonts = None;
            self.fonts_closed = true;
            return Reply::redraw_all();
        }
        let Some(f) = &mut self.fonts else {
            return Reply::none();
        };
        match repriseapp::keys::form_input(f, &ev, ctx) {
            Some(form::Event::Changed(_)) => {
                if let Some(i) = f.combo_selected(FAMILY)
                    && let Some(name) = self.families.get(i)
                {
                    self.text.font.family = name.clone();
                }
                if let Some(i) = f.combo_selected(SIZE) {
                    self.text.font.px = textbox::SIZES[i];
                }
                self.text.font.bold = f.checked(BOLD) == Some(true);
                self.text.font.italic = f.checked(ITALIC) == Some(true);
                self.text.font.underline = f.checked(UNDERLINE) == Some(true);
                Reply {
                    redraw: true,
                    redraw_wins: vec![MAIN],
                    ..Reply::none()
                }
            }
            Some(form::Event::None) | None => Reply::none(),
            Some(_) => Reply::redraw(),
        }
    }

    pub(crate) fn about_event(&mut self, ev: Event) -> Reply {
        match oneshot::event(&ev, &self.dialog_text, &self.forms, || self.about_form()) {
            oneshot::Step::Closed
            | oneshot::Step::Out(
                form::Event::Cancel | form::Event::Default | form::Event::Pressed(aboutbox::OK),
            ) => {
                self.about = false;
                Reply::redraw_all()
            }
            oneshot::Step::Redraw => Reply::redraw(),
            oneshot::Step::Out(form::Event::None) | oneshot::Step::None => Reply::none(),
            oneshot::Step::Out(_) => Reply::redraw(),
        }
    }
}
