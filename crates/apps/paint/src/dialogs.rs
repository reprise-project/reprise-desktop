//! Paint's dialogs, the text toolbar and the prompts.

use super::*;
use crate::bitmap::skewed_size;
use repriseapp::asks::Answer;
use repriseapp::picture::{Effect, resize_bytes};
use repriseapp::resizeform::{self, number};
use repriseapp::{BTN_LEFT, KeyInput, PointerInput};
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::combo::{self, Combo};
use reprisekit::controls::form::{CHECK, Control, Item, Part};
use reprisekit::controls::msgbox;
use reprisekit::textedit::{TextEdit, keysym};
use std::time::Instant;

pub const MAX_SIDE: i32 = resizeform::MAX_SIDE;

const OK: &str = "ok";
const CANCEL: &str = "cancel";
const WIDTH: &str = "width";
const HEIGHT: &str = "height";
const SKEW_H: &str = "skew-h";
const SKEW_V: &str = "skew-v";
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
const OPAQUE: &str = "opaque";

pub const FONTS_CLIENT: (i32, i32) = (556, 36);

pub(crate) const PREVIEW: &str = "preview";
/// The note beside it that the picture is too large to preview.
pub(crate) const PREVIEW_OFF: &str = "preview-off";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Attributes,
    Stretch,
    Flip,
    Effect(Fx),
    Scan,
}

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

    /// A row under the last field.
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
            Kind::Scan => tr!("title-scan"),
        }
    }

    pub fn client(self) -> (i32, i32) {
        match self {
            Kind::Attributes => (230, 80),
            Kind::Stretch => (270, 284),
            Kind::Flip => (270, 170),
            Kind::Effect(fx) => (356, (fx.preview_y() + CHECK + 9).max(SIDE_BUTTONS_H)),
            Kind::Scan => scan::CLIENT,
        }
    }
}

fn edit(id: &'static str, x: i32, y: i32, w: i32, value: &str) -> Item {
    Item::edit(id, Rect::new(x, y, w, 20), value, true)
}

/// OK and Cancel down the right edge, margins included.
const SIDE_BUTTONS_H: i32 = 8 + BUTTON_H + 6 + BUTTON_H + 8;

/// Down the right edge (`side`) or along the bottom.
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
    let mut items = resizeform::items();
    items.push(Item::group(
        "skew",
        Rect::new(8, 166, 254, 80),
        &tr!("stretch-skew"),
    ));
    items.extend(resizeform::rows(
        186,
        [SKEW_H, SKEW_V, "skew-h-label", "skew-v-label", "", ""],
        [tr!("stretch-skew-horizontal"), tr!("stretch-skew-vertical")],
        "0",
        &tr!("stretch-degrees"),
    ));
    items.extend(buttons(Kind::Stretch.client(), false));
    Form::new(items)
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

/// An effect field's range; [`effect_form`] names the unit.
const PERCENT: (i32, i32) = (-100, 100);
const RADIUS_RANGE: (i32, i32) = (1, 100);
const AMOUNT_RANGE: (i32, i32) = (0, 500);
const DEGREES: (i32, i32) = (-360, 360);
const SKEW_RANGE: (i32, i32) = (-89, 89);

/// Id, label, first value, unit and range.
type Field = (&'static str, String, i32, &'static str, (i32, i32));

/// One row a field, then the Preview check box; OK and Cancel down the right edge.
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
    /// Runs on the effects worker.
    Stretch(effects::Work),
}

/// What the box says, and the field to type in again.
struct Refused {
    text: String,
    field: Option<&'static str>,
}

impl From<String> for Refused {
    fn from(text: String) -> Refused {
        Refused { text, field: None }
    }
}

/// `text` is what the refusal says.
fn whole(
    f: &Form,
    id: &'static str,
    (lo, hi): (i32, i32),
    text: impl FnOnce() -> String,
) -> Result<i32, Refused> {
    number(f, id, lo, hi).ok_or_else(|| Refused {
        text: text(),
        field: Some(id),
    })
}

