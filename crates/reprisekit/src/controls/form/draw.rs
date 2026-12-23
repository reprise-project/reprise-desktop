use crate::classic::widgets::{
    Axis, CheckState, LINE_H, SHIELD_LEAD, draw_focus_ring, draw_label, edit_first_visible,
};
use crate::controls::arrange;
use crate::controls::calendar;
use crate::controls::colorbutton;
use crate::controls::combo;
use crate::controls::hotkey;
use crate::controls::iconlist;
use crate::controls::listbox;
use crate::controls::multiedit;
use crate::controls::navbuttons;
use crate::controls::timefield;
use crate::controls::tooltip;
use crate::controls::treeview;
use crate::controls::updown;
use crate::look::Paint;
use crate::look::widgets::item;
use crate::look::widgets::{
    draw_calc_key, draw_checkbox_state, draw_checkbox_state_disabled, draw_disabled_field,
    draw_disabled_label, draw_edit_field, draw_edit_text, draw_edit_text_dropping, draw_group_box,
    draw_link, draw_progress, draw_radio, draw_radio_disabled, draw_running_progress,
    draw_sheet_clock, draw_shield_button, draw_trackbar, draw_well, group_label_ink, page,
};
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::style::State;
use crate::text::{Align, TextRenderer};
use crate::textedit::Caret;
use crate::theme::{Color, ColorScheme, Theme};

use super::field::visible_from;
use super::item::Screen;
use super::layout::{
    ChoiceText, check_label_rect, check_parts, choice_area, choice_label_room, icon_list_layout,
    item_text, radio_label_rect, radio_parts, shown_note,
};
use super::{Control, Form, Item, Light};

/// The scheme a greyed field's value is inked in: `None` for a live field or when the style keeps
/// `button_text`. Classic inks `gray_text`.
pub(crate) fn greyed_field_scheme(p: &Paint, enabled: bool) -> Option<ColorScheme> {
    if enabled {
        return None;
    }
    let ink = match p.look.style() {
        Some(st) => st.text_color(
            crate::style::Part::EditBorder,
            crate::style::State::Disabled,
        )?,
        None => p.cs.gray_text,
    };
    Some(ColorScheme {
        button_text: ink,
        ..p.cs.clone()
    })
}

impl Form {
    /// A copy drawn with its (0, 0) at `origin` on the surface, the pointer rest moved along.
    pub(crate) fn placed_at(&self, origin: (i32, i32)) -> Form {
        let mut f = self.clone();
        let (dx, dy) = (origin.0 - self.origin.0, origin.1 - self.origin.1);
        f.origin = origin;
        f.point = self.point.map(|(x, y)| (x + dx, y + dy));
        f
    }

    /// Take what `drawn`, a [`Form::placed_at`] copy of this form, laid out when it drew: the
    /// labels it cut, its text px and how far it moved and widened items for their text.
    pub(crate) fn note_draw(&self, drawn: &Form) {
        let r = &drawn.rendered;
        self.rendered
            .ellipsized
            .replace(r.ellipsized.borrow().clone());
        self.rendered.fit.replace(r.fit.borrow().clone());
        (self.rendered.choice_labels).replace(r.choice_labels.borrow().clone());
        self.rendered.px.set(r.px.get());
    }
}

/// A check box's or radio's one-line label at `lr`'s origin (device px,
/// as tall as the item's row, its ink drawn in [`TextRenderer::ink_box`]),
/// greyed as the style's `part` greys it when not `enabled`; the rect its
/// focus dots go round.
#[expect(clippy::too_many_arguments)]
fn draw_choice_label(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    lr: Rect,
    label: &str,
    enabled: bool,
    part: crate::style::Part,
    px: u32,
) -> Rect {
    let (cs, s) = (p.cs, p.s);
    let (plain, _) = crate::text::split_mnemonic(label);
    let lw = text.measure(&plain, false, px);
    let r = Rect::new(lr.x, lr.y, lw + 2 * s, lr.height);
    let ink = text.ink_box(r, &plain, false, px, c.scale());
    if enabled {
        draw_label(
            c,
            text,
            ink,
            &p.label(label),
            false,
            cs.button_text,
            Align::Left,
            px,
            s,
        );
    } else {
        draw_disabled_label(c, text, p, ink, label, Align::Left, px, Some(part));
    }
    Rect::new(r.x - s, r.y, r.width + 2 * s, r.height)
}

