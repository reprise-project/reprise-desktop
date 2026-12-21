use crate::controls::columns::Strip;
use crate::controls::combo::{self, ComboLit};
use crate::controls::peakmeter::{self, Ballistics};
use crate::flyout;
use crate::look::Paint;
use crate::look::widgets::{
    draw_disabled_label, draw_disabled_label_tall, draw_focus_ring, draw_glyph_button,
    draw_hscrollbar, draw_label, draw_link, draw_media_button, draw_vertical_trackbar,
};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::shape::Glyph;
use crate::text::{Align, Cut, DialogFont, TextRenderer};
use crate::textedit::Caret;
use crate::theme::Theme;

use super::layout::{ColumnLayout, Layout, StripLayout};
use super::{
    Column, Dir, Focus, MAX_SHOWN, METER_FRAME, NAME_PAD, NowPlaying, Part, Pick, SPEAKER, STEPS,
    Transport, VolumePopup, combo_focus, input, output, settings,
};

/// The panel, top to bottom, its border drawn over `under`; the focus ring shows once a key was pressed, the link underlines while lit, and an open device list draws last, over the columns.
pub fn draw(
    c: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    vp: &VolumePopup,
    lay: &Layout,
    under: flyout::Backdrop,
) {
    let text = text.dialog(DialogFont::ShellDlg);
    vp.hover.styled.set(theme.look.lights_pointer());
    let p = &Paint {
        s: 1,
        ..theme.paint()
    };
    let cs = p.cs;
    let px = theme.fonts.size_px;
    let one;
    let at_1 = if theme.scale == 1 {
        theme
    } else {
        one = Theme {
            scale: 1,
            ..theme.clone()
        };
        &one
    };
    flyout::draw_shadow(at_1, c, lay.panel);
    flyout::draw_panel(at_1, c, lay.panel, cs.button_face, under);
    for (dir, label, r) in [
        (Dir::Output, &output(), lay.output_label),
        (Dir::Input, &input(), lay.input_label),
    ] {
        let combo = vp.combo(dir);
        let r = text.line_box(r, false, px);
        if combo.enabled {
            draw_label(c, text, p, r, label, cs.button_text, Align::Right, px);
        } else {
            draw_disabled_label(c, text, p, r, label, Align::Right, px, None);
        }
        draw_combo(c, text, p, vp, Pick::Device(dir), lay.combo(dir), px);
    }
    let sep = lay.separator;
    c.etched_divider_t(sep.x, sep.right() - 1, sep.y, cs, 1);
    if let Some(d) = lay.divider {
        c.etched_vline_t(d.x, d.y, d.bottom(), cs, 1);
    }
    // Names are told apart across every live program, scrolled out or not, so one keeps its cut
    // as its twin scrolls in and out of view. Program columns share one width.
    let live_program = |col: &Column| col.key.is_some() && col.volume.enabled;
    let room = (vp.columns.iter().zip(&lay.columns))
        .filter(|(col, _)| live_program(col))
        .find_map(|(_, cl)| cl.as_ref())
        .map(|cl| name_room(text.line_box(cl.label, false, px)));
    let names: Vec<(&str, i32)> = (vp.columns.iter())
        .filter(|col| live_program(col))
        .filter_map(|col| Some((col.label.as_str(), room?)))
        .collect();
    let mut names = text.ellipsize_apart(&names, false, px).into_iter();
    for (i, (col, cl)) in vp.columns.iter().zip(&lay.columns).enumerate() {
        let name = live_program(col).then(|| names.next()).flatten();
        if let Some(cl) = cl {
            draw_column(c, text, p, vp, i, col, cl, name, px);
        }
    }
    if let Some(bar) = lay.bar {
        let lit = match vp.ptr.lit() {
            Some((Part::Bar(h), how)) => Some((h, how)),
            _ => None,
        };
        let apps = vp.columns.len() - 1;
        draw_hscrollbar(c, p, bar, vp.first, MAX_SHOWN, apps, lit);
    }
    if let (Some(np), Some(st)) = (&vp.playing, &lay.strip) {
        draw_strip(c, text, p, vp, np, st, px);
    }
    let link = text.line_box(lay.settings, false, px);
    let hot = vp.ptr.of(Part::Settings) != Interaction::Idle;
    draw_link(c, text, p, link, &settings(), hot, px);
    if vp.cues && vp.focus == Focus::Settings {
        draw_focus_ring(c, p, lay.settings, cs.button_text);
    }
    if let Some(d) = vp.open_list()
        && let (Some(combo), Some(cl)) = (vp.pick(d), lay.pick(d))
    {
        combo::draw_list_rows(
            c,
            text,
            p,
            &combo.items,
            combo.open,
            combo.top,
            combo.rows,
            cl.list,
            cl.scrollbar,
            None,
            px,
            cl.row_h,
        );
    }
}

