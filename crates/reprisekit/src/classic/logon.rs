//! Classic's login screen: the "Log On to Reprise" dialog centred on the desktop colour, Ease of
//! Access at the start of its button row when the host offers it. The lock fixes the name and
//! puts Switch User there instead; its now-playing strip sits in a raised panel the dialog's width
//! under it.

use crate::art::logo;
use crate::classic::indicator;
use crate::classic::widgets::{self, BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use crate::icon::ICON_SIZE;
use crate::logon::{
    Logon, LogonLayout, Notes, Part, fitted_label, fixed_name, media, message_lines,
    text as strings, wrapped_rows,
};
use crate::paint::Paint;
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::text::{Align, TextRenderer, split_mnemonic};
use crate::textedit::{Caret, TextEdit, edit_first_visible};
use crate::theme::Theme;

/// The client area under the caption, design px at 100% text: padding, label column, rows and
/// buttons.
const CLIENT_W: i32 = 352;
const PAD: i32 = 12;
/// The band sits one face row under the caption, with an etched rule under it.
const BAND_Y: i32 = 1;
const BAND_H: i32 = 64;
const RULE: i32 = 2;
const LOGO: i32 = 40;
const MARK_GAP: i32 = 10;
const LABEL_W: i32 = 90;
/// The widest the label column grows to for a question, and what it keeps clear of the field.
const LABEL_MAX: i32 = 200;
const LABEL_GAP: i32 = 6;
const ROW_H: i32 = 20;
const ROW_GAP: i32 = 8;
const MESSAGE_LINES: usize = 2;
/// The most rows the message grows to, for a long text shown whole and the Caps Lock notice.
const MESSAGE_MAX: usize = 5;
const BADGE_GAP: i32 = 6;
/// The Ease of Access mark's radius, inside the button's focus rectangle.
const EASE_MARK: f64 = 5.0;
/// The band's wordmark: the product's name, never translated.
const MARK: &str = "Reprise";
/// The now-playing panel's gap under the dialog.
const MEDIA_GAP: i32 = 8;

/// Every rect of the dialog, design px in the output's space.
struct Geometry {
    chrome: Chrome,
    label_x: i32,
    name: Rect,
    password: Rect,
    message: Rect,
    ok: Rect,
    cancel: Rect,
    power: Rect,
    switch: Rect,
    /// Ease of Access: a square button in Switch User's place.
    ease: Rect,
    badge: Rect,
}

/// A logon dialog's frame rects: the dialog, its caption, its client and the logo band.
struct Chrome {
    dialog: Rect,
    caption: Rect,
    client: Rect,
    band: Rect,
}

/// The dialog round a client `cw` x `ch` design px (`cw` at 100% text), centred on `output`, its
/// frame and caption from `theme`'s metrics and the band at the client's top.
fn chrome(theme: &Theme, output: Rect, cw: i32, ch: i32) -> Chrome {
    let u = theme.text;
    let s = theme.scale.max(1);
    let frame = theme.metrics.frame_width / s;
    let caption_h = theme.metrics.caption_height / s;
    let cw = u.len(cw);
    let (w, h) = (cw + 2 * frame, ch + 2 * frame + caption_h);
    let dialog = Rect::new(
        output.x + (output.width - w) / 2,
        output.y + (output.height - h) / 2,
        w,
        h,
    );
    let caption = Rect::new(dialog.x + frame, dialog.y + frame, cw, caption_h);
    let client = Rect::new(caption.x, caption.bottom(), cw, ch);
    let band = Rect::new(client.x, client.y + BAND_Y, cw, u.len(BAND_H));
    Chrome {
        dialog,
        caption,
        client,
        band,
    }
}

/// The frame and caption come from `theme`'s metrics; the client grows with its text size and
/// the message's `rows`.
fn geometry(theme: &Theme, output: Rect, rows: usize) -> Geometry {
    let u = theme.text;
    let name_y = BAND_Y + BAND_H + RULE + PAD;
    let password_y = name_y + ROW_H + ROW_GAP;
    let message_y = password_y + ROW_H + ROW_GAP;
    let buttons_y = message_y + rows as i32 * LINE_H + ROW_GAP;
    let chrome = chrome(theme, output, CLIENT_W, u.len(buttons_y + BUTTON_H + PAD));
    let (client, cw) = (chrome.client, chrome.client.width);
    let y = |v: i32| client.y + u.len(v);
    let span = |top: i32, h: i32| (y(top), y(top + h) - y(top));
    let field_x = client.x + u.len(PAD + LABEL_W);
    let row = |top: i32| {
        let (y, h) = span(top, ROW_H);
        Rect::new(field_x, y, client.right() - u.len(PAD) - field_x, h)
    };
    let (my, mh) = span(message_y, rows as i32 * LINE_H);
    let message = Rect::new(client.x + u.len(PAD), my, cw - 2 * u.len(PAD), mh);
    let (bw, bh) = (u.len(BUTTON_W), u.len(BUTTON_H));
    let button = |right: i32| Rect::new(right - bw, y(buttons_y), bw, bh);
    let power = button(client.right() - u.len(PAD));
    let cancel = button(power.x - u.len(BUTTON_GAP));
    let ok = button(cancel.x - u.len(BUTTON_GAP));
    Geometry {
        chrome,
        label_x: client.x + u.len(PAD),
        name: row(name_y),
        password: row(password_y),
        message,
        ok,
        cancel,
        power,
        switch: Rect::new(client.x + u.len(PAD), y(buttons_y), bw, bh),
        ease: Rect::new(client.x + u.len(PAD), y(buttons_y), bh, bh),
        badge: Rect::new(
            power.right() - ICON_SIZE,
            message.bottom() - ICON_SIZE,
            ICON_SIZE,
            ICON_SIZE,
        ),
    }
}

/// The message's rows: the lines of the heading or of a text shown whole, wrapped as [`draw`] does
/// at the theme's scale, plus one while the Caps Lock notice shows; never fewer than two.
fn message_rows(m: &Logon, theme: &Theme, text: &TextRenderer) -> usize {
    let s = theme.scale.max(1);
    let badge = m.layout.as_ref().map_or(0, |_| ICON_SIZE + BADGE_GAP);
    let width = (theme.text.len(CLIENT_W) - 2 * theme.text.len(PAD) - badge) * s;
    let lines = (m.heading().into_iter().chain(m.whole_texts()))
        .map(|t| wrapped_rows(text.for_output(s), &t, width, theme.fonts.size_px))
        .max()
        .unwrap_or(0);
    (lines + usize::from(m.caps_lock)).clamp(MESSAGE_LINES, MESSAGE_MAX)
}

/// The message's width in device px at scale `s`: up to the badge while it shows.
fn message_width(m: &Logon, g: &Geometry, s: i32) -> i32 {
    match m.layout {
        Some(_) => (g.badge.x - BADGE_GAP - g.message.x) * s,
        None => g.message.width * s,
    }
}

/// The message's lines, `width` device px wide at `px` in `rows`: the Caps Lock notice, then
/// what the screen says.
fn said_lines(
    m: &Logon,
    text: &TextRenderer,
    width: i32,
    px: u32,
    rows: usize,
) -> Vec<crate::text::Cut<'static>> {
    let mut lines = Vec::new();
    if m.caps_lock {
        lines.push(
            text.ellipsize(&strings::caps_lock(), width, false, px)
                .into_owned(),
        );
    }
    if let Some(msg) = m.said() {
        let room = rows - lines.len();
        lines.extend(message_lines(text, &msg, width, px, room));
    }
    lines
}