/// Draw the form onto `c`, already filled with face (and the page `p.back` names on a
/// sheet). Popups draw last. `cues` shows the dotted focus rectangles, hidden until the
/// keyboard is used. The focused field draws its caret and selection only while `p.active`.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, form: &Form, cues: bool, px: u32) {
    draw_only(c, text, p, form, cues, px, &|_| true);
}

/// How far above and below its rect an item draws, at 100% text: a group box's title and the rings
/// and shadows around a control.
const DRAWS_PAST: i32 = 12;

/// Whether `c`'s clip leaves out item `i` of `form`. The focused item and the default button are
/// never left out: they tell the host where the caret is and where the pulse rests.
pub(super) fn left_out(
    c: &Canvas,
    text: &TextRenderer,
    form: &Form,
    i: usize,
    s: i32,
    px: u32,
) -> bool {
    if !c.clipped() || form.focus == Some(i) || form.ringed(i) {
        return false;
    }
    let it = &form.items[i];
    let (u, placed) = (form.units(), form.at(it));
    // What may hold more than its rect.
    let height = match &it.control {
        // A note wraps past its rect only where no view makes room for it (`lay_out_notes`).
        Control::Lines(lines) | Control::GreyedLines(lines) if form.view.is_none() => {
            let rows = match it.tops {
                Some(_) => lines.len(),
                None => shown_note(item_text(text, it), it, lines, placed.width * s, px).len(),
            };
            rows.checked_sub(1)
                .map_or(0, |k| form.note_line(it, k, u).1)
        }
        Control::Check { label, .. } => u.len(label.split('\n').count() as i32 * LINE_H),
        Control::Picture {
            canvas: Some(pic),
            frame,
            ..
        } => pic.height as i32 + 2 * frame,
        _ => 0,
    };
    let r = Rect {
        height: placed.height.max(height),
        ..placed
    };
    !c.reaches_rows(r.scaled(s), u.len(DRAWS_PAST) * s)
}

