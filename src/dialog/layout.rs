use super::*;
use crate::text::wrap;
use crate::theme::TextUnits;
use reprisekit::classic::widgets::{BUTTON_H, LINE_H};
use reprisekit::controls::dlgtemplate;
use reprisekit::frame::{Chrome, FrameGeometry};

/// In logical px: `scaled` for drawing on a HiDPI output, as is for hit testing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialogLayout {
    pub size: (i32, i32),
    /// None on a Welcome panel, which draws its own frame.
    pub frame: Option<FrameGeometry>,
    pub caption: Rect,
    /// None on a Welcome panel.
    pub close: Option<Rect>,
    /// The caption's ? button.
    pub help: Option<Rect>,
    pub icon: Option<Rect>,
    /// A Welcome panel's buttons.
    pub buttons: Vec<Rect>,
    /// A control dialog's client area.
    pub page: Option<Rect>,
    /// A Blue Welcome panel's own layout, which `buttons` repeats: its cells, then Cancel.
    pub power: Option<reprisekit::powerpanel::Layout>,
    /// The output scale its text was measured at ([`DialogLayout::compute_at`]).
    pub scale: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogHit {
    Button(usize),
    Close,
    Help,
    Caption,
    Control(reprisekit::controls::form::Hit),
    Tray(traycustomize::Hit),
}

pub fn caption_button(over: Option<DialogHit>) -> Option<CaptionButton> {
    match over? {
        DialogHit::Close => Some(CaptionButton::Close),
        _ => None,
    }
}

/// The frame every dialog is built for, a pixel thinner than a sizable window's. A look whose frame
/// differs moves the body by `client_shift`.
pub(super) const DIALOG_FRAME: i32 = dlgtemplate::FRAME;

pub(super) const CAPTION_H: i32 = dlgtemplate::CAPTION_H;

/// Where a form dialog's client area starts: inside the frame, under the caption.
pub(crate) const FORM_CLIENT: (i32, i32) = (DIALOG_FRAME, DIALOG_FRAME + CAPTION_H);

pub const ICON_PX: i32 = dlgtemplate::ICON_PX;

/// End Program's fixed size at 100%, frame and caption included. Each paragraph starts at its own
/// `EP_PARA_Y`, on no line grid.
const EP_W: i32 = 354;

const EP_H: i32 = 243;

const EP_ICON: (i32, i32) = (13, 32);

const EP_TEXT_X: i32 = 58;

const EP_TEXT_RIGHT: i32 = 18;

const EP_PARA_Y: [i32; 3] = [35, 74, 120];

const EP_BUTTONS: (i32, i32) = (188, 204);

const EP_BUTTON_W: i32 = 69;

const EP_BUTTON_PITCH: i32 = 78;

/// How far `theme`'s frame moves a body built inside `DIALOG_FRAME` under a `CAPTION_H` caption:
/// (0, 0) under the default metrics, down under Blue's taller caption.
pub(super) fn client_shift(theme: &Theme) -> (i32, i32) {
    let g = FrameGeometry::layout(&theme.metrics, 1, 1, false, Chrome::DIALOG);
    (
        g.client.x - DIALOG_FRAME,
        g.client.y - DIALOG_FRAME - CAPTION_H,
    )
}

/// A compositor dialog's frame, carrying its ? box when it has one so a styled title stops there.
fn dialog_chrome(help: bool) -> Chrome {
    Chrome {
        help,
        ..Chrome::DIALOG
    }
}

/// Whether `w` draws as a framed dialog with push buttons in place of the Blue panel: under a
/// look with glass, or under a High Contrast scheme, unless the panel is always Blue.
fn framed_welcome(theme: &Theme, w: &Welcome) -> bool {
    let wears_scheme =
        theme.glass().is_some() || reprisekit::schemes::is_high_contrast(&theme.colors);
    wears_scheme && !w.always_blue
}

impl DialogLayout {
    /// [`DialogLayout::compute_at`] on a scale 1 output.
    #[cfg(test)]
    pub fn compute(theme: &Theme, d: &Dialog) -> DialogLayout {
        Self::compute_at(theme, d, 1)
    }

