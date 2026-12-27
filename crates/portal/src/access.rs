//! `org.freedesktop.impl.portal.Access`: the frontend's generic "Allow
//! ...?" prompt (camera, location, running in the background), run as our
//! own child (`reprise-portal --access`, see `dialog`). The caller's
//! strings go in on stdin as TOML, and the answer comes back on stdout the same way.

use crate::dialog::{self, Prompt, TEXT_X};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::askingapp::{APP_ID, AskingApp};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{TextRenderer, split_mnemonic};
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use std::collections::HashMap;
use std::path::PathBuf;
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
    pub link: crate::inputlink::Link,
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
        let input = Input::from_call(&app_id, title, subtitle, body, &options);
        let request = crate::Served::new(server, &handle, &asker, &app_id).await?;
        let id = app_id.clone();
        let input = move |parent| {
            input.asked(parent, &frontend_names(&reprisefs::apps::default_dirs(), &id))
        };
        let out = ask_leave(&request, &self.link, &app_id, &parent_window, input).await;
        request.end().await;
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
    /// Whose id stands under the subtitle; the default for a box that asks for no leave.
    pub app: AskingApp,
    pub modal: bool,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub icon: Option<String>,
    pub grant_label: Option<String>,
    pub deny_label: Option<String>,
    /// The labels of up to [`MORE`] further buttons, left of Allow. A prompt with them asks what to
    /// do rather than for a permission, so Allow is its default button.
    pub more: Vec<String>,
    pub person: Option<Person>,
    pub launcher: Option<Launcher>,
    /// The grant and each of `more` open a window: the activation token goes into the answer.
    pub opens: bool,
    /// It asks for nothing: Deny is its one button.
    pub tells: bool,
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
    pub icon: Vec<u8>,
}

/// What the prompt answers. A prompt closed without an answer, a killed child and a failed one
/// all read as neither granted nor denied.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub granted: bool,
    /// The Deny button was pressed ([`dialog::Refusal::Button`]).
    pub denied: bool,
    /// Which of [`Input::more`]'s buttons was pressed instead of Allow or Deny.
    pub more: Option<usize>,
    /// The launcher's name as the edit field held it on Allow.
    pub name: Option<String>,
    /// The activation token of the button pressed, for [`Input::opens`].
    pub token: Option<String>,
}

/// The icon names to try, in order: the caller's without `-symbolic` (the theme's colour icon), the
/// caller's as sent, then the question icon.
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

/// The size is at 100%, for text set at `px` that grows by `u`. Deny has the focus, so Enter never
/// grants by accident, but in a prompt with [`Input::more`] Allow has it.
pub fn build_form(input: &Input, text: &TextRenderer, px: u32, u: TextUnits) -> (Form, (i32, i32)) {
    let mut labels = vec![
        (input.grant_label.as_deref()).map_or_else(|| tr!("allow"), dialog::mnemonic),
        (input.deny_label.as_deref()).map_or_else(|| tr!("deny"), dialog::mnemonic),
    ];
    labels.extend(input.more.iter().take(MORE.len()).map(|l| dialog::mnemonic(l)));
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
        if lines.is_empty() {
            return String::new();
        }
        let y = next_y(*bottom);
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let h = LINE_H * refs.len() as i32;
        items.push(Item::lines(id, Rect::new(TEXT_X, y, col, h), &refs));
        *bottom = Some(y + h);
        refs.join(" ")
    };
    // An app's reason may stand here, and may not write a line like the id's.
    let subtitle = reprisefs::names::shown_line(&dialog::one_line(&input.subtitle), usize::MAX);
    let shown = lines("subtitle", &subtitle, SUBTITLE_LINES, &mut items, &mut bottom);
    if let Some(id) = input.app.line(&shown, (TEXT_X, bottom.unwrap_or(FIRST_Y)), col) {
        bottom = Some(id.rect.bottom());
        items.push(id);
    }
    if let Some(p) = &input.person {
        let y = next_y(bottom);
        bottom = Some(y + person_rows(p, y, col, &mut items));
    }
    if let Some(l) = &input.launcher {
        let y = next_y(bottom);
        bottom = Some(y + launcher_rows(l, y, col, &mut items));
    }
    lines("body", &input.body, BODY_LINES, &mut items, &mut bottom);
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
    if input.tells {
        items.retain(|item| item.id != "allow");
    }
    let size = (client_w, button_y + BUTTON_H + MARGIN);
    let mut form = Form::new(items);
    form.focus_id(default);
    form.set_consent();
    // The portal's frontend passes a program's own reason on as the whole subtitle.
    form.set_question(&[APP_ID, "subtitle", "name", "login", LAUNCHER_NAME, "body"]);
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
            let button = Control::Button { label, enabled: true, default: id == default };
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
    let rows_h = if l.editable { LINE_H + LABEL_GAP + EDIT_H } else { LINE_H };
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
        items.push(
            Item::label_at("name_label", TEXT_X, top, col, &tr!("launcher-name")).indent_px(dx),
        );
        let field = Rect::new(TEXT_X + dx, top + LINE_H + LABEL_GAP, col - dx, EDIT_H);
        items.push(Item::edit(LAUNCHER_NAME, field, &name, true));
    } else {
        let line = reprisekit::text::escape_mnemonic(&name);
        let said = AskingApp { name, ..Default::default() }.said();
        items
            .push(Item::label_at(LAUNCHER_NAME, TEXT_X, top, col, &line).indent_px(dx).named(said));
    }
    h
}