/// [`draw`] with only the items `keep` passes, and their popups. Items the clip leaves out are
/// skipped.
pub fn draw_only(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    form: &Form,
    cues: bool,
    px: u32,
    keep: &dyn Fn(&Item) -> bool,
) {
    let Paint { cs, s, .. } = *p;
    form.drawn_with(p);
    form.rendered.px.set(px);
    // A canvas at 1x drawn at scale `s` passes `s` times the px.
    form.fit_text(text, px, s);
    form.measure_lists(c, text, px, s);
    form.lay_out_notes(text, s, px);
    let p = &form.draw_band(c, p);
    let cm = form.controls();
    let grow = p.text;
    let text = text.dialog(form.font);
    let left_out: Vec<bool> = (0..form.items.len())
        .map(|i| left_out(c, text, form, i, s, px))
        .collect();
    // What the last draw noted of a skipped item still holds.
    let noted = |i: usize| left_out.get(i) == Some(&true);
    (form.rendered.ellipsized.borrow_mut()).retain(|&(i, _)| noted(i));
    (form.rendered.choice_labels.borrow_mut()).retain(|&(i, _)| noted(i));
    let choices = form
        .items
        .iter()
        .any(|it| matches!(it.control, Control::Check { .. } | Control::Radio { .. }));
    let room = choices.then(|| form.choice_room(text, px));
    let choice = ChoiceText {
        text,
        px,
        s,
        room: room.as_ref(),
    };
    let note_label = |i: usize, placed: Rect, parts: [Rect; 2]| {
        let u = choice_area(parts);
        let at = Rect::new(u.x - placed.x, u.y - placed.y, u.width, u.height);
        form.rendered.choice_labels.borrow_mut().push((i, at));
    };
    let at_ink = |r: Rect| {
        if form.labels_at_ink {
            Rect::new(r.x - text.lead() * s, r.y, r.width, r.height)
        } else {
            r
        }
    };
    // An armed form's fields and default button grey while it holds input back.
    let waiting = form.arm_waits();
    let default = form.default_button();
    for (i, it) in form.items.iter().enumerate() {
        if left_out[i] || !keep(it) {
            continue;
        }
        let focused = form.focus == Some(i) && it.focusable();
        let cue = focused && cues;
        let keyed = focused && p.active && form.keyed;
        let placed = form.at(it);
        let r = placed.scaled(s);
        let clip = form.clip_of(it);
        if clip.is_some_and(|v| v.intersect(&placed).is_empty()) {
            continue;
        }
        let draw_item = |c: &mut Canvas| match &it.control {
            Control::Label {
                text: label,
                enabled,
                align,
            } => {
                let r = if *align == Align::Left { at_ink(r) } else { r };
                // The fit may widen a label past the page or window that shows it.
                let shown = clip
                    .map_or(c.bounds(), |v| v.scaled(s).intersect(&c.bounds()))
                    .right();
                let text = item_text(text, it);
                let label = &*ellipsized(form, i, text, label, r.right().min(shown) - r.x, px);
                let r = text.ink_box(r, label, false, px, c.scale());
                if *enabled {
                    let ink = match it.on_window {
                        true => cs.window_text,
                        false => cs.button_text,
                    };
                    draw_label(c, text, r, &p.label(label), false, ink, *align, px, s);
                } else {
                    draw_disabled_label(c, text, p, r, label, *align, px, None);
                }
            }
            Control::Lines(lines) | Control::GreyedLines(lines) => {
                let r = at_ink(r);
                let text = item_text(text, it);
                let lines = match &it.tops {
                    Some(_) => std::borrow::Cow::Borrowed(&lines[..]),
                    None => shown_note(text, it, lines, r.width, px),
                };
                let live = matches!(it.control, Control::Lines(_));
                for (k, line) in lines.iter().enumerate() {
                    let (top, bottom) = form.note_line(it, k, grow);
                    let lr = Rect::new(r.x, r.y + top * s, r.width, (bottom - top) * s);
                    let lr = text.ink_box(lr, line, false, px, c.scale());
                    if live {
                        text.draw(c, lr, line, false, cs.button_text, Align::Left, px);
                    } else {
                        // The greyed painter reads access keys; a note has none.
                        let line = crate::text::escape_mnemonic(line);
                        draw_disabled_label(c, text, p, lr, &line, Align::Left, px, None);
                    }
                }
            }
            Control::GroupTitle(title) => {
                let dy = p.look.style().map_or(0, |st| st.group_label.nudge.1);
                let r = at_ink(Rect::new(r.x, r.y + dy * s, r.width, r.height));
                let r = text.ink_box(r, title, false, px, c.scale());
                let ink = group_label_ink(p);
                draw_label(c, text, r, &p.label(title), false, ink, Align::Left, px, s);
            }
            Control::Group {
                title: label,
                enabled,
            } => {
                // A group box's label is laid out at its ink, 10 px in:
                // the UI font's pen sits there, the second dialog font's
                // a column left. The line's break opens 2 px before the
                // pen.
                let lw = text.measure(&crate::text::split_mnemonic(label).0, false, px);
                let lx = r.x + (grow.len(10) - text.lead()) * s;
                let lr = Rect::new(lx, r.y - grow.len(5) * s, lw, grow.len(LINE_H) * s);
                let lr = text.ink_box(lr, label, false, px, c.scale());
                match page::inks(p).filter(|_| form.sections) {
                    Some(inks) => page::draw_section(c, text, p, &inks, r, lr, label, *enabled, px),
                    None => draw_group_box(c, text, p, r, lr, label, *enabled, px),
                }
            }
            Control::Separator if form.under_rule(p, placed) => {}
            Control::Separator => c.etched_divider_t(r.x, r.right() - s, r.y, cs, s),
            Control::Rule => c.fill_rect(r, crate::schemes::line(cs)),
            Control::Blank => p.fill_back(c, r),
            Control::Check {
                label,
                checked,
                enabled,
                mixed,
            } => {
                let parts = check_parts(it, i, placed, label, &cm, &choice);
                note_label(i, placed, parts);
                let b = parts[0].scaled(s);
                let state = match (*mixed, *checked) {
                    (Some(true), _) => CheckState::Mixed,
                    (_, true) => CheckState::On,
                    (_, false) => CheckState::Off,
                };
                if *enabled {
                    let ptr = form.pointer.of((i, Light::Body));
                    draw_checkbox_state(c, p, b, state, ptr);
                } else {
                    draw_checkbox_state_disabled(c, p, b, state);
                }
                let part = crate::style::Part::CheckBox;
                let n = label.split('\n').count();
                let text = text.lang_of(label);
                let mut ring: Option<Rect> = None;
                for (k, line) in label.split('\n').enumerate() {
                    let lr = check_label_rect(placed, k, n, &cm, 0);
                    let room = choice_label_room(room.as_ref(), i, lr.x, clip, c, s);
                    let line = &*ellipsized(form, i, text, line, room, px);
                    let r = draw_choice_label(c, text, p, lr.scaled(s), line, *enabled, part, px);
                    ring = Some(ring.map_or(r, |a| a.union(&r)));
                }
                if let Some(r) = ring.filter(|_| cue) {
                    draw_focus_ring(c, r, s, cs.button_text);
                }
            }
            Control::Radio {
                label,
                checked,
                enabled,
                ..
            } => {
                let parts = radio_parts(it, i, placed, label, &cm, &choice);
                note_label(i, placed, parts);
                let b = parts[0].scaled(s);
                if *enabled {
                    let ptr = form.pointer.of((i, Light::Body));
                    draw_radio(c, p, b, *checked, ptr);
                } else {
                    draw_radio_disabled(c, p, b, *checked);
                }
                let lr = radio_label_rect(placed, &cm, 0);
                let room = choice_label_room(room.as_ref(), i, lr.x, clip, c, s);
                let text = text.lang_of(label);
                let label = &*ellipsized(form, i, text, label, room, px);
                let part = crate::style::Part::Radio;
                let ring = draw_choice_label(c, text, p, lr.scaled(s), label, *enabled, part, px);
                if cue {
                    draw_focus_ring(c, ring, s, cs.button_text);
                }
            }
            Control::Edit {
                edit,
                first,
                enabled,
            } => {
                let enabled = &(*enabled && !waiting);
                let inner = if *enabled {
                    let ptr = form.pointer.of((i, Light::Body));
                    let inner = draw_edit_field(c, p, r, cs.window, focused, ptr);
                    c.fill_rect(inner, cs.window);
                    inner
                } else {
                    draw_disabled_field(c, p, r)
                };
                let masked;
                let shown = if edit.is_masked() {
                    masked = edit.masked();
                    &masked
                } else {
                    edit
                };
                // Kept in step here because only this place holds what computes it; `inner` is the text
                // area in device px.
                // A drag resting on the field scrolls it (`drag_tick`), so the caret no longer pins
                // the view. A field without the form's focus shows its start.
                let drop = form.field_drop.filter(|d| d.item == i);
                let from = visible_from(shown, first);
                let from = match drop {
                    Some(_) => from,
                    None if focused => edit_first_visible(text, shown, inner.width, px, from),
                    None => 0,
                };
                first.set(from);
                let greyed = greyed_field_scheme(p, *enabled);
                let ep = match &greyed {
                    Some(gcs) => Paint { cs: gcs, ..*p },
                    None => *p,
                };
                let caret = Caret::new(keyed && *enabled, form.caret);
                match drop {
                    Some(d) => {
                        let dx = d.x * s - inner.x;
                        let at = crate::textedit::field_index_at(text, shown.text(), from, dx, px);
                        draw_edit_text_dropping(c, text, shown, inner, px, &ep, caret, from, at);
                    }
                    None => draw_edit_text(c, text, shown, inner, px, &ep, caret, from),
                }
            }
            Control::Combo(combo) => {
                let lay = combo::layout(combo, placed, &cm);
                let drop = form.pointer.of((i, Light::Drop));
                let frame = match drop {
                    Interaction::Idle => form.pointer.of((i, Light::Field)),
                    lit => lit,
                };
                combo::draw(
                    c,
                    text,
                    p,
                    combo,
                    &lay,
                    focused,
                    cue,
                    Caret::new(keyed && combo.edit.is_some(), form.caret),
                    combo::ComboLit { frame, drop },
                    px,
                );
                if combo::value_cut(combo, &lay, text, s, px) {
                    form.rendered.ellipsized.borrow_mut().push((i, None));
                }
            }
            Control::ListBox { list, icons } => {
                let lay = listbox::layout(list, placed, &cm);
                let p = &item::pane(p, focused);
                listbox::draw_focused(c, text, p, list, &lay, icons, form.bar_lit(i), cue, px);
                let cut = listbox::cut_rows(text, list, &lay, icons, s, px);
                (form.rendered.ellipsized.borrow_mut())
                    .extend(cut.into_iter().map(|row| (i, Some(row))));
            }
            Control::Tree(tv) => {
                let lay = treeview::layout_without_text(tv, placed, &cm);
                let bars = form
                    .bar_lit(i)
                    .map(|(hit, how)| ((Axis::Vertical, hit), how));
                let p = &item::pane(p, focused);
                treeview::draw_focused(c, text, p, tv, &lay, bars, cue, px);
            }
            Control::UpDown(u) => {
                let lay = updown::layout_for(u, placed, &cm, grow);
                updown::draw(c, text, p, u, &lay, keyed, form.spin_lit(i), px);
            }
            Control::TrackBar(t) => {
                let at = placed;
                let lay = form.track_layout(t, at);
                draw_trackbar(
                    c,
                    p,
                    &lay,
                    t.enabled,
                    focused,
                    form.pointer.of((i, Light::Thumb)),
                );
                if cue {
                    draw_focus_ring(
                        c,
                        Rect::new(r.x - 4 * s, r.y - 2 * s, r.width + 8 * s, r.height + 4 * s),
                        s,
                        cs.button_text,
                    );
                }
            }
            Control::Button { enabled, .. } if it.nav_back => {
                let state = match (*enabled, form.pointer.of((i, Light::Body))) {
                    (false, _) => State::Disabled,
                    (true, Interaction::Pressed) => State::Pressed,
                    (true, Interaction::Hot) => State::Hot,
                    (true, Interaction::Idle) => State::Normal,
                };
                navbuttons::draw_back(c, p, r, state);
                if cue {
                    draw_focus_ring(c, r, s, cs.button_text);
                }
            }
            Control::Button { label, enabled, .. } => {
                let enabled = &(*enabled && !(waiting && default == Some(i)));
                let ring = form.ringed(i);
                let ptr = form.pointer.of((i, Light::Body));
                match it.calc_key {
                    Some(key) => {
                        draw_calc_key(c, text, p, r, label, key, ring, ptr, *enabled, cue, px);
                    }
                    None => draw_shield_button(
                        c, text, p, r, label, it.shield, ring, ptr, *enabled, cue, px,
                    ),
                }
            }
            Control::Link {
                label,
                enabled,
                task,
            } => {
                let r = match it.shield {
                    // The text stays on the line an unshielded link's takes.
                    true => Rect {
                        height: grow.rect(it.rect).height * s,
                        ..shield_before(c, r, *enabled, s)
                    },
                    false => r,
                };
                let r = at_ink(r);
                let text = text.lang_of(label);
                let shown = text.ellipsize(label, r.width, false, px).text;
                let r = text.ink_box(r, &shown, false, px, c.scale());
                let mut ring_ink = cs.button_text;
                if let Some(inks) = page::inks(p) {
                    let hot = *enabled && form.pointer.of((i, Light::Body)) != Interaction::Idle;
                    let ink = page::link_ink(&inks, *task, *enabled, hot, cs.gray_text);
                    page::draw_link(c, text, s, r, &shown, ink, hot, px);
                    // A task on a pane with inks of its own rings in its ink: the text ink sinks into it.
                    if *task && inks.pane_text.is_some() {
                        ring_ink = ink;
                    }
                } else if *enabled {
                    draw_link(c, text, p, r, &shown, true, px);
                } else {
                    text.draw(c, r, &shown, false, cs.gray_text, Align::Left, px);
                }
                if cue {
                    let w = text.measure(&shown, false, px);
                    let ring = Rect::new(r.x - s, r.y, w + 2 * s, r.height);
                    draw_focus_ring(c, ring, s, ring_ink);
                }
            }
            Control::Picture {
                canvas,
                frame,
                sharp,
            } => {
                let at = (r.x + frame * s, r.y + frame * s);
                match frame {
                    2 => draw_well(c, p, r, EdgeStyle::ButtonSunken),
                    1 => draw_well(c, p, r, EdgeStyle::ThinSunken),
                    _ => {}
                }
                if it.on_window {
                    c.fill_rect(r.inset(frame * s), cs.window);
                }
                let sharp = sharp
                    .as_ref()
                    .zip(canvas.as_ref())
                    .filter(|_| s * c.scale() >= 2)
                    .map(|(p, base)| sized_like(p, base.width * s as u32, base.height * s as u32));
                let (ground, ink) = match it.on_window {
                    true => (cs.window, cs.window_text),
                    false => (cs.button_face, cs.button_text),
                };
                let pic = match (&sharp, canvas.as_ref()) {
                    (Some(pic), _) => Some(crate::icon::on_ground_once(pic, ground, ink, s)),
                    (None, Some(pic)) => Some(crate::icon::on_ground(pic, ground, ink, s)),
                    (None, None) => None,
                };
                if let Some(pic) = pic {
                    c.blit_over(at.0, at.1, &pic);
                }
            }
            Control::Progress { done, of, running } => {
                let f = if *of == 0 {
                    0.0
                } else {
                    (f64::from(*done) / f64::from(*of)).min(1.0)
                };
                match running {
                    true => draw_running_progress(c, p, placed, f),
                    false => draw_progress(c, p, placed, f, true),
                }
            }
            Control::Spectrum => {
                draw_well(c, p, r, EdgeStyle::ThinSunken);
                let bar =
                    form.rendered
                        .get(i, s, (it.rect.width, it.rect.height), &it.control, || {
                            vec![crate::classic::assets::spectrum(s)]
                        });
                c.blit_canvas(r.x + s, r.y + s, &bar[0]);
            }
            Control::Pie { used } => {
                crate::look::widgets::draw_pie(c, p, (placed.x, placed.y), *used);
            }
            Control::PieKey(slice) => {
                crate::look::widgets::draw_pie_key(c, p, (placed.x, placed.y), *slice);
            }
            Control::Monitor(screen) => {
                let (sx, sy, sw, sh) = crate::classic::assets::MONITOR_SCREEN;
                let area = Rect::new(r.x + sx * s, r.y + sy * s, sw * s, sh * s);
                let pics =
                    form.rendered
                        .get(i, s, (it.rect.width, it.rect.height), &it.control, || {
                            vec![match screen {
                                Screen::Picture(pic) => {
                                    pic.resample_box(area.width as u32, area.height as u32)
                                }
                                _ => Canvas::new(0, 0),
                            }]
                        });
                match screen {
                    Screen::Black => c.fill_rect(area, Color::rgb(0, 0, 0)),
                    Screen::Color(col) => c.fill_rect(area, *col),
                    Screen::Picture(_) => c.blit_canvas(area.x, area.y, &pics[0]),
                }
                crate::classic::assets::with_monitor(cs, s, |m| c.blit_over(r.x, r.y, m));
            }
            Control::Sample {
                themes,
                theme,
                icon,
                desktop,
            } => {
                let size = (placed.width - 4, placed.height - 4);
                let pic = form.rendered.get(i, s, size, &it.control, || {
                    vec![crate::look::draw_sample_at(
                        *themes,
                        theme,
                        s,
                        text,
                        icon.as_ref(),
                        size,
                        *desktop,
                    )]
                });
                draw_well(c, p, r, EdgeStyle::ButtonSunken);
                c.with_clip(r.inset(2 * s), |c| {
                    c.blit_canvas(r.x + 2 * s, r.y + 2 * s, &pic[0])
                });
            }
            Control::Color(b) => colorbutton::draw(c, p, placed, b),
            Control::Calendar(cal) => {
                let lay = calendar::layout(placed, &cm);
                calendar::draw(c, text, p, cal, &lay, cue, None, px);
            }
            Control::Clock(face) => draw_sheet_clock(c, p, placed, *face),
            Control::Time(tf) => {
                let lay = timefield::layout(placed, &cm);
                timefield::draw(c, text, p, tf, &lay, keyed, form.spin_lit(i), px);
            }
            Control::HotKey(h) => {
                let ptr = form.pointer.of((i, Light::Body));
                let field = hotkey::layout(placed);
                hotkey::draw(c, text, p, h, field, keyed, form.caret, ptr, px);
            }
            Control::IconList(l) => {
                let lay = icon_list_layout(l.flow, it.grows, placed, &cm);
                iconlist::draw(c, p, l, &lay, cue, form.bar_lit(i));
            }
            Control::Arrange(a) => {
                let lay = arrange::layout(placed, a);
                arrange::draw(c, text, p, a, &lay, cue, px);
            }
            Control::Memo(memo) => {
                let m = memo.metrics(px, &cm, grow);
                let lay = multiedit::layout(text, &m, &memo.edit, r, s);
                memo.lay.set(Some(lay));
                let mut view = memo.view.get();
                let caret = memo.edit.caret();
                if memo.followed.get() != Some(caret) {
                    view.follow(text, &m, &memo.edit, &lay, s);
                    memo.view.set(view);
                    memo.followed.set(Some(caret));
                }
                let greyed = (!memo.enabled).then(|| {
                    let base = greyed_field_scheme(p, false).unwrap_or_else(|| cs.clone());
                    ColorScheme {
                        window: cs.button_face,
                        ..base
                    }
                });
                let mp = match &greyed {
                    Some(gcs) => Paint { cs: gcs, ..*p },
                    None => *p,
                };
                let caret = Caret::new(keyed && memo.enabled, form.caret);
                multiedit::draw(c, text, &mp, &m, &memo.edit, view, &lay, caret, None);
            }
        };
        match clip {
            Some(v) => c.with_clip(v.scaled(s), draw_item),
            None => draw_item(c),
        }
    }
    draw_open_popups(c, text, p, form, px, keep);
    if let (Some(text), Some(at)) = (form.label_tip(), form.point) {
        c.report_tip(crate::raster::ReportedTip { text, at });
    }
}

