//! `org.freedesktop.impl.portal.Access`: the frontend's generic "Allow
//! ...?" prompt (camera, location, running in the background), run as our
//! own child (`reprise-portal --access`, see `dialog`). The caller's
//! strings and choices go in on stdin as TOML, and the answer and the
//! picked choices come back on stdout the same way.

use crate::choices::{self, Choice};
use crate::dialog::{self, Prompt, TEXT_X};
use reprisebus::asker::Asker;
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::metrics::ControlMetrics;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{TextRenderer, split_mnemonic};
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use zbus::{ObjectPath, OwnedVariant, Variant};

const CLIENT_W: i32 = 391;
const FIRST_Y: i32 = 12;
/// The permit prompt's button row; the buttons never sit higher.
const MIN_BUTTON_Y: i32 = 97;
const BUTTON_GAP_Y: i32 = 20;
/// From a button's edge to its label, where the label makes it wider than `BUTTON_W`.
const BUTTON_PAD: i32 = 8;
/// The edges a label must clear in a `BUTTON_W` button.
const BUTTON_FRAME: i32 = 3;
/// The ids of [`Input::more`]'s buttons.
const MORE: [&str; 2] = ["more0", "more1"];
const MARGIN: i32 = 11;
/// The most lines the subtitle and the body take; a longer text ends in
/// "..." on the last line kept.
const SUBTITLE_LINES: usize = 4;
const BODY_LINES: usize = 12;
const FALLBACK_ICON: &str = "dialog-question";
/// The account picture's and launcher icon's side, and its gap to the name beside it.
const PICTURE_PX: i32 = 48;
const PICTURE_GAP: i32 = 8;
const EDIT_H: i32 = 21;
/// From the launcher's Name label to its edit field.
const LABEL_GAP: i32 = 3;

pub struct Access {
    pub frontend: crate::Frontend,
    /// Exports an `x11:` parent window (`dialog::Parent`).
    pub link: Option<crate::inputlink::Link>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Access")]
impl Access {
    #[allow(clippy::too_many_arguments)]
    async fn access_dialog(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        app_id: String,
        parent_window: String,
        title: String,
        subtitle: String,
        body: String,
        options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let asker = self.frontend.check(&hdr).await?;
        let mut input = Input::from_call(None, title, subtitle, body, &options);
        let id = app_id.clone();
        let owner = (&self.link, parent_window.as_str());
        let out = crate::with_owned_request(
            server,
            &handle,
            &asker,
            &app_id,
            owner,
            crate::OnLeave::Close,
            move |parent, _, cancel| {
                input.parent = parent;
                ask(&input, Some(&id), cancel)
            },
        )
        .await?;
        let answer = match (out.granted, out.denied) {
            (true, _) => "granted",
            (_, true) => "denied",
            _ => "no answer",
        };
        log::info!("Access for {app_id:?}: {answer}");
        reply(&out)
    }
}

/// What the parent tells the prompt.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Input {
    pub parent: Option<String>,
    pub modal: bool,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub icon: Option<String>,
    pub grant_label: Option<String>,
    pub deny_label: Option<String>,
    /// The labels of up to [`MORE`] further buttons, left of Allow. A prompt with them asks what to
    /// do rather than for a permission, so Allow is its default button.
    #[serde(default)]
    pub more: Vec<String>,
    pub choices: Vec<Choice>,
    #[serde(default)]
    pub person: Option<Person>,
    #[serde(default)]
    pub launcher: Option<Launcher>,
    /// The grant and each of `more` open a window: the activation token goes into the answer.
    #[serde(default)]
    pub opens: bool,
    /// The program that handed over the file the box is about.
    #[serde(default)]
    pub asked_by: Option<Asker>,
}

/// An account the prompt shows under the subtitle: its picture file, when it has one, beside the
/// name and the login.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Person {
    pub name: String,
    pub login: String,
    pub picture: Option<String>,
}

/// A launcher the prompt installs, shown under the subtitle: its icon beside its name, in an edit
/// field when the name may be changed. `icon` holds the icon file's bytes; the child decodes them
/// and drops them when they don't decode.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Launcher {
    pub name: String,
    pub editable: bool,
    #[serde(default)]
    pub icon: Vec<u8>,
}

/// What the prompt answers. A prompt closed without an answer, a killed child and a failed one
/// all read as neither granted nor denied.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub granted: bool,
    /// The Deny button was pressed ([`dialog::Refusal::Button`]).
    #[serde(default)]
    pub denied: bool,
    /// Which of [`Input::more`]'s buttons was pressed instead of Allow or Deny.
    #[serde(default)]
    pub more: Option<usize>,
    pub choices: Vec<(String, String)>,
    /// The launcher's name as the edit field held it on Allow.
    #[serde(default)]
    pub name: Option<String>,
    /// The activation token of the button pressed, for [`Input::opens`].
    #[serde(default)]
    pub token: Option<String>,
}

/// The icon names to try, in order: the caller's without `-symbolic`
/// (the theme's colour icon), the caller's as sent, then the question
/// icon.
pub fn icon_names(icon: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(name) = icon.filter(|n| !n.is_empty()) {
        if let Some(plain) = name.strip_suffix("-symbolic") {
            names.push(plain.to_string());
        }
        names.push(name.to_string());
    }
    names.push(FALLBACK_ICON.to_string());
    names
}