    /// A form dialog is fitted first ([`Dialog::fit`]).
    pub fn compute_at(theme: &Theme, d: &Dialog, scale: i32) -> DialogLayout {
        let scale = scale.max(1);
        DialogLayout {
            scale,
            ..Self::compute_body(theme, d)
        }
    }

    fn compute_body(theme: &Theme, d: &Dialog) -> DialogLayout {
        if let Style::Welcome(w) = &d.style
            && let Some(f) = &w.classic
        {
            return Self::compute_form(theme, d, f);
        }
        let body = match &d.style {
            Style::Welcome(w) if framed_welcome(theme, w) => Self::compute_welcome_glass(d),
            Style::Welcome(w) => return Self::compute_welcome(w, theme.text),
            Style::Form(f) => return Self::compute_form(theme, d, f),
            Style::TrayCustomize(t) => {
                return Self::compute_client(t.client()).framed(theme, d.help);
            }
        };
        body.grown(theme.text).framed(theme, d.help)
    }

    /// A body laid out at 100% under `DIALOG_FRAME` and a `CAPTION_H` caption, at the text size
    /// `u`: the client and its rects grow from the client's corner, the icon keeps its size.
    fn grown(mut self, u: TextUnits) -> DialogLayout {
        let (ox, oy) = FORM_CLIENT;
        let map = |r: &mut Rect| {
            let g = u.rect(Rect::new(r.x - ox, r.y - oy, r.width, r.height));
            *r = Rect::new(g.x + ox, g.y + oy, g.width, g.height);
        };
        if let Some(page) = &mut self.page {
            map(page);
        }
        if let Some(icon) = &mut self.icon {
            let g = u.at(Rect::new(icon.x - ox, icon.y - oy, icon.width, icon.height));
            *icon = Rect::new(g.x + ox, g.y + oy, g.width, g.height);
        }
        self.buttons.iter_mut().for_each(map);
        let pad = (2 * DIALOG_FRAME, DIALOG_FRAME + FORM_CLIENT.1);
        let (w, h) = u.size((self.size.0 - pad.0, self.size.1 - pad.1));
        self.size = (w + pad.0, h + pad.1);
        self
    }

    /// Moves a body built for `DIALOG_FRAME` and `CAPTION_H` by `client_shift` and grows the dialog
    /// around it.
    pub(super) fn framed(mut self, theme: &Theme, help: bool) -> DialogLayout {
        let (dx, dy) = client_shift(theme);
        let mv = |r: &mut Rect| {
            r.x += dx;
            r.y += dy;
        };
        [&mut self.icon, &mut self.page]
            .into_iter()
            .flatten()
            .for_each(mv);
        self.buttons.iter_mut().for_each(mv);
        let f = DIALOG_FRAME;
        let (w, h) = (self.size.0 - 2 * f, self.size.1 - 2 * f - CAPTION_H);
        let g = FrameGeometry::layout(&theme.metrics, w, h, false, dialog_chrome(help));
        self.with_frame(g, help)
    }

    fn with_frame(self, g: FrameGeometry, help: bool) -> DialogLayout {
        DialogLayout {
            size: g.total,
            caption: g.caption,
            close: Some(g.buttons[2]),
            help: help.then_some(g.help_box()),
            frame: Some(g),
            ..self
        }
    }

    /// A control dialog, the tray's Customize: `client` becomes the `page`.
    pub(super) fn compute_client(client: (i32, i32)) -> DialogLayout {
        let (cw, ch) = client;
        DialogLayout {
            size: (cw + 2 * DIALOG_FRAME, ch + DIALOG_FRAME + FORM_CLIENT.1),
            page: Some(Rect::new(FORM_CLIENT.0, FORM_CLIENT.1, cw, ch)),
            ..Default::default()
        }
    }

    fn compute_form(theme: &Theme, d: &Dialog, f: &FormDialog) -> DialogLayout {
        let (tw, th) = f.grown_size(theme.text);
        let chrome = dialog_chrome(d.help);
        let (w, h) = FrameGeometry::client_size_for_total(&theme.metrics, tw, th, false, chrome);
        let g = FrameGeometry::layout(&theme.metrics, w, h, false, chrome);
        // A form without an "icon" picture shows none. The session end's form draws its own warning
        // sign there; its dialog icon goes to the caption and task button only.
        DialogLayout {
            icon: (f.kind != FormKind::EndSession)
                .then(|| f.form.rect("icon"))
                .flatten(),
            ..Default::default()
        }
        .with_frame(g, d.help)
    }

