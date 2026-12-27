//! "Allow this program to ...?": the prompt of RemoteDesktop, Screenshot, InputCapture,
//! GlobalShortcuts, Background, Wallpaper and Usb, run as our own child (`--permit`, see
//! `dialog`). The parent writes an `Input` on stdin and reads a `RemoteAnswer` on stdout.

use crate::dialog::{self, Prompt, TEXT_X};
use crate::inputlink::Asks;
use repriseapp::decode::{Budget, Decoders};
use reprisekit::classic::assets::MONITOR_SIZE;
use reprisekit::classic::widgets::{BUTTON_H, LINE_H};
use reprisekit::controls::askingapp::{APP_ID, AskingApp};
use reprisekit::controls::form::{Control, Form, Item, Screen};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use reprisekit::wallpaper::MAX_BYTES;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// The client and button row of a prompt that lists nothing; each listed
/// line moves the rows under the prompt down by `ITEM_H`.
const CLIENT: (i32, i32) = (391, 131);
const BUTTON_Y: i32 = 97;
const REMEMBER_Y: i32 = 64;
const NARROW_MOST: i32 = 24;
/// The "Share the clipboard" check box takes Remember's row and moves the rows under it down by
/// this.
const CHECK_H: i32 = 20;
/// The two lines under the prompts check box that say what it risks.
const PROMPTS_NOTE_H: i32 = 2 * LINE_H;
/// What the prompts check box and its note move the rows under them down by.
const PROMPTS_H: i32 = CHECK_H + PROMPTS_NOTE_H + 2;
const ITEM_H: i32 = 16;
/// The most lines listed as labels; more go into a list box of as many rows, `LIST_H` high.
const MAX_ITEMS: usize = 6;
const LIST_H: i32 = MAX_ITEMS as i32 * listbox::ROW_H + 4;
/// The first listed line: 8 px under the prompt's row, leaving 8 px over the moved note.
const ITEMS_Y: i32 = 12 + LINE_H + 8;
/// The space a preview takes: the monitor and a line's gap under it.
const PREVIEW_H: i32 = MONITOR_SIZE.1 + LINE_H;
const PREVIEW_MAX: (u32, u32) = (304, 224);
/// The preview's status line, right of the monitor: its gap from it, its drop below the
/// monitor's top and its height in lines.
const STATUS_GAP: i32 = 8;
const STATUS_DY: i32 = 16;
const STATUS_LINES: i32 = 4;
const ITEM_IDS: [&str; MAX_ITEMS] = ["item0", "item1", "item2", "item3", "item4", "item5"];

/// What the app asks for; picks the dialog's title, wording and icon.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    RemoteControl(Devices),
    Screenshot,
    InputCapture(Devices),
    Shortcuts,
    /// Shortcuts a host program bound last, asked for by a sandboxed app: a Deny is not kept.
    HostShortcuts,
    Background,
    Wallpaper,
    Usb,
}

/// Which input devices a RemoteControl or InputCapture grant covers, so the
/// prompt names only those.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Devices {
    Keyboard,
    Pointer,
    Both,
}

impl Devices {
    /// From the portal's device bits, which RemoteDesktop's device types and
    /// InputCapture's capabilities share. An empty mask words the prompt as
    /// both, since a consent prompt must never understate.
    pub fn from_mask(mask: u32) -> Devices {
        use crate::remotedesktop::{DEVICE_KEYBOARD, DEVICE_POINTER};
        match (mask & DEVICE_KEYBOARD != 0, mask & DEVICE_POINTER != 0) {
            (true, false) => Devices::Keyboard,
            (false, true) => Devices::Pointer,
            _ => Devices::Both,
        }
    }

    fn arg(self) -> &'static str {
        match self {
            Devices::Keyboard => "keyboard",
            Devices::Pointer => "pointer",
            Devices::Both => "both",
        }
    }
}

impl Kind {
    fn title(self) -> String {
        match self {
            Kind::RemoteControl(_) => tr!("permit-remote-title"),
            Kind::Screenshot => tr!("permit-screenshot-title"),
            Kind::InputCapture(_) => tr!("permit-capture-title"),
            Kind::Shortcuts | Kind::HostShortcuts => tr!("permit-shortcuts-title"),
            Kind::Background => tr!("permit-background-title"),
            Kind::Wallpaper => tr!("permit-wallpaper-title"),
            Kind::Usb => tr!("permit-usb-title"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Kind::RemoteControl(_) => "input-keyboard",
            Kind::Screenshot => "camera-photo",
            Kind::InputCapture(_) => "input-mouse",
            Kind::Shortcuts | Kind::HostShortcuts => "input-keyboard",
            Kind::Background => "system-run",
            Kind::Wallpaper => "preferences-desktop-wallpaper",
            Kind::Usb => "drive-removable-media",
        }
    }

    fn prompt(self, who: &str) -> String {
        match self {
            Kind::RemoteControl(d) => tr!("permit-remote-prompt", who = who, devices = d.arg()),
            Kind::Screenshot => tr!("permit-screenshot-prompt", who = who),
            Kind::InputCapture(d) => tr!("permit-capture-prompt", who = who, devices = d.arg()),
            Kind::Shortcuts | Kind::HostShortcuts => tr!("permit-shortcuts-prompt", who = who),
            Kind::Background => tr!("permit-background-prompt", who = who),
            Kind::Wallpaper => tr!("permit-wallpaper-prompt", who = who),
            Kind::Usb => tr!("permit-usb-prompt", who = who),
        }
    }

    fn note(self) -> String {
        match self {
            Kind::RemoteControl(Devices::Keyboard) => tr!("permit-remote-note-keyboard"),
            Kind::RemoteControl(Devices::Pointer) => tr!("permit-remote-note-pointer"),
            Kind::RemoteControl(Devices::Both) => tr!("permit-remote-note-both"),
            Kind::Screenshot => tr!("permit-screenshot-note"),
            Kind::InputCapture(Devices::Both) => tr!(
                "permit-capture-note-both",
                keys = reprisekit::keycap::shown_chord("Super+Shift+Esc")
            ),
            Kind::InputCapture(_) => tr!(
                "permit-capture-note-one",
                keys = reprisekit::keycap::shown_chord("Super+Shift+Esc")
            ),
            Kind::Shortcuts => tr!("permit-shortcuts-note"),
            Kind::HostShortcuts => tr!("permit-shortcuts-note-host"),
            Kind::Background => tr!("permit-background-note"),
            Kind::Wallpaper => tr!("permit-wallpaper-note"),
            Kind::Usb => tr!("permit-usb-note"),
        }
    }
}

/// What the user answered. `remember` is true only when the dialog offered the check box and the
/// user ticked it. `Deny` is the Deny button; `Dismissed` is no answer: Esc, the window closed, a
/// frontend Close, or a prompt that failed to start or crashed.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    Deny,
    #[default]
    Dismissed,
    Allow {
        remember: bool,
    },
}

impl Answer {
    pub fn allowed(self) -> bool {
        matches!(self, Answer::Allow { .. })
    }
}

/// A remote control prompt's answer, and which of "Share the clipboard" and "Let it also answer
/// permission prompts" were offered and ticked.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemoteAnswer {
    pub answer: Answer,
    pub clipboard: bool,
    pub prompts: bool,
}