fn ranged(f: &Form, id: &'static str, (lo, hi): (i32, i32)) -> Result<i32, Refused> {
    whole(f, id, (lo, hi), || tr!("bad-number", lo = lo, hi = hi))
}

fn effect(fx: Fx, f: &Form) -> Result<Effect, Refused> {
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
    let mut size = Combo::new(&sizes, size_at, 12);
    size.edit = Some(TextEdit::new(font.px.to_string(), true));
    let mut family = Combo::new(&names, at, 12);
    family.elide = true;
    let mut opaque = Item::check(OPAQUE, 414, 10, &tr!("fonts-opaque")).checked(font.opaque);
    opaque.rect.width = FONTS_CLIENT.0 - 8 - opaque.rect.x;
    Form::new(vec![
        Item::new(
            FAMILY,
            Rect::new(8, 7, 160, reprisekit::controls::combo::COMBO_H),
            Control::Combo(family),
        )
        .named(tr!("fonts-family")),
        Item::new(
            SIZE,
            Rect::new(174, 7, 48, reprisekit::controls::combo::COMBO_H),
            Control::Combo(size),
        )
        .named(tr!("fonts-size")),
        Item::check(BOLD, 230, 10, &tr!("fonts-bold")).checked(font.bold),
        Item::check(ITALIC, 280, 10, &tr!("fonts-italic")).checked(font.italic),
        Item::check(UNDERLINE, 334, 10, &tr!("fonts-underline")).checked(font.underline),
        opaque,
    ])
}

fn size_edit(f: &mut Form) -> Option<&mut TextEdit> {
    match f.item_mut(SIZE).map(|i| &mut i.control) {
        Some(Control::Combo(c)) => c.edit.as_mut(),
        _ => None,
    }
}

/// Capped at [`textbox::MAX_SIZE`]; None for a size the text cannot take.
fn typed_size(f: &mut Form) -> Option<u32> {
    let px: u32 = size_edit(f)?.text().trim().parse().ok()?;
    (px > 0).then_some(px.min(textbox::MAX_SIZE))
}

