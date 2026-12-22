//! The security page in the interface in force.

use crate::interface::Interface;
use crate::look::Paint;
use crate::look::widgets::draw_button;
use crate::pointer::lit_of;
use crate::raster::{Canvas, Rect};
use crate::security::{Part, Security, SecurityLayout};
use crate::text::TextRenderer;
use crate::theme::Theme;
use crate::{blue, classic, glass};

pub fn security_layout(
    m: &Security,
    theme: &Theme,
    text: &TextRenderer,
    output: Rect,
) -> SecurityLayout {
    match m.interface {
        Interface::Classic => classic::logon::security::layout(m, theme, output),
        Interface::Blue => blue::logon::security::layout(m, theme, text, output),
        Interface::Glass => glass::logon::security::layout(m, theme, text, output),
    }
}

/// `c` covers `l.output` at scale `s`; Glass leaves it clear round its parts for the host's
/// wallpaper, but under a High Contrast scheme fills it.
pub fn draw_security(
    c: &mut Canvas,
    m: &Security,
    l: &SecurityLayout,
    theme: &Theme,
    text: &TextRenderer,
    s: i32,
) {
    match m.interface {
        Interface::Classic => classic::logon::security::draw(c, m, l, theme, text, s),
        Interface::Blue => {
            blue::logon::security::draw(c, m, l, theme, text, s);
            draw_cancel(c, m, l, theme, text, s);
        }
        Interface::Glass => {
            glass::logon::security::draw(c, m, l, theme, text, s);
            if glass::logon::security::in_contrast(theme) {
                draw_cancel(c, m, l, theme, text, s);
            }
        }
    }
}

/// Cancel as the look's push button.
fn draw_cancel(
    c: &mut Canvas,
    m: &Security,
    l: &SecurityLayout,
    theme: &Theme,
    text: &TextRenderer,
    s: i32,
) {
    let Some(r) = l.rect(Part::Cancel) else {
        return;
    };
    let o = l.output;
    let at = Rect::new(r.x - o.x, r.y - o.y, r.width, r.height).scaled(s);
    let p = Paint { s, ..theme.paint() };
    let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
    let part = Part::Cancel;
    let ptr = lit_of(m.lit, part);
    let focus = m.focus == part;
    let label = m.name_of(part);
    draw_button(c, text, &p, at, &label, focus, ptr, true, focus, px);
}