/// Shows the `kind` prompt for `app_id`, listing `items` one per line (see `listed`), modal on the
/// window `parent` names (see `dialog::Parent`). Blocks the calling thread, which also scans the
/// desktop entries for the app's name; `cancel` kills the dialog (a frontend Close).
pub fn ask(
    kind: Kind,
    app_id: &str,
    items: Vec<String>,
    offer_remember: bool,
    parent: Option<String>,
    cancel: Arc<AtomicBool>,
) -> Answer {
    let input = Input {
        parent,
        app_id: app_id.into(),
        app: crate::remotedesktop::asking(app_id),
        offer_remember,
        items,
        ..Default::default()
    };
    ask_with(kind, input, &cancel)
}

/// The check boxes of a remote control prompt: None leaves one out, else whether it starts ticked.
/// `prompts` offers "Let it also answer permission prompts", which always starts off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offers {
    pub remember: Option<bool>,
    pub clipboard: Option<bool>,
    pub prompts: bool,
}

pub fn ask_remote(
    kind: Kind,
    app_id: &str,
    offers: Offers,
    parent: Option<String>,
    cancel: Arc<AtomicBool>,
) -> RemoteAnswer {
    let input = Input {
        parent,
        app_id: app_id.into(),
        app: crate::remotedesktop::asking(app_id),
        offer_remember: offers.remember.is_some(),
        remember: offers.remember == Some(true),
        offer_clipboard: offers.clipboard.is_some(),
        clipboard: offers.clipboard == Some(true),
        offer_prompts: offers.prompts,
        ..Default::default()
    };
    run(kind, input, &cancel)
}

/// `ask` with the prompt's whole input.
pub fn ask_with(kind: Kind, input: Input, cancel: &AtomicBool) -> Answer {
    run(kind, input, cancel).answer
}

fn run(kind: Kind, input: Input, cancel: &AtomicBool) -> RemoteAnswer {
    let asks = asks(kind, &input);
    dialog::run_toml(&["--permit"], &Asked { kind, input }, Some(asks), cancel).unwrap_or_default()
}

const STORE_YES: &str = "yes";

/// Held after `yes` by an Allow a sandboxed app was given, and needed by one to find it
/// remembered: a host program's Allow, kept under the same app id, never covers a sandbox.
const STORE_SANDBOXED: &str = "sandboxed";

/// The words `grant` needs held after `yes`, for a caller `sandboxed` or not.
pub(crate) fn held_for<'a>(grant: &[&'a str], sandboxed: bool) -> Vec<&'a str> {
    let mark = sandboxed.then_some(STORE_SANDBOXED);
    grant.iter().copied().chain(mark).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Consent {
    /// An Allow remembered in the store: no prompt.
    Remembered,
    Ask {
        offer_remember: bool,
    },
}

/// The consent `app_id` needs for `grant`, given `stored`, its store lookup: a stored `yes` is
/// remembered when the words after it hold all of `grant`. Remember is offered only where an
/// answer can be kept: an empty app id has nothing to file it under, an unreachable store no place.
pub(crate) fn consent(
    app_id: &str,
    grant: &[&str],
    stored: impl FnOnce() -> zbus::Result<Option<Vec<String>>>,
) -> Consent {
    if app_id.is_empty() {
        return Consent::Ask { offer_remember: false };
    }
    let covers = |p: &[String]| match p.split_first() {
        Some((yes, held)) => yes == STORE_YES && grant.iter().all(|g| held.iter().any(|h| h == g)),
        None => false,
    };
    match stored() {
        Ok(Some(p)) if covers(&p) => Consent::Remembered,
        Ok(_) => Consent::Ask { offer_remember: true },
        Err(e) => {
            log::warn!("no permission store for {app_id:?}: {e}");
            Consent::Ask { offer_remember: false }
        }
    }
}

/// Reads `app_id`'s answer in a store: [`stored`] outside tests. Blocking.
pub type Lookup = fn(&str, &str) -> zbus::Result<Option<Vec<String>>>;

/// `app_id`'s remembered Allow, `["yes", grant...]`, in the permission store's entry whose table
/// and id are both `store`. Settings lists and forgets them. Blocking.
pub fn stored(store: &str, app_id: &str) -> zbus::Result<Option<Vec<String>>> {
    reprisebus::permissions::app_permission(store, store, app_id)
}

/// The consent `app_id` needs for `grant` from `store`, read once through `lookup`, for a caller
/// `sandboxed` or not. Blocking.
pub(crate) fn remembered(
    lookup: Lookup,
    store: &str,
    app_id: &str,
    sandboxed: bool,
    grant: &[&str],
) -> Consent {
    let found = consent(app_id, &held_for(grant, sandboxed), || lookup(store, app_id));
    if found == Consent::Remembered {
        log::info!("{} for {app_id:?}: the permission store allows it", store);
    }
    found
}

/// What the `kind` prompt over `input` asks, as the compositor hears it.
fn asks(kind: Kind, input: &Input) -> Asks {
    let app_id = input.app_id.clone();
    match kind {
        Kind::RemoteControl(_) | Kind::InputCapture(_) => Asks::Control(app_id),
        Kind::Screenshot
        | Kind::Shortcuts
        | Kind::HostShortcuts
        | Kind::Background
        | Kind::Wallpaper
        | Kind::Usb => Asks::Permission(app_id),
    }
}

/// The entry an Allow of `grant` with Remember leaves in the store. USB devices join those of the
/// entry so far (`stored`) when the same kind of caller holds it; any other grant replaces it.
fn kept(
    kind: Kind,
    grant: &[&str],
    sandboxed: bool,
    stored: impl FnOnce() -> zbus::Result<Option<Vec<String>>>,
) -> zbus::Result<Vec<String>> {
    let before = match kind {
        Kind::Usb => stored()?.unwrap_or_default(),
        _ => Vec::new(),
    };
    let of_sandbox = before.iter().any(|w| w == STORE_SANDBOXED);
    let words = match before.split_first() {
        Some((yes, held)) if yes == STORE_YES && of_sandbox == sandboxed => {
            let held = held.iter().map(String::as_str).filter(|w| *w != STORE_SANDBOXED);
            crate::usb::joined(grant, held)
        }
        _ => grant.to_vec(),
    };
    let entry = std::iter::once(STORE_YES).chain(held_for(&words, sandboxed));
    Ok(entry.map(String::from).collect())
}