/// No field is picked, and Size shows `px`, selected so that typing there replaces it.
fn leave_fonts(f: &mut Form, px: u32) {
    f.set_focus(None);
    if let Some(edit) = size_edit(f) {
        edit.set_selected(px.to_string());
    }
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
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning);
        self.prompt.ask(b, Prompt::Error);
    }

    pub(crate) fn ask(&mut self, text: String, buttons: Vec<String>, default: usize, then: Prompt) {
        let b = self.question(text, buttons, default);
        self.prompt.ask(b, then);
    }

    pub(crate) fn question(&self, text: String, buttons: Vec<String>, default: usize) -> MsgBox {
        MsgBox::new(
            tr!("name"),
            msgbox::Fields {
                text,
                icon: self.warn_icon.clone(),
                buttons,
                default,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        )
        .sounding(repriseapp::sound::Event::Warning)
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
        let mut f = match kind {
            Kind::Attributes => attributes_form(self.doc.img.w, self.doc.img.h),
            Kind::Stretch => stretch_form(),
            Kind::Flip => flip_form(),
            Kind::Effect(fx) => effect_form(fx),
            Kind::Scan => return self.open_scan(),
        };
        // As Tab does it, so that typing replaces the first field's number.
        if let Some(first) = f.focus().map(|i| f.items[i].id) {
            f.focus_id_by_key(first);
        }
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

    /// None while a field holds no valid value.
    pub(crate) fn dialog_effect(&self) -> Option<Effect> {
        match &self.dialog {
            Some((Kind::Effect(fx), f)) => effect(*fx, f).ok(),
            _ => None,
        }
    }

    /// Takes an effect's preview back.
    pub(crate) fn close_dialog(&mut self) {
        match self.dialog.take() {
            Some((Kind::Effect(_), _)) => self.take_back_effect(),
            Some((Kind::Scan, _)) => {
                self.scan = None;
                self.discarding = None;
            }
            _ => {}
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
        if kind == Kind::Scan {
            return self.scan_event(ev, ctx);
        }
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
                resizeform::follow(f, id, (self.doc.img.w, self.doc.img.h), MAX_SIDE);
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

    /// One undo step, after a paste that landed while the dialog was up is laid down. False keeps
    /// the dialog up: a field is out of range, the result would pass [`MAX_SIDE`] or memory, or a
    /// worker still runs.
    fn apply(&mut self, kind: Kind) -> bool {
        if !matches!(kind, Kind::Effect(_)) {
            self.doc.finish();
        }
        let Some((_, f)) = &mut self.dialog else {
            return false;
        };
        let img = &self.doc.img;
        let out: Result<Change, Refused> = match kind {
            Kind::Attributes => {
                let sides = (1, MAX_SIDE);
                let w = whole(f, WIDTH, sides, || tr!("bad-width", max = MAX_SIDE));
                let h = whole(f, HEIGHT, sides, || tr!("bad-height", max = MAX_SIDE));
                match (w, h) {
                    (Ok(w), Ok(h))
                        if !effects::takes_size((img.w, img.h), (w, h), self.memory_cap) =>
                    {
                        Err(tr!("sheet-too-large").into())
                    }
                    (Ok(w), Ok(h)) => Ok(Change::Picture(img.with_size(w, h, self.doc.secondary))),
                    (Err(e), _) | (_, Err(e)) => Err(e),
                }
            }
            Kind::Stretch => {
                let skew = (ranged(f, SKEW_H, SKEW_RANGE), ranged(f, SKEW_V, SKEW_RANGE));
                match (resizeform::size(f, (img.w, img.h), MAX_SIDE), skew) {
                    (Ok((w, h)), (Ok(sh), Ok(sv))) => {
                        let filter = resizeform::filter(f);
                        let (grown_w, grown_h) = skewed_size(w, h, sh, sv);
                        let sides = |w: i32, h: i32| (w as u32, h as u32);
                        let px = |w: i64, h: i64| w as u64 * h as u64;
                        let between = match (sh, sv) {
                            (0, _) | (_, 0) => 0,
                            _ => px(grown_w, h.into()),
                        };
                        // Beside the resize's own: the picture as copy and RGBA, the resized one,
                        // the one with its rows slanted and the skewed one.
                        let bytes = resize_bytes(sides(img.w, img.h), sides(w, h), filter)
                            + 8 * px(img.w.into(), img.h.into())
                            + 4 * px(w.into(), h.into())
                            + 4 * between
                            + 4 * px(grown_w, grown_h);
                        if grown_w > i64::from(MAX_SIDE) || grown_h > i64::from(MAX_SIDE) {
                            Err(tr!("too-large", max = MAX_SIDE).into())
                        } else if bytes > self.memory_cap {
                            Err(tr!("resize-too-large").into())
                        } else if !effects::takes_size(
                            (img.w, img.h),
                            (grown_w as i32, grown_h as i32),
                            self.memory_cap,
                        ) {
                            Err(tr!("sheet-too-large").into())
                        } else {
                            Ok(Change::Stretch(effects::Work::Stretch {
                                size: (w, h),
                                filter,
                                skew: (sh, sv),
                                bg: self.doc.secondary,
                            }))
                        }
                    }
                    (Err(e), _) => Err(e.into()),
                    (_, (Err(e), _) | (_, Err(e))) => Err(e),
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
            Kind::Scan => return false,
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
            Err(refused) => {
                if let Some(field) = refused.field {
                    f.focus_id_by_key(field);
                }
                self.error(refused.text);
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
        let mut f = fonts_form(&self.families, &self.text.font);
        f.set_focus(None);
        self.fonts = Some(f);
    }

    /// Typing while no field of the bar is picked, and a Ctrl shortcut no edit field takes, are for
    /// the picture. Escape only leaves the bar: the picture would drop the text.
    fn passes_fonts(&self, ev: &Event) -> bool {
        let Some(f) = self.fonts.as_ref().filter(|f| !f.popup_open()) else {
            return false;
        };
        let idle = f.focus().is_none();
        match ev {
            Event::Key(k) if k.sym == keysym::ESCAPE => false,
            Event::Key(k) if k.mods.ctrl => f.focused_edit().is_none(),
            Event::Key(k) => {
                idle && !k.mods.alt && !matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB)
            }
            Event::KeyUp(_) | Event::Pasted(_) | Event::PastedImage(_) | Event::PastedFiles(..) => {
                idle
            }
            _ => false,
        }
    }

    /// A pick, a finished click, Enter and Escape give the keyboard back to the picture, where the
    /// text is typed. A click on Size's number leaves it there.
    pub(crate) fn fonts_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        if ev == Event::CloseRequest {
            self.fonts = None;
            self.fonts_closed = true;
            return Reply::redraw_all();
        }
        // The picture may have had its press, as Shift+Tab's when no field was picked.
        if matches!(&ev, Event::KeyUp(k) if keysym::is_shift(k.sym)) {
            self.shift = false;
        }
        if self.passes_fonts(&ev) {
            let bar = std::mem::replace(&mut ctx.size, self.main_size);
            let mut reply = self.main_event(ev, ctx);
            ctx.size = bar;
            reply.redraw_wins.push(MAIN);
            return reply;
        }
        let Some(f) = &mut self.fonts else {
            return Reply::none();
        };
        // A press that closes a list is done with the bar, unless it is on Size's number. The form
        // only closes another field's list on the press, so there it takes the press once more.
        let mut closes = false;
        if let Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            ..
        }) = ev
            && f.popup_open()
        {
            let hit = f.hit(x, y, &ctx.text, f.units().px(ctx.base_px()));
            match hit.filter(|h| f.items[h.item].id == SIZE).map(|h| h.part) {
                Some(Part::Combo(combo::Hit::Field)) => {}
                Some(Part::Edit(_)) => {
                    repriseapp::keys::form_input(f, &ev, ctx);
                }
                _ => closes = true,
            }
        }
        let was = f.focus();
        let out = repriseapp::keys::form_input(f, &ev, ctx);
        let pressed = matches!(ev, Event::Pointer(PointerInput::Press { .. }));
        let released = matches!(ev, Event::Pointer(PointerInput::Release { .. }));
        if pressed {
            self.size_pressed =
                f.focus() != was && f.focus().is_some_and(|i| f.items[i].id == SIZE);
        } else if released
            && std::mem::take(&mut self.size_pressed)
            && let Some(edit) = size_edit(f).filter(|e| !e.has_selection())
        {
            edit.select_all();
        }
        let old = &self.text.font;
        let family = f.combo_selected(FAMILY).and_then(|i| self.families.get(i));
        let font = textbox::Font {
            family: family.unwrap_or(&old.family).clone(),
            px: typed_size(f).unwrap_or(old.px),
            bold: f.checked(BOLD) == Some(true),
            italic: f.checked(ITALIC) == Some(true),
            underline: f.checked(UNDERLINE) == Some(true),
            opaque: f.checked(OPAQUE) == Some(true),
        };
        let changed = font != *old;
        let ended =
            |k: &KeyInput| matches!(k.sym, keysym::ESCAPE | keysym::RETURN | keysym::KP_ENTER);
        let done = f.take_chosen().is_some()
            || closes && !f.popup_open()
            || matches!(&ev, Event::Key(k) if ended(k))
            || changed && (pressed || released);
        let left = ev == Event::Focus(false) && !f.popup_open();
        if done || left {
            leave_fonts(f, font.px);
        }
        self.text.font = font;
        Reply {
            redraw: done || left || !matches!(out, Some(form::Event::None) | None),
            redraw_wins: Vec::from_iter(changed.then_some(MAIN)),
            raise: done.then_some(MAIN),
            ..Reply::none()
        }
    }
}
