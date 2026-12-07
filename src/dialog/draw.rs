use super::*;
use crate::raster::Canvas;
use crate::text::Align;
use reprisekit::classic::widgets::draw_label;
use reprisekit::controls::combo;
use reprisekit::controls::form::BAND_ABOVE;
use reprisekit::cues::Cues;
use reprisekit::frame::FrameState;
use reprisekit::look::Paint;
use reprisekit::look::widgets::{draw_button, draw_dialog_band, on_dialog_content};
use reprisekit::pointer::{Interaction, Lit, lit_of};

/// The Run box's sunken field, drop button and value. Its caret is the
/// only one a dialog blinks, so a blink repaints just this over the kept
/// canvas; the field fills its own background, so nothing blends twice.
/// The focused field shows its caret and selection only while `keyed`.
pub fn draw_field(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &DialogLayout,
    d: &Dialog,
    caret: bool,
    keyed: bool,
) {
    let px = theme.fonts.size_px;
    if let (Some(fr), Some(field)) = (layout.field, &d.field) {
        let s = theme.scale.max(1);
        let p = match band(layout, d) {
            Some((client, y)) => on_dialog_content(&theme.paint(), client.scaled(s), y * s),
            None => theme.paint(),
        };
        let focused = d.button_focus.is_none();
        let lay = combo::layout(&field.combo, fr, &layout.controls);
        let drop = d.field_lit.of(FieldPart::Drop);
        let lit = combo::ComboLit {
            frame: match drop {
                Interaction::Idle => d.field_lit.of(FieldPart::Edit),
                lit => lit,
            },
            drop,
        };
        combo::draw(
            c,
            text,
            &p,
            &field.combo,
            &lay,
            focused,
            false,
            reprisekit::textedit::Caret::new(focused && keyed, caret),
            lit,
            px,
        );
    }
}

/// A template or End Program dialog's client and the top of the band its button row sits in, in
/// logical px.
fn band(layout: &DialogLayout, d: &Dialog) -> Option<(Rect, i32)> {
    if !matches!(d.style, Style::Classic { .. } | Style::EndProgram) {
        return None;
    }
    let client = layout.frame?.client;
    let top = layout.buttons.iter().map(|b| b.y).min()?;
    Some((client, top - BAND_ABOVE))
}