/// `label`, or when its ink outruns `width` its text cut to end in an ellipsis (keeping its
/// access key when the cut leaves it), noted for [`Form::label_tip`].
pub(super) fn ellipsized<'a>(
    form: &Form,
    i: usize,
    text: &TextRenderer,
    label: &'a str,
    width: i32,
    px: u32,
) -> std::borrow::Cow<'a, str> {
    let (plain, key) = crate::text::split_mnemonic(label);
    if text.ink_width(&plain, false, px) <= width {
        return label.into();
    }
    let mut noted = form.rendered.ellipsized.borrow_mut();
    if !noted.contains(&(i, None)) {
        noted.push((i, None));
    }
    let cut = match form.items[i].keep {
        0 => text.ellipsize(&plain, width, false, px),
        keep => text.ellipsize_keeping(&plain, keep, width, false, px),
    };
    keyed(&cut.text, key).into()
}

/// `cut`, a label's text cut to end in "...", marked again with the access key at char `key`
/// when the cut leaves it.
pub(super) fn keyed(cut: &str, key: Option<usize>) -> String {
    let kept = cut.chars().count().saturating_sub(3);
    let mut out = String::with_capacity(cut.len() + 2);
    for (k, ch) in cut.chars().enumerate() {
        if key == Some(k) && k < kept {
            out.push('&');
        }
        if ch == '&' {
            out.push('&');
        }
        out.push(ch);
    }
    out
}

