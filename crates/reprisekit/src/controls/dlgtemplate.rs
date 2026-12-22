//! The fixed templates the shell's own prompts are built on (Run, delete confirmations, key aid
//! prompts, desktop notices): a width, icon margins, text wrap and a button row. [`layout`] works
//! in whole-dialog coordinates under a [`FRAME`] px frame and [`CAPTION_H`] caption, for 100%
//! text; [`Layout::grown`] puts it at the text size. A program whose frame the compositor draws
//! takes [`Layout::client`] and [`form`], which grows with the form.

use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H, ROW_H};
use crate::controls::combo::Combo;
use crate::controls::form::{BAND_ABOVE, Control, Form, Item};
use crate::controls::msgbox;
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, split_mnemonic, wrap};
use crate::theme::TextUnits;

pub const FRAME: i32 = 3;
pub const CAPTION_H: i32 = 18;
pub const ICON_PX: i32 = 32;
/// Confirm Folder Delete's text box height, however short the question.
pub const FOLDER_TEXT_H: i32 = 51;
/// The 100% room each side of a button's label: it clears the focus ring 4 px inside the edge.
const BUTTON_LABEL_PAD: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Run,
    MessageBox,
    MultiDelete,
    ShellNotice,
    KeyAid,
}

struct Metrics {
    /// The whole dialog's width at 100%, or `None` for the text's own width: its client then
    /// wraps the text at [`msgbox::WRAP_W`] at the text size.
    width: Option<i32>,
    left: i32,
    top: i32,
    icon_gap: i32,
    line_pitch: i32,
    field_gap: i32,
    button_gap: i32,
    right: i32,
    button_right: i32,
    field_right: i32,
    bottom: i32,
    centered: bool,
    text_dy: i32,
    button_w: i32,
    button_pitch: i32,
}

impl Metrics {
    /// The height of `rows` rows of buttons, as far apart as the buttons in one.
    fn button_rows_h(&self, rows: i32) -> i32 {
        BUTTON_H + (rows - 1) * (BUTTON_H + self.button_pitch)
    }

    /// The width of `n` buttons `button_w` wide side by side.
    fn button_row_w(&self, n: i32, button_w: i32) -> i32 {
        n * button_w + (n - 1).max(0) * self.button_pitch
    }

    /// Where a row of buttons `row_w` wide starts in a dialog `w` wide.
    fn button_x(&self, w: i32, row_w: i32) -> i32 {
        match self.centered {
            true => (w - row_w) / 2,
            false => w - self.button_right - row_w,
        }
    }
}

const KEY_AID_TOP: i32 = 9;
pub const KEY_AID_TEXT_H: i32 = 7 * LINE_H;
const KEY_AID_BUTTONS: i32 = 129;