/// Render `d` at `theme.scale`; `layout` is the logical layout, `icon` the
/// dialog's 32 px (times scale) icon unless `d.art` takes its place,
/// `caption_icon` the same icon at the theme's icon size for a styled caption.
#[allow(clippy::too_many_arguments)]
pub fn draw_at(
    theme: &Theme,
    text: &TextRenderer,
    layout: &DialogLayout,
    icon: Option<&Canvas>,
    caption_icon: Option<&Canvas>,
    d: &Dialog,
    caret: bool,
    lit: Lit<usize>,
    cues: Cues,
    // Whether the dialog has the keyboard. An inactive one draws a grey
    // caption, no default ring and no focus rectangle.
    active: bool,
    // Whether typing reaches it, which lights its field (`draw_field`).
    keyed: bool,
    preedit: Option<&reprisekit::textedit::Preedit>,
    // The clock its moving parts draw at, while it has the keyboard.
    clock: Option<std::time::Duration>,
) -> Canvas {
    // Under a look with glass the panel has a frame and draws as a dialog.
    if let (Style::Welcome(w), Some(lay)) = (&d.style, &layout.power) {
        return draw_welcome(theme, text, lay, w, lit, cues);
    }
    let s = theme.scale.max(1);
    let cs = &theme.colors;
    let px = theme.fonts.size_px;
    let dots = cues.focus && active;
    let paint = Paint {
        active,
        access_keys: cues.keys,
        ..theme.paint()
    };
    let (w, h) = (layout.size.0 * s, layout.size.1 * s);
    let mut c = Canvas::new(w.max(1) as u32, h.max(1) as u32);
    c.set_preedit(preedit.cloned());
    c.set_clock(clock);
    if let Some(g) = layout.frame {
        let state = FrameState {
            title: &d.title,
            active,
            maximized: false,
            pressed: d
                .caption_box
                .lit()
                .and_then(|(b, how)| (how == Interaction::Pressed).then_some(b)),
            glow: reprisekit::frame::Glow::lit(d.caption_hot),
            icon: caption_icon,
            tabbed: false,
        };
        reprisekit::look::draw_dialog_frame(
            &mut c,
            theme,
            text,
            &g.scaled(s),
            &state,
            layout.help.map(|_| d.help_box.of(())),
        );
    }
    let paint = match band(layout, d) {
        Some((client, y)) => draw_dialog_band(&mut c, &paint, client.scaled(s), y * s),
        None => paint,
    };

    if let Some(f) = d.form() {
        draw_form(&mut c, &paint, theme, text, f, dots);
    }
    if let (Some(t), Some(client)) = (d.tray(), layout.page) {
        let lay = t.layout(text, px, (client.x, client.y));
        t.draw(&mut c, text, &paint, &lay, cues, px);
    }
    if let (Some(r), Some(art)) = (layout.icon, d.art) {
        let r = r.scaled(s);
        let pic = reprisekit::art::icons::sized(art, ICON_PX * s);
        let (w, h) = (pic.width as i32, pic.height as i32);
        c.blit_over(r.x + (r.width - w) / 2, r.y + (r.height - h) / 2, &pic);
    } else if let (Some(r), Some(ic)) = (layout.icon, icon) {
        let r = r.scaled(s);
        c.blit_over(
            r.x + (r.width - ic.width as i32) / 2,
            r.y + (r.height - ic.height as i32) / 2,
            ic,
        );
    }
    if let (
        Some(r),
        Style::Classic {
            delete_badge: true, ..
        },
    ) = (layout.icon, &d.style)
    {
        let r = r.scaled(s);
        draw_delete_badge(&mut c, r.x, r.y, s);
    }
    // The dialog's own text and buttons, in the font it is set in; the
    // frame and a form's pages above pick their own.
    let text = text.dialog(d.font());
    let ink_scale = c.scale();
    for (r, line) in &layout.lines {
        text.draw(
            &mut c,
            text.ink_box(r.scaled(s), line, false, px, ink_scale),
            line,
            false,
            cs.button_text,
            Align::Left,
            px,
        );
    }
    if let (Some(lr), Some(field)) = (layout.field_label, &d.field) {
        draw_label(
            &mut c,
            text,
            text.ink_box(
                lr.scaled(s),
                &reprisekit::text::split_mnemonic(&field.label).0,
                false,
                px,
                ink_scale,
            ),
            &paint.label(&field.label),
            false,
            cs.button_text,
            Align::Left,
            px,
            s,
        );
    }
    draw_field(&mut c, theme, text, layout, d, caret, keyed);
    for (i, (r, b)) in layout.buttons.iter().zip(&d.buttons).enumerate() {
        // With no field to hold the focus, the default button has it and
        // wears the dotted focus rectangle. With one, a button Tab moved
        // to has it and takes the ring from the default.
        let (ring, focus) = match (&d.field, d.button_focus) {
            (None, _) => (b.default, b.default && dots),
            (Some(_), Some(f)) => (f == i, f == i && dots),
            (Some(_), None) => (b.default, false),
        };
        if b.action == DialogAction::ToggleUpdates {
            let checked = welcome_installs(d);
            let ptr = lit_of(lit, i);
            let (focus, ink) = (b.default && dots, cs.button_text);
            let r = *r;
            reprisekit::interfaces::draw_updates_box(
                &mut c, text, &paint, r, checked, ptr, focus, ink, px,
            );
            continue;
        }
        if b.choice.is_some() {
            let look = IconButton {
                default: ring && active,
                ptr: lit_of(lit, i),
                focus,
            };
            draw_icon_button(&mut c, theme, text, &paint, r.scaled(s), b, look, cues);
            continue;
        }
        draw_button(
            &mut c,
            text,
            &paint,
            r.scaled(s),
            &b.label,
            ring && active,
            lit_of(lit, i),
            b.enabled,
            focus,
            px,
        );
    }
    if let Some((f, l)) = layout.completion(d) {
        pathcomplete::draw(&f.complete, &mut c, text, &paint, &l, px);
    }
    c
}

/// Whether `d`, a Turn Off Computer panel, installs the prepared update.
fn welcome_installs(d: &Dialog) -> bool {
    matches!(&d.style, Style::Welcome(w) if w.panel.installs_updates())
}