/// `sharp`'s device pixels read as a `w` x `h` logical picture, which the blit then stretches to
/// the canvas's scale; resampled when its size is no whole multiple of that.
fn sized_like(sharp: &Canvas, w: u32, h: u32) -> Canvas {
    let (dw, dh) = sharp.device_size();
    let k = dw.checked_div(w).unwrap_or(0).max(1);
    match (w * k, h * k) == (dw, dh) {
        true => sharp.clone().at_scale(k as i32),
        false => sharp.resample_box(w, h),
    }
}

/// The tip a form drawn into `c` reported ([`Canvas::report_tip`]), kept inside `c` with its
/// shadow and wrapped to its width; the rect it covers, its shadow included. `theme` is the one the form draws in.
/// The program runtime and the compositor's dialogs call it after the window's draw, so it lands
/// over everything.
pub fn draw_tip(c: &mut Canvas, text: &TextRenderer, theme: &Theme) -> Option<Rect> {
    let crate::raster::ReportedTip {
        text: full,
        at: (x, y),
    } = c.take_tip()?;
    let s = theme.scale.max(1);
    let room = tooltip::shadow_room(theme, c.bounds());
    let frame = tooltip::tip_size(text, theme, "").0;
    let text = text.lang_of(&full);
    let lines = crate::text::wrap(text, &full, room.width - 2 - frame, theme.fonts.size_px);
    let label = (lines.iter())
        .map(|l| &*l.text)
        .collect::<Vec<_>>()
        .join("\n");
    let size = tooltip::tip_size(text, theme, &label);
    let at = tooltip::place((x * s, y * s), size, room, true);
    let tip = tooltip::draw_tip_at(theme, text, &label, c.scale());
    c.blit_over(at.0, at.1, &tip);
    Some(Rect::new(at.0, at.1, tip.width as i32, tip.height as i32))
}

