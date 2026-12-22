use super::*;
use super::{
    build::message,
    draw::draw_delete_badge,
    welcome::{
        GLASS_WELCOME_CELL, GLASS_WELCOME_MARGIN, GLASS_WELCOME_TOP, GLASS_WELCOME_W,
        WELCOME_ICON_Y,
    },
};
use crate::config::PowerConfig;
use crate::raster::Canvas;
use crate::text::wrap;
use crate::textedit::EditKey;
use crate::theme::Color;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::combo;
use reprisekit::controls::form::Key;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::cues::Cues;
use reprisekit::pointer::{Interaction, Lit};

mod fit;
mod frame;
mod powerbox;
mod preview;
mod prompts;
mod run;
mod welcome;

use crate::theme::FontConfig;

/// The test fonts' UI face, for tests that pin exact pixels.
/// A two-button message box over a file named `name`, Yes the default: the plain prompt the
/// frame and fit tests draw in every look.
fn yes_no(name: &str) -> Dialog {
    let t = TemplateBox {
        template: Template::MessageBox,
        text: format!("Are you sure you want to send '{name}' to the Recycle Bin?"),
        icon: true,
        buttons: vec!["&Yes".into(), "&No".into()],
        greyed: Vec::new(),
        default: 0,
        text_h: None,
        badge: false,
        field: None,
        max_w: 0,
    };
    let answers = vec![Outcome::Close, Outcome::Close];
    message("Confirm File Delete", Some("user-trash-full"), t, answers)
}

/// A dialog's layout with where a form's items draw: its text lines (`Form::note_line`), its
/// field's label, field and drop button, and its buttons.
struct Laid {
    layout: DialogLayout,
    lines: Vec<(Rect, String)>,
    field_label: Option<Rect>,
    field: Option<Rect>,
    drop: Option<Rect>,
    buttons: Vec<Rect>,
    /// The look's control sizes the form was laid out with.
    controls: ControlMetrics,
}

impl std::ops::Deref for Laid {
    type Target = DialogLayout;

    fn deref(&self) -> &DialogLayout {
        &self.layout
    }
}

/// `d` fitted to `theme` and laid out on a scale 1 output.
fn laid(theme: &Theme, text: &TextRenderer, d: &mut Dialog) -> Laid {
    laid_at(theme, text, d, 1)
}

/// [`laid`] on an output at `scale`.
fn laid_at(theme: &Theme, text: &TextRenderer, d: &mut Dialog, scale: i32) -> Laid {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Control};
    d.fit(theme, text, scale);
    let layout = DialogLayout::compute_at(theme, d, scale);
    let mut l = Laid {
        buttons: layout.buttons.clone(),
        layout,
        lines: Vec::new(),
        field_label: None,
        field: None,
        drop: None,
        controls: theme.look.controls_at_100().grown(theme.text),
    };
    let Some(form) = d.form().map(FormDialog::open_page) else {
        return l;
    };
    if let (Some(it), Some(r)) = (form.item("text"), form.rect("text"))
        && let Control::Lines(lines) = &it.control
    {
        l.lines = (lines.iter().enumerate())
            .map(|(k, s)| {
                let (top, bottom) = form.note_line(it, k, theme.text);
                (Rect::new(r.x, r.y + top, r.width, bottom - top), s.clone())
            })
            .collect();
    }
    l.field_label = form.rect("label");
    l.field = form.rect(form::FIELD);
    if let (Some(r), Some(c)) = (l.field, field_combo(d)) {
        l.drop = Some(combo::layout(c, r, &l.controls).drop);
    }
    l.buttons = BUTTON_IDS.iter().map_while(|id| form.rect(id)).collect();
    l
}

/// Run's or Rename Desktop's combo: the built form's, else the one it is built from.
fn field_combo(d: &Dialog) -> Option<&combo::Combo> {
    use reprisekit::controls::form::Control;
    let f = d.form()?;
    match f.form.item(form::FIELD).map(|i| &i.control) {
        Some(Control::Combo(c)) => Some(c),
        _ => match &f.measured {
            Some(Measured::Template(TemplateBox { field: Some(t), .. })) => Some(&t.field.combo),
            _ => None,
        },
    }
}