/// The prompt's form and 100% client size for text set at `px` that grows by `u`: subtitle, the account ([`Person`]) or launcher ([`Launcher`]), body and choices stacked from line 12, Allow and Deny 20 px under the lowest row and never above the permit prompt's row at 97. Subtitle and body are capped at `SUBTITLE_LINES` and `BODY_LINES`. Deny is the default button and has the focus, so Enter never grants by accident, but in a prompt with [`Input::more`] Allow is; a consent form ([`Form::set_consent`]), so every button has an access key ([`dialog::key_row`]). `cm` is the look the prompt runs in, whose combo lists are kept inside it.
pub fn build_form(
    input: &Input,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
    cm: &ControlMetrics,
) -> (Form, (i32, i32)) {
    let mut labels = vec![
        (input.grant_label.as_deref()).map_or_else(|| tr!("allow"), dialog::mnemonic),
        (input.deny_label.as_deref()).map_or_else(|| tr!("deny"), dialog::mnemonic),
    ];
    labels.extend(
        input
            .more
            .iter()
            .take(MORE.len())
            .map(|l| dialog::mnemonic(l)),
    );
    dialog::key_row(&mut labels);
    let more = labels.split_off(2);
    let default = if more.is_empty() { "deny" } else { "allow" };
    let fits = |l: &String| label_w(l, text, px, u) <= BUTTON_W - 2 * BUTTON_FRAME;
    let wide = (!more.is_empty() || !labels.iter().all(fits)).then(|| {
        let row = MORE.into_iter().zip(more);
        let row = row.chain(["allow", "deny"].into_iter().zip(labels.iter().cloned()));
        wide_buttons(row, default, text, px, u)
    });
    let client_w = (wide.as_ref()).map_or(CLIENT_W, |(_, w)| CLIENT_W.max(w + 2 * MARGIN));
    let col = client_w - TEXT_X - MARGIN;
    let wrap_w = u.len(col);
    let mut items: Vec<Item> = Vec::new();
    let mut bottom: Option<i32> = None;
    let next_y = |bottom: Option<i32>| bottom.map_or(FIRST_Y, |b| b + LINE_H);
    let lines = |id, s: &str, max, items: &mut Vec<Item>, bottom: &mut Option<i32>| {
        let lines = reprisekit::text::wrap_capped(text, s, wrap_w, px, false, max);
        let Some(lang) = lines.first().map(|l| l.lang) else {
            return;
        };
        let y = next_y(*bottom);
        let refs: Vec<&str> = lines.iter().map(|l| &*l.text).collect();
        let h = LINE_H * refs.len() as i32;
        items.push(Item::lines(id, Rect::new(TEXT_X, y, col, h), &refs).lang(lang));
        *bottom = Some(y + h);
    };
    lines(
        "subtitle",
        &input.subtitle,
        SUBTITLE_LINES,
        &mut items,
        &mut bottom,
    );
    if let Some(p) = &input.person {
        let y = next_y(bottom);
        bottom = Some(y + person_rows(p, y, col, &mut items));
    }
    if let Some(l) = &input.launcher {
        let y = next_y(bottom);
        bottom = Some(y + launcher_rows(l, y, col, &mut items));
    }
    lines("body", &input.body, BODY_LINES, &mut items, &mut bottom);
    if !input.choices.is_empty() {
        let (rows, end) = choices::choice_rows(
            &input.choices,
            (TEXT_X, next_y(bottom)),
            col,
            col,
            text,
            px,
            u,
        );
        items.extend(rows);
        bottom = Some(end);
    }
    let button_y = bottom.map_or(MIN_BUTTON_Y, |b| (b + BUTTON_GAP_Y).max(MIN_BUTTON_Y));
    match wide {
        Some((row, w)) => {
            let left = client_w - MARGIN - w;
            items.extend(row.into_iter().map(|b| Item {
                rect: Rect::new(left + b.rect.x, button_y, b.rect.width, BUTTON_H),
                ..b
            }));
        }
        None => {
            let (allow, deny) = (("allow", &*labels[0]), ("deny", &*labels[1]));
            items.extend(dialog::buttons(CLIENT_W - MARGIN, button_y, allow, deny));
        }
    }
    let size = (client_w, button_y + BUTTON_H + MARGIN);
    let mut form = Form::new(items);
    choices::fit_lists(&mut form, size.1, cm, u);
    form.focus_id(default);
    form.set_consent();
    if input.opens {
        // It may open without the keyboard and grants nothing, so the click that gives it counts.
        form.set_armed();
    }
    (form, size)
}

/// The width a button's `label` draws at, in 100% units.
fn label_w(label: &str, text: &TextRenderer, px: u32, u: TextUnits) -> i32 {
    u.design(text.measure(&split_mnemonic(label).0, false, px))
}