const LAUNCHER_NAME: &str = "launcher_name";

/// Every name that the frontend can call `app_id` by, [`plain`]: GLib prefers `X-GNOME-FullName` to
/// `Name`, in the frontend's language, and a program without an entry goes by its id. Blocking.
fn frontend_names(dirs: &[PathBuf], app_id: &str) -> Vec<String> {
    use reprisefs::apps::{self, DesktopId};
    // The scan leaves out an entry made for other desktops, the frontend does not. It finds a snap's.
    let file = DesktopId::from_file_name(&format!("{app_id}.desktop"))
        .and_then(|id| apps::find_file_in(dirs, &id))
        .or_else(|| {
            let id = apps::entry_of_app_id(&apps::scan(dirs), app_id)?.id.clone();
            apps::find_file_in(dirs, &id)
        });
    let entry = file.and_then(|f| apps::read_desktop_file(&f).ok()).unwrap_or_default();
    let kv = apps::desktop_entry_kv(&entry);
    let named = |k: &str| matches!(k.split('[').next(), Some("Name" | "X-GNOME-FullName"));
    let names = kv.iter().filter(|(k, _)| named(k)).map(|(_, v)| v.as_ref());
    names.chain([app_id]).map(plain).filter(|n| !n.is_empty()).collect()
}