/// The rows `l` was laid out with: the count whose dialog it is.
fn laid_rows(theme: &Theme, l: &LogonLayout) -> usize {
    (MESSAGE_LINES..=MESSAGE_MAX)
        .find(|&n| Some(geometry(theme, l.output, n).chrome.dialog) == l.dialog)
        .unwrap_or(MESSAGE_LINES)
}

pub fn layout(m: &Logon, theme: &Theme, text: &TextRenderer, output: Rect) -> LogonLayout {
    laid_out(m, theme, text, output, message_rows(m, theme, text))
}

/// The label column's width in design px, wide enough for the question asked in it.
fn label_width(m: &Logon, theme: &Theme, text: &TextRenderer) -> i32 {
    let (u, s) = (theme.text, theme.scale.max(1));
    let asked = m.prompt.as_ref().map_or(0, |q| {
        let w = (text.for_output(s)).measure(&q.text, false, theme.fonts.size_px);
        (w + s - 1) / s + u.len(LABEL_GAP)
    });
    asked.clamp(u.len(LABEL_W), u.len(LABEL_MAX))
}

/// [`layout`] with the message `rows` tall.
fn laid_out(
    m: &Logon,
    theme: &Theme,
    text: &TextRenderer,
    output: Rect,
    rows: usize,
) -> LogonLayout {
    let mut g = geometry(theme, output, rows);
    let field_x = g.label_x + label_width(m, theme, text);
    for field in [&mut g.name, &mut g.password] {
        *field = Rect::new(field_x, field.y, field.right() - field_x, field.height);
    }
    // Without Shut Down... the row stays right-aligned: OK and Cancel move into its place.
    let (ok, cancel) = match m.offers_power() {
        true => (g.ok, g.cancel),
        false => (g.cancel, g.power),
    };
    let mut parts = vec![
        (Part::Name, g.name),
        (Part::Password, g.password),
        (Part::Submit, ok),
        (Part::Cancel, cancel),
    ];
    if m.offers_power() {
        parts.push((Part::Power, g.power));
    }
    if m.unlocking() && m.offers_switch_user() {
        parts.push((Part::SwitchUser, g.switch));
    }
    if m.offers_ease_of_access() {
        parts.push((Part::EaseOfAccess, g.ease));
    }
    if m.layout.is_some() {
        parts.push((Part::Layout, g.badge));
    }
    let u = theme.text;
    let media = m.media.as_ref().map(|_| {
        let (_, h) = media::size(u);
        let d = g.chrome.dialog;
        let pad = u.len(media::PAD);
        let panel = Rect::new(d.x, d.bottom() + u.len(MEDIA_GAP), d.width, h + 2 * pad);
        parts.extend(media::buttons(u, panel.inset(pad)));
        panel
    });
    LogonLayout {
        output,
        parts,
        dialog: Some(g.chrome.dialog),
        said: Some(g.message),
        media,
    }
}