    /// The renderer and font size resolve a hit in an edit field to a byte index in its value.
    pub fn hit(
        &self,
        d: &Dialog,
        x: i32,
        y: i32,
        text: &TextRenderer,
        px: u32,
    ) -> Option<DialogHit> {
        // An open list lies over the rest, the caption too when it opens upwards.
        if let Some(h) = d.form().and_then(|f| f.form.popup_hit(x, y)) {
            return Some(DialogHit::Control(h));
        }
        if self.close.is_some_and(|r| r.contains(x, y)) {
            return Some(DialogHit::Close);
        }
        if self.help.is_some_and(|r| r.contains(x, y)) {
            return Some(DialogHit::Help);
        }
        // The caption is the grip a dialog is dragged by; a Welcome panel has none.
        if !matches!(d.style, Style::Welcome(_)) && self.caption.contains(x, y) {
            return Some(DialogHit::Caption);
        }
        if let Some(f) = d.form() {
            return f.form.hit(x, y, text, px).map(DialogHit::Control);
        }
        if let (Some(t), Some(client)) = (d.tray(), self.page) {
            let lay = t.layout(text, px, (client.x, client.y));
            return t.hit(&lay, x, y).map(DialogHit::Tray);
        }
        self.buttons
            .iter()
            .position(|r| r.contains(x, y))
            .map(DialogHit::Button)
    }
}

/// End Program's client at 100% and its form, as an output at `scale` draws it. Each line of `body`
/// is a paragraph that wraps in the column and starts at its own height.
pub(super) fn end_program(
    body: &str,
    buttons: &[String],
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
    scale: i32,
) -> ((i32, i32), reprisekit::controls::form::Form) {
    use reprisekit::controls::dlgtemplate::BUTTON_IDS;
    use reprisekit::controls::form::{BAND_ABOVE, Form, Item};
    let (ox, oy) = FORM_CLIENT;
    let width = EP_W - EP_TEXT_RIGHT - EP_TEXT_X;
    // The column is laid out at its ink: the second dialog font's pen sits a column left of it.
    let x = EP_TEXT_X - text.lead() - ox;
    let (mut lines, mut tops) = (Vec::new(), Vec::new());
    for (para, y) in body.split('\n').zip(EP_PARA_Y) {
        for (i, s) in wrap(text, para, u.len(width) * scale, px * scale as u32)
            .into_iter()
            .enumerate()
        {
            tops.push(y - EP_PARA_Y[0] + i as i32 * LINE_H);
            lines.push(s);
        }
    }
    let h = tops.last().map_or(0, |t| t + LINE_H);
    let lines: Vec<&str> = lines.iter().map(|l| &*l.text).collect();
    let mut items = vec![
        Item::picture(
            "icon",
            Rect::new(EP_ICON.0 - ox, EP_ICON.1 - oy, ICON_PX, ICON_PX),
            None,
        ),
        Item::lines("text", Rect::new(x, EP_PARA_Y[0] - oy, width, h), &lines).tops(tops),
    ];
    let by = EP_BUTTONS.1 - oy;
    for (i, label) in buttons.iter().enumerate() {
        let bx = EP_BUTTONS.0 - ox + i as i32 * EP_BUTTON_PITCH;
        let r = Rect::new(bx, by, EP_BUTTON_W, BUTTON_H);
        items.push(Item::button(BUTTON_IDS[i], r, label, true, i == 1));
    }
    let mut form = Form::new(items);
    form.font = DialogFont::ShellDlg;
    form.focus_id(BUTTON_IDS[1]);
    let (w, h) = (EP_W - 2 * ox, EP_H - ox - oy);
    form.band = Some(Rect::new(0, by - BAND_ABOVE, w, h - (by - BAND_ABOVE)));
    ((w, h), form)
}