/// `d`'s `access` part under the dialog node `ROOT`, in dialog
/// coordinates: its text, Run's labelled field, a form's controls, and the
/// buttons. Returns the node with the focus: the field, the
/// form's focused control, else the default button.
pub fn access(
    d: &Dialog,
    layout: &DialogLayout,
    text: &TextRenderer,
    px: u32,
    tree: &mut reprisekit::access::Tree,
) -> reprisekit::access::accesskit::NodeId {
    use reprisekit::access::{self as ax, ROOT};
    if let (Some(t), Some(client)) = (d.tray(), layout.page) {
        let lay = t.layout(text, px, (client.x, client.y));
        return t.access(tree, &lay, text, px);
    }
    let mut focus = None;
    if let Some(f) = d.form() {
        focus = f.form.access(tree, ROOT, text, px);
    }
    if let Some((first, _)) = layout.lines.first() {
        let all = layout.lines.iter().fold(*first, |u, (r, _)| u.union(r));
        tree.push(
            ROOT,
            "text",
            ax::label(all, &d.text.replace('\n', " "), true),
        );
    }
    if let (Some(fr), Some(field)) = (layout.field, &d.field) {
        let label = layout
            .field_label
            .map(|lr| tree.push(ROOT, "field label", ax::label(lr, &field.label, true)));
        let lay = combo::layout(&field.combo, fr, &layout.controls);
        focus = Some(combo::access_unlabelled(
            &field.combo,
            &lay,
            text,
            px,
            tree,
            ROOT,
            "field",
        ));
        let combo_id = reprisekit::access::Tree::id_of(ROOT, "field");
        // An editable combo's text input is what holds the keyboard, so it carries the name too.
        let edit_id = reprisekit::access::Tree::id_of(combo_id, "edit");
        for id in [combo_id, edit_id] {
            if let (Some(l), Some(n)) = (label, tree.get_mut(id)) {
                n.push_labelled_by(l);
            }
        }
        if let Some((f, l)) = layout.completion(d) {
            pathcomplete::access(&f.complete, &l, tree, combo_id);
        }
    }
    let mut default = None;
    for (i, (r, b)) in layout.buttons.iter().zip(&d.buttons).enumerate() {
        let n = if b.action == DialogAction::ToggleUpdates {
            let label = crate::text::split_mnemonic(&b.label).0;
            let role = reprisekit::access::accesskit::Role::CheckBox;
            ax::toggle(role, *r, &label, welcome_installs(d).into(), true)
        } else {
            ax::button(*r, &b.label, b.enabled, b.default)
        };
        let id = tree.push(ROOT, ("button", i), n);
        if b.default {
            default = Some(id);
        }
        if d.button_focus == Some(i) {
            focus = Some(id);
        }
    }
    focus.or(default).unwrap_or(ROOT)
}

/// A form dialog's form. `p` is the dialog's paint.
fn draw_form(
    c: &mut Canvas,
    p: &Paint,
    theme: &Theme,
    text: &TextRenderer,
    f: &FormDialog,
    cues: bool,
) {
    let px = theme.fonts.size_px;
    reprisekit::controls::form::draw(c, text, p, &f.form, cues, px);
}

/// The red exclamation badge on the Confirm Delete icon: a 12 px disc
/// with a white exclamation mark over the bottom-left corner of the 32 px
/// icon at (`x`, `y`).
pub fn draw_delete_badge(c: &mut Canvas, x: i32, y: i32, s: i32) {
    reprisekit::art::icons::DELETE_BADGE.paint(c, x + 3 * s, y + 18 * s, s);
}

/// Run's open drop list at `theme.scale` on a canvas of its own, which shows on a node over the
/// dialog so the list can reach past its edges: the list with its shadow, and the canvas's rect
/// in dialog px.
pub fn draw_drop(
    theme: &Theme,
    text: &TextRenderer,
    layout: &DialogLayout,
    d: &Dialog,
) -> Option<(Canvas, Rect)> {
    let f = d.field.as_ref().filter(|f| f.combo.open.is_some())?;
    let l = layout.list(d)?;
    let (s, shadow) = (theme.scale.max(1), combo::list_shadow(theme));
    let at = Rect::new(l.x, l.y, l.width + shadow, l.height + shadow);
    let mut c = Canvas::new((at.width * s).max(1) as u32, (at.height * s).max(1) as u32);
    let moved = |r: Rect| Rect::new(r.x - at.x, r.y - at.y, r.width, r.height);
    combo::draw_list(
        &mut c,
        text,
        &theme.paint(),
        &f.combo.items,
        f.combo.open,
        f.combo.top,
        f.combo.rows,
        moved(l),
        layout.scrollbar(d).map(moved),
        None,
        theme.fonts.size_px,
    );
    Some((c, at))
}