/// The message rows, the badge at their end included, for the notes; for the badge too while `l`
/// has one, as the rows narrow for it.
pub fn notes(theme: &Theme, l: &LogonLayout) -> Notes {
    let g = geometry(theme, l.output, laid_rows(theme, l));
    Notes {
        said: Some(g.message),
        badge: l.rect(Part::Layout).map(|_| g.message),
    }
}

/// Where `draw` paints from the model on a dialog that stays where `l` puts it: the title, the
/// rows with their labels, the message rows and the buttons.
pub fn live(theme: &Theme, l: &LogonLayout) -> Vec<Rect> {
    let g = geometry(theme, l.output, laid_rows(theme, l));
    let row = |r: Rect| Rect::new(g.label_x, r.y, r.right() - g.label_x, r.height);
    let parts = l.parts.iter().map(|&(_, r)| r);
    [g.chrome.caption, row(g.name), row(g.password), g.message]
        .into_iter()
        .chain(parts)
        .chain(l.media)
        .collect()
}

/// `c` covers `l.output` at scale `s`; `theme` is the output's (`Theme::scaled(s)`) and `text`
/// its renderer.
pub fn draw(
    c: &mut Canvas,
    m: &Logon,
    l: &LogonLayout,
    theme: &Theme,
    text: &TextRenderer,
    s: i32,
) {
    let rows = laid_rows(theme, l);
    let g = geometry(theme, l.output, rows);
    let o = l.output;
    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height).scaled(s);
    let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
    let p = Paint {
        s,
        access_keys: theme.access_keys || m.underlined,
        ..theme.paint()
    };
    let cs = &theme.colors;
    draw_chrome(c, &g.chrome, &m.title(), m.over_picture, theme, text, o, s);

    let field_of = |part: Part, usual: Rect| l.rect(part).unwrap_or(usual);
    let name = field_of(Part::Name, g.name);
    let label_w = (name.x - g.label_x) * s;
    let label_at = |row: Rect| Rect::new((g.label_x - o.x) * s, row.y, label_w, row.height);
    let label = |c: &mut Canvas, row: Rect, name: &str| {
        let (text, name) = fitted_label(text, name, label_w, px);
        let r = label_at(row);
        let name = p.label(&name);
        widgets::draw_label(c, text, r, &name, false, cs.button_text, Align::Left, px, s);
    };
    let caret = |part: Part| Caret::new(m.focus == part && !m.busy, true);
    let name = at(name);
    // The lock's user name is fixed, so its label carries no access key.
    let user_name = if m.unlocking() {
        split_mnemonic(&strings::user_name()).0.replace('&', "&&")
    } else {
        strings::user_name()
    };
    label(c, name, &user_name);
    let short = short_name(m, text, name.width - 2 * widgets::FIELD_PAD * s, px);
    let shown = short.as_ref().unwrap_or(&m.name);
    field(c, text, &p, name, shown, caret(Part::Name), px);
    let password = at(field_of(Part::Password, g.password));
    match &m.prompt {
        // The conversation's text has no access keys: an `&` in it is drawn as is.
        Some(q) => {
            let asked = text.ellipsize(&q.text, label_w, false, px);
            let r = label_at(password);
            text.pinned(asked.lang)
                .draw(c, r, &asked.text, false, cs.button_text, Align::Left, px);
        }
        None => label(c, password, &strings::password()),
    }
    let shown = if m.password.is_secret() {
        m.password.masked()
    } else {
        m.password.clone()
    };
    field(c, text, &p, password, &shown, caret(Part::Password), px);

    let message = at(g.message);
    let badge = at(g.badge);
    let width = message_width(m, &g, s);
    let lines = said_lines(m, text, width, px, rows);
    let line_h = message.height / rows as i32;
    for (i, line) in lines.iter().enumerate() {
        let r = Rect::new(message.x, message.y + i as i32 * line_h, width, line_h);
        let r = text.line_box(r, false, px);
        let room = Rect::new(
            r.x,
            password.bottom(),
            r.width,
            r.bottom() - password.bottom(),
        );
        (text.pinned(line.lang)).draw_tall(
            c,
            r,
            room,
            &line.text,
            false,
            cs.button_text,
            Align::Left,
            px,
        );
    }
    if let Some(short) = &m.layout {
        // The badge is the taskbar's picture: its label keeps the 100% size.
        let b = indicator::draw_layout(text, cs, short, badge.width, theme.text.base_px(px));
        c.blit_canvas(badge.x, badge.y, &b);
        if m.focus == Part::Layout {
            crate::paint::draw_focus_ring(c, badge, s, cs.hilight_text);
        }
    }

    let default = match m.focus {
        Part::Submit | Part::Cancel | Part::Power | Part::SwitchUser | Part::EaseOfAccess => {
            m.focus
        }
        _ => Part::Submit,
    };
    // No Alt chord presses a button, so their access keys stay hidden.
    let buttons = Paint {
        access_keys: false,
        ..p
    };
    for (part, caption) in [
        (Part::Submit, strings::ok()),
        (Part::Cancel, strings::cancel()),
        (Part::Power, strings::shut_down()),
        (Part::SwitchUser, strings::switch_user()),
        // The mark is drawn over it below.
        (Part::EaseOfAccess, String::new()),
    ] {
        let Some(r) = l.rect(part) else { continue };
        let enabled = !m.busy || part == Part::Power;
        widgets::draw_button(
            c,
            text,
            &p,
            at(r),
            &buttons.label(&caption),
            enabled && part == default,
            m.lit == Some((part, Interaction::Pressed)),
            enabled,
            m.focus == part,
            px,
        );
    }
    if let Some(r) = l.rect(Part::EaseOfAccess) {
        let r = at(r);
        let pushed = i32::from(m.lit == Some((Part::EaseOfAccess, Interaction::Pressed))) * s;
        let ink = if m.busy { cs.gray_text } else { cs.button_text };
        let side = r.height / s;
        let at = (r.x + pushed, r.y + pushed);
        let ink = crate::shape::premul(ink, 255);
        crate::logon::draw_ease_mark(c, at, (side, side), EASE_MARK, ink, s);
    }
    if let (Some(np), Some(panel)) = (&m.media, l.media) {
        let r = at(panel);
        c.fill_rect(r, cs.button_face);
        c.edge_t(r, EdgeStyle::WindowRaised, cs, s);
        let inside = r.inset(2 * s);
        let strip = panel.inset(theme.text.len(media::PAD));
        for (line, words) in media::lines(np, theme.text, strip) {
            let r = text.line_box(at(line), false, px);
            let words = text.ellipsize(words, r.width, false, px);
            let ink = cs.button_text;
            (text.pinned(words.lang)).draw_tall(
                c,
                r,
                inside,
                &words.text,
                false,
                ink,
                Align::Left,
                px,
            );
        }
    }
}