fn draw_combo(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    vp: &VolumePopup,
    pick: Pick,
    cl: &combo::Layout,
    px: u32,
) {
    let Some(combo) = vp.pick(pick) else { return };
    let lit = vp.ptr.of(Part::Combo(pick));
    combo::draw(
        c,
        text,
        p,
        combo,
        cl,
        vp.focus == combo_focus(pick),
        vp.cues,
        Caret::default(),
        ComboLit {
            frame: lit,
            drop: lit,
        },
        px,
    );
}

/// The width a program's name is cut to, inside its name row's text box.
fn name_room(label: Rect) -> i32 {
    label.width - 2 * NAME_PAD
}

/// The whole name of the program column whose name row holds (`x`, `y`), when the column cuts
/// it to fit: the host shows it in a tip once the pointer rests there. `None` on master, on a
/// name drawn whole and while a list is open.
pub fn cut_name(
    vp: &VolumePopup,
    theme: &Theme,
    text: &TextRenderer,
    lay: &Layout,
    x: i32,
    y: i32,
) -> Option<(usize, String)> {
    if vp.open_list().is_some() {
        return None;
    }
    let text = text.dialog(DialogFont::ShellDlg);
    let px = theme.fonts.size_px;
    let (i, col, cl) =
        (vp.columns.iter().zip(&lay.columns).enumerate()).find_map(|(i, (col, cl))| {
            let cl = cl.as_ref()?;
            cl.label.contains(x, y).then_some((i, col, cl))
        })?;
    let room = name_room(text.line_box(cl.label, false, px));
    (col.key.is_some() && col.volume.enabled && text.cuts(&col.label, room, false, px))
        .then(|| (i, col.label.clone()))
}

/// A column's level in percent.
pub(super) fn level_text(col: &Column) -> String {
    let percent = (col.volume.pos * 100 / (STEPS - 1)) as i64;
    tr!("volumepopup-level", percent = percent)
}

