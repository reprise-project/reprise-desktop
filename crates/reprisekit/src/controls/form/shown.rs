//! What a form shows, so that an event can name the fields it changed: a copy from before it
//! compared with one from after ([`Shown::changed`]), whatever changed them.

use super::field::{FieldDrop, as_shown};
use super::tip::LabelTip;
use super::*;
use crate::pointer::Lit;

/// What [`draw`] would show of a form: kept from [`Form::shown`] before an event, for
/// [`Shown::changed`] after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    items: Vec<ItemShown>,
    rest: Rest,
    /// The px the text sets at.
    px: u32,
    focus: Option<usize>,
    lit: Lit<(usize, Light)>,
}

/// What of a form shows outside its fields.
#[derive(Clone, Debug, PartialEq)]
struct Rest {
    /// The push button with the default ring.
    ringed: Option<usize>,
    keyed: bool,
    font: DialogFont,
    labels_at_ink: bool,
    field_drop: Option<FieldDrop>,
    origin: (i32, i32),
    view: Option<View>,
    band: Option<Rect>,
    sections: bool,
    tip: LabelTip,
    hosted: bool,
    consent: bool,
    arm: Option<Arm>,
}

#[derive(Clone, Debug, PartialEq)]
enum ItemShown {
    /// An edit or a memo at `at`, cut to `clip`.
    Field {
        at: Rect,
        clip: Option<Rect>,
        enabled: bool,
        value: Value,
    },
    Other(Box<Item>),
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    /// `text` as the field draws it: bullets for a password.
    Line {
        text: String,
        cue: String,
        caret: usize,
        anchor: usize,
        first: usize,
    },
    Untold(Untold),
    Memo(Box<multiedit::Shown>),
}

/// A password drawn in the clear. No copy of it is kept, so it is like none, itself included.
#[derive(Clone, Debug)]
struct Untold;

impl PartialEq for Untold {
    fn eq(&self, _: &Untold) -> bool {
        false
    }
}

impl Form {
    /// What the form shows, `text` being what it last drew with; `None` before its first draw or
    /// when it draws in device px. A memo scrolls to its caret here, as its next draw would.
    pub fn shown(&self, text: &crate::text::TextRenderer) -> Option<Shown> {
        if self.rendered.scale.get() != 1 {
            return None;
        }
        // Taken apart so that a new field has to be told or left out here.
        let Form {
            items,
            focus,
            pointer,
            caret,
            keyed,
            font,
            labels_at_ink,
            field_drop,
            origin,
            view,
            band,
            sections,
            tip,
            hosted,
            consent,
            arm,
            parked: _,
            start: _,
            drag: _,
            point: _,
            file_field: _,
            rendered,
            paste_to: _,
            clicks: _,
            wheel: _,
        } = self;
        let px = rendered.px.get();
        let text = text.dialog(*font);
        let item = |(i, it): (usize, &Item)| {
            let (enabled, value) = match &it.control {
                Control::Edit {
                    edit,
                    first,
                    enabled,
                } => (*enabled, Value::line(edit, first.get())),
                Control::Memo(memo) => {
                    let caret = Caret::new(*focus == Some(i) && memo.enabled, *caret);
                    let m = memo.metrics(px, &self.controls(), self.units());
                    let lay = memo.lay_out(text, &m, self.at(it), 1);
                    let view = memo.view.get();
                    let shown = multiedit::shown(text, &m, &memo.edit, view, &lay, caret, 1);
                    (memo.enabled, Value::Memo(Box::new(shown)))
                }
                _ => return ItemShown::Other(Box::new(it.clone())),
            };
            ItemShown::Field {
                at: self.at(it),
                clip: self.clip_of(it),
                enabled,
                value,
            }
        };
        Some(Shown {
            items: items.iter().enumerate().map(item).collect(),
            rest: Rest {
                ringed: (0..items.len()).find(|&i| self.ringed(i)),
                keyed: *keyed,
                font: *font,
                labels_at_ink: *labels_at_ink,
                field_drop: *field_drop,
                origin: *origin,
                view: *view,
                band: *band,
                sections: *sections,
                tip: *tip,
                hosted: *hosted,
                consent: *consent,
                arm: arm.clone(),
            },
            px,
            focus: *focus,
            lit: pointer.lit(),
        })
    }
}

impl Value {
    fn line(edit: &TextEdit, first: usize) -> Value {
        if edit.is_secret() && !edit.is_masked() {
            return Value::Untold(Untold);
        }
        let shown = as_shown(edit);
        Value::Line {
            text: shown.text().to_string(),
            cue: shown.cue().to_string(),
            caret: shown.caret(),
            anchor: shown.anchor(),
            first,
        }
    }
}

impl Shown {
    /// The rects that draw otherwise than when the form showed `was`, while only its edits and
    /// memos do; `None` when more differs. The focused field's caret is always among them, as its
    /// blink starts over with a key or a press.
    pub fn changed(&self, was: &Shown, text: &crate::text::TextRenderer) -> Option<Vec<Rect>> {
        if (&self.rest, self.px, self.items.len()) != (&was.rest, was.px, was.items.len()) {
            return None;
        }
        let part = |lit: Lit<(usize, Light)>| lit.map(|((i, _), _)| i);
        let mut whole = Vec::new();
        if self.focus != was.focus {
            whole.extend([was.focus, self.focus]);
        }
        if self.lit != was.lit {
            whole.extend([part(was.lit), part(self.lit)]);
        }
        let mut rects = Vec::new();
        for (i, (a, b)) in was.items.iter().zip(&self.items).enumerate() {
            let whole = whole.contains(&Some(i));
            let (at, clip, value, was_value) = match (a, b) {
                (ItemShown::Other(a), ItemShown::Other(b)) if a == b && !whole => continue,
                (
                    ItemShown::Field {
                        at: a_at,
                        clip: a_clip,
                        enabled: a_enabled,
                        value: a,
                    },
                    ItemShown::Field {
                        at,
                        clip,
                        enabled,
                        value: b,
                    },
                ) if (a_at, a_clip, a_enabled) == (at, clip, enabled) => (*at, *clip, b, a),
                _ => return None,
            };
            let seen = |r: Rect| clip.map_or(r, |c| r.intersect(&c));
            match (was_value, value) {
                (Value::Memo(was), Value::Memo(now)) if !whole => {
                    let focused = self.focus == Some(i);
                    let changed = (now != was || focused)
                        .then(|| now.changed(was, text.dialog(self.rest.font)));
                    rects.extend(changed.into_iter().flatten().map(seen));
                }
                (Value::Line { .. }, Value::Line { .. })
                    if was_value == value && !whole && self.focus != Some(i) => {}
                _ => rects.push(seen(at)),
            }
        }
        rects.retain(|r| !r.is_empty());
        Some(rects)
    }
}