impl Template {
    fn metrics(self) -> Metrics {
        match self {
            Template::Run => Metrics {
                width: Some(347),
                left: 14,
                top: 19,
                icon_gap: 11,
                line_pitch: LINE_H,
                field_gap: 10,
                button_gap: 33,
                right: 14,
                button_right: 14,
                field_right: 15,
                bottom: 20,
                centered: false,
                text_dy: 0,
                button_w: BUTTON_W,
                button_pitch: BUTTON_GAP,
            },
            Template::MessageBox => Metrics {
                width: Some(419),
                left: 17,
                top: 17,
                icon_gap: 16,
                line_pitch: LINE_H,
                field_gap: 10,
                button_gap: 26,
                right: 24,
                button_right: 13,
                field_right: 24,
                bottom: 14,
                centered: false,
                text_dy: 0,
                button_w: 80,
                button_pitch: 7,
            },
            Template::MultiDelete => Metrics {
                width: Some(419),
                left: 17,
                top: 17,
                icon_gap: 16,
                line_pitch: LINE_H,
                field_gap: 10,
                button_gap: 26,
                right: 14,
                button_right: 14,
                field_right: 14,
                bottom: 16,
                centered: false,
                text_dy: 7,
                button_w: 87,
                button_pitch: 7,
            },
            Template::KeyAid => Metrics {
                width: Some(410),
                left: 18,
                top: KEY_AID_TOP,
                icon_gap: 0,
                line_pitch: LINE_H,
                field_gap: 10,
                button_gap: KEY_AID_BUTTONS - KEY_AID_TOP - KEY_AID_TEXT_H - 21,
                right: 18,
                button_right: 83,
                field_right: 18,
                bottom: 11,
                centered: false,
                text_dy: 0,
                button_w: 75,
                button_pitch: 12,
            },
            Template::ShellNotice => Metrics {
                width: None,
                left: 14,
                top: 12,
                icon_gap: 19,
                line_pitch: LINE_H,
                field_gap: 10,
                button_gap: 17,
                right: 10,
                button_right: 10,
                field_right: 10,
                bottom: 14,
                centered: true,
                text_dy: 0,
                button_w: BUTTON_W,
                button_pitch: BUTTON_GAP,
            },
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Fields<'a> {
    pub text: &'a str,
    pub icon: bool,
    pub field: bool,
    /// The button labels, `&` before an access key; every button takes the widest one's width.
    /// Those too wide side by side for the box go in two rows.
    pub buttons: &'a [String],
    /// The height the text's room takes at least; a text that fills it gets a line more, so
    /// its last line keeps a blank line under it.
    pub text_h: Option<i32>,
    /// The widest client width as drawn that the screen leaves, 0 for no limit: a template wider
    /// than it narrows, and its text wraps there.
    pub max_w: i32,
    /// The tallest client height as drawn that the work area leaves, 0 for no limit: a text too
    /// tall for it loses rows before its last one.
    pub max_h: i32,
}

impl Fields<'_> {
    /// The most rows of text a box on `cm` with `button_rows` rows of buttons, no taller than
    /// [`Fields::max_h`], holds, at least one.
    fn most_rows(&self, cm: &Metrics, button_rows: i32, u: TextUnits) -> usize {
        if self.max_h == 0 {
            return usize::MAX;
        }
        let field = i32::from(self.field) * (cm.field_gap + ROW_H);
        let blank = self.text_h.map_or(0, |_| cm.line_pitch);
        let buttons = cm.button_rows_h(button_rows);
        let around = cm.top + blank + field + cm.button_gap + buttons + cm.bottom;
        ((u.within(self.max_h) - around - LINE_H) / cm.line_pitch + 1).max(1) as usize
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    pub size: (i32, i32),
    pub icon: Option<Rect>,
    pub lines: Vec<(Rect, String)>,
    pub field_label: Option<Rect>,
    pub field: Option<Rect>,
    pub buttons: Vec<Rect>,
}

impl Layout {
    pub fn client(mut self) -> Layout {
        let (dx, dy) = (FRAME, FRAME + CAPTION_H);
        let mv = |r: &mut Rect| {
            r.x -= dx;
            r.y -= dy;
        };
        [&mut self.icon, &mut self.field_label, &mut self.field]
            .into_iter()
            .flatten()
            .for_each(mv);
        self.lines.iter_mut().for_each(|(r, _)| mv(r));
        self.buttons.iter_mut().for_each(mv);
        self.size = (self.size.0 - 2 * FRAME, self.size.1 - 2 * FRAME - CAPTION_H);
        self
    }

    /// How far right of the icon's left edge the text starts, when it keeps that at every text
    /// size: beside an icon with no field below. The icon and its gap keep their px; only the
    /// text column grows.
    fn beside_icon(&self) -> Option<i32> {
        let icon = self.icon.filter(|_| self.field.is_none())?;
        self.lines.first().map(|(r, _)| r.x - icon.x)
    }

    /// This whole-dialog layout at the text size `u`: the client area and every rect in it grow
    /// from the client's corner; the frame and caption keep theirs.
    pub fn grown(mut self, u: TextUnits) -> Layout {
        let beside = self.beside_icon();
        let (ox, oy) = (FRAME, FRAME + CAPTION_H);
        let map = |r: &mut Rect| {
            let g = u.rect(Rect::new(r.x - ox, r.y - oy, r.width, r.height));
            *r = Rect::new(g.x + ox, g.y + oy, g.width, g.height);
        };
        [&mut self.icon, &mut self.field_label, &mut self.field]
            .into_iter()
            .flatten()
            .for_each(map);
        if let Some(icon) = &mut self.icon {
            (icon.width, icon.height) = (ICON_PX, ICON_PX);
        }
        self.lines.iter_mut().for_each(|(r, _)| map(r));
        if let (Some(step), Some(icon)) = (beside, self.icon) {
            for (r, _) in &mut self.lines {
                let right = r.right();
                r.x = icon.x + step;
                r.width = right - r.x;
            }
        }
        self.buttons.iter_mut().for_each(map);
        let (cw, ch) = u.size((self.size.0 - 2 * FRAME, self.size.1 - 2 * FRAME - CAPTION_H));
        self.size = (cw + 2 * FRAME, ch + 2 * FRAME + CAPTION_H);
        self
    }
}

/// `template` laid out at 100% for text set at `px`, which grows by `u`: the text wraps at the
/// width its column grows to, and a column sized to its text reserves the 100% width that grows
/// to fit it. For a host that draws on a canvas at the output's scale, as a program does.
pub fn layout(
    template: Template,
    text: &TextRenderer,
    px: u32,
    f: &Fields,
    u: TextUnits,
) -> Layout {
    layout_at(template, text, px, f, u, 1)
}

/// [`layout`] for a host that draws `scale * px` glyphs on a canvas of device pixels with `text`:
/// the text is measured at that size and rounded up to logical pixels.
pub fn layout_at(
    template: Template,
    text: &TextRenderer,
    px: u32,
    f: &Fields,
    u: TextUnits,
    scale: i32,
) -> Layout {
    let s = scale.max(1);
    let device_px = px * s as u32;
    let text = text.lang_of(f.text);
    let design = |device: i32| (device + s - 1) / s;
    let cm = template.metrics();
    let n = f.buttons.len() as i32;
    let widest = f
        .buttons
        .iter()
        .map(|l| design(text.ink_width(&split_mnemonic(l).0, false, device_px)))
        .max()
        .unwrap_or(0);
    let button_w = cm.button_w.max(u.design(widest) + 2 * BUTTON_LABEL_PAD);
    let wrap_in = |room: i32, button_rows: i32| {
        let most = f.most_rows(&cm, button_rows, u);
        let rows = wrap(text, f.text, room * s, device_px);
        let rows = rows.into_iter().map(|l| l.text.into_owned()).collect();
        let last = wrap(text, msgbox::last_line(f.text), room * s, device_px).len();
        msgbox::rows_within(rows, last, most, text, room * s, device_px)
    };
    let screen = match f.max_w {
        0 => i32::MAX,
        w => u.within(w) + 2 * FRAME,
    };
    let left = cm.left;
    let text_x = if f.icon {
        left + ICON_PX + cm.icon_gap
    } else {
        left
    };
    // Where the text starts at the text size: see `Layout::beside_icon`.
    let start = if f.icon && !f.field {
        u.len(left) + ICON_PX + cm.icon_gap
    } else {
        u.len(text_x)
    };
    let column = |button_rows: i32| match cm.width {
        Some(w) => {
            let w = w.min(screen);
            (w, wrap_in(u.len(w - cm.right) - start, button_rows))
        }
        None => {
            let cap = (msgbox::WRAP_W + 2 * FRAME).min(screen);
            let lines = wrap_in(u.len(cap - cm.right) - start, button_rows);
            let widest = lines
                .iter()
                .map(|l| design(text.measure(l, false, device_px)))
                .max()
                .unwrap_or(0);
            (u.design(start + widest) + cm.right, lines)
        }
    };
    let (mut w, mut wrapped) = column(1);
    let one_row = n < 2 || cm.button_x(w, cm.button_row_w(n, button_w)) >= FRAME;
    let (per_row, button_rows) = if one_row { (n, 1) } else { ((n + 1) / 2, 2) };
    if !one_row {
        (w, wrapped) = column(button_rows);
    }
    let body_y = FRAME + CAPTION_H + cm.top;
    let right = w - cm.right;
    let icon = f.icon.then(|| Rect::new(left, body_y, ICON_PX, ICON_PX));
    let text_span = (wrapped.len() as i32 - 1).max(0) * cm.line_pitch + LINE_H;
    let text_y = match icon {
        Some(r) if cm.centered && text_span < r.height => r.y + (r.height - text_span) / 2,
        _ => body_y + cm.text_dy,
    };
    let lines: Vec<(Rect, String)> = wrapped
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            (
                Rect::new(
                    text_x,
                    text_y + i as i32 * cm.line_pitch,
                    right - text_x,
                    LINE_H,
                ),
                s,
            )
        })
        .collect();
    let room = match f.text_h {
        Some(h) => (text_span + cm.line_pitch).max(h),
        None => text_span,
    };
    let text_bottom = body_y + room;
    let content_bottom = text_bottom.max(icon.map(|r| r.bottom()).unwrap_or(0));
    let mut y = content_bottom;
    let (mut field_label, mut field) = (None, None);
    if f.field {
        y += cm.field_gap;
        field_label = Some(Rect::new(left, y, text_x - left, ROW_H));
        field = Some(Rect::new(text_x, y, w - cm.field_right - text_x, ROW_H));
        y += ROW_H;
    }
    y += cm.button_gap;
    let buttons = (0..n)
        .map(|i| {
            let (row, at) = (i / per_row, i % per_row);
            let bx = cm.button_x(w, cm.button_row_w(per_row.min(n - row * per_row), button_w));
            Rect::new(
                bx + at * (button_w + cm.button_pitch),
                y + row * (BUTTON_H + cm.button_pitch),
                button_w,
                BUTTON_H,
            )
        })
        .collect();
    Layout {
        size: (w, y + cm.button_rows_h(button_rows) + cm.bottom),
        icon,
        lines,
        field_label,
        field,
        buttons,
    }
}