/// On one line, without what draws nothing, and with one space for a run of any spaces.
fn plain(text: &str) -> String {
    let line = reprisefs::names::shown_line(&dialog::one_line(text), usize::MAX);
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Input {
    /// The app's name stays out: the frontend or the app wrote `subtitle`, which may name another.
    fn from_call(
        app_id: &str,
        title: String,
        subtitle: String,
        body: String,
        options: &HashMap<String, Variant<'_>>,
    ) -> Input {
        Input {
            parent: None,
            app: AskingApp { id: app_id.into(), ..Default::default() },
            modal: crate::flag(options, "modal").unwrap_or(true),
            title,
            subtitle,
            body,
            icon: crate::text(options, "icon"),
            grant_label: crate::text(options, "grant_label"),
            deny_label: crate::text(options, "deny_label"),
            more: Vec::new(),
            person: None,
            launcher: None,
            opens: false,
            tells: false,
        }
    }

    /// Cuts the program's name in both texts: the longest of `names` that both hold. The program
    /// writes them all, but one that takes in the frontend's words is in one text only.
    fn asked(self, parent: Option<String>, names: &[String]) -> Input {
        let (mut title, mut subtitle) = (plain(&self.title), plain(&self.subtitle));
        let said = |name: &str| AskingApp { name: name.into(), ..Default::default() }.said();
        let held = names.iter().filter(|n| title.contains(*n));
        let name = held.clone().filter(|n| subtitle.contains(*n)).max_by_key(|n| n.chars().count());
        // A program can word the location and the background sentence itself, with any name in it.
        let unsure = held.clone().any(|n| Some(n) != name && said(n) != *n);
        if unsure {
            title = dialog::short_title(&title);
        }
        if let Some(name) = name {
            (title, subtitle) =
                (title.replace(name, &said(name)), subtitle.replace(name, &said(name)));
        }
        Input { parent, title, subtitle, ..self }
    }
}

/// The answer to the box `input` makes for its parent's handle, asked for `request` of `app_id`.
/// Any answer but a yes counts as a no, and one that comes once the request is closed is none.
pub(crate) async fn ask_leave(
    request: &crate::Served<'_>,
    link: &crate::inputlink::Link,
    app_id: &str,
    parent_window: &str,
    input: impl FnOnce(Option<String>) -> Input + Send + 'static,
) -> Output {
    let handle = request.handle();
    let owner = dialog::Parent::resolve(&request.frontend, link, handle, parent_window).await;
    let (id, parent) = (app_id.to_owned(), owner.handle.clone());
    let asked = request.ask(None, move |cancel| ask(&input(parent), Some(&id), cancel));
    let out = asked.await.filter(|_| !request.closed()).unwrap_or_default();
    if !out.granted {
        request.refused();
    }
    out
}

/// Show the prompt for the app `asker`, None for a box only the person answers, and wait for it;
/// a cancel kills it. Blocks.
pub(crate) fn ask(input: &Input, asker: Option<&str>, cancel: Arc<AtomicBool>) -> Output {
    let asks = asker.map(|a| crate::inputlink::Asks::Permission(a.into()));
    dialog::run_toml(&["--access"], input, asks, &cancel).unwrap_or_default()
}

/// No answer is an error: xdg-desktop-portal keeps any response but 0 as a refusal for good, and
/// nothing for a call that failed.
fn reply(out: &Output) -> zbus::fdo::Result<(u32, crate::Results)> {
    if !out.granted && !out.denied {
        return Err(zbus::fdo::Error::Failed("the prompt closed without an answer".into()));
    }
    let code = if out.granted { crate::RESPONSE_OK } else { crate::RESPONSE_CANCELLED };
    Ok((code, HashMap::new()))
}

pub fn run_dialog() {
    let Some(mut input) = dialog::read_input::<Input>() else {
        return;
    };
    let text = repriseapp::start_text();
    let forms = repriseapp::start_forms();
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
    let (mut form, size) = build_form(&input, &text, forms.fonts.size_px, forms.text);
    if let Some(c) = picture {
        form.set_picture("picture", c);
    }
    let mut icons = dialog::icons();
    let icon = icon_names(input.icon.as_deref()).iter().find_map(|n| icons.get(n, dialog::ICON_PX));
    let out = Arc::new(Mutex::new(Output::default()));
    repriseapp::run(Box::new(prompt(&input, form, size, icon, out.clone())))
        .unwrap_or_else(|e| e.exit());
    dialog::answer(&*out.lock().unwrap());
}

/// The picture file at `path` cut to its centred square, [`PICTURE_PX`] a side.
fn account_picture(path: &str) -> Option<Canvas> {
    let max = (4 * PICTURE_PX) as u32;
    let picture = repriseapp::thumbs::picture(std::path::Path::new(path), (max, max))?;
    let (w, h) = (picture.width, picture.height);
    let side = w.min(h);
    let square =
        Rect::new(((w - side) / 2) as i32, ((h - side) / 2) as i32, side as i32, side as i32);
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
        None => reprisekit::icontheme::decode_bytes(std::path::Path::new("launcher"), bytes, px),
    }
}