/// Column `i`, a live program's `name` cut to its row.
#[expect(clippy::too_many_arguments)]
pub(super) fn draw_column(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    vp: &VolumePopup,
    i: usize,
    col: &Column,
    cl: &ColumnLayout,
    name: Option<Cut>,
    px: u32,
) {
    let cs = p.cs;
    let live = col.volume.enabled;
    if let (Some(icon), Some(r)) = (&col.icon, cl.icon) {
        let icon = crate::icon::on_ground(icon, cs.button_face, cs.button_text, p.s);
        c.blit_over(r.x, r.y, &icon);
    }
    // A row is 13 px at 100%; a face whose line is taller draws in its line, baseline kept.
    let (label, level_row) = (
        text.line_box(cl.label, false, px),
        text.line_box(cl.level, false, px),
    );
    let top = cl.icon.map_or(cl.rect.y, |r| r.bottom());
    let room = Rect::new(label.x, top, label.width, label.bottom() - top);
    if !live {
        draw_disabled_label_tall(c, text, p, label, room, &col.label, Align::Center, px, None);
    } else if col.key.is_none() {
        let (ink, align) = (cs.button_text, Align::Center);
        text.draw_marked_tall(
            c,
            label,
            room,
            &p.label(&col.label),
            false,
            ink,
            align,
            px,
            p.s,
        );
    } else {
        // A program's name is plain text: an `&` in it is no access key.
        let name = name.unwrap_or_else(|| text.ellipsize(&col.label, name_room(label), false, px));
        text.pinned(name.lang).draw_tall(
            c,
            label,
            room,
            &name.text,
            false,
            cs.button_text,
            Align::Center,
            px,
        );
    }
    let level = level_text(col);
    if live && !col.mute {
        text.draw(
            c,
            level_row,
            &level,
            false,
            cs.button_text,
            Align::Center,
            px,
        );
    } else {
        draw_disabled_label(c, text, p, level_row, &level, Align::Center, px, None);
    }
    draw_vertical_trackbar(
        c,
        p,
        &cl.track,
        live && !col.mute,
        vp.focus == Focus::Thumb(i),
        vp.ptr.of(Part::Thumb(i)),
    );
    if let (Some(m), Some(r)) = (&col.meter, cl.meter) {
        peakmeter::draw(c, p, &m.meter(live && !col.mute), &peakmeter::layout(r));
        ask_meter_frame(c, m, r);
    }
    let glyph = if col.mute {
        Glyph::SpeakerMuted
    } else {
        Glyph::Speaker
    };
    draw_glyph_button(
        c,
        text,
        p,
        cl.mute,
        (glyph, p.text.icon(SPEAKER)),
        live,
        vp.ptr.of(Part::Mute(i)),
        live && vp.cues && vp.focus == Focus::Mute(i),
        px,
    );
    if vp.cues && live && vp.focus == Focus::Thumb(i) {
        draw_focus_ring(c, p, cl.track.bounds, cs.button_text);
    }
    if let Some(ol) = &cl.output {
        draw_combo(c, text, p, vp, Pick::App(i), ol, px);
    }
}

/// A moving meter asks for its next frame [`METER_FRAME`] on, until it rests on its last level.
fn ask_meter_frame(c: &mut Canvas, m: &Ballistics, r: Rect) {
    if !m.resting() {
        c.ask_frame(METER_FRAME, r);
    }
}

/// Redraws only the shown meters' lights over the panel drawn last, for a frame that moves
/// them alone ([`Canvas::motion_only`]), and reports each as the frame's damage. False, drawing
/// nothing, while a list lies over the columns: the host draws the whole panel then.
pub fn draw_meters(c: &mut Canvas, theme: &Theme, vp: &VolumePopup, lay: &Layout) -> bool {
    if vp.open_list().is_some() {
        return false;
    }
    let p = &Paint {
        s: 1,
        ..theme.paint()
    };
    for (col, cl) in vp.columns.iter().zip(&lay.columns) {
        let (Some(m), Some(r)) = (&col.meter, cl.as_ref().and_then(|cl| cl.meter)) else {
            continue;
        };
        let on = col.volume.enabled && !col.mute;
        let light = peakmeter::draw_light(c, p, &m.meter(on), &peakmeter::layout(r));
        c.report_damage(light);
        ask_meter_frame(c, m, r);
    }
    true
}

pub(super) fn draw_strip(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    vp: &VolumePopup,
    np: &NowPlaying,
    st: &StripLayout,
    px: u32,
) {
    let cs = p.cs;
    let sep = st.separator;
    c.etched_divider_t(sep.x, sep.right() - 1, sep.y, cs, 1);
    let lines = [(st.title, &np.title)]
        .into_iter()
        .chain(st.artist.map(|r| (r, &np.artist)));
    for (r, line) in lines {
        let r = text.line_box(r, false, px);
        let cut = text.ellipsize(line, r.width, false, px);
        text.pinned(cut.lang).draw_tall(
            c,
            r,
            st.rect,
            &cut.text,
            false,
            cs.button_text,
            Align::Left,
            px,
        );
    }
    for t in Transport::ALL {
        let (glyph, _) = np.glyph(t);
        draw_media_button(
            c,
            text,
            p,
            st.button(t),
            glyph,
            np.can(t),
            vp.ptr.of(Part::Media(t)),
            vp.cues && vp.focus == Focus::Media(t),
            px,
        );
    }
}