/// `ask_with`; true when allowed. An Allow with Remember, offered by `input.offer_remember`, is
/// [`kept`] in `store` for the app id of `input`, a Deny never. Blocking.
pub fn ask_keeping(
    kind: Kind,
    store: &str,
    sandboxed: bool,
    grant: &[&str],
    input: Input,
    cancel: &AtomicBool,
) -> bool {
    let (offered, app_id) = (input.offer_remember, &*input.app_id.clone());
    match ask_with(kind, input, cancel) {
        Answer::Allow { remember: true } if offered => {
            let kept = kept(kind, grant, sandboxed, || stored(store, app_id)).and_then(|entry| {
                let entry: Vec<&str> = entry.iter().map(String::as_str).collect();
                reprisebus::permissions::set_app_permission(store, store, app_id, &entry)
            });
            match kept {
                Ok(()) => log::info!("{kind:?}: remembered the Allow for {app_id:?}"),
                Err(e) => log::warn!("{kind:?}: could not remember {app_id:?}: {e}"),
            }
            true
        }
        a => a.allowed(),
    }
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Input {
    pub parent: Option<String>,
    /// What the frontend knows the program by. Without it only the person can answer.
    pub app_id: String,
    pub app: AskingApp,
    pub offer_remember: bool,
    /// Remember starts ticked.
    pub remember: bool,
    /// The "Share the clipboard" check box, above Remember.
    pub offer_clipboard: bool,
    /// "Share the clipboard" starts ticked.
    pub clipboard: bool,
    /// The "Let it also answer permission prompts" check box, above Remember.
    pub offer_prompts: bool,
    /// Lines listed under the prompt, such as the shortcuts asked for.
    pub items: Vec<String>,
    /// A picture file shown on a monitor under the listed lines.
    pub preview: Option<String>,
}

/// The child's document.
#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq, Eq)]
struct Asked {
    kind: Kind,
    input: Input,
}

/// The preview's status line while the picture decodes, and when it cannot be shown.
fn loading() -> String {
    tr!("permit-preview-loading")
}

/// The picture at `path` fitted inside [`PREVIEW_MAX`], None where the desktop would show none.
fn preview(path: &std::path::Path) -> Option<Canvas> {
    let file = std::fs::File::open(path).ok()?;
    let bytes = repriseapp::decode::read_capped_from(file, MAX_BYTES).ok()?;
    let shown = fitted(&bytes);
    if shown.is_none() {
        log::info!("the Wallpaper prompt cannot show the picture");
    }
    shown
}

fn fitted(bytes: &[u8]) -> Option<Canvas> {
    let budget = Budget { file: MAX_BYTES, pixels: MAX_BYTES };
    Some(Decoders::default_set().decode(bytes, PREVIEW_MAX, budget).ok()?.canvas)
}

/// Puts the decoded preview on the monitor, or says [`cannot_show`]. Allow lights only for a
/// picture shown.
fn show_preview(form: &mut Form, picture: Option<Canvas>) {
    let status = match picture {
        Some(picture) => {
            if let Some(Control::Monitor(screen)) = form.control_mut("preview") {
                *screen = Screen::Picture(picture);
            }
            form.set_enabled("allow", true);
            Vec::new()
        }
        None => vec![tr!("permit-preview-cannot-show")],
    };
    form.set_lines("status", &status);
}

pub fn run_dialog() {
    let Some(Asked { kind, input }) = dialog::read_input() else {
        return;
    };
    let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
    let icon = dialog::icons().get(kind.icon(), dialog::ICON_PX);
    let forms = repriseapp::start_forms();
    let form = build_form(kind, &input, &TextRenderer::load(&forms.fonts), &forms);
    let size = client_size(&form);
    let mut p = prompt(kind, form, size, icon, input.parent, answer.clone());
    p.job = input.preview.map(|path| {
        dialog::Job::new(move || {
            let picture = preview(std::path::Path::new(&path));
            Box::new(move |form: &mut Form| show_preview(form, picture))
        })
    });
    repriseapp::run(Box::new(p)).unwrap_or_else(|e| e.exit());
    dialog::answer(&*answer.lock().unwrap());
}

/// How a prompt's sentence names `app`: "A program" where nothing names it.
pub fn who(app: &AskingApp) -> String {
    Some(app.said()).filter(|name| !name.is_empty()).unwrap_or_else(|| tr!("permit-unknown-app"))
}

/// The prompt line in a client `w` wide, and what it shows: where it does not fit, `who` is cut, so
/// the request's own words still show, and the whole line becomes its tip.
fn prompt_line(
    kind: Kind,
    who: &str,
    w: i32,
    text: &TextRenderer,
    forms: &Theme,
) -> (Item, String) {
    let whole = kind.prompt(who);
    let [line, _] = dialog::header(w, whole.clone(), String::new());
    let (room, px) = (forms.text.rect(line.rect).width, forms.fonts.size_px);
    let ink = |s: &str| text.ink_width(s, false, px);
    if ink(&whole) <= room {
        return (line, whole);
    }
    let mut name_room = room - ink(&kind.prompt(""));
    loop {
        let shown = kind.prompt(&text.ellipsize(who, name_room, false, px));
        let over = ink(&shown) - room;
        if over <= 0 || name_room <= 0 {
            let [line, _] = dialog::header(w, shown.clone(), String::new());
            return (line.tip(whole), shown);
        }
        name_room -= over;
    }
}

/// `items` under the prompt: labels, or past `MAX_ITEMS` a list box, so a program cannot hide
/// one behind the others.
fn listed(items: &[String], w: i32) -> Vec<Item> {
    let lines = items.iter().map(|i| i.replace('\n', " "));
    if items.len() > MAX_ITEMS {
        let at = Rect::new(TEXT_X, ITEMS_Y, w, LIST_H);
        let list =
            Control::ListBox { list: ListBox::new(lines.collect(), None), icons: Vec::new() };
        return vec![Item::new("items", at, list)];
    }
    let label = |(i, (id, line)): (usize, (&'static str, String))| {
        let line = reprisekit::text::escape_mnemonic(&line);
        Item::label_at(id, TEXT_X, ITEMS_Y + i as i32 * ITEM_H, w, &line)
    };
    (ITEM_IDS.into_iter().zip(lines).enumerate()).map(label).collect()
}

fn list_h(input: &Input) -> i32 {
    match input.items.len() {
        n if n > MAX_ITEMS => LIST_H,
        n => n as i32 * ITEM_H,
    }
}

fn grown_h(input: &Input) -> i32 {
    list_h(input) + if input.preview.is_some() { PREVIEW_H } else { 0 }
}

fn clipboard_h(input: &Input) -> i32 {
    if input.offer_clipboard { CHECK_H } else { 0 }
}

fn prompts_h(input: &Input) -> i32 {
    if input.offer_prompts { PROMPTS_H } else { 0 }
}

fn client_size(form: &Form) -> (i32, i32) {
    let buttons = form.item("deny").map_or(0, |it| it.rect.bottom());
    (CLIENT.0, buttons + CLIENT.1 - BUTTON_Y - BUTTON_H)
}

/// A consent form ([`Form::set_consent`]) with Deny the default, so Enter never grants by accident.
/// Allow is greyed until [`show_preview`] shows a preview's picture.
fn build_form(kind: Kind, input: &Input, text: &TextRenderer, forms: &Theme) -> Form {
    let (w, _) = CLIENT;
    let dy = grown_h(input);
    let (prompt, shown) = prompt_line(kind, &who(&input.app), w, text, forms);
    let at = prompt.rect;
    let [_, mut note] = dialog::header(w, String::new(), kind.note());
    note.rect.y += dy;
    let mut items = listed(&input.items, w - TEXT_X - 11);
    if input.preview.is_some() {
        let (mw, mh) = MONITOR_SIZE;
        let at = Rect::new(TEXT_X, ITEMS_Y + list_h(input), mw, mh);
        items.push(Item::new("preview", at, Control::Monitor(Screen::Black)));
        let x = at.right() + STATUS_GAP;
        let status = Rect::new(x, at.y + STATUS_DY, w - 11 - x, STATUS_LINES * LINE_H);
        let loading = Control::Lines(vec![loading()]);
        items.push(Item::new("status", status, loading).live());
    }
    items.push(note);
    if input.offer_clipboard {
        items.push(
            Item::check("clipboard", TEXT_X, REMEMBER_Y + dy, &tr!("permit-share-clipboard"))
                .checked(input.clipboard),
        );
    }
    let dy = dy + clipboard_h(input);
    if input.offer_prompts {
        let y = REMEMBER_Y + dy;
        items.push(Item::check("prompts", TEXT_X, y, &tr!("permit-answer-prompts")));
        let note = Control::Lines(vec![tr!("permit-answer-prompts-note")]);
        let at = Rect::new(TEXT_X, y + LINE_H + 2, w - TEXT_X - 11, PROMPTS_NOTE_H);
        let note = Item::new("prompts-note", at, note);
        items.push(note.under_check());
    }
    let dy = dy + prompts_h(input);
    if input.offer_remember {
        items.push(
            Item::check("remember", TEXT_X, REMEMBER_Y + dy, &tr!("remember-choice"))
                .checked(input.remember),
        );
    }
    items.extend(dialog::buttons(
        w - 11,
        BUTTON_Y + dy,
        ("allow", &tr!("allow")),
        ("deny", &tr!("deny")),
    ));
    let id = input.app.line(&shown, (at.x, at.bottom()), at.width);
    if let Some(id) = &id {
        items.iter_mut().for_each(|it| it.rect.y += id.rect.height);
    }
    let mut f = Form::new([Some(prompt), id].into_iter().flatten().chain(items).collect());
    f.focus_id("deny");
    f.set_consent();
    f.set_question(&[&["prompt", APP_ID][..], &ITEM_IDS, &["items", "note"]].concat());
    if input.preview.is_some() {
        f.set_enabled("allow", false);
    }
    f
}

/// Who asks stays in view over the lines a client cut short scrolls.
fn fit() -> FormScroll {
    FormScroll::new(&["allow", "deny"], lay).head(&["prompt"])
}

/// The lines and the buttons end left of a bar.
fn lay(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let right = |id| form.item(id).map_or(0, |it| it.rect.right());
    let (was, narrow) = (right("prompt"), (CLIENT.0 - room.0).clamp(0, NARROW_MOST));
    let by = CLIENT.0 - 11 - narrow - was;
    for it in &mut form.items {
        match it.control {
            Control::Button { .. } => it.rect.x += by,
            _ if it.rect.right() == was => it.rect.width += by,
            _ => {}
        }
    }
    let (w, h) = client_size(form);
    (w - narrow, h)
}

/// The dialog window, `size` large and modal on `parent`: Allow records the
/// answer, with the check boxes, into `answer`, and the Deny button records Deny.
/// Any other close leaves `answer` as it was (Dismissed).
fn prompt(
    kind: Kind,
    form: Form,
    size: (i32, i32),
    icon: Option<Canvas>,
    parent: Option<String>,
    answer: Arc<Mutex<RemoteAnswer>>,
) -> Prompt {
    Prompt {
        parent,
        modal: true,
        on_cancel: Box::new({
            let answer = answer.clone();
            move |_, how| {
                if how == dialog::Refusal::Button {
                    answer.lock().unwrap().answer = Answer::Deny;
                }
            }
        }),
        title: kind.title(),
        size,
        form,
        icon,
        window_icon: Some(kind.icon()),
        accept: "allow",
        cancel: "deny",
        on_accept: Box::new(move |form| {
            if form.enabled("allow") != Some(true) {
                return false;
            }
            *answer.lock().unwrap() = RemoteAnswer {
                answer: Answer::Allow { remember: form.checked("remember").unwrap_or(false) },
                clipboard: form.checked("clipboard").unwrap_or(false),
                prompts: form.checked("prompts").unwrap_or(false),
            };
            true
        }),
        others: Vec::new(),
        on_change: None,
        job: None,
        fit: Some(fit()),
        on_token: None,
        answered: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialog::tests::drawn;
    use repriseapp::{App, MAIN};
    use reprisekit::controls::form::{Event, Key};
    use reprisekit::interface::Interface;
    use reprisekit::theme::FontConfig;

    const KINDS: [Kind; 12] = [
        Kind::RemoteControl(Devices::Keyboard),
        Kind::RemoteControl(Devices::Pointer),
        Kind::RemoteControl(Devices::Both),
        Kind::Screenshot,
        Kind::InputCapture(Devices::Keyboard),
        Kind::InputCapture(Devices::Pointer),
        Kind::InputCapture(Devices::Both),
        Kind::Shortcuts,
        Kind::HostShortcuts,
        Kind::Background,
        Kind::Wallpaper,
        Kind::Usb,
    ];

    /// Without an id, so without its line.
    fn named(name: &str) -> AskingApp {
        AskingApp { name: name.into(), ..Default::default() }
    }

    fn deskflow_app() -> AskingApp {
        AskingApp { id: "org.deskflow.deskflow".into(), ..named("Deskflow") }
    }

    #[test]
    fn every_prompt_fits_its_text() {
        let input = Input {
            parent: None,
            app: deskflow_app(),
            offer_remember: true,
            offer_clipboard: true,
            offer_prompts: true,
            items: vec!["Mute: Ctrl+M".into(), "Push to talk: Ctrl+Space".into()],
            ..Default::default()
        };
        for kind in KINDS {
            let over = crate::dialog::overflows(|theme, text| {
                build_form(kind, &input, text, theme).fits(fit())
            });
            assert!(over.is_empty(), "{kind:?}:\n{}", over.join("\n"));
        }
        let previewed = Input {
            preview: Some("/proc/1/fd/9".into()),
            offer_clipboard: false,
            offer_prompts: false,
            items: vec!["Reprise-desktop-wallpaper-in-the-largest-size.jpeg".into()],
            ..input
        };
        for status in [loading(), tr!("permit-preview-cannot-show")] {
            let over = crate::dialog::overflows(|theme, text| {
                let mut f = build_form(Kind::Wallpaper, &previewed, text, theme);
                if status == tr!("permit-preview-cannot-show") {
                    show_preview(&mut f, None);
                }
                f.fits(fit())
            });
            assert!(over.is_empty(), "{status:?}:\n{}", over.join("\n"));
        }
    }

    fn built(kind: Kind, input: &Input) -> Form {
        let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
        build_form(kind, input, &text, &Theme::default())
    }

    #[test]
    fn a_long_app_name_keeps_the_prompt_sentence() {
        let names = [
            "Wonderful Multimedia Workstation Manager for Many Monitors W".to_string(),
            "M".repeat(60),
            "W".repeat(200),
        ];
        for name in names {
            let input = Input { app: named(&name), ..Default::default() };
            for kind in KINDS {
                let marked = kind.prompt("\u{E000}");
                let tail = marked.split('\u{E000}').next_back().unwrap();
                let mut shown = Vec::new();
                let over = crate::dialog::overflows(|theme, text| {
                    let f = build_form(kind, &input, text, theme);
                    shown.push(f.item("prompt").cloned().unwrap());
                    f
                });
                assert!(over.is_empty(), "{kind:?}:\n{}", over.join("\n"));
                for it in shown {
                    let Control::Label { text, .. } = &it.control else {
                        panic!("{kind:?}: the prompt is a label");
                    };
                    assert!(text.ends_with(tail), "{kind:?}: {text:?} ends in {tail:?}");
                    assert!(text.contains("..."), "{kind:?}: {text:?} cuts the name");
                    assert_eq!(it.tip, Some(kind.prompt(&who(&named(&name)))), "{kind:?}: the tip");
                }
            }
        }
    }

    #[test]
    fn a_long_app_name_is_cut_to_forty_characters() {
        let name = "\u{1F468}\u{200D}\u{1F469}".repeat(50);
        let cut = who(&named(&name));
        assert!(cut.ends_with("..."), "{cut:?} ends in ...");
        assert_eq!(reprisekit::text::first_graphemes(&cut, 40), cut);
        assert!(cut.starts_with(reprisekit::text::first_graphemes(&name, 37)));
        assert_eq!(who(&named("Chromium")), "Chromium", "a short name stays whole");
    }

    #[test]
    fn the_app_id_stands_under_the_prompt_line_and_moves_the_rest_down() {
        let kind = Kind::Shortcuts;
        let bare = built(kind, &two_shortcuts());
        let same = |id: &str| AskingApp { name: id.into(), id: id.into() };
        let long = "org.example.Application.With.Many.Parts";
        for (app, id) in [
            (deskflow_app(), Some("org.deskflow.deskflow")),
            (same("a.B"), None),
            (same(long), Some(long)),
        ] {
            let f = built(kind, &Input { app, ..two_shortcuts() });
            assert_eq!(f.label(APP_ID), id);
            let down = if id.is_some() { LINE_H } else { 0 };
            if let Some(it) = f.item(APP_ID) {
                assert_eq!(it.rect, Rect { y: 12 + LINE_H, ..f.item("prompt").unwrap().rect });
            }
            for it in bare.items.iter().skip(1) {
                assert_eq!(f.item(it.id).unwrap().rect.y, it.rect.y + down, "{}", it.id);
            }
            assert_eq!(client_size(&f).1, client_size(&bare).1 + down);
        }
    }

    #[test]
    fn a_bare_letter_answers_no_permission_prompt() {
        let input = Input { app: named("Chromium"), offer_remember: true, ..Default::default() };
        for kind in KINDS {
            let mut f = built(kind, &input);
            for ch in ['a', 'r', 'd'] {
                assert_eq!(f.key(Key::Char(ch)), Event::None, "{kind:?}: {ch}");
            }
            assert_eq!(f.checked("remember"), Some(false), "{kind:?}");
            assert_eq!(f.key(Key::Access('a')), Event::Pressed("allow"), "{kind:?}");
        }
    }

    #[test]
    fn up_then_enter_answers_no_permission_prompt_with_allow() {
        for kind in KINDS {
            let mut f = built(kind, &Input::default());
            f.key(Key::Up);
            assert_eq!(f.key(Key::Enter), Event::Pressed("deny"), "{kind:?}");
            f.key(Key::Tab { back: true });
            assert_ne!(f.key(Key::Space), Event::Pressed("allow"), "{kind:?}");
        }
    }

    fn deskflow(offer_remember: bool) -> Form {
        let input =
            Input { parent: None, app: named("Deskflow"), offer_remember, ..Default::default() };
        built(Kind::RemoteControl(Devices::Both), &input)
    }

    #[test]
    fn a_preview_puts_a_monitor_under_the_file_name_and_moves_the_rows_under_it() {
        let input = Input {
            app: named("Wallpapers"),
            items: vec!["dunes.jpg".into()],
            preview: Some("/pictures/dunes.jpg".into()),
            ..Default::default()
        };
        let kind = Kind::Wallpaper;
        let f = built(kind, &input);
        let monitor = f.item("preview").unwrap();
        assert_eq!(monitor.control, Control::Monitor(Screen::Black));
        assert_eq!(monitor.rect, Rect::new(TEXT_X, ITEMS_Y + ITEM_H, 191, 168));
        let dy = ITEM_H + PREVIEW_H;
        assert_eq!(f.item("allow").unwrap().rect.y, BUTTON_Y + dy);
        assert_eq!(client_size(&f), (CLIENT.0, CLIENT.1 + dy));
        let bare = Input { preview: None, ..input };
        assert!(built(kind, &bare).item("preview").is_none());
        assert_eq!(client_size(&built(kind, &bare)), (CLIENT.0, CLIENT.1 + ITEM_H));
    }

    #[test]
    fn remember_is_offered_only_when_asked_and_starts_off() {
        assert_eq!(deskflow(false).checked("remember"), None);
        assert_eq!(deskflow(true).checked("remember"), Some(false));
    }

    #[test]
    fn a_stopped_grants_boxes_start_ticked() {
        let input = Input { remember: true, clipboard: true, ..sharing(true).0 };
        let f = built(Kind::RemoteControl(Devices::Both), &input);
        let boxes = ["remember", "clipboard"].map(|id| f.checked(id));
        assert_eq!(boxes, [Some(true); 2]);
    }

    #[test]
    fn only_the_deny_button_answers_deny() {
        let answer_to = |ev| {
            let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
            let kind = Kind::Shortcuts;
            let mut p = prompt(kind, deskflow(false), CLIENT, None, None, answer.clone());
            p.decide(ev);
            answer.lock().unwrap().answer
        };
        assert_eq!(answer_to(Event::Pressed("deny")), Answer::Deny);
        assert_eq!(answer_to(Event::Pressed("allow")), Answer::Allow { remember: false });
        assert_eq!(answer_to(Event::Cancel), Answer::Dismissed);
        assert_eq!(answer_to(Event::Default), Answer::Dismissed);
    }

    #[test]
    fn enter_and_space_close_the_prompt_unanswered_and_alt_d_denies() {
        use repriseapp::{Event, KeyInput, Mods};
        use reprisekit::textedit::keysym;
        let answer_to = |sym: u32, ch: &str, mods: Mods| {
            let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
            let mut p = waited(&two_shortcuts(), &answer);
            let key = KeyInput {
                sym,
                utf8: Some(ch.into()),
                mods,
                edit: reprisekit::textedit::key_for(sym, mods.ctrl, mods.shift, Some(ch)),
            };
            let reply = p.event(MAIN, Event::Key(key), &mut dialog::test_ctx(100));
            assert!(reply.quit, "{sym:#x} closes the prompt");
            answer.lock().unwrap().answer
        };
        for (sym, ch) in [(keysym::RETURN, "\r"), (keysym::KP_ENTER, "\r"), (u32::from(b' '), " ")]
        {
            for mods in [Mods::default(), Mods::SHIFT] {
                assert_eq!(answer_to(sym, ch, mods), Answer::Dismissed, "{sym:#x}");
            }
        }
        assert_eq!(answer_to(u32::from(b'd'), "d", Mods::ALT), Answer::Deny);
        let allow = Answer::Allow { remember: false };
        assert_eq!(answer_to(u32::from(b'a'), "a", Mods::ALT), allow);
    }

    #[test]
    fn a_press_after_the_prompt_answered_or_closed_changes_nothing() {
        let answer_to = |events: [Event; 2]| {
            let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
            let kind = Kind::Shortcuts;
            let mut p = prompt(kind, deskflow(false), CLIENT, None, None, answer.clone());
            let [first, second] = events;
            assert!(p.decide(first).quit);
            assert!(!p.decide(second).quit, "a second answers nothing");
            answer.lock().unwrap().answer
        };
        let (allow, deny) = (Event::Pressed("allow"), Event::Pressed("deny"));
        assert_eq!(answer_to([deny, allow]), Answer::Deny);
        assert_eq!(answer_to([allow, deny]), Answer::Allow { remember: false });
        assert_eq!(answer_to([Event::Cancel, allow]), Answer::Dismissed);
    }

    #[test]
    fn remote_control_prompt_names_only_the_granted_devices() {
        let prompt = |mask| Kind::RemoteControl(Devices::from_mask(mask)).prompt("Deskflow");
        assert_eq!(prompt(1), "Deskflow wants to control your keyboard.");
        assert_eq!(prompt(2), "Deskflow wants to control your mouse.");
        assert_eq!(prompt(3), "Deskflow wants to control your keyboard and mouse.");
        assert_eq!(prompt(0), "Deskflow wants to control your keyboard and mouse.");
    }

    #[test]
    fn every_kind_survives_the_childs_document() {
        for kind in KINDS {
            let asked = Asked { kind, input: two_shortcuts() };
            let text = toml::to_string(&asked).unwrap();
            assert_eq!(toml::from_str(&text), Ok(asked), "{text}");
        }
    }

    fn two_shortcuts() -> Input {
        Input {
            parent: None,
            app: named("Taltos"),
            items: vec!["Pause: Hold to talk".into(), "Mute (no key)".into()],
            ..Default::default()
        }
    }

    #[test]
    fn a_shortcuts_prompt_lists_each_shortcut_and_grows_to_fit() {
        let input = two_shortcuts();
        let f = built(Kind::Shortcuts, &input);
        assert_eq!(client_size(&f), (391, 131 + 2 * ITEM_H));
        let texts: Vec<&str> = f
            .items
            .iter()
            .filter_map(|i| match &i.control {
                Control::Label { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"Pause: Hold to talk"), "{texts:?}");
        assert!(texts.contains(&"Mute (no key)"), "{texts:?}");
        assert_eq!(f.item("allow").unwrap().rect.y, BUTTON_Y + 2 * ITEM_H);
    }

    /// `n` lines to list, "s0: F0" on.
    fn listing(n: usize) -> Input {
        Input {
            app: named("Taltos"),
            items: (0..n).map(|i| format!("s{i}: F{i}")).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_long_list_holds_every_line_and_a_reader_hears_each() {
        use reprisekit::access::{Tree, accesskit::Role};
        let input = listing(10);
        let f = built(Kind::Shortcuts, &input);
        let list = f.list("items").unwrap();
        assert_eq!(list.items, input.items);
        assert_eq!(f.focus(), f.index_of("deny"));
        let mut tree = Tree::window("T", client_size(&f));
        let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
        repriseapp::oneshot::access_form(&f, &mut tree, &text, 11);
        for line in &input.items {
            assert!(tree.find(Role::ListBoxOption, line).is_some(), "{line:?}");
        }
        let id_line = |id: &str| format!("The system knows this program by the app ID {id}.");
        for n in [1, 7] {
            let mut input = Input { app: deskflow_app(), ..listing(n) };
            input.items[0] = id_line("org.good.App");
            let start = "Deskflow wants keyboard shortcuts in every program.";
            let heard = crate::dialog::tests::heard(&built(Kind::Shortcuts, &input));
            let whole = [
                &[start.into(), id_line("org.deskflow.deskflow")],
                &*input.items,
                &["Deny is kept. Change it on Settings' Shortcuts page.".into()],
            ];
            assert_eq!(heard, whole.concat().join("\n"), "the id before what the program wrote");
        }
    }

    #[test]
    fn the_list_box_takes_over_past_six_lines_and_the_rows_under_it_clear_it() {
        let six = built(Kind::Shortcuts, &listing(MAX_ITEMS));
        assert!(six.item("items").is_none(), "six lines are labels");
        let input = listing(64);
        let f = built(Kind::Shortcuts, &input);
        let list = f.item("items").expect("a list box").rect;
        assert_eq!((list.x, list.y), (TEXT_X, ITEMS_Y));
        assert!(list.bottom() < f.item("note").unwrap().rect.y);
        let past = client_size(&f).1 - f.item("deny").unwrap().rect.y;
        assert_eq!(past, CLIENT.1 - BUTTON_Y, "the client ends under Deny");
        let over = crate::dialog::overflows(|theme, text| {
            build_form(Kind::Shortcuts, &input, text, theme)
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// The Shortcuts prompt for `input` with its [`ARM`](reprisekit::controls::form::CONSENT_ARM)
    /// wait over.
    fn waited(input: &Input, answer: &Arc<Mutex<RemoteAnswer>>) -> Prompt {
        let kind = Kind::Shortcuts;
        let f = built(kind, input);
        let mut p = prompt(kind, f, CLIENT, None, None, answer.clone());
        let armed = std::time::Instant::now().checked_sub(reprisekit::controls::form::CONSENT_ARM);
        p.form.consent_focused(armed.unwrap());
        p
    }

    #[test]
    fn a_double_click_on_a_listed_line_answers_nothing() {
        use repriseapp::{Event, PointerInput};
        let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
        let input = listing(10);
        let mut p = waited(&input, &answer);
        let at = p.form.item("items").unwrap().rect;
        let mut ctx = dialog::test_ctx(100);
        for _ in 0..2 {
            let press = PointerInput::Press {
                x: at.x + 30,
                y: at.y + 10,
                button: 0x110,
                time: 1000,
                mods: Default::default(),
            };
            assert!(!p.event(MAIN, Event::Pointer(press), &mut ctx).quit);
        }
        assert!(!p.answered);
    }

    #[test]
    fn the_shortcuts_prompt_says_a_deny_is_kept_and_where_to_change_it() {
        assert_eq!(
            Kind::Shortcuts.prompt("Taltos"),
            "Taltos wants keyboard shortcuts in every program."
        );
        assert_eq!(Kind::Shortcuts.note(), "Deny is kept. Change it on Settings' Shortcuts page.");
        assert_eq!(
            Kind::HostShortcuts.note(),
            "Change the keys on Reprise Settings' Shortcuts page."
        );
    }

    #[test]
    fn every_prompt_and_note_fit_the_text_column() {
        let column = CLIENT.0 - TEXT_X - 11;
        for face in ["Tahoma", "DejaVu Sans"] {
            let cfg = FontConfig { family: vec![face.into()], ..FontConfig::default() };
            let text = TextRenderer::load(&cfg);
            if !text.has_face(face) {
                continue;
            }
            for kind in KINDS {
                for line in [kind.prompt(&who(&AskingApp::default())), kind.note()] {
                    let w = text.measure(&line, false, 11);
                    assert!(w <= column, "{line:?} is {w} px in {face}, the column {column} px");
                }
            }
        }
    }

    fn sharing(offer_remember: bool) -> (Input, Form) {
        let input = Input {
            app: named("Deskflow"),
            offer_remember,
            offer_clipboard: true,
            ..Default::default()
        };
        let f = built(Kind::RemoteControl(Devices::Both), &input);
        (input, f)
    }

    #[test]
    fn the_clipboard_box_starts_off_above_remember_and_pushes_the_buttons_down() {
        assert_eq!(deskflow(true).checked("clipboard"), None, "offered only when asked");
        let (_, f) = sharing(true);
        assert_eq!(f.checked("clipboard"), Some(false));
        let y = |id| f.item(id).unwrap().rect.y;
        assert_eq!(y("clipboard"), REMEMBER_Y);
        assert_eq!(y("remember"), REMEMBER_Y + CHECK_H);
        assert_eq!(y("allow"), BUTTON_Y + CHECK_H);
        assert_eq!(client_size(&f), (CLIENT.0, CLIENT.1 + CHECK_H));
    }

    #[test]
    fn the_prompts_box_starts_off_with_its_risk_under_it_and_above_remember() {
        assert_eq!(sharing(true).1.checked("prompts"), None, "only when offered");
        let input =
            Input { offer_prompts: true, remember: true, clipboard: true, ..sharing(true).0 };
        let f = built(Kind::RemoteControl(Devices::Both), &input);
        assert_eq!(f.checked("prompts"), Some(false), "off beside ticked ones");
        let y = |id| f.item(id).unwrap().rect.y;
        let rows = ["clipboard", "prompts", "prompts-note", "remember", "allow"].map(y);
        assert!(rows.is_sorted_by(|a, b| a < b), "{rows:?}");
        let note = f.lines("prompts-note").unwrap();
        assert!(note[0].contains("share your screen"), "{note:?}");
        assert_eq!(client_size(&f).1, CLIENT.1 + CHECK_H + PROMPTS_H);
    }

    #[test]
    fn only_an_allow_with_a_box_ticked_grants_what_the_box_says() {
        let answer_to = |ticked: &'static str, ev| {
            let input = Input { offer_prompts: true, ..sharing(true).0 };
            let kind = Kind::RemoteControl(Devices::Both);
            let mut f = built(kind, &input);
            if !ticked.is_empty() {
                f.set_check(ticked, true);
            }
            let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
            let mut p = prompt(kind, f, CLIENT, None, None, answer.clone());
            p.decide(ev);
            let answer = answer.lock().unwrap();
            (answer.clipboard, answer.prompts)
        };
        for (ticked, button, granted) in [
            ("clipboard", "allow", (true, false)),
            ("prompts", "allow", (false, true)),
            ("", "allow", (false, false)),
            ("clipboard", "deny", (false, false)),
            ("prompts", "deny", (false, false)),
        ] {
            assert_eq!(answer_to(ticked, Event::Pressed(button)), granted, "{ticked} {button}");
        }
    }

    #[test]
    fn remote_control_and_input_capture_prompts_are_told_apart_from_permissions() {
        for (kind, id) in KINDS.into_iter().flat_map(|k| [(k, "org.deskflow.deskflow"), (k, "")]) {
            let input = Input { app_id: id.into(), app: deskflow_app(), ..Default::default() };
            let control = matches!(kind, Kind::RemoteControl(_) | Kind::InputCapture(_));
            let want = if control { Asks::Control(id.into()) } else { Asks::Permission(id.into()) };
            assert_eq!(asks(kind, &input), want, "{kind:?}");
        }
    }

    #[test]
    fn remote_prompt_with_prompts_pixels() {
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for (pct, scale) in [(100, 1), (200, 1), (100, 2)] {
                let theme =
                    (reprisekit::interfaces::theme_for(i).with_form_text(pct)).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let app = deskflow_app();
                let input = Input { app, offer_prompts: true, ..sharing(true).0 };
                let f = build_form(Kind::RemoteControl(Devices::Both), &input, &text, &theme);
                let (w, h) = theme.text.size(client_size(&f));
                let c = drawn(&f, (w * scale, h * scale), &text, &theme);
                let hash = reprisekit::pins::fnv(&c);
                got.push((format!("{}-{pct}-x{scale}", i.name()), hash));
            }
        }
        reprisekit::check_pins!("remote_prompt_prompts", &got);
    }

    fn wallpaper() -> Form {
        let app = AskingApp { id: "org.example.Wallpapers".into(), ..named("Wallpapers") };
        let input = Input {
            app,
            offer_remember: true,
            items: vec!["dunes.jxl".into()],
            preview: Some("/proc/1/fd/9".into()),
            ..Default::default()
        };
        built(Kind::Wallpaper, &input)
    }

    fn allow_answers(f: Form) -> Answer {
        let answer = Arc::new(Mutex::new(RemoteAnswer::default()));
        let mut p = prompt(Kind::Wallpaper, f, CLIENT, None, None, answer.clone());
        p.decide(Event::Pressed("allow"));
        answer.lock().unwrap().answer
    }

    /// 304x224 of a vertical gradient, a decoded preview.
    fn picture() -> Canvas {
        let mut c = Canvas::new(PREVIEW_MAX.0, PREVIEW_MAX.1);
        for (i, p) in c.pixels.iter_mut().enumerate() {
            let y = (i as u32 / PREVIEW_MAX.0) as u8;
            *p = 0xFF00_0000 | u32::from(y) << 8 | 0x40;
        }
        c
    }

    #[test]
    fn a_previewed_prompt_greys_allow_until_the_picture_shows() {
        let mut f = wallpaper();
        assert_eq!(f.enabled("allow"), Some(false));
        assert_eq!(f.lines("status").unwrap(), [loading()]);
        assert_ne!(f.key(Key::Access('a')), Event::Pressed("allow"));
        assert_eq!(allow_answers(f.clone()), Answer::Dismissed);
        show_preview(&mut f, Some(picture()));
        assert_eq!(f.enabled("allow"), Some(true));
        assert!(f.lines("status").unwrap().is_empty());
        assert_eq!(
            f.item("preview").unwrap().control,
            Control::Monitor(Screen::Picture(picture()))
        );
        assert_eq!(f.key(Key::Access('a')), Event::Pressed("allow"));
        assert_eq!(allow_answers(f), Answer::Allow { remember: false });
    }

    #[test]
    fn a_preview_is_fitted_upright_within_the_desktops_limit() {
        use image::ImageEncoder as _;
        let img = image::RgbImage::from_fn(32, 16, |x, _| {
            image::Rgb(if x < 16 { [255, 0, 0] } else { [0, 0, 255] })
        });
        let mut jpeg = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 100);
        enc.set_exif_metadata(reprisebus::testbus::oriented(6)).unwrap();
        enc.write_image(img.as_raw(), 32, 16, image::ExtendedColorType::Rgb8).unwrap();
        let c = fitted(&jpeg).unwrap();
        assert_eq!((c.width, c.height), (16, 32));
        let red = c.get(0, 0).to_be_bytes();
        assert!(red[1] > 200 && red[3] < 50, "the left side is on top, {red:?}");
        let header = |w, h| {
            let mut png = Vec::new();
            let mut enc = png::Encoder::new(&mut png, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header().unwrap().write_chunk(png::chunk::IDAT, &[]).unwrap();
            png
        };
        assert_eq!(fitted(&header(12_000, 12_000)), None);
    }

    #[test]
    fn a_picture_that_cannot_be_previewed_cannot_be_allowed() {
        let mut f = wallpaper();
        show_preview(&mut f, None);
        assert_eq!(f.enabled("allow"), Some(false));
        assert_eq!(f.lines("status").unwrap(), [tr!("permit-preview-cannot-show")]);
        assert_eq!(f.item("preview").unwrap().control, Control::Monitor(Screen::Black));
        assert_ne!(f.key(Key::Access('a')), Event::Pressed("allow"));
        assert_eq!(allow_answers(f), Answer::Dismissed);
    }

    #[test]
    fn a_prompt_without_a_preview_allows_at_once() {
        let input = Input { app: named("Wallpapers"), ..Default::default() };
        let f = built(Kind::Wallpaper, &input);
        assert_eq!(f.enabled("allow"), Some(true));
        assert!(f.item("status").is_none());
        assert_eq!(allow_answers(f), Answer::Allow { remember: false });
    }

    #[test]
    fn wallpaper_prompt_pixels() {
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                let theme = reprisekit::interfaces::theme_for(i).with_form_text(pct);
                let text = TextRenderer::load(&theme.fonts);
                for state in ["loading", "shown", "cannot-show"] {
                    let mut f = wallpaper();
                    match state {
                        "shown" => show_preview(&mut f, Some(picture())),
                        "cannot-show" => show_preview(&mut f, None),
                        _ => {}
                    }
                    let (w, h) = theme.text.size(client_size(&f));
                    let c = drawn(&f, (w, h), &text, &theme);
                    let hash = reprisekit::pins::fnv(&c);
                    got.push((format!("{}-{pct}-{state}", i.name()), hash));
                }
            }
        }
        reprisekit::check_pins!("wallpaper_prompt", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_wallpaper() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        for state in ["loading", "shown", "cannot-show"] {
            let mut f = wallpaper();
            match state {
                "shown" => show_preview(&mut f, Some(picture())),
                "cannot-show" => show_preview(&mut f, None),
                _ => {}
            }
            let (w, h) = client_size(&f);
            let c = drawn(&f, (w, h), &text, &theme);
            reprisekit::raster::write_preview(&c, &format!("permit-wallpaper-{state}.png"));
        }
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_remote_prompts() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let app = deskflow_app();
        let input = Input { app, offer_prompts: true, ..sharing(true).0 };
        let f = build_form(Kind::RemoteControl(Devices::Both), &input, &text, &theme);
        let (w, h) = client_size(&f);
        let c = drawn(&f, (w, h), &text, &theme);
        reprisekit::raster::write_preview(&c, "permit-remote-prompts.png");
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_shortcuts() {
        let theme = Theme { access_keys: true, ..Theme::default() };
        let text = TextRenderer::load(&FontConfig::default());
        let input = Input {
            offer_remember: true,
            items: (0..8).map(|i| format!("Ctrl+Alt+F{i}: Shortcut {i}")).collect(),
            ..two_shortcuts()
        };
        let f = built(Kind::Shortcuts, &input);
        let (w, h) = client_size(&f);
        let c = drawn(&f, (w, h), &text, &theme);
        reprisekit::raster::write_preview(&c, "permit-shortcuts.png");
    }

    fn store(perms: &[&str]) -> impl FnOnce() -> zbus::Result<Option<Vec<String>>> {
        let perms = perms.iter().map(|p| p.to_string()).collect();
        move || Ok(Some(perms))
    }

    #[test]
    fn a_stored_yes_skips_the_prompt_only_for_what_it_granted() {
        let app = "org.deskflow.deskflow";
        let ask = Consent::Ask { offer_remember: true };
        let both = ["keyboard", "pointer"];
        assert_eq!(consent(app, &[], store(&["yes"])), Consent::Remembered);
        assert_eq!(consent(app, &["pointer"], store(&["yes", "pointer"])), Consent::Remembered);
        assert_eq!(
            consent(app, &["pointer"], store(&["yes", "keyboard", "pointer"])),
            Consent::Remembered
        );
        assert_eq!(consent(app, &both, store(&["yes", "pointer"])), ask, "a wider ask");
        assert_eq!(consent(app, &["keyboard"], store(&["yes", "pointer"])), ask);
        assert_eq!(consent(app, &["pointer"], store(&["yes"])), ask, "a bare yes grants no device");
        assert_eq!(consent(app, &["pointer"], store(&["no", "pointer"])), ask);
    }

    #[test]
    fn a_host_program_s_remembered_allow_does_not_cover_a_sandbox_with_its_id() {
        let app = "org.deskflow.deskflow";
        let ask = Consent::Ask { offer_remember: true };
        let sandboxed = held_for(&["pointer"], true);
        assert_eq!(consent(app, &sandboxed, store(&["yes", "pointer"])), ask);
        assert_eq!(
            consent(app, &sandboxed, store(&["yes", "pointer", "sandboxed"])),
            Consent::Remembered,
            "the sandbox's own Allow"
        );
        assert_eq!(
            consent(app, &held_for(&["pointer"], false), store(&["yes", "pointer"])),
            Consent::Remembered
        );
    }

    #[test]
    fn no_stored_yes_asks_with_remember() {
        let ask = Consent::Ask { offer_remember: true };
        assert_eq!(consent("org.deskflow.deskflow", &[], || Ok(None)), ask);
        assert_eq!(consent("org.deskflow.deskflow", &[], store(&["no"])), ask);
        assert_eq!(consent("org.deskflow.deskflow", &[], store(&["ask"])), ask);
        assert_eq!(consent("org.deskflow.deskflow", &[], store(&[])), ask);
    }

    #[test]
    fn an_empty_app_id_asks_without_remember_and_without_a_lookup() {
        let lookup = || -> zbus::Result<Option<Vec<String>>> { panic!("looked up") };
        assert_eq!(consent("", &[], lookup), Consent::Ask { offer_remember: false });
    }

    #[test]
    fn an_unreachable_store_asks_without_remember() {
        let lookup = || Err(zbus::Error::Failure("no store".into()));
        assert_eq!(
            consent("org.deskflow.deskflow", &[], lookup),
            Consent::Ask { offer_remember: false }
        );
    }

    #[test]
    fn a_remembered_usb_device_joins_those_the_same_kind_of_caller_was_given() {
        let (stick, board) = (&["usb:1/1/a"][..], &["rw usb:2/2/b", "usb:2/2/b"][..]);
        fn of<'a>(mark: &[&'a str], words: &[&[&'a str]]) -> Vec<&'a str> {
            [&["yes"], words.concat().as_slice(), mark].concat()
        }
        let (host, sandbox): (&[&str], &[&str]) = (&[], &["sandboxed"]);
        let entry = |kind, grant: &[&str], sandboxed, before: &[&str]| {
            kept(kind, grant, sandboxed, store(before)).unwrap()
        };
        for (mark, sandboxed) in [(host, false), (sandbox, true)] {
            let usb = |grant: &[&str], before: &[&str]| entry(Kind::Usb, grant, sandboxed, before);
            let both = of(mark, &[board, stick]);
            assert_eq!(usb(board, &of(mark, &[stick])), both);
            assert_eq!(usb(board, &both), both, "asked again");
            let read = usb(&["usb:2/2/b"], &both);
            assert!(read.contains(&"rw usb:2/2/b".into()), "a read-only call takes no write away");
            let alone = of(mark, &[board]);
            let others = if sandboxed { host } else { sandbox };
            assert_eq!(usb(board, &of(others, &[stick])), alone, "the other kind's Allow");
            assert_eq!(usb(board, &[&["no"], stick, mark].concat()), alone);
        }
        let keys: Vec<String> = (0..64).map(|i| format!("usb:3/3/{i}")).collect();
        let full: Vec<&str> = keys.iter().map(String::as_str).collect();
        let left = of(host, &[board, &full[..63]]);
        assert_eq!(entry(Kind::Usb, board, false, &of(host, &[&full])), left, "past 64 devices");
        let captured = entry(Kind::InputCapture(Devices::Both), &["pointer"], false, &["yes", "x"]);
        assert_eq!(captured, ["yes", "pointer"]);
        let lost = kept(Kind::Usb, board, false, || Err(zbus::Error::InvalidReply));
        assert!(lost.is_err(), "the entry that did not read is not replaced");
    }
}
