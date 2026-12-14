use super::*;
use crate::raster::Canvas;
use reprisekit::cues::Cues;
use reprisekit::frame::FrameState;
use reprisekit::look::Paint;
use reprisekit::look::widgets::draw_button;
use reprisekit::pointer::{Interaction, Lit, lit_of};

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
    lit: Lit<usize>,
    cues: Cues,
    // Whether the dialog has the keyboard. An inactive one draws a grey
    // caption, no default ring and no focus rectangle.
    active: bool,
    preedit: Option<&reprisekit::textedit::Preedit>,
    // The clock its moving parts draw at while it has the keyboard, and its default button's
    // pulse.
    clock: Option<(std::time::Duration, reprisekit::anim::Pulse)>,
) -> Canvas {
    // A framed Welcome panel has no `power` layout and draws as a dialog.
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
    c.set_clock(clock.map(|(t, _)| t));
    if let Some((_, pulse)) = clock {
        c.set_pulse(pulse);
    }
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
        let at = (
            r.x + (r.width - ic.width as i32) / 2,
            r.y + (r.height - ic.height as i32) / 2,
        );
        let ic = reprisekit::icon::on_canvas(ic, &c, at, cs.button_text, s);
        c.blit_over(at.0, at.1, &ic);
    }
    if let Some(r) = layout
        .icon
        .filter(|_| d.form().is_some_and(FormDialog::badge))
    {
        let r = r.scaled(s);
        draw_delete_badge(&mut c, r.x, r.y, s);
    }
    for (i, (r, b)) in layout.buttons.iter().zip(&d.buttons).enumerate() {
        // The default button has the focus and wears the dotted focus rectangle.
        let (ring, focus) = (b.default, b.default && dots);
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
    c
}

/// Whether `d`, a Turn Off Computer panel, installs the prepared update.
fn welcome_installs(d: &Dialog) -> bool {
    matches!(&d.style, Style::Welcome(w) if w.panel.installs_updates())
}

/// `d`'s `access` part under the dialog node `ROOT`, in dialog coordinates: a form's controls,
/// or a Welcome panel's buttons. Returns the node with the focus: the form's focused control,
/// else the default button.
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

/// A form's open drop list at `theme.scale` on a canvas of its own, which shows on a node over
/// the dialog so the list can reach past its edges: the list with its shadow, and the canvas's
/// rect in dialog px.
pub fn draw_drop(theme: &Theme, text: &TextRenderer, d: &Dialog) -> Option<(Canvas, Rect)> {
    use reprisekit::controls::hosted::Hosted;
    let form = &d.form()?.form;
    let l = form.is_hosted().then(|| form.spots())?.first()?.rect;
    let (s, shadow) = (theme.scale.max(1), form.shadow(theme));
    let at = Rect::new(l.x, l.y, l.width + shadow, l.height + shadow);
    let mut c = Canvas::new((at.width * s).max(1) as u32, (at.height * s).max(1) as u32);
    form.draw_level(0, &mut c, (-at.x, -at.y), theme, text);
    Some((c, at))
}