pub const BUTTON_IDS: [&str; 4] = ["btn0", "btn1", "btn2", "btn3"];

pub fn yes() -> String {
    tr!("yes")
}
pub fn no() -> String {
    tr!("no")
}

/// The label of the button Enter presses on a delete prompt: Yes when the Recycle Bin can give
/// the items back, No when `erase` deletes them for good.
pub fn delete_default(erase: bool) -> String {
    if erase { no() } else { yes() }
}

/// Where [`delete_default`]'s button sits in `buttons`; the first when it is not among them.
pub fn delete_default_index(buttons: &[impl AsRef<str>], erase: bool) -> usize {
    let label = delete_default(erase);
    buttons
        .iter()
        .position(|b| b.as_ref() == label)
        .unwrap_or(0)
}

/// A template's field: its label, `&` before the access key, and the editable combo it labels.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub label: String,
    pub combo: Combo,
}

/// The ids of a field's label and combo in [`field_form`].
pub const FIELD_IDS: [&str; 2] = ["label", "field"];

/// A form over a client-side `lay` with no field: the icon, top-aligned text with each line where
/// `lay` puts it ([`Item::tops`]) and `buttons` left to right, the `default`-th ringed and
/// focused, the buttons on the band ([`Form::band`]). Panics past four buttons.
pub fn form(lay: &Layout, icon: Option<Canvas>, buttons: &[String], default: usize) -> Form {
    build(lay, icon, None, buttons, default)
}