/// [`field_combo`] to change.
fn field_combo_mut(d: &mut Dialog) -> &mut combo::Combo {
    use reprisekit::controls::form::Control;
    let f = d.form_mut().expect("a form");
    if f.form.item(form::FIELD).is_some() {
        return match f.form.item_mut(form::FIELD).map(|i| &mut i.control) {
            Some(Control::Combo(c)) => c,
            _ => unreachable!("the field is a combo"),
        };
    }
    match &mut f.measured {
        Some(Measured::Template(TemplateBox { field: Some(t), .. })) => &mut t.field.combo,
        _ => panic!("a box with a field"),
    }
}

/// A click on button `i` of `d` laid out as `l`: what its release answers.
fn click_button(d: &mut Dialog, l: &Laid, i: usize, text: &TextRenderer) -> Outcome {
    let r = l.buttons[i];
    let px = Theme::default().fonts.size_px;
    let hit = l.hit(d, r.x + r.width / 2, r.y + r.height / 2, text, px);
    d.click(hit, false);
    d.release(hit)
}

fn tahoma() -> TextRenderer {
    reprisekit::pins::fonts();
    TextRenderer::load(&FontConfig::default())
}

fn power() -> PowerConfig {
    PowerConfig {
        standby: "systemctl suspend".into(),
        poweroff: "systemctl poweroff".into(),
        reboot: "systemctl reboot".into(),
        ..PowerConfig::default()
    }
}

/// The Log Off panel of a console session with no login link.
fn log_off() -> Dialog {
    Dialog::log_off(Leave::SwitchUser { live: false })
}

#[test]
fn the_welcome_panels_name_an_icon_for_their_caption_and_task_button() {
    let power = PowerConfig::default();
    assert_eq!(log_off().icon.as_deref(), Some("system-log-out"));
    for d in [Dialog::turn_off(&power, false), Dialog::greeter_turn_off()] {
        assert_eq!(d.icon.as_deref(), Some("system-shutdown"), "{}", d.title);
    }
}

/// The Turn Off panel of a console session.
fn turn_off() -> Dialog {
    Dialog::turn_off(&power(), false)
}

fn tree_of(
    d: &Dialog,
) -> (
    reprisekit::access::Tree,
    reprisekit::access::accesskit::NodeId,
) {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default());
    let mut d = d.clone();
    d.fit(&theme, &text, 1);
    let layout = DialogLayout::compute(&theme, &d);
    let mut t = reprisekit::access::Tree::window(&d.title, layout.size);
    let focus = access(&d, &layout, &text, theme.fonts.size_px, &mut t);
    (t, focus)
}

fn history() -> Vec<String> {
    ["notepad", "mspaint", "calc", "cmd", "regedit"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// Run over `history()` with its list cut to three rows, as `Combo::drop_within` leaves it
/// with little room, so its five commands scroll.
fn run_squeezed() -> Dialog {
    let mut d = Dialog::run(&history());
    field_combo_mut(&mut d).rows = 3;
    d
}

fn blue() -> Theme {
    reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue)
}

fn render(theme: &Theme, text: &TextRenderer, l: &DialogLayout, d: &Dialog) -> Canvas {
    draw_at(
        theme,
        text,
        l,
        None,
        None,
        d,
        Lit::default(),
        Cues::NONE,
        true,
        None,
        None,
    )
}

fn top_panel(h: &crate::harness::Harness) -> &reprisekit::powerpanel::Panel {
    match &h.state.dialogs.views.last().expect("a dialog").dialog.style {
        Style::Welcome(w) => &w.panel,
        _ => panic!("a Welcome panel"),
    }
}

#[test]
fn the_log_off_dialog_offers_disconnect_on_the_remote_side() {
    let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
    h.state.run_action(&Action::LogOff, 0);
    assert_eq!(top_panel(&h).bigs[0].choice, Choice::Disconnect);

    let mut h = crate::harness::Harness::new();
    h.output("eDP-1", 1920, 1080);
    h.state.run_action(&Action::LogOff, 0);
    assert_eq!(top_panel(&h).bigs[0].choice, Choice::SwitchUser);
}

#[test]
fn the_turn_off_dialog_offers_disconnect_in_stand_bys_place_with_the_focus() {
    let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
    h.state.run_action(&Action::TurnOff, 0);
    let panel = top_panel(&h);
    let choices: Vec<Choice> = panel.bigs.iter().map(|b| b.choice).collect();
    assert_eq!(
        choices,
        [Choice::Disconnect, Choice::TurnOff, Choice::Restart]
    );
    assert_eq!(panel.focus, reprisekit::powerpanel::Part::Big(0));
    let d = &mut h.state.dialogs.views.last_mut().expect("a dialog").dialog;
    assert_eq!(d.key(Key::Enter), Outcome::Disconnect);
}