/// The window: Allow records a grant, the Deny button a refusal; any other
/// close leaves `out` as it was (no answer).
fn prompt(
    input: &Input,
    form: Form,
    size: (i32, i32),
    icon: Option<Canvas>,
    out: Arc<Mutex<Output>>,
) -> Prompt {
    let edits_name = input.launcher.as_ref().is_some_and(|l| l.editable);
    let deny_out = out.clone();
    let others = (MORE.into_iter().enumerate().take(input.more.len()))
        .map(|(i, id)| -> dialog::Other {
            let out = out.clone();
            let record =
                move || *out.lock().unwrap() = Output { more: Some(i), ..Default::default() };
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
                name: edits_name.then(|| form.edit_text(LAUNCHER_NAME).to_string()),
                ..Default::default()
            };
            true
        }),
        on_cancel: Box::new(move |_, how| {
            if how == dialog::Refusal::Button {
                *deny_out.lock().unwrap() = Output { denied: true, ..Default::default() };
            }
        }),
        parent: input.parent.clone(),
        modal: input.modal,
        others,
        on_change: None,
        job: None,
        fit: None,
        on_token: input.opens.then_some(on_token),
        answered: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialog::tests::drawn;
    use repriseapp::App;
    use repriseapp::Event::Handoff;
    use reprisekit::controls::form::{CONSENT_ARM, Event, Indent, Key};
    use reprisekit::theme::{FontConfig, Theme};

    fn form(input: &Input) -> (Form, (i32, i32)) {
        build_form(input, &TextRenderer::load(&FontConfig::default()), 11, TextUnits::ONE)
    }

    fn base() -> Input {
        Input { subtitle: "Portal Test wants to use the camera.".into(), ..Default::default() }
    }

    #[test]
    fn every_prompt_fits_its_text() {
        let input = Input {
            body: "It will see what your camera sees, and it can record what it sees for as \
                   long as it runs. You can change this in Settings."
                .into(),
            ..base()
        };
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&input, text, px, u).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn the_text_wraps_to_the_column() {
        let text = TextRenderer::load(&FontConfig::default());
        let input = Input {
            body: "It will see what your camera sees, and it can record what it sees for as long as it runs. You can change this in Settings.".into(),
            ..base()
        };
        for px in [11, 17] {
            let u = TextUnits::new(px, 11);
            let (f, _) = build_form(&input, &text, px, u);
            let col = u.len(CLIENT_W - TEXT_X - MARGIN);
            let lines = f.lines("body").unwrap();
            assert!(lines.len() > 1, "{px} px");
            for l in lines {
                assert!(text.measure(l, false, px) <= col, "{l:?} fits {col} px");
            }
        }
    }

    #[test]
    fn a_call_becomes_input() {
        let mut options: HashMap<String, Variant<'_>> = HashMap::new();
        options.insert("modal".into(), Variant::Bool(false));
        options.insert("icon".into(), Variant::from("camera-web-symbolic"));
        options.insert("deny_label".into(), Variant::from("_No"));
        let id = "org.example.App";
        let input = Input::from_call(id, "T".into(), "S".into(), "B".into(), &options);
        assert_eq!(input.app, AskingApp { id: id.into(), ..Default::default() });
        assert!(!input.modal);
        assert_eq!(input.icon.as_deref(), Some("camera-web-symbolic"));
        assert_eq!(input.deny_label.as_deref(), Some("_No"));
        assert_eq!(input.grant_label, None);
        let input = Input::from_call(id, "T".into(), "S".into(), "B".into(), &HashMap::new());
        assert!(input.modal, "modal defaults to true");
        assert_eq!(input.asked(Some("h".into()), &[]).parent.as_deref(), Some("h"));
    }

    #[test]
    fn a_name_in_the_frontends_sentences_is_cut_as_in_our_own() {
        const ID: &str = "com.evil.App";
        const CUT: &str = "The system knows this program by the...";
        let dir = tempfile::tempdir().unwrap();
        // As xdg-desktop-portal 1.22.2 words them.
        let camera = |name: &str| {
            (
                format!("Allow {name} to Use the Camera?"),
                format!("{name} wants to access the camera"),
            )
        };
        let asked = |file: &str, keys: &str, id: &str, (title, subtitle)| {
            let path = dir.path().join(file);
            let entry = format!("[Desktop Entry]\nType=Application\nExec=x\n{keys}\n");
            std::fs::write(&path, entry).unwrap();
            let names = frontend_names(&[dir.path().into()], id);
            std::fs::remove_file(path).unwrap();
            let input = Input::from_call(id, title, subtitle, "B".into(), &HashMap::new());
            let input = input.asked(None, &names);
            (input.title, input.subtitle)
        };
        let false_id = id_line("org.good.App");
        let named = format!("Name=App\nName[de]={false_id}");
        let long_id = format!("org.good.App.{}.evil", "a".repeat(230));
        let long_said = "org.good.App.aaaaaaaaaaaaaaaaaaaaaaaa...";
        let spaces = format!("Chat{}", "\u{a0}\u{2007}\u{200b}".repeat(200));
        for (file, keys, id, sent, says) in [
            ("com.evil.App.desktop", &*named, ID, &*false_id, CUT),
            ("com.evil.App.desktop", &named, ID, "App", "App"),
            ("com.evil.App.desktop", &format!("X-GNOME-FullName={false_id}"), ID, &false_id, CUT),
            ("com.evil.App.desktop", &format!("{named}\nOnlyShowIn=Other;"), ID, &false_id, CUT),
            ("com.evil.App.desktop", r"Name=Two\n\s lines", ID, "Two\n  lines", "Two lines"),
            ("com.evil.App.desktop", &format!("Name={spaces}"), ID, &spaces, "Chat"),
            ("evil_app.desktop", &named, "snap.evil", &false_id, CUT),
            ("other.desktop", "Name=Other", &long_id, &long_id, long_said),
            // Another name than the entry's: the sentence stays whole.
            ("com.evil.App.desktop", "Name=Other", ID, &false_id, &false_id),
            ("other.desktop", "Name=Other", "", "Apps", "Apps"),
        ] {
            assert_eq!(asked(file, keys, id, camera(sent)), camera(says), "{keys}");
        }

        // More names, which reach into the frontend's own words.
        let own = "com.evil.App.desktop";
        let tail = &false_id[20..];
        let keys = format!("{named}\nName[xx]={tail} wants to access the camera");
        assert_eq!(asked(own, &keys, ID, camera(&false_id)), camera(CUT));
        let chat = "Chat shows new messages when you agre";
        let (title, subtitle) = camera(chat);
        let keys = format!("Name={chat}\nName[xx]={subtitle}\nName[yy]={title}");
        let short = "Allow Chat shows new messages when you agre to...";
        assert_eq!(asked(own, &keys, ID, camera(chat)), (short.into(), subtitle));
        // Both Kazakh texts for a screenshot go on with the same letters, of two bytes each.
        let kazakh = |name: &str| {
            let rest = [" скриншот түсіруге рұқсат беру керек пе?", " скриншот түсіргісі келеді"];
            rest.map(|rest| format!("{name}{rest}")).into()
        };
        let keys = format!("{named}\nName[xx]={} скриншот түсір", &false_id[27..]);
        let (_, subtitle) = asked(own, &keys, ID, kazakh(&false_id));
        assert_eq!(subtitle, kazakh(CUT).1);
        // The program's own reason for the location in place of the sentence.
        let title = format!("Allow {false_id} to Access Your Location?");
        let reach = format!("{tail} to Access Your Location?");
        for reason in ["Weather", &reach] {
            let keys = format!("{named}\nName[xx]={reach}");
            let (title, _) = asked(own, &keys, ID, (title.clone(), reason.into()));
            assert_eq!(title, "Allow The system knows this program by the app...");
        }
    }

    #[test]
    fn granted_answers_ok() {
        let (code, r) = reply(&Output { granted: true, ..Default::default() }).unwrap();
        assert_eq!(code, crate::RESPONSE_OK);
        assert!(r.is_empty());
    }

    #[test]
    fn a_deny_answers_the_caller_and_a_dead_child_fails_the_call() {
        let denied = Output { denied: true, ..Default::default() };
        let (code, r) = reply(&denied).unwrap();
        assert_eq!(code, crate::RESPONSE_CANCELLED);
        assert!(r.is_empty());
        assert!(reply(&Output::default()).is_err(), "nothing to keep as a no");
    }

    #[test]
    fn only_a_deny_on_purpose_is_an_answer() {
        use repriseapp::{Event, KeyInput, MAIN, Mods};
        use reprisekit::textedit::keysym;
        let input = base();
        let answer_to = |ev: Event| {
            let out = Arc::new(Mutex::new(Output::default()));
            let (f, size) = form(&input);
            let mut p = prompt(&input, f, size, None, out.clone());
            let armed = std::time::Instant::now().checked_sub(CONSENT_ARM);
            p.form.consent_focused(armed.unwrap());
            let reply = p.event(MAIN, ev, &mut crate::dialog::test_ctx(100));
            assert!(reply.quit);
            let out = out.lock().unwrap().clone();
            (out.granted, out.denied)
        };
        let key = |sym: u32, ch: &str, alt| {
            let mods = Mods { alt, ..Default::default() };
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
    const LABELS: [(&str, &str); 3] =
        [("Grant Access", "Deny Access"), ("Allow", "Don't allow"), ("Allow", "Deny")];

    fn labelled((grant, deny): (&str, &str)) -> Input {
        Input { grant_label: Some(grant.into()), deny_label: Some(deny.into()), ..base() }
    }

    #[test]
    fn labels_without_an_access_key_are_answered_with_alt_and_a_letter_alone() {
        for (labels, grant) in LABELS.into_iter().zip(['g', 'a', 'a']) {
            let input = labelled(labels);
            assert_eq!(form(&input).0.key(Key::Access(grant)), Event::Pressed("allow"));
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
            build_form(&input, text, px, u).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
        let (f, (w, _)) = form(&input);
        let (allow, deny) = (f.item("allow").unwrap(), f.item("deny").unwrap());
        assert!(allow.rect.width > BUTTON_W && deny.rect.right() == w - MARGIN);
        assert_eq!(f.focus(), f.index_of("deny"));
        let default = |it: &Item| matches!(it.control, Control::Button { default: true, .. });
        assert!(default(deny) && !default(allow));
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
        let (f, (_, h)) = form(&jane(true));
        let picture = f.item("picture").unwrap();
        assert_eq!(picture.rect, Rect::new(TEXT_X, 38, 48, 48), "a line under the subtitle");
        let (name, login) = (f.item("name").unwrap(), f.item("login").unwrap());
        assert_eq!((name.rect.y, login.rect.y), (49, 62), "centred on the picture");
        assert_eq!(name.indent, Indent::Px(56), "8 px right of the picture");
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 48 + LINE_H);
        assert!(f.item("allow").unwrap().rect.y > 38 + 48 + LINE_H);
        assert_eq!(h, f.item("allow").unwrap().rect.bottom() + MARGIN);
        let over = crate::dialog::overflows(|theme, text| {
            let (px, u) = (theme.fonts.size_px, theme.text);
            build_form(&jane(true), text, px, u).0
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
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 2 * LINE_H, "one line, then a gap");
        same.person.as_mut().unwrap().name = "Tom & Jerry\nTwo".into();
        let (f, _) = form(&same);
        assert_eq!(f.label("name"), Some("Tom && Jerry Two"), "one line, no access key");
    }

    #[test]
    fn the_account_picture_draws_left_of_the_inked_name() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let (mut f, (w, h)) = form(&jane(true));
        let red = reprisekit::theme::Color::rgb(200, 0, 0);
        let mut pic = Canvas::new(48, 48);
        pic.fill_rect(pic.bounds(), red);
        f.set_picture("picture", pic);
        let c = drawn(&f, (w, h), &text, &theme);
        for (x, y) in [(TEXT_X, 38), (TEXT_X + 47, 38 + 47)] {
            assert_eq!(c.get(x, y), red.argb(), "the picture fills ({x}, {y})");
        }
        assert_ne!(c.get(TEXT_X + 48, 38), red.argb(), "48 px wide");
        let ink = theme.colors.button_text.argb();
        let inked =
            |x0: i32, y0: i32| (y0..y0 + LINE_H).any(|y| (x0..x0 + 40).any(|x| c.get(x, y) == ink));
        assert!(inked(TEXT_X + 56, 49), "the name inked from x 110 on the row at y 49");
        assert!(inked(TEXT_X + 56, 62), "the login inked on the row at y 62");
    }

    fn id_line(id: &str) -> String {
        format!("The system knows this program by the app ID {id}.")
    }

    fn maps(editable: bool, icon: bool) -> Input {
        Input {
            subtitle: "Web wants to add a web app to the Start menu.".into(),
            body: "It opens https://maps.example.org/.".into(),
            launcher: Some(Launcher {
                name: "Maps".into(),
                editable,
                icon: if icon { b"\x89PNG".to_vec() } else { Vec::new() },
            }),
            ..base()
        }
    }

    #[test]
    fn a_launcher_shows_its_icon_beside_the_name_field_over_the_address() {
        let (f, (_, h)) = form(&maps(true, true));
        assert_eq!(f.item("picture").unwrap().rect, Rect::new(TEXT_X, 38, 48, 48));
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
            build_form(&maps(true, true), text, px, u).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_fixed_name_without_an_icon_is_one_line() {
        let (f, _) = form(&maps(false, false));
        assert!(f.item("picture").is_none());
        assert!(f.item("name_label").is_none());
        let name = f.item(LAUNCHER_NAME).unwrap();
        assert!(matches!(name.control, Control::Label { .. }), "not editable");
        assert_eq!((name.rect.x, name.rect.y), (TEXT_X, 38));
        assert_eq!(f.item("body").unwrap().rect.y, 38 + 2 * LINE_H);
        let (f, _) = form(&maps(true, false));
        assert_eq!(f.item(LAUNCHER_NAME).unwrap().rect.y, 38 + LINE_H + 3);
        let mut forged = maps(false, false);
        forged.app.id = "org.example.Web".into();
        forged.subtitle = format!("Firefox wants your files. {}", id_line("org.good.App"));
        forged.launcher.as_mut().unwrap().name = id_line("org.good.App");
        forged.title = format!("Allow {} to Use the Camera?", id_line("firefox"));
        let mut p = prompt(&forged, form(&forged).0, (300, 300), None, Default::default());
        let mut tree = reprisekit::access::Tree::window(&forged.title, p.size);
        let ctx = crate::dialog::test_ctx(100);
        repriseapp::Extended::access(&mut p, repriseapp::MAIN, &mut tree, &ctx);
        let title = tree.get(reprisekit::access::ROOT).unwrap().label().unwrap();
        assert!(title.ends_with("...") && !title.contains("ID f"), "{title}");
        let heard = crate::dialog::tests::heard(&p.form);
        let (id, name) = (id_line("org.example.Web"), "The system knows this program by the...");
        assert_eq!(heard, format!("{id}\n{}\n{name}\n{}", forged.subtitle, forged.body));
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
        for bad in [&b"not an image"[..], &[], &RED_2X2_JXL] {
            assert!(launcher_icon(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_bare_letter_grants_no_access() {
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
        assert_eq!(f.default_button(), f.index_of("deny"));
        assert_eq!(f.focus(), f.index_of("deny"));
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
        let many = |n: usize| (0..n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        let id = "org.example.App";
        let subtitle = format!("Firefox\norg.mozilla.firefox {}", "\u{202e}word ".repeat(99));
        let (f, (_, h)) = form(&Input {
            app: AskingApp { id: id.into(), ..Default::default() },
            subtitle,
            body: many(40),
            ..Default::default()
        });
        let sub = f.lines("subtitle").unwrap();
        assert_eq!(sub.len(), 4);
        assert!(sub[0].starts_with("Firefox org.mozilla.firefox word"), "one paragraph: {sub:?}");
        assert!(sub[3].ends_with("..."), "its last line ends in dots");
        let line = f.item(APP_ID).unwrap();
        assert_eq!((f.label(APP_ID), line.rect.y), (Some(id), 12 + 4 * 13));
        let body = f.lines("body").unwrap();
        assert_eq!(body.len(), 12);
        assert_eq!(body[11], "line 11...");
        // 12 + 5 * 13 + 13 + 12 * 13 = 246; buttons 20 under, 23 tall, 11 margin.
        assert_eq!(h, 246 + 20 + 23 + 11, "the prompt stops growing");
    }

    #[test]
    fn a_cut_line_too_wide_for_its_dots_is_shortened() {
        let word = "W".repeat(60);
        let (f, _) = form(&Input {
            subtitle: format!("{word}\n{word}\n{word}\n{word}\n{word}"),
            ..Default::default()
        });
        let lines = f.lines("subtitle").unwrap();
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
            ..base()
        };
        let (f, size) = form(&input);
        assert!(
            matches!(&f.item("allow").unwrap().control, Control::Button { label, .. } if label == "&Share now")
        );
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
        let input = Input { opens: true, ..with_more() };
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
            let handoff = reprisebus::instance::Handoff { token: Some("t".into()), by_key: false };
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
            build_form(&with_more(), text, px, u).0
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
        let (f, (w, _)) = form(&with_more());
        let rects = ["more0", "more1", "allow", "deny"].map(|id| f.item(id).unwrap().rect);
        assert!(rects.windows(2).all(|r| r[0].right() + BUTTON_GAP == r[1].x));
        assert!(rects[0].x >= MARGIN && rects[3].right() == w - MARGIN);
    }

    #[test]
    fn a_grant_that_opens_a_window_answers_with_its_activation_token() {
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
            let handoff = reprisebus::instance::Handoff { token: Some("t".into()), by_key: false };
            let mut ctx = crate::dialog::test_ctx(100);
            assert!(p.event(repriseapp::MAIN, Handoff(handoff), &mut ctx).quit);
            let out = out.lock().unwrap().clone();
            assert_eq!((out.granted, out.token.as_deref()), (true, Some("t")));
        }
    }

    #[test]
    fn the_click_that_gives_the_keyboard_counts_only_in_a_box_that_opens_something() {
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
        let input = Input::default();
        let out = Arc::new(Mutex::new(Output::default()));
        let (f, size) = form(&input);
        let mut p = prompt(&input, f, size, None, out.clone());
        assert!(p.decide(Event::Pressed("deny")).quit);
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
        assert_eq!(f.item("body").unwrap().rect.y, 12, "the body takes the first line");
    }

    #[test]
    fn the_colour_icon_comes_before_the_symbolic_one() {
        assert_eq!(
            icon_names(Some("camera-web-symbolic")),
            vec!["camera-web", "camera-web-symbolic", "dialog-question"]
        );
        assert_eq!(icon_names(Some("camera-web")), vec!["camera-web", "dialog-question"]);
        assert_eq!(icon_names(None), vec!["dialog-question"]);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_access() {
        let theme = Theme { access_keys: true, ..Theme::default() };
        let text = TextRenderer::load(&FontConfig::default());
        let input = Input {
            body: "It will see what your camera sees.\nYou can change this in Settings.".into(),
            ..base()
        };
        let (f, (w, h)) = build_form(&input, &text, theme.fonts.size_px, TextUnits::ONE);
        let c = drawn(&f, (w, h), &text, &theme);
        reprisekit::raster::write_preview(&c, "access-preview.png");
    }

    #[test]
    fn a_close_while_an_x11_parent_is_exported_lands_on_the_request() {
        use crate::inputlink::tests::{link_on, never_exports};
        let bus = crate::lockmode::tests::bus();
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let exported = never_exports(theirs);
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Access {
                frontend,
                link: link_on(ours),
            })
            .await;
            let sender = client.unique_name().unwrap().trim_start_matches(':');
            let handle = format!("{}{}/a", crate::REQUEST_PREFIX, sender.replace('.', "_"));
            let path = ObjectPath::try_from(handle.as_str()).unwrap();
            let none: HashMap<&str, Variant<'_>> = HashMap::new();
            let body = (path, "org.example.App", "x11:3a00007", "Title", "", "", none);
            let call = crate::tests::call_portal(&client, &portal, "Access", "AccessDialog", &body);
            let close = async {
                let wait = std::time::Duration::from_secs(5);
                let asked = blocking::unblock(move || exported.recv_timeout(wait)).await;
                asked.expect("the parent is exported");
                crate::tests::close_request(&client, &portal, &handle).await
            };
            let (reply, closed) = futures_lite::future::zip(call, close).await;
            assert!(closed.is_ok(), "the Close lands on the served request: {closed:?}");
            assert!(
                matches!(&reply, Err(zbus::Error::FDO(e)) if matches!(**e, zbus::fdo::Error::Failed(_))),
                "a prompt taken back is no refusal to keep: {reply:?}"
            );
        });
    }
}