/// [`form`] with `field` at `lay.field`, its label at `lay.field_label`: the field has the focus
/// and the `default`-th button the ring.
pub fn field_form(
    lay: &Layout,
    icon: Option<Canvas>,
    field: Field,
    buttons: &[String],
    default: usize,
) -> Form {
    build(lay, icon, Some(field), buttons, default)
}

fn build(
    lay: &Layout,
    icon: Option<Canvas>,
    field: Option<Field>,
    buttons: &[String],
    default: usize,
) -> Form {
    let mut items = Vec::new();
    if let Some(r) = lay.icon {
        items.push(Item::picture("icon", r, icon));
    }
    if let Some((first, _)) = lay.lines.first() {
        let lines: Vec<&str> = lay.lines.iter().map(|(_, s)| s.as_str()).collect();
        let h = lay
            .lines
            .last()
            .map_or(first.height, |(r, _)| r.bottom() - first.y);
        let step = lay.beside_icon().unwrap_or(0);
        let r = Rect::new(first.x - step, first.y, first.width + step, h);
        let tops = lay.lines.iter().map(|(l, _)| l.y - first.y).collect();
        items.push(Item::lines("text", r, &lines).indent_px(step).tops(tops));
    }
    let focus = match field.zip(lay.field_label.zip(lay.field)) {
        Some((f, (label, at))) => {
            let [label_id, field_id] = FIELD_IDS;
            items.push(Item::label(label_id, label, &f.label));
            items.push(Item::new(field_id, at, Control::Combo(f.combo)));
            field_id
        }
        None => BUTTON_IDS[default],
    };
    for (i, (r, label)) in lay.buttons.iter().zip(buttons).enumerate() {
        items.push(Item::button(BUTTON_IDS[i], *r, label, true, i == default));
    }
    let mut form = Form::new(items);
    form.focus_id(focus);
    if let Some(first) = lay.buttons.first() {
        let band_y = first.y - BAND_ABOVE;
        form.band = Some(Rect::new(0, band_y, lay.size.0, lay.size.1 - band_y));
    }
    form
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{FontConfig, Theme};

    fn rend() -> (TextRenderer, u32) {
        (
            TextRenderer::load(&FontConfig::default()),
            Theme::default().fonts.size_px,
        )
    }

    #[test]
    fn a_short_confirm_keeps_the_template_width() {
        const EXPECTED_W: i32 = 419;
        const EXPECTED_ICON_X: i32 = 17;
        const EXPECTED_BUTTON_W: i32 = 80;
        const EXPECTED_BUTTON_RIGHT: i32 = 13;
        let (text, px) = rend();
        let f = Fields {
            text: "Are you sure you want to delete 'a'?",
            icon: true,
            field: false,
            buttons: &["&Yes".into(), "&No".into()],
            ..Default::default()
        };
        let lay = layout(Template::MessageBox, &text, px, &f, TextUnits::ONE);
        assert_eq!(lay.size.0, EXPECTED_W);
        assert_eq!(lay.icon.map(|r| r.x), Some(EXPECTED_ICON_X));
        assert_eq!(lay.lines.len(), 1);
        let no = lay.buttons[1];
        assert_eq!(no.width, EXPECTED_BUTTON_W);
        assert_eq!(EXPECTED_W - no.right(), EXPECTED_BUTTON_RIGHT);
        assert_eq!(lay.buttons[0].right() + 7, no.x, "7 px between the buttons");
    }

    #[test]
    fn the_client_layout_drops_the_frame_and_caption() {
        let (text, px) = rend();
        let f = Fields {
            text: "Are you sure you want to delete these 2 items?",
            icon: true,
            field: false,
            buttons: &["&Yes".into(), "&No".into()],
            ..Default::default()
        };
        let whole = layout(Template::MultiDelete, &text, px, &f, TextUnits::ONE);
        let client = whole.clone().client();
        assert_eq!(client.size, (whole.size.0 - 6, whole.size.1 - 24));
        let (a, b) = (whole.buttons[0], client.buttons[0]);
        assert_eq!((b.x, b.y), (a.x - 3, a.y - 21));
        let form = form(&client, None, &["&Yes".into(), "&No".into()], 0);
        assert_eq!(
            form.item(BUTTON_IDS[1]).map(|it| it.rect),
            Some(client.buttons[1])
        );
    }

    #[test]
    fn a_label_wider_than_the_template_button_widens_every_button() {
        let (text, px) = rend();
        let labels = ["&Run".into(), "Open in &Notepad".into(), "Cancel".into()];
        let f = Fields {
            text: "Running it can change or delete your files.",
            icon: true,
            field: false,
            buttons: &labels,
            ..Default::default()
        };
        let lay = layout(Template::MessageBox, &text, px, &f, TextUnits::ONE);
        let ink = text.ink_width("Open in Notepad", false, px);
        let w = lay.buttons[1].width;
        assert!(
            w > 80,
            "the button is wider than the template's 80 px, at {w}"
        );
        assert!(
            ink + 2 * BUTTON_LABEL_PAD <= w,
            "{ink} px of label fits {w} px"
        );
        assert!(
            lay.buttons.iter().all(|r| r.width == w),
            "one width for the row"
        );
        assert!(lay.buttons[0].x >= 0, "the row stays inside the dialog");
    }

    /// A grown Run-like template keeps its frame and caption and grows the client: its lines
    /// sit a grown pitch apart and wrap to the grown column, the field and buttons grow.
    #[test]
    fn a_grown_template_grows_the_client_inside_the_frame() {
        let (text, _) = rend();
        let f = Fields {
            text: "Type the name of a program, folder, document, or Internet resource, and Reprise will open it for you.",
            icon: true,
            field: true,
            buttons: &["OK".into(), "Cancel".into(), "&Browse...".into()],
            ..Default::default()
        };
        let one = layout(Template::Run, &text, 11, &f, TextUnits::ONE);
        assert_eq!(one.clone().grown(TextUnits::ONE), one);
        let u = TextUnits::new(17, 11);
        let big = layout(Template::Run, &text, 17, &f, u).grown(u);
        assert_eq!(big.size.0, 2 * FRAME + u.len(347 - 2 * FRAME));
        let pitch = big.lines[1].0.y - big.lines[0].0.y;
        assert!(
            pitch >= u.len(LINE_H) - 1 && pitch <= u.len(LINE_H) + 1,
            "pitch {pitch}"
        );
        for (r, line) in &big.lines {
            assert!(text.measure(line, false, 17) <= r.width, "{line:?} fits");
        }
        let icon = big.icon.unwrap();
        assert_eq!((icon.width, icon.height), (ICON_PX, ICON_PX));
        let field_h = big.field.unwrap().height;
        assert!(
            (u.len(ROW_H) - 1..=u.len(ROW_H) + 1).contains(&field_h),
            "{field_h}"
        );
        let last = *big.buttons.last().unwrap();
        assert!(last.right() <= big.size.0 - FRAME && last.bottom() <= big.size.1 - FRAME);
    }

    /// A message box keeps its 32 px icon and the 16 px gap to its text at every text size, drawn
    /// by the compositor (whole-dialog layout) or by a program (the form); only the text column
    /// grows, and its lines still fit it.
    #[test]
    fn a_grown_message_box_keeps_its_icon_and_its_gap() {
        const EXPECTED_GAP: i32 = 16;
        let text = TextRenderer::load(&FontConfig::default());
        let f = Fields {
            text: "Are you sure you want to send 'a considerably longer file name.txt' to the Recycle Bin?",
            icon: true,
            field: false,
            buttons: &["&Yes".into(), "&No".into()],
            ..Default::default()
        };
        for pct in [100, 150, 200] {
            let theme = Theme::default().with_form_text(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let lay = layout(Template::MessageBox, &text, px, &f, u);
            let whole = lay.clone().grown(u);
            let icon = whole.icon.unwrap();
            assert_eq!((icon.width, icon.height), (ICON_PX, ICON_PX), "{pct}%");
            for (r, line) in &whole.lines {
                assert_eq!(r.x - icon.right(), EXPECTED_GAP, "{pct}%: the gap");
                assert!(
                    text.measure(line, false, px) <= r.width,
                    "{pct}%: {line:?} fits"
                );
            }
            let form = form(&lay.client(), None, &["&Yes".into(), "&No".into()], 0);
            form.drawn_with(&theme.paint());
            let (icon, lines) = (form.rect("icon").unwrap(), form.rect("text").unwrap());
            assert_eq!((icon.width, icon.height), (ICON_PX, ICON_PX), "{pct}%");
            assert_eq!(
                lines.x - icon.right(),
                EXPECTED_GAP,
                "{pct}%: the form's gap"
            );
        }
    }

    #[test]
    fn a_box_past_the_screen_narrows_and_loses_rows_before_its_last_and_keeps_its_buttons() {
        const SCREEN: (i32, i32) = (760, 460);
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default().with_form_text(200);
        let (u, px) = (theme.text, theme.fonts.size_px);
        let buttons = ["&Skip", "Skip &All", "&Retry", "Cancel"].map(String::from);
        let long = format!(
            "Cannot copy {}: it is gone.\n\nThe end.",
            "a long name/".repeat(80)
        );
        let laid = |body: &str, (max_w, max_h)| {
            let f = Fields {
                text: body,
                icon: true,
                buttons: &buttons,
                max_w,
                max_h,
                ..Default::default()
            };
            layout(Template::MessageBox, &text, px, &f, u).client()
        };
        let free = u.size(laid(&long, (0, 0)).size);
        assert!(free.0 > SCREEN.0 && free.1 > SCREEN.1, "{free:?}");
        let cut = laid(&long, SCREEN);
        let size = u.size(cut.size);
        assert!(size.0 <= SCREEN.0 && size.1 <= SCREEN.1, "{size:?}");
        let inside = |r: &Rect| r.x >= 0 && r.right() <= cut.size.0 && r.bottom() <= cut.size.1;
        assert!(cut.buttons.iter().all(inside), "{:?}", cut.buttons);
        let (last, above) = cut.lines.split_last().unwrap();
        assert_eq!(last.1, "The end.");
        assert!(above.last().unwrap().1.ends_with("..."), "{above:?}");
        assert_eq!(laid("Short.", (4000, 4000)), laid("Short.", (0, 0)));

        let why = "You do not have permission to add files to this folder, which its owner keeps.";
        let told = laid(&format!("{}\n{why}", "a long name/".repeat(80)), SCREEN);
        let rows: Vec<&str> = told.lines.iter().map(|(_, l)| l.as_str()).collect();
        let at = rows.iter().rposition(|l| l.ends_with("...")).unwrap();
        assert!(rows.len() - at > 2, "the reason wraps: {rows:?}");
        assert_eq!(rows[at + 1..].join(" "), why);
    }

    #[test]
    fn buttons_too_wide_for_a_narrow_screen_go_in_two_rows_and_the_text_makes_room() {
        const SCREEN: (i32, i32) = (600, 360);
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default().with_form_text(200);
        let (u, px) = (theme.text, theme.fonts.size_px);
        let ran = ["&Run", "Run in &Terminal", "&Open in Notepad", "Cancel"].map(String::from);
        let said = "Do you want to run this file, or see what is in it? ".repeat(9);
        let laid = |buttons: &[String], (max_w, max_h)| {
            let f = Fields {
                text: &said,
                icon: true,
                buttons,
                max_w,
                max_h,
                ..Default::default()
            };
            layout(Template::MessageBox, &text, px, &f, u).client()
        };
        for n in [3, 4] {
            let lay = laid(&ran[..n], SCREEN);
            let size = u.size(lay.size);
            assert!(size.0 <= SCREEN.0 && size.1 <= SCREEN.1, "{size:?}");
            let inside = |r: &Rect| r.x >= 0 && r.right() <= lay.size.0 && r.bottom() <= lay.size.1;
            assert!(lay.buttons.iter().all(inside), "{:?}", lay.buttons);
            let rows: Vec<i32> = lay.buttons.iter().map(|r| r.y).collect();
            assert!(rows[0] == rows[1] && rows[1] < rows[2], "{rows:?}");
            assert!(rows[2..].iter().all(|y| *y == rows[2]), "{rows:?}");
            assert_eq!(lay.buttons[1].right(), lay.buttons[n - 1].right());
            let (last, _) = lay.lines.last().expect("some text");
            assert!(last.bottom() < rows[0]);
            for (r, label) in lay.buttons.iter().zip(&ran) {
                let ink = text.ink_width(&split_mnemonic(label).0, false, px);
                assert!(ink <= u.len(r.width), "{label}: {ink} px in {r:?}");
            }
        }
        let short = ["&Skip", "Skip &All", "&Retry", "Cancel"].map(String::from);
        let wide = laid(&short, (0, 0));
        assert!(wide.buttons.iter().all(|r| r.y == wide.buttons[0].y));
    }

    /// Laid out for a scale 2 output, every template's lines and button labels fit their rects
    /// at twice the size, as a host drawing on device pixels sets them; at scale 1 `layout_at`
    /// is `layout`.
    #[test]
    fn a_template_laid_out_at_scale_2_fits_its_text_at_twice_the_size() {
        let text = TextRenderer::load(&FontConfig::default());
        let device = text.for_output(2);
        let buttons = [
            "&Yes".into(),
            "Yes to &All of These Items".into(),
            "&No".into(),
        ];
        let f = Fields {
            text: "The contents of the folder will not be deleted. You can restore this icon \
                   to the desktop on the Background page of Reprise Settings.",
            icon: true,
            field: false,
            buttons: &buttons,
            ..Default::default()
        };
        for template in [
            Template::Run,
            Template::MessageBox,
            Template::MultiDelete,
            Template::KeyAid,
            Template::ShellNotice,
        ] {
            for pct in [100, 150] {
                let theme = Theme::default().with_text_size(pct);
                let (u, px) = (theme.text, theme.fonts.size_px);
                let at = format!("{template:?} at {pct}%");
                let one = layout(template, &text, px, &f, u);
                assert_eq!(layout_at(template, &text, px, &f, u, 1), one, "{at}");
                let two = layout_at(template, device, px, &f, u, 2).grown(u);
                for (r, line) in &two.lines {
                    let w = device.measure(line, false, 2 * px);
                    assert!(
                        w <= 2 * r.width,
                        "{at}: {line:?} is {w} px in {}",
                        2 * r.width
                    );
                }
                for (r, label) in two.buttons.iter().zip(&buttons) {
                    let w = device.ink_width(&split_mnemonic(label).0, false, 2 * px);
                    let room = 2 * (r.width - 2 * BUTTON_LABEL_PAD);
                    assert!(w <= room, "{at}: {label:?} is {w} px in {room}");
                }
            }
        }
    }

    /// A shell notice takes its text's own width up to the message box cap at the text size: a
    /// short one keeps its width, a long line wraps at the cap and its lines fit their column.
    #[test]
    fn a_shell_notice_wraps_at_the_message_box_cap() {
        let text = TextRenderer::load(&FontConfig::default());
        let buttons = ["&Yes".into(), "&No".into()];
        let fields = |t| Fields {
            text: t,
            icon: true,
            field: false,
            buttons: &buttons,
            ..Default::default()
        };
        let short = "Are you sure you want to delete this icon?";
        let long = "The contents of the folder will not be deleted. You can restore this icon \
                    to the desktop on the Background page of Reprise Settings.";
        for pct in [100, 150, 200] {
            let theme = Theme::default().with_form_text(pct);
            let (u, px) = (theme.text, theme.fonts.size_px);
            let cap = u.len(crate::controls::msgbox::WRAP_W);
            let lay = |t| layout(Template::ShellNotice, &text, px, &fields(t), u).grown(u);
            let one = lay(short);
            assert_eq!(one.lines.len(), 1, "{pct}%: a short notice keeps one line");
            assert!(one.size.0 - 2 * FRAME < cap, "{pct}%: and its own width");
            let wrapped = lay(long);
            let w = wrapped.size.0 - 2 * FRAME;
            assert!(
                w <= cap,
                "{pct}%: the client is {w} px, within the {cap} px cap"
            );
            assert!(
                w > cap * 3 / 4,
                "{pct}%: {w} px fills most of the {cap} px cap"
            );
            assert!(wrapped.lines.len() > 1, "{pct}%: the long line wraps");
            for (r, line) in &wrapped.lines {
                assert!(
                    text.measure(line, false, px) <= r.width,
                    "{pct}%: {line:?} fits"
                );
            }
        }
    }

    /// Under Glass, light and dark, a delete prompt on either template holds Yes and No on a face
    /// band under a rule [`BAND_ABOVE`] over them, its icon and text on the window colour;
    /// Classic and Blue keep one face.
    #[test]
    fn under_glass_a_delete_prompt_holds_its_buttons_on_a_band() {
        use crate::glass::{Mode, Settings};
        use crate::interface::Interface;
        use crate::interfaces::{theme_for, theme_with};
        let dark = Settings {
            mode: Mode::Dark,
            ..Settings::default()
        };
        let themes = [
            ("glass", theme_for(Interface::Glass)),
            (
                "glass dark",
                theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
            ("classic", theme_for(Interface::Classic)),
            ("blue", theme_for(Interface::Blue)),
        ];
        let buttons = [yes(), no()];
        let mut got = Vec::new();
        for (name, theme) in themes {
            let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
            for (template, question) in [
                (
                    Template::MessageBox,
                    "Are you sure you want to delete 'notes.txt'?",
                ),
                (
                    Template::MultiDelete,
                    "Are you sure you want to delete these 3 items?",
                ),
            ] {
                let f = Fields {
                    text: question,
                    icon: true,
                    field: false,
                    buttons: &buttons,
                    ..Default::default()
                };
                let lay = layout(template, &text, px, &f, TextUnits::ONE).client();
                let (w, h) = lay.size;
                // A 32 px icon with a clear 4 px rim, which shows the content under it.
                let mut icon = Canvas::new(ICON_PX as u32, ICON_PX as u32);
                icon.fill_rect(
                    Rect::new(4, 4, 24, 24),
                    crate::theme::Color::rgb(200, 40, 40),
                );
                let built = form(&lay, Some(icon), &buttons, 0);
                let rim = lay.icon.map(|r| (r.x + 1, r.y + 1)).expect("an icon");
                for s in [1, 2] {
                    let tag = format!("{name} {template:?} {s}");
                    let theme = theme.scaled(s);
                    let cs = &theme.colors;
                    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                    c.fill_rect(c.bounds(), cs.button_face);
                    let paint = theme.paint();
                    let device_px = px * s as u32;
                    crate::controls::form::draw(&mut c, &text, &paint, &built, false, device_px);
                    got.push((tag.clone(), crate::pins::hash(&c)));
                    let rule = (lay.buttons[0].y - BAND_ABOVE) * s;
                    let at = |y: i32| c.pixels[(y * w * s + 2) as usize];
                    let under_icon = c.pixels[(rim.1 * s * w * s + rim.0 * s) as usize];
                    assert_eq!(at(rule + s), cs.button_face.argb(), "{tag}: the band");
                    assert_eq!(at(h * s - 1), cs.button_face.argb(), "{tag}: its foot");
                    match theme.look.style().and_then(|st| st.dialog_band) {
                        Some(ink) => {
                            assert_eq!(at(rule - 1), cs.window.argb(), "{tag}: the content");
                            assert_eq!(at(0), cs.window.argb(), "{tag}: from the top");
                            assert_eq!(under_icon, cs.window.argb(), "{tag}: under the icon");
                            for y in rule..rule + s {
                                assert_eq!(at(y), ink.argb(), "{tag}: the rule's row {y}");
                            }
                        }
                        None => {
                            assert!(!name.starts_with("glass"), "{tag} has a band");
                            for y in [0, rule - 1, rule] {
                                assert_eq!(at(y), cs.button_face.argb(), "{tag}: one face");
                            }
                            assert_eq!(under_icon, cs.button_face.argb(), "{tag}: under the icon");
                        }
                    }
                }
            }
        }
        crate::pins::check("controls/dlgtemplate_band", &got);
    }

    #[test]
    fn a_delete_prompt_defaults_to_yes_unless_it_erases() {
        let two = [yes(), no()];
        let four = [yes(), "Yes to &All".to_string(), no(), "Cancel".to_string()];
        assert_eq!(delete_default_index(&two, false), 0, "recycling: Yes");
        assert_eq!(delete_default_index(&two, true), 1, "erasing: No");
        assert_eq!(delete_default_index(&four, true), 2, "erasing a batch: No");
        assert_eq!(delete_default_index(&["&Run", "Cancel"], true), 0);
    }

    #[test]
    fn enter_on_an_erasing_delete_prompt_presses_no() {
        use crate::controls::form::{Event, Key};
        let (text, px) = rend();
        let buttons = [yes(), no()];
        let f = Fields {
            text: "Are you sure you want to delete 'a'?",
            icon: true,
            field: false,
            buttons: &buttons,
            ..Default::default()
        };
        let lay = layout(Template::MessageBox, &text, px, &f, TextUnits::ONE).client();
        for (erase, pressed) in [(false, BUTTON_IDS[0]), (true, BUTTON_IDS[1])] {
            let mut form = form(&lay, None, &buttons, delete_default_index(&buttons, erase));
            assert_eq!(
                form.key(Key::Enter),
                Event::Pressed(pressed),
                "erase {erase}"
            );
        }
    }

    fn notice() -> (Layout, Vec<String>) {
        let (text, px) = rend();
        notice_at(&text, px, TextUnits::ONE)
    }

    fn notice_at(text: &TextRenderer, px: u32, u: TextUnits) -> (Layout, Vec<String>) {
        let buttons = vec!["&Yes".to_string(), "&No".to_string()];
        let f = Fields {
            text: "Delete it?\n\nIt comes back from the Recycle Bin.",
            icon: true,
            field: false,
            buttons: &buttons,
            ..Default::default()
        };
        let lay = layout(Template::ShellNotice, text, px, &f, u).client();
        (lay, buttons)
    }

    #[test]
    fn a_notice_keeps_its_blank_line_and_puts_each_line_at_its_top() {
        let (lay, buttons) = notice();
        let lines: Vec<&str> = lay.lines.iter().map(|(_, s)| s.as_str()).collect();
        assert_eq!(
            lines,
            ["Delete it?", "", "It comes back from the Recycle Bin."]
        );
        let f = form(&lay, None, &buttons, 0);
        let text = f.item("text").expect("the text");
        assert_eq!(text.tops, Some(vec![0, LINE_H, 2 * LINE_H]));
    }

    #[test]
    fn a_notice_draws_its_blank_line_as_an_empty_band_at_100_and_150_percent() {
        let mut got = Vec::new();
        for pct in [100, 150] {
            let theme = Theme::default().with_text_size(pct);
            let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
            let u = theme.text;
            let (lay, buttons) = notice_at(&text, px, u);
            let f = form(&lay, None, &buttons, 0);
            let (w, h) = lay.size;
            let face = theme.colors.button_face;
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), face);
            crate::controls::form::draw(&mut c, &text, &theme.paint(), &f, false, px);
            got.push((format!("{pct}%"), crate::pins::hash(&c)));
            let (it, r) = (f.item("text").unwrap(), f.rect("text").unwrap());
            let inked = |k: usize| {
                let (top, bottom) = f.note_line(it, k, u);
                (r.y + top + 2..r.y + bottom - 2).any(|y| {
                    (r.x..r.right()).any(|x| c.pixels[(y * w + x) as usize] != face.argb())
                })
            };
            assert_eq!(
                [0, 1, 2].map(inked),
                [true, false, true],
                "{pct}%: the second line's band is empty"
            );
        }
        crate::pins::check("controls/dlgtemplate_notice", &got);
    }

    #[test]
    fn a_reader_hears_the_focused_button_as_the_default() {
        use crate::access::accesskit::Role;
        use crate::controls::form::Key;
        let (text, px) = rend();
        let (lay, buttons) = notice();
        let mut f = form(&lay, None, &buttons, 0);
        f.key(Key::Tab { back: false });
        let mut tree = crate::access::Tree::window("Confirm Delete", lay.size);
        let focus = f.access(&mut tree, crate::access::ROOT, &text, px);
        let no = tree.get(focus.expect("a focused node")).unwrap();
        assert_eq!(no.label(), Some("No"));
        assert_eq!(no.role(), Role::DefaultButton);
        let yes = tree
            .nodes()
            .find(|(_, n)| n.label() == Some("Yes"))
            .unwrap();
        assert_eq!(yes.1.role(), Role::Button, "the ring left Yes");
    }
}