/// The backdrop (none `over_picture`), the dialog's frame, its caption titled `title` and the logo
/// band, `o` the output.
#[expect(clippy::too_many_arguments)]
fn draw_chrome(
    c: &mut Canvas,
    ch: &Chrome,
    title: &str,
    over_picture: bool,
    theme: &Theme,
    text: &TextRenderer,
    o: Rect,
    s: i32,
) {
    let at = |r: Rect| Rect::new(r.x - o.x, r.y - o.y, r.width, r.height).scaled(s);
    let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
    let cs = &theme.colors;
    if !over_picture {
        c.fill_rect(at(o), cs.background);
    }

    let dialog = at(ch.dialog);
    c.fill_rect(dialog, cs.button_face);
    c.edge_t(dialog, EdgeStyle::WindowRaised, cs, s);
    let caption = at(ch.caption);
    c.fill_rect(caption, cs.gradient_active_title);
    let ramp = widgets::caption_ramp(caption.width, 0, s);
    c.hgradient_stepped(
        Rect {
            width: ramp,
            ..caption
        },
        cs.active_title,
        cs.gradient_active_title,
    );
    let title_at = Rect::new(
        caption.x + 4 * s,
        caption.y,
        caption.width - 8 * s,
        caption.height,
    );
    text.draw(c, title_at, title, true, cs.title_text, Align::Left, px);

    let band = at(ch.band);
    c.hgradient_stepped(band, cs.active_title, cs.gradient_active_title);
    let rule = Rect::new(band.x, band.bottom(), band.width, s);
    c.fill_rect(rule, cs.button_shadow);
    c.fill_rect(
        Rect {
            y: rule.bottom(),
            ..rule
        },
        cs.button_hilight,
    );
    let pad = theme.text.len(PAD) * s;
    let mark_x = band.x + pad;
    let mark_y = band.y + (band.height - LOGO * s) / 2;
    logo::draw_any(c, mark_x, mark_y, LOGO * s, cs.title_text);
    let word_x = mark_x + (LOGO + MARK_GAP) * s;
    let word = Rect::new(word_x, band.y, band.right() - pad - word_x, band.height);
    text.draw(c, word, MARK, true, cs.title_text, Align::Left, px * 2);
}

/// The lock's name field when both names of its user are wider than `width`: the full name gives way.
fn short_name(m: &Logon, text: &TextRenderer, width: i32, px: u32) -> Option<TextEdit> {
    let user = m.users.first().filter(|_| m.unlocking())?;
    let named = user.named();
    if !text.cuts(&named.text, width, false, px) {
        return None;
    }
    let cut = text.ellipsize_keeping(&named.text, named.keep, width, false, px);
    Some(fixed_name(cut.text.into_owned()))
}

/// A sunken field showing `edit`, from its start without the focus; a read-only one keeps the
/// face colour.
fn field(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    edit: &TextEdit,
    caret: Caret,
    px: u32,
) {
    let inner = widgets::draw_sunken_field(c, p, r, p.cs.window);
    if edit.is_read_only() {
        c.fill_rect(r.inset(2 * p.s), p.cs.button_face);
    }
    let first = match caret.focused() {
        true => edit_first_visible(text, edit, inner.width, px, 0),
        false => 0,
    };
    widgets::draw_edit(c, text, edit, inner, px, p, caret, first);
}

pub mod security;

#[cfg(test)]
mod tests;