/// A row of buttons from x 0, each as wide as its label needs, `default` the default, and its
/// width.
fn wide_buttons(
    row: impl Iterator<Item = (&'static str, String)>,
    default: &str,
    text: &TextRenderer,
    px: u32,
    u: TextUnits,
) -> (Vec<Item>, i32) {
    let mut end = 0;
    let row: Vec<Item> = row
        .map(|(id, label)| {
            let x = if end == 0 { 0 } else { end + BUTTON_GAP };
            let w = BUTTON_W.max(label_w(&label, text, px, u) + 2 * BUTTON_PAD);
            end = x + w;
            let button = Control::Button {
                label,
                enabled: true,
                default: id == default,
            };
            Item::new(id, Rect::new(x, 0, w, BUTTON_H), button)
        })
        .collect();
    (row, end)
}

/// `p`'s picture at `y` with its name and login beside it, the login left out when it is the name;
/// the height they take.
fn person_rows(p: &Person, y: i32, col: i32, items: &mut Vec<Item>) -> i32 {
    let shown: Vec<(&'static str, &str)> = [("name", p.name.as_str()), ("login", &p.login)]
        .into_iter()
        .filter(|(id, s)| *id == "name" || *s != p.name)
        .collect();
    let lines_h = shown.len() as i32 * LINE_H;
    let (dx, h) = match p.picture {
        Some(_) => (PICTURE_PX + PICTURE_GAP, PICTURE_PX),
        None => (0, lines_h),
    };
    if p.picture.is_some() {
        let at = Rect::new(TEXT_X, y, PICTURE_PX, PICTURE_PX);
        items.push(Item::picture("picture", at, None));
    }
    let top = y + (h - lines_h) / 2;
    for (i, (id, s)) in shown.into_iter().enumerate() {
        let line = reprisekit::text::escape_mnemonic(&dialog::one_line(s));
        let row = Item::label_at(id, TEXT_X, top + i as i32 * LINE_H, col, &line);
        items.push(row.indent_px(dx));
    }
    h
}

/// `l`'s icon at `y` with the "Name:" label over its edit field beside it, or the name alone when
/// it can't be changed; the height they take.
fn launcher_rows(l: &Launcher, y: i32, col: i32, items: &mut Vec<Item>) -> i32 {
    let rows_h = if l.editable {
        LINE_H + LABEL_GAP + EDIT_H
    } else {
        LINE_H
    };
    let (dx, h) = if l.icon.is_empty() {
        (0, rows_h)
    } else {
        let at = Rect::new(TEXT_X, y, PICTURE_PX, PICTURE_PX);
        items.push(Item::picture("picture", at, None));
        (PICTURE_PX + PICTURE_GAP, PICTURE_PX)
    };
    let top = y + (h - rows_h) / 2;
    let name = dialog::one_line(&l.name);
    if l.editable {
        items.push(Item::label_at("name_label", TEXT_X, top, col, "&Name:").indent_px(dx));
        let field = Rect::new(TEXT_X + dx, top + LINE_H + LABEL_GAP, col - dx, EDIT_H);
        items.push(Item::edit(LAUNCHER_NAME, field, &name, true));
    } else {
        let line = reprisekit::text::escape_mnemonic(&name);
        items.push(Item::label_at(LAUNCHER_NAME, TEXT_X, top, col, &line).indent_px(dx));
    }
    h
}

const LAUNCHER_NAME: &str = "launcher_name";

impl Input {
    fn from_call(
        parent: Option<String>,
        title: String,
        subtitle: String,
        body: String,
        options: &HashMap<String, Variant<'_>>,
    ) -> Input {
        let string = |k: &str| match options.get(k) {
            Some(Variant::Str(s)) => Some(s.to_string()),
            _ => None,
        };
        Input {
            parent,
            modal: !matches!(options.get("modal"), Some(Variant::Bool(false))),
            title,
            subtitle,
            body,
            icon: string("icon"),
            grant_label: string("grant_label"),
            deny_label: string("deny_label"),
            more: Vec::new(),
            choices: options
                .get("choices")
                .map(choices::parse_choices)
                .unwrap_or_default(),
            person: None,
            launcher: None,
            opens: false,
            asked_by: None,
        }
    }
}

/// Show the prompt for the app `asker`, None for a box only the person answers, and wait for it;
/// a cancel kills it. Blocks.
pub(crate) fn ask(input: &Input, asker: Option<&str>, cancel: Arc<AtomicBool>) -> Output {
    let asks = asker.map(|a| crate::inputlink::Asks::Permission(a.into()));
    dialog::run_toml(&["--access"], input, asks, &cancel)
        .and_then(|out| {
            toml::from_str(&out)
                .map_err(|e| log::warn!("access answer: {e}"))
                .ok()
        })
        .unwrap_or_default()
}

/// No answer is an error: xdg-desktop-portal keeps any response but 0 as a refusal for good, and
/// nothing for a call that failed.
fn reply(out: &Output) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
    if !out.granted && !out.denied {
        return Err(zbus::fdo::Error::Failed(
            "the prompt closed without an answer".into(),
        ));
    }
    let mut r = HashMap::new();
    if !out.choices.is_empty() {
        let v = Variant::new(out.choices.clone())
            .try_to_owned()
            .expect("choices are plain strings");
        r.insert("choices".to_string(), v);
    }
    let code = if out.granted {
        crate::RESPONSE_OK
    } else {
        crate::RESPONSE_CANCELLED
    };
    Ok((code, r))
}

pub fn run_dialog() {
    let Some(mut input) = dialog::read_input::<Input>() else {
        return;
    };
    let text = repriseapp::start_text();
    let forms = dialog::start_forms();
    let cm = forms.look.controls_at_100();
    let mut picture = input.person.as_mut().and_then(|p| {
        let c = p.picture.as_deref().and_then(account_picture);
        if c.is_none() {
            p.picture = None;
        }
        c
    });
    if let Some(l) = input.launcher.as_mut() {
        picture = launcher_icon(&l.icon);
        if picture.is_none() {
            l.icon.clear();
        }
    }
    let (mut form, size) = build_form(&input, &text, forms.fonts.size_px, forms.text, &cm);
    if let Some(c) = picture {
        form.set_picture("picture", c);
    }
    let mut icons = dialog::icons();
    let icon = icon_names(input.icon.as_deref())
        .iter()
        .find_map(|n| icons.get(n, dialog::ICON_PX));
    let out = Arc::new(Mutex::new(Output::default()));
    repriseapp::run(Box::new(prompt(&input, form, size, icon, out.clone())))
        .unwrap_or_else(|e| e.exit());
    let out = out.lock().unwrap().clone();
    match toml::to_string(&out) {
        Ok(s) => print!("{s}"),
        Err(e) => log::warn!("access answer: {e}"),
    }
}

/// The picture file at `path` cut to its centred square, [`PICTURE_PX`] a side.
fn account_picture(path: &str) -> Option<Canvas> {
    let max = (4 * PICTURE_PX) as u32;
    let picture = repriseapp::thumbs::picture(std::path::Path::new(path), (max, max))?;
    let (w, h) = (picture.width, picture.height);
    let side = w.min(h);
    let square = Rect::new(
        ((w - side) / 2) as i32,
        ((h - side) / 2) as i32,
        side as i32,
        side as i32,
    );
    let px = PICTURE_PX as u32;
    Some(picture.copy_rect(square).resample_box(px, px))
}

/// A lossless 2x2 JPEG XL.
#[cfg(test)]
pub(crate) const RED_2X2_JXL: [u8; 24] = [
    0xff, 0x0a, 0x08, 0x10, 0xb0, 0x12, 0x08, 0x00, 0x10, 0x00, 0x30, 0x00, 0x4b, 0x18, 0x8b, 0x15,
    0xc2, 0x49, 0x41, 0x4e, 0x7f, 0x00, 0xf4, 0x07,
];

/// A launcher's icon file (PNG, JPEG or SVG), [`PICTURE_PX`] a side.
fn launcher_icon(bytes: &[u8]) -> Option<Canvas> {
    if bytes.is_empty() {
        return None;
    }
    let px = PICTURE_PX as u32;
    let max = 4 * px;
    let raster = repriseapp::decode::Decoders::built_in().decode(
        bytes,
        (max, max),
        repriseapp::decode::Budget::THUMBNAIL,
    );
    match raster.ok() {
        Some(d) => Some(d.canvas.resample_box(px, px)),
        None => {
            reprisekit::icontheme::decode_bytes(std::path::Path::new("launcher"), bytes, px, false)
        }
    }
}

/// The window: Allow records a grant, the Deny button a refusal, each with the choices; any other
/// close leaves `out` as it was (no answer).
fn prompt(
    input: &Input,
    form: Form,
    size: (i32, i32),
    icon: Option<Canvas>,
    out: Arc<Mutex<Output>>,
) -> Prompt {
    let (on_allow, on_deny) = (input.choices.clone(), input.choices.clone());
    let edits_name = input.launcher.as_ref().is_some_and(|l| l.editable);
    let deny_out = out.clone();
    let others = (MORE.into_iter().enumerate().take(input.more.len()))
        .map(|(i, id)| -> dialog::Other {
            let out = out.clone();
            let record = move || {
                *out.lock().unwrap() = Output {
                    more: Some(i),
                    ..Default::default()
                }
            };
            (id, Box::new(record))
        })
        .collect();
    let token_out = out.clone();
    let on_token: dialog::OnToken = Box::new(move |t| token_out.lock().unwrap().token = t);
    Prompt {
        title: dialog::one_line(&input.title),
        size,
        form,
        icon,
        window_icon: None,
        accept: "allow",
        cancel: "deny",
        on_accept: Box::new(move |form| {
            *out.lock().unwrap() = Output {
                granted: true,
                choices: choices::choice_answers(&on_allow, form),
                name: edits_name.then(|| form.edit_text(LAUNCHER_NAME).to_string()),
                ..Default::default()
            };
            true
        }),
        on_cancel: Box::new(move |form, how| {
            if how == dialog::Refusal::Button {
                *deny_out.lock().unwrap() = Output {
                    denied: true,
                    choices: choices::choice_answers(&on_deny, form),
                    ..Default::default()
                };
            }
        }),
        parent: input.parent.clone(),
        modal: input.modal,
        others,
        on_change: None,
        job: None,
        fit: None,
        on_token: input.opens.then_some(on_token),
        asked_by: input.asked_by.clone(),
        answered: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::choices::Choice;
    use reprisekit::controls::form::Control;
    use reprisekit::theme::FontConfig;
    use std::collections::HashMap;
    use zbus::Variant;

    fn form(input: &Input) -> (Form, (i32, i32)) {
        build_form(
            input,
            &TextRenderer::load(&FontConfig::default()),
            11,
            TextUnits::ONE,
            &ControlMetrics::CLASSIC,
        )
    }

    fn base() -> Input {
        Input {
            subtitle: "Portal Test wants to use the camera.".into(),
            ..Default::default()
        }
    }

    #[test]
    fn every_prompt_fits_its_text() {
        let input = Input {
            body: "It will see what your camera sees, and it can record what it sees for as \
                   long as it runs. You can change this in Settings."
                .into(),
            choices: vec![
                Choice {
                    id: "m".into(),
                    label: "Camera:".into(),
                    options: (0..3)
                        .map(|i| (format!("{i}"), format!("Integrated Camera {i}")))
                        .collect(),
                    initial: "0".into(),
                },
                Choice {
                    id: "r".into(),
                    label: "Remember this choice".into(),
                    options: Vec::new(),
                    initial: "false".into(),
                },
            ],
            ..base()
        };
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&input, text, px, u, &theme.controls()).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn at_150_percent_the_text_wraps_to_the_grown_column_and_the_combo_list_fits_the_window() {
        let text = TextRenderer::load(&FontConfig::default());
        let u = TextUnits::new(17, 11);
        let input = Input {
            body: "It will see what your camera sees, and it can record what it sees for as long as it runs. You can change this in Settings.".into(),
            choices: vec![Choice {
                id: "m".into(),
                label: "Camera:".into(),
                options: (0..8).map(|i| (format!("{i}"), format!("Camera {i}"))).collect(),
                initial: "0".into(),
            }],
            ..base()
        };
        let (f, size) = build_form(&input, &text, 17, u, &ControlMetrics::CLASSIC);
        let col = u.len(CLIENT_W - TEXT_X - MARGIN);
        let Control::Lines(lines) = &f.item("body").unwrap().control else {
            panic!("the body is lines");
        };
        assert!(lines.len() > 1);
        for l in lines {
            assert!(text.measure(l, false, 17) <= col, "{l:?} fits {col} px");
        }
        let Control::Combo(c) = &f.item("choice0").unwrap().control else {
            panic!("the choice is a combo");
        };
        let field = u.rect(f.item("choice0").unwrap().rect);
        let cm = ControlMetrics::CLASSIC.grown(u);
        let list = reprisekit::controls::combo::list_rect(c, field, &cm);
        assert!(
            list.bottom() <= u.len(size.1),
            "the open list ends inside the window"
        );
    }

    #[test]
    fn a_call_becomes_input() {
        let mut options: HashMap<String, Variant<'_>> = HashMap::new();
        options.insert("modal".into(), Variant::Bool(false));
        options.insert("icon".into(), Variant::from("camera-web-symbolic"));
        options.insert("deny_label".into(), Variant::from("_No"));
        let input = Input::from_call(None, "T".into(), "S".into(), "B".into(), &options);
        assert_eq!(input.parent, None);
        assert!(!input.modal);
        assert_eq!(input.icon.as_deref(), Some("camera-web-symbolic"));
        assert_eq!(input.deny_label.as_deref(), Some("_No"));
        assert_eq!(input.grant_label, None);
        let input = Input::from_call(
            Some("h".into()),
            "T".into(),
            "S".into(),
            "B".into(),
            &HashMap::new(),
        );
        assert_eq!(input.parent.as_deref(), Some("h"));
        assert!(input.modal, "modal defaults to true");
    }

    #[test]
    fn granted_answers_ok_with_choices() {
        let (code, r) = reply(&Output {
            granted: true,
            choices: vec![("remember".into(), "true".into())],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(code, crate::RESPONSE_OK);
        assert_eq!(r["choices"].value_signature().to_string(), "a(ss)");
    }

    #[test]
    fn a_deny_answers_the_caller_and_a_dead_child_fails_the_call() {
        let denied = Output {
            denied: true,
            ..Default::default()
        };
        let (code, r) = reply(&denied).unwrap();
        assert_eq!(code, crate::RESPONSE_CANCELLED);
        assert!(r.is_empty());
        assert!(
            reply(&Output::default()).is_err(),
            "nothing to keep as a no"
        );
    }

    #[test]
    fn only_a_deny_on_purpose_is_an_answer() {
        use repriseapp::{App, Event, KeyInput, MAIN, Mods};
        use reprisekit::controls::form::CONSENT_ARM;
        use reprisekit::textedit::keysym;
        let input = base();
        let answer_to = |ev: Event| {
            let out = Arc::new(Mutex::new(Output::default()));
            let (f, size) = form(&input);
            let mut p = prompt(&input, f, size, None, out.clone());
            let armed = std::time::Instant::now().checked_sub(CONSENT_ARM);
            p.form.consent_focused(armed.unwrap());
            let reply = p.event(MAIN, ev, &mut crate::dialog::test_ctx(100));
            assert!(reply.quit, "it closes the prompt");
            let out = out.lock().unwrap().clone();
            (out.granted, out.denied)
        };
        let key = |sym: u32, ch: &str, alt| {
            let mods = Mods {
                alt,
                ..Default::default()
            };
            Event::Key(KeyInput {
                sym,
                utf8: Some(ch.into()),
                mods,
                edit: reprisekit::textedit::key_for(sym, false, false, Some(ch)),
            })
        };
        let none = (false, false);
        assert_eq!(answer_to(key(keysym::RETURN, "\r", false)), none, "Enter");
        assert_eq!(answer_to(key(u32::from(b' '), " ", false)), none, "Space");
        assert_eq!(answer_to(key(keysym::ESCAPE, "\x1b", false)), none, "Esc");
        assert_eq!(answer_to(Event::CloseRequest), none, "the close box");
        let deny = answer_to(key(u32::from(b'd'), "d", true));
        assert_eq!(deny, (false, true), "Alt+D");
        let allow = answer_to(key(u32::from(b'a'), "a", true));
        assert_eq!(allow, (true, false), "Alt+A");
    }

    /// The labels the frontend sends for location, background, and screenshots and wallpaper.
    const LABELS: [(&str, &str); 3] = [
        ("Grant Access", "Deny Access"),
        ("Allow", "Don't allow"),
        ("Allow", "Deny"),
    ];

    fn labelled((grant, deny): (&str, &str)) -> Input {
        Input {
            grant_label: Some(grant.into()),
            deny_label: Some(deny.into()),
            ..base()
        }
    }

    #[test]
    fn labels_without_an_access_key_are_answered_with_alt_and_a_letter_alone() {
        use reprisekit::controls::form::{Event, Key};
        for (labels, grant) in LABELS.into_iter().zip(['g', 'a', 'a']) {
            let input = labelled(labels);
            assert_eq!(
                form(&input).0.key(Key::Access(grant)),
                Event::Pressed("allow")
            );
            assert_eq!(form(&input).0.key(Key::Access('d')), Event::Pressed("deny"));
            for on in ["allow", "deny"] {
                for key in [Key::Char(grant), Key::Enter, Key::Space] {
                    let (mut f, _) = form(&input);
                    f.focus_id(on);
                    let ev = f.key(key.clone());
                    assert_ne!(ev, Event::Pressed("allow"), "{key:?} on {on} of {labels:?}");
                }
            }
        }
    }

    #[test]
    fn a_label_too_wide_for_its_button_widens_it_and_deny_stays_the_default() {
        let input = labelled(("Предоставить доступ", "Отказать в доступе"));
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&input, text, px, u, &theme.controls()).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
        let (f, (w, _)) = form(&input);
        let (allow, deny) = (f.item("allow").unwrap(), f.item("deny").unwrap());
        assert!(allow.rect.width > BUTTON_W && deny.rect.right() == w - MARGIN);
        assert_eq!(f.focus(), f.index_of("deny"));
        let default = |it: &Item| matches!(it.control, Control::Button { default: true, .. });
        assert!(default(deny) && !default(allow));
    }

    #[test]
    fn a_combo_list_fits_inside_the_prompt() {
        let options: Vec<(String, String)> = (0..12)
            .map(|i| (format!("o{i}"), format!("Option {i}")))
            .collect();
        let (f, (_, h)) = form(&Input {
            choices: vec![Choice {
                id: "m".into(),
                label: "Mode".into(),
                options,
                initial: String::new(),
            }],
            ..base()
        });
        let it = f.item("choice0").unwrap();
        let Control::Combo(c) = &it.control else {
            panic!("choice0 is a combo");
        };
        let list = reprisekit::controls::combo::list_rect(c, it.rect, &ControlMetrics::CLASSIC);
        assert!(
            list.bottom() <= h,
            "the open list ends at {} inside the {h} px client",
            list.bottom()
        );
    }

    #[test]
    fn a_capped_subtitle_and_body_keep_the_language_of_their_whole_text() {
        let long = format!("漢字 {}の", "word ".repeat(400));
        let (f, _) = form(&Input {
            subtitle: long.clone(),
            body: long,
            ..base()
        });
        for id in ["subtitle", "body"] {
            let it = f.item(id).unwrap();
            let Control::Lines(lines) = &it.control else {
                panic!("{id} is a note");
            };
            assert!(
                !lines.concat().contains('の'),
                "{id}'s kana is past its cap"
            );
            assert_eq!(it.lang, Some(reprisekit::text::Lang::Ja), "{id}");
        }
    }

    fn jane(picture: bool) -> Input {
        Input {
            subtitle: "Recipes wants your name and picture.".into(),
            body: "Allows your name to be included with recipes you share.".into(),
            person: Some(Person {
                name: "Jane Doe".into(),
                login: "jane".into(),
                picture: picture.then(|| "/var/lib/AccountsService/icons/jane".into()),
            }),
            ..base()
        }
    }

    #[test]
    fn an_account_shows_its_picture_beside_the_name_and_login_over_the_reason() {
        use reprisekit::controls::form::Indent;
        let (f, (_, h)) = form(&jane(true));
        let picture = f.item("picture").unwrap();
        assert_eq!(
            picture.rect,
            Rect::new(TEXT_X, 38, 48, 48),
            "a line under the subtitle"
        );
        let (name, login) = (f.item("name").unwrap(), f.item("login").unwrap());
        assert_eq!(
            (name.rect.y, login.rect.y),
            (49, 62),
            "centred on the picture"
        );
        assert_eq!(name.indent, Indent::Px(56), "8 px right of the picture");
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 48 + LINE_H);
        assert!(f.item("allow").unwrap().rect.y > 38 + 48 + LINE_H);
        assert_eq!(h, f.item("allow").unwrap().rect.bottom() + MARGIN);
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&jane(true), text, px, u, &theme.controls()).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn an_account_without_a_picture_or_real_name_shows_only_its_lines() {
        let (f, _) = form(&jane(false));
        assert!(f.item("picture").is_none());
        let name = f.item("name").unwrap();
        assert_eq!((name.rect.x, name.rect.y), (TEXT_X, 38));
        assert_eq!(name.indent, reprisekit::controls::form::Indent::Px(0));
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 3 * LINE_H);
        let mut same = jane(false);
        same.person.as_mut().unwrap().name = "jane".into();
        let (f, _) = form(&same);
        assert!(f.item("login").is_none(), "the login is the name");
        assert_eq!(
            f.item("body").unwrap().rect.y,
            38 + 2 * LINE_H,
            "one line, then a gap"
        );
        let line = |f: &Form| match &f.item("name").unwrap().control {
            Control::Label { text, .. } => text.clone(),
            _ => panic!("the name is a label"),
        };
        same.person.as_mut().unwrap().name = "Tom & Jerry\nTwo".into();
        assert_eq!(
            line(&form(&same).0),
            "Tom && Jerry Two",
            "one line, no access key"
        );
    }

    #[test]
    fn the_account_picture_draws_left_of_the_inked_name() {
        use reprisekit::controls::form as kit;
        use reprisekit::theme::Theme;
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let (mut f, (w, h)) = form(&jane(true));
        let red = reprisekit::theme::Color::rgb(200, 0, 0);
        let mut pic = Canvas::new(48, 48);
        pic.fill_rect(pic.bounds(), red);
        f.set_picture("picture", pic);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        kit::draw(&mut c, &text, &theme.paint(), &f, true, 11);
        for (x, y) in [(TEXT_X, 38), (TEXT_X + 47, 38 + 47)] {
            assert_eq!(c.get(x, y), red.argb(), "the picture fills ({x}, {y})");
        }
        assert_ne!(c.get(TEXT_X + 48, 38), red.argb(), "48 px wide");
        let ink = theme.colors.button_text.argb();
        let inked =
            |x0: i32, y0: i32| (y0..y0 + LINE_H).any(|y| (x0..x0 + 40).any(|x| c.get(x, y) == ink));
        assert!(
            inked(TEXT_X + 56, 49),
            "the name inked from x 110 on the row at y 49"
        );
        assert!(inked(TEXT_X + 56, 62), "the login inked on the row at y 62");
    }

    fn maps(editable: bool, icon: bool) -> Input {
        Input {
            subtitle: "Web wants to add a web app to the Start menu.".into(),
            body: "It opens https://maps.example.org/.".into(),
            launcher: Some(Launcher {
                name: "Maps".into(),
                editable,
                icon: if icon {
                    b"\x89PNG".to_vec()
                } else {
                    Vec::new()
                },
            }),
            ..base()
        }
    }

    #[test]
    fn a_launcher_shows_its_icon_beside_the_name_field_over_the_address() {
        use reprisekit::controls::form::Indent;
        let (f, (_, h)) = form(&maps(true, true));
        assert_eq!(
            f.item("picture").unwrap().rect,
            Rect::new(TEXT_X, 38, 48, 48)
        );
        let label = f.item("name_label").unwrap();
        assert_eq!(label.rect.y, 43, "label and field centred on the icon");
        assert_eq!(label.indent, Indent::Px(56), "8 px right of the icon");
        let field = f.item(LAUNCHER_NAME).unwrap();
        assert_eq!(
            field.rect,
            Rect::new(TEXT_X + 56, 59, CLIENT_W - MARGIN - TEXT_X - 56, 21),
            "3 px under the label, to the right margin"
        );
        assert_eq!(f.edit_text(LAUNCHER_NAME), "Maps");
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 48 + LINE_H);
        assert_eq!(h, f.item("allow").unwrap().rect.bottom() + MARGIN);
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&maps(true, true), text, px, u, &theme.controls()).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_fixed_name_without_an_icon_is_one_line() {
        let (f, _) = form(&maps(false, false));
        assert!(f.item("picture").is_none());
        assert!(f.item("name_label").is_none());
        let name = f.item(LAUNCHER_NAME).unwrap();
        assert!(
            matches!(name.control, Control::Label { .. }),
            "not editable"
        );
        assert_eq!((name.rect.x, name.rect.y), (TEXT_X, 38));
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 2 * LINE_H);
        let (f, _) = form(&maps(true, false));
        assert_eq!(f.item(LAUNCHER_NAME).unwrap().rect.y, 38 + LINE_H + 3);
    }

    #[test]
    fn the_launcher_icon_and_name_field_draw() {
        use reprisekit::controls::form as kit;
        use reprisekit::theme::Theme;
        let theme = Theme::default();
        let cs = &theme.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let (mut f, (w, h)) = form(&maps(true, true));
        let red = reprisekit::theme::Color::rgb(200, 0, 0);
        let mut pic = Canvas::new(48, 48);
        pic.fill_rect(pic.bounds(), red);
        f.set_picture("picture", pic);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        kit::draw(&mut c, &text, &theme.paint(), &f, true, 11);
        assert_eq!(c.get(TEXT_X, 38), red.argb(), "the icon fills its square");
        assert_eq!(c.get(TEXT_X + 47, 38 + 47), red.argb());
        let field = f.item(LAUNCHER_NAME).unwrap().rect;
        assert_eq!(
            c.get(field.x, field.y),
            cs.button_shadow.argb(),
            "the field's sunken edge"
        );
        assert_eq!(
            c.get(field.right() - 4, field.y + 10),
            cs.window.argb(),
            "the field's well is the window colour"
        );
    }

    #[test]
    fn a_launcher_icon_decodes_from_png_bytes_and_bad_bytes_drop() {
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 2, 2);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[255; 16]).unwrap();
        }
        let c = launcher_icon(&png).unwrap();
        assert_eq!((c.width, c.height), (48, 48));
        assert!(launcher_icon(b"not an image").is_none());
        assert!(launcher_icon(&[]).is_none());
    }

    #[test]
    fn a_jpeg_xl_launcher_icon_drops() {
        assert!(launcher_icon(&RED_2X2_JXL).is_none());
    }

    #[test]
    fn access_input_with_a_launcher_survives_the_pipe() {
        let input = maps(true, true);
        let back: Input = toml::from_str(&toml::to_string(&input).unwrap()).unwrap();
        assert_eq!(back, input);
        let out = Output {
            granted: true,
            denied: true,
            more: Some(1),
            choices: Vec::new(),
            name: Some("My maps".into()),
            token: None,
        };
        let back: Output = toml::from_str(&toml::to_string(&out).unwrap()).unwrap();
        assert_eq!(back, out);
    }

    #[test]
    fn access_input_with_an_account_survives_the_pipe() {
        let input = jane(true);
        let back: Input = toml::from_str(&toml::to_string(&input).unwrap()).unwrap();
        assert_eq!(back, input);
    }

    #[test]
    fn a_bare_prompt_is_the_permit_prompts_size() {
        let (f, size) = form(&base());
        assert_eq!(size, (391, 131));
        assert_eq!(f.item("subtitle").unwrap().rect.y, 12);
        assert_eq!(f.item("allow").unwrap().rect, Rect::new(224, 97, 75, 23));
        assert_eq!(f.item("deny").unwrap().rect, Rect::new(305, 97, 75, 23));
    }

    #[test]
    fn body_and_choices_grow_the_prompt() {
        let input = Input {
            body: "one\ntwo\nthree".into(),
            choices: vec![
                Choice {
                    id: "r".into(),
                    label: "Remember".into(),
                    options: vec![],
                    initial: "false".into(),
                },
                Choice {
                    id: "m".into(),
                    label: "Mode".into(),
                    options: vec![("a".into(), "A".into())],
                    initial: "a".into(),
                },
            ],
            ..base()
        };
        let (f, size) = form(&input);
        let body = f.item("body").unwrap().rect;
        assert_eq!(
            (body.y, body.height),
            (38, 39),
            "body from line 38, three 13 px rows"
        );
        assert_eq!(
            f.item("choice0").unwrap().rect.y,
            90,
            "choices a blank line under the body"
        );
        assert_eq!(
            f.item("allow").unwrap().rect.y,
            151,
            "buttons 20 px under the combo's bottom (131)"
        );
        assert_eq!(size, (391, 185));
    }

    #[test]
    fn a_bare_letter_grants_no_access() {
        use reprisekit::controls::form::{Event, Key};
        let (mut f, _) = form(&base());
        assert_eq!(f.key(Key::Char('a')), Event::None);
        assert_eq!(f.key(Key::Access('a')), Event::Pressed("allow"));
    }

    #[test]
    fn default_labels_and_deny_is_the_default_with_focus() {
        let (f, _) = form(&base());
        assert!(
            matches!(&f.item("allow").unwrap().control, Control::Button { label, default: false, .. } if label == "&Allow")
        );
        assert!(
            matches!(&f.item("deny").unwrap().control, Control::Button { label, default: true, .. } if label == "&Deny")
        );
        assert_eq!(
            f.default_button(),
            f.index_of("deny"),
            "Deny is the default button"
        );
        assert_eq!(f.focus(), f.index_of("deny"), "Deny has the focus");
    }

    #[test]
    fn caller_labels_are_mnemonic_labels() {
        let (f, _) = form(&Input {
            grant_label: Some("_Share".into()),
            deny_label: Some("Do_n't".into()),
            ..base()
        });
        assert!(
            matches!(&f.item("allow").unwrap().control, Control::Button { label, .. } if label == "&Share")
        );
        assert!(
            matches!(&f.item("deny").unwrap().control, Control::Button { label, .. } if label == "Do&n't")
        );
    }

    #[test]
    fn a_long_subtitle_and_body_stop_at_their_line_caps() {
        let many = |n: usize| {
            (0..n)
                .map(|i| format!("line {i}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let (f, (_, h)) = form(&Input {
            subtitle: many(9),
            body: many(40),
            ..Default::default()
        });
        let lines = |id| match &f.item(id).unwrap().control {
            Control::Lines(lines) => lines.clone(),
            c => panic!("{id} is text lines, got {c:?}"),
        };
        let sub = lines("subtitle");
        assert_eq!(sub.len(), 4, "the subtitle keeps 4 lines");
        assert_eq!(sub[3], "line 3...", "its last line ends in dots");
        let body = lines("body");
        assert_eq!(body.len(), 12, "the body keeps 12 lines");
        assert_eq!(body[11], "line 11...");
        // 12 + 4 * 13 + 13 + 12 * 13 = 233; buttons 20 under, 23 tall, 11 margin.
        assert_eq!(h, 233 + 20 + 23 + 11, "the prompt stops growing");
    }

    #[test]
    fn a_cut_line_too_wide_for_its_dots_is_shortened() {
        let word = "W".repeat(60);
        let (f, _) = form(&Input {
            subtitle: format!("{word}\n{word}\n{word}\n{word}\n{word}"),
            ..Default::default()
        });
        let Control::Lines(lines) = &f.item("subtitle").unwrap().control else {
            panic!("subtitle is text lines");
        };
        let text = TextRenderer::load(&FontConfig::default());
        assert!(lines[3].ends_with("..."), "{:?} ends in dots", lines[3]);
        assert!(
            text.measure(&lines[3], false, 11) <= 391 - 54 - 11,
            "the dotted line fits the column"
        );
    }

    #[test]
    fn caller_labels_and_the_title_are_one_line() {
        let input = Input {
            title: "Allow\naccess?".into(),
            grant_label: Some("_Share\tnow".into()),
            choices: vec![
                Choice {
                    id: "r".into(),
                    label: "Remember\nthis".into(),
                    options: vec![],
                    initial: "false".into(),
                },
                Choice {
                    id: "m".into(),
                    label: "Camera\tone".into(),
                    options: vec![("a".into(), "Built\nin".into())],
                    initial: "a".into(),
                },
            ],
            ..base()
        };
        let (f, size) = form(&input);
        assert!(
            matches!(&f.item("allow").unwrap().control, Control::Button { label, .. } if label == "&Share now")
        );
        assert!(
            matches!(&f.item("choice0").unwrap().control, Control::Check { label, .. } if label == "Remember this")
        );
        assert!(
            matches!(&f.item("choice1-label").unwrap().control, Control::Label { text, .. } if text == "Camera one")
        );
        let Control::Combo(c) = &f.item("choice1").unwrap().control else {
            panic!("choice1 is a combo");
        };
        assert_eq!(c.items[0].text, "Built in");
        let p = prompt(&input, f, size, None, Arc::default());
        assert_eq!(p.title, "Allow access?");
    }

    /// The box for a downloaded AppImage.
    fn with_more() -> Input {
        Input {
            grant_label: Some(tr!("noprogram-show")),
            deny_label: Some(tr!("noprogram-close")),
            more: vec![tr!("noprogram-run"), tr!("noprogram-add")],
            body: tr!("noprogram-appimage"),
            ..base()
        }
    }

    #[test]
    fn no_plain_key_presses_a_further_button_and_enter_presses_allow() {
        use reprisekit::controls::form::{Event, Key};
        for on in ["allow", "more0", "more1", "deny"] {
            let (mut f, _) = form(&with_more());
            assert_eq!(f.focus(), f.index_of("allow"));
            f.focus_id(on);
            assert_eq!(f.key(Key::Enter), Event::Pressed("allow"), "on {on}");
            f.focus_id(on);
            let space = f.key(Key::Space);
            let further = MORE.into_iter().any(|id| space == Event::Pressed(id));
            assert!(!further, "Space on {on}: {space:?}");
            assert_eq!(f.key(Key::Char('r')), Event::None);
        }
        let (mut f, _) = form(&with_more());
        assert_eq!(f.key(Key::Access('r')), Event::Pressed("more0"));
        assert_eq!(f.key(Key::Access('a')), Event::Pressed("more1"));
    }

    #[test]
    fn a_further_button_answers_alone_and_a_close_answers_nothing() {
        use reprisekit::controls::form::Event;
        let input = with_more();
        let answers = |events: &[Event]| {
            let out = Arc::new(Mutex::new(Output::default()));
            let (f, size) = form(&input);
            let mut p = prompt(&input, f, size, None, out.clone());
            for ev in events {
                p.decide(*ev);
            }
            let out = out.lock().unwrap().clone();
            (out.granted, out.more)
        };
        assert_eq!(answers(&[Event::Pressed("more0")]), (false, Some(0)));
        assert_eq!(answers(&[Event::Pressed("more1")]), (false, Some(1)));
        assert_eq!(answers(&[Event::Pressed("allow")]), (true, None));
        assert_eq!(answers(&[Event::Cancel]), (false, None), "Esc");
        assert_eq!(answers(&[Event::Pressed("deny")]), (false, None));
        let late = [Event::Pressed("deny"), Event::Pressed("more0")];
        assert_eq!(answers(&late), (false, None), "the first answer stands");
    }

    #[test]
    fn a_further_button_that_opens_a_window_answers_with_its_activation_token() {
        use repriseapp::{App, Event::Handoff};
        use reprisekit::controls::form::Event;
        let input = Input {
            opens: true,
            ..with_more()
        };
        let asked = || {
            let out = Arc::new(Mutex::new(Output::default()));
            let (f, size) = form(&input);
            (prompt(&input, f, size, None, out.clone()), out)
        };
        for (i, id) in MORE.into_iter().enumerate() {
            let (mut p, out) = asked();
            let pressed = p.decide(Event::Pressed(id));
            assert_eq!((pressed.handoffs, pressed.quit), (1, false), "{id}");
            for late in [Event::Cancel, Event::Pressed("allow"), Event::Pressed(id)] {
                let late = p.decide(late);
                assert_eq!((late.handoffs, late.quit), (0, false), "{id} waits");
            }
            let handoff = reprisebus::instance::Handoff {
                token: Some("t".into()),
                by_key: false,
            };
            let mut ctx = crate::dialog::test_ctx(100);
            assert!(p.event(repriseapp::MAIN, Handoff(handoff), &mut ctx).quit);
            let out = out.lock().unwrap().clone();
            let answer = (out.granted, out.more, out.token.as_deref());
            assert_eq!(answer, (false, Some(i), Some("t")));
        }
        for close in [Event::Cancel, Event::Pressed("deny")] {
            let (mut p, out) = asked();
            let closed = p.decide(close);
            assert_eq!((closed.handoffs, closed.quit), (0, true), "{close:?}");
            let out = out.lock().unwrap().clone();
            assert_eq!((out.granted, out.more, out.token), (false, None, None));
        }
    }

    #[test]
    fn a_prompt_with_further_buttons_fits_its_labels() {
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&with_more(), text, px, u, &theme.controls()).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
        let (f, (w, _)) = form(&with_more());
        let rects = ["more0", "more1", "allow", "deny"].map(|id| f.item(id).unwrap().rect);
        assert!(
            rects
                .windows(2)
                .all(|r| r[0].right() + BUTTON_GAP == r[1].x)
        );
        assert!(rects[0].x >= MARGIN && rects[3].right() == w - MARGIN);
    }

    #[test]
    fn a_grant_that_opens_a_window_answers_with_its_activation_token() {
        use repriseapp::{App, Event::Handoff};
        use reprisekit::controls::form::Event;
        for opens in [false, true] {
            let input = Input { opens, ..base() };
            let out = Arc::new(Mutex::new(Output::default()));
            let (f, size) = form(&input);
            let mut p = prompt(&input, f, size, None, out.clone());
            let granted = p.decide(Event::Pressed("allow"));
            assert_eq!((granted.handoffs, granted.quit), (opens.into(), !opens));
            if !opens {
                continue;
            }
            let closed = p.decide(Event::Cancel);
            assert!(!closed.quit, "the prompt waits for the token");
            let handoff = reprisebus::instance::Handoff {
                token: Some("t".into()),
                by_key: false,
            };
            let mut ctx = crate::dialog::test_ctx(100);
            assert!(p.event(repriseapp::MAIN, Handoff(handoff), &mut ctx).quit);
            let out = out.lock().unwrap().clone();
            assert_eq!((out.granted, out.token.as_deref()), (true, Some("t")));
        }
    }

    #[test]
    fn the_click_that_gives_the_keyboard_counts_only_in_a_box_that_opens_something() {
        use reprisekit::controls::form::CONSENT_ARM;
        for opens in [false, true] {
            let (mut f, _) = form(&Input { opens, ..base() });
            let up = std::time::Instant::now() + CONSENT_ARM;
            f.consent_focused(up);
            f.arm_mut().unwrap().clicked_in(up);
            assert_eq!(f.consent_press(up), opens);
            assert!(!f.consent_key(0x61, up), "keys wait");
        }
    }

    #[test]
    fn an_allow_after_a_deny_in_one_dispatch_grants_nothing() {
        use reprisekit::controls::form::Event;
        let input = Input::default();
        let out = Arc::new(Mutex::new(Output::default()));
        let (f, size) = form(&input);
        let mut p = prompt(&input, f, size, None, out.clone());
        assert!(
            p.decide(Event::Pressed("deny")).quit,
            "Deny closes the prompt"
        );
        let allow = p.decide(Event::Pressed("allow"));
        assert!(!allow.quit, "an Allow after it answers nothing");
        assert!(!out.lock().unwrap().granted, "the Deny stands");
    }

    #[test]
    fn empty_strings_leave_their_rows_out() {
        let (f, _) = form(&Input {
            subtitle: String::new(),
            body: "only body".into(),
            ..Default::default()
        });
        assert!(f.item("subtitle").is_none());
        assert_eq!(
            f.item("body").unwrap().rect.y,
            12,
            "the body takes the first line"
        );
    }

    #[test]
    fn the_colour_icon_comes_before_the_symbolic_one() {
        assert_eq!(
            icon_names(Some("camera-web-symbolic")),
            vec!["camera-web", "camera-web-symbolic", "dialog-question"]
        );
        assert_eq!(
            icon_names(Some("camera-web")),
            vec!["camera-web", "dialog-question"]
        );
        assert_eq!(icon_names(None), vec!["dialog-question"]);
    }

    #[test]
    fn access_input_survives_the_pipe() {
        let input = Input {
            parent: Some("h".into()),
            modal: true,
            body: "a\nb & _c".into(),
            ..base()
        };
        let back: Input = toml::from_str(&toml::to_string(&input).unwrap()).unwrap();
        assert_eq!(back, input);
    }

    /// The prompt drawn: subtitle and two body lines as text rows, an
    /// unchecked box, a combo with its drop button, Allow raised and Deny
    /// ringed as the default.
    #[test]
    fn access_prompt_pixels() {
        use reprisekit::controls::form;
        use reprisekit::theme::Theme;
        let theme = Theme::default();
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let text = TextRenderer::load(&FontConfig::default());
        let input = Input {
            body: "It will see what your camera sees.\nYou can change this in Settings.".into(),
            choices: vec![
                Choice {
                    id: "r".into(),
                    label: "Remember this choice".into(),
                    options: vec![],
                    initial: "false".into(),
                },
                Choice {
                    id: "m".into(),
                    label: "Camera:".into(),
                    options: vec![("a".into(), "Built-in".into())],
                    initial: "a".into(),
                },
            ],
            ..base()
        };
        let (f, (w, h)) = build_form(&input, &text, px, TextUnits::ONE, &ControlMetrics::CLASSIC);
        assert_eq!(
            (w, h),
            (391, 172),
            "client 172 tall: buttons at 138 + 23 + 11"
        );
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        form::draw(&mut c, &text, &theme.paint(), &f, true, px);
        let inked = |y0: i32| {
            (y0..y0 + LINE_H)
                .any(|y| (TEXT_X..TEXT_X + 60).any(|x| c.get(x, y) == cs.button_text.argb()))
        };
        assert!(inked(12), "subtitle inked on the row from y 12");
        assert!(inked(38), "first body line inked on the row from y 38");
        assert!(inked(51), "second body line inked on the row from y 51");
        assert!(!inked(64), "a blank row at y 64 before the choices");
        // The check box at (54, 77): sunken edge, white well.
        assert_eq!(
            c.get(54, 77),
            cs.button_shadow.argb(),
            "check box outer edge at (54, 77)"
        );
        assert_eq!(
            c.get(60, 83),
            cs.window.argb(),
            "unchecked well is the window colour"
        );
        // The combo from y 97: sunken field, raised drop button at its right.
        let combo = f.item("choice1").unwrap().rect;
        assert_eq!(
            (combo.y, combo.right()),
            (97, 380),
            "combo field at y 97, ending at x 380"
        );
        assert_eq!(
            c.get(combo.x, combo.y),
            cs.button_shadow.argb(),
            "combo outer edge"
        );
        // 100 px in, past "Built-in": at x + 5 the text's first glyph is inked.
        assert_eq!(
            c.get(combo.x + 100, combo.y + 10),
            cs.window.argb(),
            "combo field is the window colour"
        );
        // Buttons from y 138, 20 under the combo: Allow raised, Deny ringed.
        assert_eq!(
            c.get(224, 143),
            cs.button_hilight.argb(),
            "Allow's raised edge at (224, 143)"
        );
        assert_eq!(
            c.get(305, 143),
            cs.button_text.argb(),
            "Deny's default ring at (305, 143)"
        );
        assert_eq!(
            c.get(306, 143),
            cs.button_hilight.argb(),
            "Deny's bevel inside its ring"
        );
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_access() {
        use reprisekit::controls::form;
        use reprisekit::theme::Theme;
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let input = Input {
            body: "It will see what your camera sees.\nYou can change this in Settings.".into(),
            choices: vec![
                Choice {
                    id: "r".into(),
                    label: "Remember this choice".into(),
                    options: vec![],
                    initial: "true".into(),
                },
                Choice {
                    id: "m".into(),
                    label: "Camera:".into(),
                    options: vec![("a".into(), "Built-in".into()), ("b".into(), "USB".into())],
                    initial: "b".into(),
                },
            ],
            ..base()
        };
        let (f, (w, h)) = build_form(
            &input,
            &text,
            theme.fonts.size_px,
            TextUnits::ONE,
            &theme.look.controls_at_100(),
        );
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
        reprisekit::raster::write_preview(&c, "access-preview.png");
    }

    #[test]
    fn a_close_while_an_x11_parent_is_exported_lands_on_the_request() {
        use crate::inputlink::tests::{fake_compositor, link_on, request};
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return;
        };
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let (exporting, exported) = std::sync::mpsc::channel();
        // Takes the export and never answers it, so the call waits out its export.
        std::thread::spawn(move || {
            let input = fake_compositor(&mut theirs, 2, 14);
            while let Ok((object, opcode, _)) = request(&mut theirs) {
                if (object, opcode) == (input, 14) {
                    let _ = exporting.send(());
                }
            }
        });
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Access {
                frontend,
                link: Some(link_on(ours)),
            })
            .await;
            let sender = client.unique_name().unwrap().trim_start_matches(':');
            let handle = format!("{}{}/a", crate::REQUEST_PREFIX, sender.replace('.', "_"));
            let path = ObjectPath::try_from(handle.as_str()).unwrap();
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let body = (
                path,
                "org.example.App",
                "x11:3a00007",
                "Title",
                "",
                "",
                none,
            );
            let call = crate::tests::call_portal(&client, &portal, "Access", "AccessDialog", &body);
            let close = async {
                let wait = std::time::Duration::from_secs(5);
                let asked = blocking::unblock(move || exported.recv_timeout(wait)).await;
                asked.expect("the parent is exported");
                crate::tests::close_request(&client, &portal, &handle).await
            };
            let (reply, closed) = futures_lite::future::zip(call, close).await;
            assert!(
                closed.is_ok(),
                "the Close lands on the served request: {closed:?}"
            );
            assert!(
                matches!(&reply, Err(zbus::Error::FDO(e)) if matches!(**e, zbus::fdo::Error::Failed(_))),
                "a prompt taken back is no refusal to keep: {reply:?}"
            );
        });
    }
}