/// The form's open popups, which [`draw`] puts over the other controls. A host drawing its
/// own control over the form draws them again after it.
pub fn draw_popups(c: &mut Canvas, text: &TextRenderer, p: &Paint, form: &Form, px: u32) {
    draw_open_popups(c, text.dialog(form.font), p, form, px, &|_| true);
}

fn draw_open_popups(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    form: &Form,
    px: u32,
    keep: &dyn Fn(&Item) -> bool,
) {
    form.drawn_with(p);
    for (i, it) in form.items.iter().enumerate() {
        if !keep(it) {
            continue;
        }
        match &it.control {
            Control::Combo(combo) if combo.open.is_some() && !form.hosted => {
                let lay = form.combo_layout(i, combo, form.at(it));
                combo::draw_list(
                    c,
                    text,
                    p,
                    &combo.items,
                    combo.open,
                    combo.top,
                    combo.rows,
                    lay.list,
                    lay.scrollbar,
                    form.bar_lit(i),
                    px,
                );
            }
            Control::Color(b) if b.open && !form.hosted => {
                colorbutton::draw_popup(c, text, p, form.at(it), b, px)
            }
            _ => {}
        }
    }
    form.draw_completion(c, text, p, px);
}

/// Draws the administrator shield at the left of `r`, centred on its height, grey unless
/// `enabled`; the rect the link's text takes after it.
fn shield_before(c: &mut Canvas, r: Rect, enabled: bool, s: i32) -> Rect {
    use crate::art::shield;
    let y = r.y + (r.height - shield::H * s) / 2;
    c.blit_over(r.x, y, &shield::draw(enabled, s));
    let lead = SHIELD_LEAD * s;
    Rect::new(r.x + lead, r.y, (r.width - lead).max(0), r.height)
}
