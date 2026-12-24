//! "Allow this program to ...?": the RemoteDesktop, Screenshot,
//! InputCapture, GlobalShortcuts, Background, Wallpaper and Usb prompt, run as our own child
//! (`--permit <kind>`, see `dialog`). The parent writes an `Input` on stdin
//! (the asking window, the app's display name, whether to offer Remember and
//! the clipboard, the lines to list) and reads `yes` (then `remember` and
//! `clipboard` for the boxes ticked) on stdout for Allow, `no` for Deny, and
//! nothing when the prompt closed unanswered.

use crate::dialog::{self, Prompt, TEXT_X};
use crate::inputlink::Asks;
use reprisekit::classic::assets::MONITOR_SIZE;
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::{Control, Form, Item, Screen};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// The client and button row of a prompt that lists nothing; each listed
/// line moves the rows under the prompt down by `ITEM_H`.
const CLIENT: (i32, i32) = (391, 131);
const BUTTON_Y: i32 = 97;
/// The "Remember this choice" check box, under the note.
const REMEMBER_Y: i32 = 64;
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
/// The most characters of an app's name a prompt shows, "..." included.
const WHO_CHARS: usize = 40;
/// The first listed line: 8 px under the prompt's row, leaving 8 px over
/// the moved note.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    RemoteControl(Devices),
    Screenshot,
    InputCapture(Devices),
    Shortcuts,
    /// Shortcuts a host program bound last, asked for by a sandboxed app: a Deny is not kept.
    HostShortcuts,
    Background,
    /// A new desktop picture.
    Wallpaper,
    /// Opening the USB devices listed.
    Usb,
}

/// Which input devices a RemoteControl or InputCapture grant covers, so the
/// prompt names only those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    const ALL: [Kind; 12] = [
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

    fn arg(self) -> &'static str {
        match self {
            Kind::RemoteControl(Devices::Keyboard) => "remote-keyboard",
            Kind::RemoteControl(Devices::Pointer) => "remote-pointer",
            Kind::RemoteControl(Devices::Both) => "remote",
            Kind::Screenshot => "screenshot",
            Kind::InputCapture(Devices::Keyboard) => "capture-keyboard",
            Kind::InputCapture(Devices::Pointer) => "capture-pointer",
            Kind::InputCapture(Devices::Both) => "capture",
            Kind::Shortcuts => "shortcuts",
            Kind::HostShortcuts => "host-shortcuts",
            Kind::Background => "background",
            Kind::Wallpaper => "wallpaper",
            Kind::Usb => "usb",
        }
    }

    fn from_arg(arg: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.arg() == arg)
    }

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

/// What the user answered. `remember` is true only when the dialog
/// offered the check box and the user ticked it. `Deny` is the Deny
/// button; `Dismissed` is no answer: Esc, the window closed, a frontend
/// Close, or a prompt that failed to start or crashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Deny,
    Dismissed,
    Allow { remember: bool },
}

impl Answer {
    pub fn allowed(self) -> bool {
        matches!(self, Answer::Allow { .. })
    }

    fn parse(out: &str) -> Answer {
        RemoteAnswer::parse(out).answer
    }
}

/// A remote control prompt's answer, and which of "Share the clipboard" and "Let it also answer
/// permission prompts" were offered and ticked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteAnswer {
    pub answer: Answer,
    pub clipboard: bool,
    pub prompts: bool,
}

impl RemoteAnswer {
    const DISMISSED: RemoteAnswer = RemoteAnswer {
        answer: Answer::Dismissed,
        clipboard: false,
        prompts: false,
    };

    /// The child's line: `yes`, then `remember`, `clipboard` and `prompts` for the boxes ticked; or
    /// `no`.
    fn parse(out: &str) -> RemoteAnswer {
        let mut words = out.split_whitespace();
        let (first, rest): (_, Vec<&str>) = (words.next(), words.collect());
        let known = (rest.iter()).all(|w| matches!(*w, "remember" | "clipboard" | "prompts"));
        let answer = match first {
            Some("yes") if known => Answer::Allow {
                remember: rest.contains(&"remember"),
            },
            Some("no") if rest.is_empty() => Answer::Deny,
            _ => Answer::Dismissed,
        };
        RemoteAnswer {
            answer,
            clipboard: answer.allowed() && rest.contains(&"clipboard"),
            prompts: answer.allowed() && rest.contains(&"prompts"),
        }
    }
}

/// Show the `kind` prompt for `app_id`, listing `items` one per line under
/// the prompt (see `listed`), with a "Remember this choice" check box (off)
/// when `offer_remember`. Blocks the calling thread, which also scans the
/// desktop entries for the app's name. The prompt is modal on the window
/// `parent` names (see `dialog::Parent`); `cancel` kills the dialog
/// (a frontend Close).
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
        app: crate::remotedesktop::display_name(app_id),
        asker: app_id.into(),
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

/// `ask` for a remote control `kind`, with the check boxes of `offers`.
pub fn ask_remote(
    kind: Kind,
    app_id: &str,
    offers: Offers,
    parent: Option<String>,
    cancel: Arc<AtomicBool>,
) -> RemoteAnswer {
    let input = Input {
        parent,
        app: crate::remotedesktop::display_name(app_id).replace('\n', " "),
        offer_remember: offers.remember.is_some(),
        remember: offers.remember == Some(true),
        offer_clipboard: offers.clipboard.is_some(),
        clipboard: offers.clipboard == Some(true),
        offer_prompts: offers.prompts,
        ..Default::default()
    };
    let asks = asks(kind, app_id.into());
    match dialog::run_toml(&["--permit", kind.arg()], &input, Some(asks), &cancel) {
        Some(out) => RemoteAnswer::parse(&out),
        None => RemoteAnswer::DISMISSED,
    }
}

/// `ask` with the prompt's whole input, `app` being the name to show.
pub fn ask_with(kind: Kind, mut input: Input, cancel: &AtomicBool) -> Answer {
    input.app = input.app.replace('\n', " ");
    let asks = asks(kind, std::mem::take(&mut input.asker));
    let Some(out) = dialog::run_toml(&["--permit", kind.arg()], &input, Some(asks), cancel) else {
        return Answer::Dismissed;
    };
    Answer::parse(&out)
}

/// The permission store entry, table and id, keeping the apps whose Allow was remembered. Reprise
/// Settings lists and forgets them, so the format (app id to `["yes", grant...]`) is shared with it.
#[derive(Clone, Copy, Debug)]
pub struct Store {
    pub table: &'static str,
    pub id: &'static str,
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

/// How a prompt backed by a [`Store`] gets the user's consent.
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
        return Consent::Ask {
            offer_remember: false,
        };
    }
    let covers = |p: &[String]| match p.split_first() {
        Some((yes, held)) => yes == STORE_YES && grant.iter().all(|g| held.iter().any(|h| h == g)),
        None => false,
    };
    match stored() {
        Ok(Some(p)) if covers(&p) => Consent::Remembered,
        Ok(_) => Consent::Ask {
            offer_remember: true,
        },
        Err(e) => {
            log::warn!("no permission store for {app_id:?}: {e}");
            Consent::Ask {
                offer_remember: false,
            }
        }
    }
}

/// Reads `app_id`'s answer in a store: [`stored`] outside tests. Blocking.
pub type Lookup = fn(Store, &str) -> zbus::Result<Option<Vec<String>>>;

/// `app_id`'s answer in `store`, read from the permission store. Blocking.
pub fn stored(store: Store, app_id: &str) -> zbus::Result<Option<Vec<String>>> {
    reprisebus::permissions::app_permission(store.table, store.id, app_id)
}

/// The consent `app_id` needs for `grant` from `store`, read once through `lookup`, for a caller
/// `sandboxed` or not. Blocking.
pub(crate) fn remembered(
    lookup: Lookup,
    store: Store,
    app_id: &str,
    sandboxed: bool,
    grant: &[&str],
) -> Consent {
    let found = consent(app_id, &held_for(grant, sandboxed), || {
        lookup(store, app_id)
    });
    if found == Consent::Remembered {
        log::info!(
            "{} for {app_id:?}: the permission store allows it",
            store.id
        );
    }
    found
}

/// What the `kind` prompt for the app `app_id` asks, as the compositor hears it.
fn asks(kind: Kind, app_id: String) -> Asks {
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

/// `ask_with`; true when allowed. An Allow with Remember, offered by `input.offer_remember`, is
/// kept in `store` as `yes` and `grant`, marked when the caller is `sandboxed`
/// ([`STORE_SANDBOXED`]), a Deny never. Blocking.
pub fn ask_keeping(
    kind: Kind,
    store: Store,
    app_id: &str,
    sandboxed: bool,
    grant: &[&str],
    mut input: Input,
    cancel: &AtomicBool,
) -> bool {
    use reprisebus::permissions::set_app_permission;
    let grant = held_for(grant, sandboxed);
    let offered = input.offer_remember;
    input.asker = app_id.into();
    match ask_with(kind, input, cancel) {
        Answer::Allow { remember: true } if offered => {
            let kept: Vec<&str> = std::iter::once(STORE_YES)
                .chain(grant.iter().copied())
                .collect();
            match set_app_permission(store.table, store.id, app_id, &kept) {
                Ok(()) => log::info!("{kind:?}: remembered the Allow for {app_id:?}"),
                Err(e) => log::warn!("{kind:?}: could not remember {app_id:?}: {e}"),
            }
            true
        }
        a => a.allowed(),
    }
}

/// What the parent tells the prompt, as TOML on stdin.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Input {
    pub parent: Option<String>,
    pub app: String,
    /// The app id of the app that asks, for the compositor alone; "" lets only the person answer.
    #[serde(skip)]
    pub asker: String,
    pub offer_remember: bool,
    /// Remember starts ticked.
    #[serde(default)]
    pub remember: bool,
    /// The "Share the clipboard" check box, above Remember.
    #[serde(default)]
    pub offer_clipboard: bool,
    /// "Share the clipboard" starts ticked.
    #[serde(default)]
    pub clipboard: bool,
    /// The "Let it also answer permission prompts" check box, above Remember.
    #[serde(default)]
    pub offer_prompts: bool,
    /// Lines listed under the prompt, such as the shortcuts asked for.
    #[serde(default)]
    pub items: Vec<String>,
    /// A picture file shown on a monitor under the listed lines.
    #[serde(default)]
    pub preview: Option<String>,
}

/// The preview's status line while the picture decodes, and when it cannot be shown.
fn loading() -> String {
    tr!("permit-preview-loading")
}

fn cannot_show() -> String {
    tr!("permit-preview-cannot-show")
}

/// The picture at `path` fitted inside [`PREVIEW_MAX`], None where the desktop would show none.
fn preview(path: &std::path::Path) -> Option<Canvas> {
    let file = std::fs::File::open(path).ok()?;
    crate::wallpaperpreview::preview(file, PREVIEW_MAX)
        .map_err(|why| log::info!("the Wallpaper prompt shows no preview: {why:?}"))
        .ok()
}

/// The decoded preview on the monitor, or when there is none, [`CANNOT_SHOW`]. Allow lights only
/// for a picture shown.
fn show_preview(form: &mut Form, picture: Option<Canvas>) {
    let status = match picture {
        Some(picture) => {
            if let Some(Control::Monitor(screen)) = form.item_mut("preview").map(|i| &mut i.control)
            {
                *screen = Screen::Picture(picture);
            }
            form.set_enabled("allow", true);
            Vec::new()
        }
        None => vec![cannot_show()],
    };
    form.set_lines("status", &status);
}

fn allow_enabled(form: &Form) -> bool {
    matches!(
        form.item("allow").map(|i| &i.control),
        Some(Control::Button { enabled: true, .. })
    )
}

/// The child's side; the argument after `--permit` names the kind.
pub fn run_dialog() {
    let kind = std::env::args()
        .skip_while(|a| a != "--permit")
        .nth(1)
        .and_then(|a| Kind::from_arg(&a))
        .unwrap_or(Kind::RemoteControl(Devices::Both));
    let Some(input) = dialog::read_input::<Input>() else {
        return;
    };
    let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
    let icon = dialog::icons().get(kind.icon(), dialog::ICON_PX);
    let forms = dialog::start_forms();
    let form = build_form(kind, &input, &TextRenderer::load(&forms.fonts), &forms);
    let size = client_size(&input);
    let mut p = prompt(kind, form, size, icon, input.parent, answer.clone());
    p.job = input.preview.map(|path| {
        dialog::Job::new(move || {
            let picture = preview(std::path::Path::new(&path));
            Box::new(move |form: &mut Form| show_preview(form, picture))
        })
    });
    repriseapp::run(Box::new(p)).unwrap_or_else(|e| e.exit());
    let given = *answer.lock().unwrap();
    match given.answer {
        Answer::Allow { remember } => {
            let remember = if remember { " remember" } else { "" };
            let clipboard = if given.clipboard { " clipboard" } else { "" };
            let prompts = if given.prompts { " prompts" } else { "" };
            println!("yes{remember}{clipboard}{prompts}");
        }
        Answer::Deny => println!("no"),
        Answer::Dismissed => {}
    }
}

/// How a prompt names the asking app: its display name cut to `WHO_CHARS`, or "A program"
/// for an unsandboxed client, which sends none.
pub fn who(app: &str) -> String {
    use reprisekit::text::first_graphemes;
    if app.is_empty() {
        tr!("permit-unknown-app")
    } else if first_graphemes(app, WHO_CHARS).len() < app.len() {
        format!("{}...", first_graphemes(app, WHO_CHARS - 3).trim_end())
    } else {
        app.to_string()
    }
}

/// The prompt line naming `who` in a client `w` wide, for text drawn with `text` at `forms`'
/// size. When the line does not fit, the name is cut to end in "..." so the request's own words
/// still show, and the whole line becomes its tip.
fn prompt_line(kind: Kind, who: &str, w: i32, text: &TextRenderer, forms: &Theme) -> Item {
    let whole = kind.prompt(who);
    let [line, _] = dialog::header(w, whole.clone(), String::new());
    let (room, px) = (forms.text.rect(line.rect).width, forms.fonts.size_px);
    let ink = |s: &str| text.ink_width(s, false, px);
    if ink(&whole) <= room {
        return line;
    }
    let mut name_room = room - ink(&kind.prompt(""));
    loop {
        let shown = kind.prompt(&text.ellipsize(who, name_room, false, px).text);
        let over = ink(&shown) - room;
        if over <= 0 || name_room <= 0 {
            let [line, _] = dialog::header(w, shown, String::new());
            return line.tip(whole);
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
        let list = Control::ListBox {
            list: ListBox::new(lines.collect(), None),
            icons: Vec::new(),
        };
        return vec![Item::new("items", at, list)];
    }
    let label = |(i, (id, line)): (usize, (&'static str, String))| {
        let line = reprisekit::text::escape_mnemonic(&line);
        Item::label_at(id, TEXT_X, ITEMS_Y + i as i32 * ITEM_H, w, &line)
    };
    (ITEM_IDS.into_iter().zip(lines).enumerate())
        .map(label)
        .collect()
}

fn list_h(input: &Input) -> i32 {
    match input.items.len() {
        n if n > MAX_ITEMS => LIST_H,
        n => n as i32 * ITEM_H,
    }
}

/// How far the rows under the prompt move down: the listed lines and the preview.
fn grown_h(input: &Input) -> i32 {
    list_h(input)
        + if input.preview.is_some() {
            PREVIEW_H
        } else {
            0
        }
}

/// How far the clipboard check box moves the rows under it down.
fn clipboard_h(input: &Input) -> i32 {
    if input.offer_clipboard { CHECK_H } else { 0 }
}

/// How far the prompts check box moves the rows under it down.
fn prompts_h(input: &Input) -> i32 {
    if input.offer_prompts { PROMPTS_H } else { 0 }
}

fn client_size(input: &Input) -> (i32, i32) {
    let checks = clipboard_h(input) + prompts_h(input);
    (CLIENT.0, CLIENT.1 + grown_h(input) + checks)
}

/// The dialog's controls: who is asking, the listed lines, the preview, what it gets, the
/// Remember check box when offered, Allow and Deny. Deny is the default button, so Enter never
/// grants by accident, and Remember starts off. A consent form ([`Form::set_consent`]): a bare
/// letter presses nothing. A preview starts black beside [`loading`], with Allow greyed until
/// [`show_preview`] shows the picture. The prompt line fits `text` at `forms`' size
/// ([`prompt_line`]).
fn build_form(kind: Kind, input: &Input, text: &TextRenderer, forms: &Theme) -> Form {
    let (w, _) = CLIENT;
    let dy = grown_h(input);
    let prompt = prompt_line(kind, &who(input.app.trim()), w, text, forms);
    let [_, mut note] = dialog::header(w, String::new(), kind.note());
    note.rect.y += dy;
    let mut items = vec![prompt];
    items.extend(listed(&input.items, w - TEXT_X - 11));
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
        items.push(Item::new(
            "clipboard",
            Rect::new(TEXT_X, REMEMBER_Y + dy, 13, 13),
            Control::Check {
                label: tr!("permit-share-clipboard"),
                checked: input.clipboard,
                enabled: true,
                mixed: None,
            },
        ));
    }
    let dy = dy + clipboard_h(input);
    if input.offer_prompts {
        let y = REMEMBER_Y + dy;
        items.push(Item::new(
            "prompts",
            Rect::new(TEXT_X, y, 13, 13),
            Control::Check {
                label: tr!("permit-answer-prompts"),
                checked: false,
                enabled: true,
                mixed: None,
            },
        ));
        let note = Control::Lines(vec![tr!("permit-answer-prompts-note")]);
        let at = Rect::new(TEXT_X, y + LINE_H + 2, w - TEXT_X - 11, PROMPTS_NOTE_H);
        let note = Item::new("prompts-note", at, note);
        items.push(note.under_check());
    }
    let dy = dy + prompts_h(input);
    if input.offer_remember {
        items.push(Item::new(
            "remember",
            Rect::new(TEXT_X, REMEMBER_Y + dy, 13, 13),
            Control::Check {
                label: tr!("remember-choice"),
                checked: input.remember,
                enabled: true,
                mixed: None,
            },
        ));
    }
    items.extend(dialog::buttons(
        w - 11,
        BUTTON_Y + dy,
        ("allow", &tr!("allow")),
        ("deny", &tr!("deny")),
    ));
    let mut f = Form::new(items);
    f.focus_id("deny");
    f.set_consent();
    if input.preview.is_some() {
        f.set_enabled("allow", false);
    }
    f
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
            if !allow_enabled(form) {
                return false;
            }
            *answer.lock().unwrap() = RemoteAnswer {
                answer: Answer::Allow {
                    remember: form.checked("remember").unwrap_or(false),
                },
                clipboard: form.checked("clipboard").unwrap_or(false),
                prompts: form.checked("prompts").unwrap_or(false),
            };
            true
        }),
        others: Vec::new(),
        on_change: None,
        job: None,
        fit: None,
        on_token: None,
        answered: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prompt_fits_its_text() {
        let input = Input {
            parent: None,
            app: "Chromium".into(),
            offer_remember: true,
            offer_clipboard: true,
            offer_prompts: true,
            items: vec!["Mute: Ctrl+M".into(), "Push to talk: Ctrl+Space".into()],
            ..Default::default()
        };
        for kind in Kind::ALL {
            let over =
                crate::dialog::overflows(|theme, text| build_form(kind, &input, text, theme));
            assert!(over.is_empty(), "{kind:?}:\n{}", over.join("\n"));
        }
        let previewed = Input {
            preview: Some("/proc/1/fd/9".into()),
            ..input
        };
        for status in [loading(), cannot_show()] {
            let over = crate::dialog::overflows(|theme, text| {
                let mut f = build_form(Kind::Wallpaper, &previewed, text, theme);
                if status == cannot_show() {
                    show_preview(&mut f, None);
                }
                f
            });
            assert!(over.is_empty(), "{status:?}:\n{}", over.join("\n"));
        }
    }

    #[test]
    fn permit_input_survives_the_pipe() {
        for parent in [Some("h1".to_string()), None] {
            let input = Input {
                parent,
                app: "Line\none".into(),
                asker: String::new(),
                offer_remember: true,
                remember: true,
                offer_clipboard: true,
                clipboard: true,
                offer_prompts: true,
                items: vec!["Mute: Ctrl+M".into()],
                preview: None,
            };
            let back: Input = toml::from_str(&toml::to_string(&input).unwrap()).unwrap();
            assert_eq!(back, input);
        }
    }

    /// [`build_form`] in the default theme.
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
            let input = Input {
                app: name.clone(),
                ..Default::default()
            };
            for kind in Kind::ALL {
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
                    assert_eq!(it.tip, Some(kind.prompt(&who(&name))), "{kind:?}: the tip");
                }
            }
        }
    }

    #[test]
    fn a_long_app_name_is_cut_to_forty_characters() {
        let name = "\u{1F468}\u{200D}\u{1F469}".repeat(50);
        let cut = who(&name);
        assert!(cut.ends_with("..."), "{cut:?} ends in ...");
        assert_eq!(
            reprisekit::text::first_graphemes(&cut, 40),
            cut,
            "40 characters"
        );
        assert!(cut.starts_with(reprisekit::text::first_graphemes(&name, 37)));
        assert_eq!(who("Chromium"), "Chromium", "a short name stays whole");
    }

    #[test]
    fn a_bare_letter_answers_no_permission_prompt() {
        use reprisekit::controls::form::{Event, Key};
        let input = Input {
            app: "Chromium".into(),
            offer_remember: true,
            ..Default::default()
        };
        for kind in Kind::ALL {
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
        use reprisekit::controls::form::{Event, Key};
        for kind in Kind::ALL {
            let mut f = built(kind, &Input::default());
            f.key(Key::Up);
            assert_eq!(f.key(Key::Enter), Event::Pressed("deny"), "{kind:?}");
            f.key(Key::Tab { back: true });
            assert_ne!(f.key(Key::Space), Event::Pressed("allow"), "{kind:?}");
        }
    }

    /// A Deskflow remote control prompt, Remember offered or not.
    fn deskflow(offer_remember: bool) -> Form {
        let input = Input {
            parent: None,
            app: "Deskflow".into(),
            offer_remember,
            ..Default::default()
        };
        built(Kind::RemoteControl(Devices::Both), &input)
    }

    #[test]
    fn a_preview_puts_a_monitor_under_the_file_name_and_moves_the_rows_under_it() {
        let input = Input {
            app: "Wallpapers".into(),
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
        assert_eq!(client_size(&input), (CLIENT.0, CLIENT.1 + dy));
        let bare = Input {
            preview: None,
            ..input
        };
        assert!(built(kind, &bare).item("preview").is_none());
        assert_eq!(client_size(&bare), (CLIENT.0, CLIENT.1 + ITEM_H));
    }

    #[test]
    fn deny_is_the_default_button() {
        let f = deskflow(false);
        let ids: Vec<&str> = ["prompt", "note", "allow", "deny"]
            .into_iter()
            .filter(|id| f.item(id).is_some())
            .collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(f.default_button(), f.index_of("deny"));
    }

    #[test]
    fn remember_is_offered_only_when_asked_and_starts_off() {
        assert_eq!(deskflow(false).checked("remember"), None);
        assert_eq!(deskflow(true).checked("remember"), Some(false));
    }

    #[test]
    fn a_stopped_grants_boxes_start_ticked() {
        let input = Input {
            remember: true,
            clipboard: true,
            ..sharing(true).0
        };
        let f = built(Kind::RemoteControl(Devices::Both), &input);
        let boxes = ["remember", "clipboard"].map(|id| f.checked(id));
        assert_eq!(boxes, [Some(true); 2]);
    }

    #[test]
    fn only_a_ticked_remember_comes_back_as_remember() {
        assert_eq!(Answer::parse("yes\n"), Answer::Allow { remember: false });
        assert_eq!(
            Answer::parse("yes remember\n"),
            Answer::Allow { remember: true }
        );
        assert_eq!(Answer::parse("no\n"), Answer::Deny);
        assert_eq!(Answer::parse(""), Answer::Dismissed);
        assert_eq!(Answer::parse("remember"), Answer::Dismissed);
    }

    #[test]
    fn only_the_deny_button_answers_deny() {
        let answer_to = |ev| {
            let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
            let kind = Kind::Shortcuts;
            let mut p = prompt(kind, deskflow(false), CLIENT, None, None, answer.clone());
            p.decide(ev);
            answer.lock().unwrap().answer
        };
        use reprisekit::controls::form::Event;
        assert_eq!(answer_to(Event::Pressed("deny")), Answer::Deny);
        assert_eq!(
            answer_to(Event::Pressed("allow")),
            Answer::Allow { remember: false }
        );
        assert_eq!(answer_to(Event::Cancel), Answer::Dismissed);
        assert_eq!(answer_to(Event::Default), Answer::Dismissed);
    }

    #[test]
    fn enter_and_space_close_the_prompt_unanswered_and_alt_d_denies() {
        use repriseapp::{App, Event, KeyInput, MAIN, Mods};
        use reprisekit::textedit::keysym;
        let answer_to = |sym: u32, ch: &str, mods: Mods| {
            let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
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
        let plain = Mods::default();
        let alt = Mods { alt: true, ..plain };
        let shift = Mods {
            shift: true,
            ..plain
        };
        for (sym, ch) in [
            (keysym::RETURN, "\r"),
            (keysym::KP_ENTER, "\r"),
            (u32::from(b' '), " "),
        ] {
            for mods in [plain, shift] {
                assert_eq!(answer_to(sym, ch, mods), Answer::Dismissed, "{sym:#x}");
            }
        }
        assert_eq!(answer_to(u32::from(b'd'), "d", alt), Answer::Deny);
        let allow = Answer::Allow { remember: false };
        assert_eq!(answer_to(u32::from(b'a'), "a", alt), allow);
    }

    #[test]
    fn a_press_after_the_prompt_answered_or_closed_changes_nothing() {
        use reprisekit::controls::form::Event;
        let answer_to = |events: [Event; 2]| {
            let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
            let kind = Kind::Shortcuts;
            let mut p = prompt(kind, deskflow(false), CLIENT, None, None, answer.clone());
            let [first, second] = events;
            assert!(p.decide(first).quit, "the first answer closes the prompt");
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
        assert_eq!(
            prompt(3),
            "Deskflow wants to control your keyboard and mouse."
        );
        assert_eq!(
            prompt(0),
            "Deskflow wants to control your keyboard and mouse."
        );
    }

    #[test]
    fn every_kind_survives_the_child_argument() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_arg(k.arg()), Some(k));
        }
    }

    /// Two shortcuts to list, as the GlobalShortcuts backend sends them.
    fn two_shortcuts() -> Input {
        Input {
            parent: None,
            app: "Taltos".into(),
            items: vec!["Pause: Hold to talk".into(), "Mute (no key)".into()],
            ..Default::default()
        }
    }

    #[test]
    fn a_shortcuts_prompt_lists_each_shortcut_and_grows_to_fit() {
        let input = two_shortcuts();
        let f = built(Kind::Shortcuts, &input);
        assert_eq!(client_size(&input), (391, 131 + 2 * ITEM_H));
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
            app: "Taltos".into(),
            items: (0..n).map(|i| format!("s{i}: F{i}")).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_long_list_holds_every_line_and_a_reader_hears_each() {
        use reprisekit::access::{Tree, accesskit::Role};
        let input = listing(10);
        let f = built(Kind::Shortcuts, &input);
        let Some(Control::ListBox { list, .. }) = f.item("items").map(|i| &i.control) else {
            panic!("ten lines are a list box");
        };
        assert_eq!(list.items, input.items);
        assert_eq!(f.focus(), f.index_of("deny"), "Deny has the first focus");
        let mut tree = Tree::window("T", client_size(&input));
        let text = TextRenderer::load(&reprisekit::theme::FontConfig::default());
        repriseapp::oneshot::access_form(&f, &mut tree, &text, 11);
        for line in &input.items {
            assert!(tree.find(Role::ListBoxOption, line).is_some(), "{line:?}");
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
        let past = client_size(&input).1 - f.item("deny").unwrap().rect.y;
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
        let mut p = prompt(kind, f, client_size(input), None, None, answer.clone());
        let armed = std::time::Instant::now().checked_sub(reprisekit::controls::form::CONSENT_ARM);
        p.form.consent_focused(armed.unwrap());
        p
    }

    #[test]
    fn a_double_click_on_a_listed_line_answers_nothing() {
        use repriseapp::{App, Event, MAIN, PointerInput};
        let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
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
        assert!(!p.answered, "the prompt stays open");
    }

    #[test]
    fn the_shortcuts_prompt_says_a_deny_is_kept_and_where_to_change_it() {
        assert_eq!(
            Kind::Shortcuts.prompt("Taltos"),
            "Taltos wants keyboard shortcuts in every program."
        );
        assert_eq!(
            Kind::Shortcuts.note(),
            "Deny is kept. Change it on Settings' Shortcuts page."
        );
        assert_eq!(
            Kind::HostShortcuts.note(),
            "Change the keys on Reprise Settings' Shortcuts page."
        );
    }

    /// Every kind's prompt, for an app that sends no name, and note fit the
    /// text column on one line in each UI face installed.
    #[test]
    fn every_prompt_and_note_fit_the_text_column() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::FontConfig;
        let column = CLIENT.0 - TEXT_X - 11;
        for face in ["Tahoma", "DejaVu Sans"] {
            let cfg = FontConfig {
                family: vec![face.into()],
                ..FontConfig::default()
            };
            let text = TextRenderer::load(&cfg);
            if !text.has_face(face) {
                continue;
            }
            for kind in Kind::ALL {
                for line in [kind.prompt(&who("")), kind.note()] {
                    let w = text.measure(&line, false, 11);
                    assert!(
                        w <= column,
                        "{line:?} is {w} px in {face}, the column {column} px"
                    );
                }
            }
        }
    }

    /// The Shortcuts prompt drawn with two shortcuts: each listed line
    /// inked under the prompt, the note under the list, and the buttons
    /// two rows lower than in a bare prompt.
    #[test]
    fn shortcuts_prompt_pixels() {
        use reprisekit::classic::widgets::BUTTON_H;
        use reprisekit::controls::form;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme::default();
        let cs = &theme.colors;
        let px = theme.fonts.size_px;
        let text = TextRenderer::load(&FontConfig::default());
        let input = two_shortcuts();
        let f = built(Kind::Shortcuts, &input);
        let (w, h) = client_size(&input);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), cs.button_face);
        form::draw(&mut c, &text, &theme.paint(), &f, true, px);
        let inked = |y0: i32| {
            (y0..y0 + LINE_H)
                .any(|y| (TEXT_X..TEXT_X + 60).any(|x| c.get(x, y) == cs.button_text.argb()))
        };
        assert!(inked(12), "prompt inked on the row from y 12");
        assert!(inked(33), "first shortcut inked on the row from y 33");
        assert!(inked(49), "second shortcut inked on the row from y 49");
        assert!(inked(70), "note inked on the row from y 70");
        let y = BUTTON_Y + 2 * ITEM_H;
        assert_eq!(y, 129, "buttons two rows down, at y 129");
        assert_eq!(
            c.get(230, y + BUTTON_H - 2),
            cs.button_shadow.argb(),
            "Allow's inner shadow on its bottom row at y {}",
            y + BUTTON_H - 2
        );
        assert_eq!(
            c.get(230, y),
            cs.button_hilight.argb(),
            "Allow's raised edge at y 129"
        );
    }

    /// A Deskflow remote control prompt offering "Share the clipboard", Remember offered or not.
    fn sharing(offer_remember: bool) -> (Input, Form) {
        let input = Input {
            app: "Deskflow".into(),
            offer_remember,
            offer_clipboard: true,
            ..Default::default()
        };
        let f = built(Kind::RemoteControl(Devices::Both), &input);
        (input, f)
    }

    #[test]
    fn the_clipboard_box_starts_off_above_remember_and_pushes_the_buttons_down() {
        assert_eq!(
            deskflow(true).checked("clipboard"),
            None,
            "offered only when asked"
        );
        let (input, f) = sharing(true);
        assert_eq!(f.checked("clipboard"), Some(false));
        let y = |id| f.item(id).unwrap().rect.y;
        assert_eq!(y("clipboard"), REMEMBER_Y);
        assert_eq!(y("remember"), REMEMBER_Y + CHECK_H);
        assert_eq!(y("allow"), BUTTON_Y + CHECK_H);
        assert_eq!(client_size(&input), (CLIENT.0, CLIENT.1 + CHECK_H));
    }

    #[test]
    fn the_prompts_box_starts_off_with_its_risk_under_it_and_above_remember() {
        assert_eq!(
            sharing(true).1.checked("prompts"),
            None,
            "only when offered"
        );
        let input = Input {
            offer_prompts: true,
            remember: true,
            clipboard: true,
            ..sharing(true).0
        };
        let f = built(Kind::RemoteControl(Devices::Both), &input);
        assert_eq!(f.checked("prompts"), Some(false), "off beside ticked ones");
        let y = |id| f.item(id).unwrap().rect.y;
        let rows = ["clipboard", "prompts", "prompts-note", "remember", "allow"].map(y);
        assert!(rows.is_sorted_by(|a, b| a < b), "{rows:?}");
        let Control::Lines(note) = &f.item("prompts-note").unwrap().control else {
            panic!("the note is lines");
        };
        assert!(note[0].contains("share your screen"), "{note:?}");
        assert_eq!(client_size(&input).1, CLIENT.1 + CHECK_H + PROMPTS_H);
    }

    #[test]
    fn only_an_allow_with_the_box_ticked_lets_it_answer_prompts() {
        use reprisekit::controls::form::Event;
        let answer_to = |tick: bool, ev| {
            let input = Input {
                offer_prompts: true,
                ..sharing(true).0
            };
            let kind = Kind::RemoteControl(Devices::Both);
            let mut f = built(kind, &input);
            f.set_check("prompts", tick);
            let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
            let mut p = prompt(kind, f, CLIENT, None, None, answer.clone());
            p.decide(ev);
            answer.lock().unwrap().prompts
        };
        assert!(answer_to(true, Event::Pressed("allow")));
        assert!(!answer_to(false, Event::Pressed("allow")));
        assert!(!answer_to(true, Event::Pressed("deny")));
        for (line, want) in [
            ("yes prompts", true),
            ("yes remember clipboard prompts\n", true),
            ("yes remember clipboard", false),
            ("no prompts", false),
            ("prompts", false),
        ] {
            assert_eq!(RemoteAnswer::parse(line).prompts, want, "{line:?}");
        }
    }

    #[test]
    fn remote_control_and_input_capture_prompts_are_told_apart_from_permissions() {
        for kind in Kind::ALL {
            let app = || "org.example.Desk".to_string();
            let control = matches!(kind, Kind::RemoteControl(_) | Kind::InputCapture(_));
            let want = if control {
                Asks::Control(app())
            } else {
                Asks::Permission(app())
            };
            assert_eq!(asks(kind, app()), want, "{kind:?}");
        }
    }

    #[test]
    fn allow_answers_the_clipboard_only_when_ticked() {
        use reprisekit::controls::form::Event;
        let answer_to = |tick: bool| {
            let (_, mut f) = sharing(false);
            if tick {
                f.set_check("clipboard", true);
            }
            let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
            let kind = Kind::RemoteControl(Devices::Both);
            let mut p = prompt(kind, f, CLIENT, None, None, answer.clone());
            p.decide(Event::Pressed("allow"));
            *answer.lock().unwrap()
        };
        let allow = Answer::Allow { remember: false };
        assert_eq!(
            answer_to(false),
            RemoteAnswer {
                answer: allow,
                clipboard: false,
                prompts: false,
            }
        );
        assert_eq!(
            answer_to(true),
            RemoteAnswer {
                answer: allow,
                clipboard: true,
                prompts: false,
            }
        );
    }

    #[test]
    fn only_an_allow_carries_the_clipboard_back() {
        let parse = RemoteAnswer::parse;
        let allow = |remember| Answer::Allow { remember };
        assert_eq!(
            parse("yes remember clipboard\n"),
            RemoteAnswer {
                answer: allow(true),
                clipboard: true,
                prompts: false,
            }
        );
        assert_eq!(
            parse("yes clipboard"),
            RemoteAnswer {
                answer: allow(false),
                clipboard: true,
                prompts: false,
            }
        );
        assert_eq!(
            parse("yes"),
            RemoteAnswer {
                answer: allow(false),
                clipboard: false,
                prompts: false,
            }
        );
        assert_eq!(parse("no clipboard"), RemoteAnswer::DISMISSED);
        assert_eq!(parse("clipboard"), RemoteAnswer::DISMISSED);
        assert_eq!(parse("yes share"), RemoteAnswer::DISMISSED);
    }

    #[test]
    fn remote_prompt_with_clipboard_pixels() {
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        use reprisekit::text::TextRenderer;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                let theme = reprisekit::interfaces::theme_for(i).with_form_text(pct);
                let text = TextRenderer::load(&theme.fonts);
                for remember in [false, true] {
                    let (input, f) = sharing(remember);
                    let (w, h) = theme.text.size(client_size(&input));
                    let mut c = Canvas::new(w as u32, h as u32);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
                    let hash = reprisekit::pins::fnv(&c);
                    got.push((format!("{}-{pct}-remember-{remember}", i.as_str()), hash));
                }
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/remote_prompt.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// The remote control prompt with every check box, in each look, at 100% and 200% text and at
    /// scale 1 and 2.
    #[test]
    fn remote_prompt_with_prompts_pixels() {
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for (pct, scale) in [(100, 1), (200, 1), (100, 2)] {
                let theme =
                    (reprisekit::interfaces::theme_for(i).with_form_text(pct)).scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let input = Input {
                    offer_prompts: true,
                    ..sharing(true).0
                };
                let f = build_form(Kind::RemoteControl(Devices::Both), &input, &text, &theme);
                let (w, h) = theme.text.size(client_size(&input));
                let mut c = Canvas::new((w * scale) as u32, (h * scale) as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
                let hash = reprisekit::pins::fnv(&c);
                got.push((format!("{}-{pct}-x{scale}", i.as_str()), hash));
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/remote_prompt_prompts.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// A Wallpaper prompt with a preview, Remember offered.
    fn wallpaper() -> (Input, Form) {
        let input = Input {
            app: "Wallpapers".into(),
            offer_remember: true,
            items: vec!["dunes.jxl".into()],
            preview: Some("/proc/1/fd/9".into()),
            ..Default::default()
        };
        let f = built(Kind::Wallpaper, &input);
        (input, f)
    }

    /// A Usb prompt for two devices, Remember offered or not.
    fn usb(offer_remember: bool) -> Input {
        Input {
            app: "Flasher".into(),
            offer_remember,
            items: vec![
                "SanDisk Corp. Cruzer Blade (0781:5567)".into(),
                "Unnamed USB device".into(),
            ],
            ..Default::default()
        }
    }

    /// The Usb prompt for two devices, with and without Remember, in each interface at 100% and
    /// 150% text.
    #[test]
    fn usb_prompt_pixels() {
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                let theme = reprisekit::interfaces::theme_for(i).with_form_text(pct);
                let text = TextRenderer::load(&theme.fonts);
                for remember in [false, true] {
                    let input = usb(remember);
                    let f = build_form(Kind::Usb, &input, &text, &theme);
                    let (w, h) = theme.text.size(client_size(&input));
                    let mut c = Canvas::new(w as u32, h as u32);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
                    let hash = reprisekit::pins::fnv(&c);
                    got.push((format!("{}-{pct}-remember-{remember}", i.as_str()), hash));
                }
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/usb_prompt.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// What pressing Allow on `f` answers.
    fn allow_answers(f: Form) -> Answer {
        let answer = Arc::new(Mutex::new(RemoteAnswer::DISMISSED));
        let mut p = prompt(Kind::Wallpaper, f, CLIENT, None, None, answer.clone());
        p.decide(reprisekit::controls::form::Event::Pressed("allow"));
        answer.lock().unwrap().answer
    }

    fn status(f: &Form) -> Vec<String> {
        match &f.item("status").unwrap().control {
            Control::Lines(l) => l.clone(),
            other => panic!("the status is lines, not {other:?}"),
        }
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
        use reprisekit::controls::form::{Event, Key};
        let (_, mut f) = wallpaper();
        assert!(!allow_enabled(&f));
        assert_eq!(status(&f), [loading()]);
        assert_ne!(f.key(Key::Access('a')), Event::Pressed("allow"));
        assert_eq!(allow_answers(f.clone()), Answer::Dismissed);
        show_preview(&mut f, Some(picture()));
        assert!(allow_enabled(&f));
        assert!(status(&f).is_empty());
        assert_eq!(
            f.item("preview").unwrap().control,
            Control::Monitor(Screen::Picture(picture()))
        );
        assert_eq!(f.key(Key::Access('a')), Event::Pressed("allow"));
        assert_eq!(allow_answers(f), Answer::Allow { remember: false });
    }

    #[test]
    fn a_picture_that_cannot_be_previewed_cannot_be_allowed() {
        use reprisekit::controls::form::{Event, Key};
        let (_, mut f) = wallpaper();
        show_preview(&mut f, None);
        assert!(!allow_enabled(&f));
        assert_eq!(status(&f), [cannot_show()]);
        assert_eq!(
            f.item("preview").unwrap().control,
            Control::Monitor(Screen::Black)
        );
        assert_ne!(f.key(Key::Access('a')), Event::Pressed("allow"));
        assert_eq!(allow_answers(f), Answer::Dismissed);
    }

    #[test]
    fn a_prompt_without_a_preview_allows_at_once() {
        let input = Input {
            app: "Wallpapers".into(),
            ..Default::default()
        };
        let f = built(Kind::Wallpaper, &input);
        assert!(allow_enabled(&f) && f.item("status").is_none());
        assert_eq!(allow_answers(f), Answer::Allow { remember: false });
    }

    /// The Wallpaper prompt loading its preview, showing it and unable to show it, in each
    /// interface at 100% and 150% text.
    #[test]
    fn wallpaper_prompt_pixels() {
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        use reprisekit::text::TextRenderer;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150] {
                let theme = reprisekit::interfaces::theme_for(i).with_form_text(pct);
                let text = TextRenderer::load(&theme.fonts);
                for state in ["loading", "shown", "cannot-show"] {
                    let (input, mut f) = wallpaper();
                    match state {
                        "shown" => show_preview(&mut f, Some(picture())),
                        "cannot-show" => show_preview(&mut f, None),
                        _ => {}
                    }
                    let (w, h) = theme.text.size(client_size(&input));
                    let mut c = Canvas::new(w as u32, h as u32);
                    c.fill_rect(c.bounds(), theme.colors.button_face);
                    form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
                    let hash = reprisekit::pins::fnv(&c);
                    got.push((format!("{}-{pct}-{state}", i.as_str()), hash));
                }
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/wallpaper_prompt.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// Writes target/permit-wallpaper-<state>.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_wallpaper() {
        use reprisekit::controls::form;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        for state in ["loading", "shown", "cannot-show"] {
            let (input, mut f) = wallpaper();
            match state {
                "shown" => show_preview(&mut f, Some(picture())),
                "cannot-show" => show_preview(&mut f, None),
                _ => {}
            }
            let (w, h) = client_size(&input);
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
            reprisekit::raster::write_preview(&c, &format!("permit-wallpaper-{state}.png"));
        }
    }

    /// Writes target/permit-remote-clipboard.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_remote_clipboard() {
        use reprisekit::controls::form;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let (input, f) = sharing(true);
        let (w, h) = client_size(&input);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
        reprisekit::raster::write_preview(&c, "permit-remote-clipboard.png");
    }

    /// Writes target/permit-remote-prompts.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_remote_prompts() {
        use reprisekit::controls::form;
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let input = Input {
            offer_prompts: true,
            ..sharing(true).0
        };
        let f = build_form(Kind::RemoteControl(Devices::Both), &input, &text, &theme);
        let (w, h) = client_size(&input);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
        reprisekit::raster::write_preview(&c, "permit-remote-prompts.png");
    }

    /// Writes target/permit-shortcuts.png for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_shortcuts() {
        use reprisekit::controls::form;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let input = Input {
            offer_remember: true,
            items: (0..8)
                .map(|i| format!("Ctrl+Alt+F{i}: Shortcut {i}"))
                .collect(),
            ..two_shortcuts()
        };
        let f = built(Kind::Shortcuts, &input);
        let (w, h) = client_size(&input);
        let mut c = Canvas::new(w as u32, h as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &f, true, theme.fonts.size_px);
        reprisekit::raster::write_preview(&c, "permit-shortcuts.png");
    }

    fn store(perms: &[&str]) -> impl FnOnce() -> zbus::Result<Option<Vec<String>>> {
        let perms = perms.iter().map(|p| p.to_string()).collect();
        move || Ok(Some(perms))
    }

    #[test]
    fn a_stored_yes_skips_the_prompt() {
        assert_eq!(
            consent("org.deskflow.deskflow", &[], store(&["yes"])),
            Consent::Remembered
        );
    }

    #[test]
    fn a_stored_yes_skips_the_prompt_only_for_what_it_granted() {
        let app = "org.deskflow.deskflow";
        let ask = Consent::Ask {
            offer_remember: true,
        };
        let both = ["keyboard", "pointer"];
        assert_eq!(
            consent(app, &["pointer"], store(&["yes", "pointer"])),
            Consent::Remembered
        );
        assert_eq!(
            consent(app, &["pointer"], store(&["yes", "keyboard", "pointer"])),
            Consent::Remembered
        );
        assert_eq!(
            consent(app, &both, store(&["yes", "pointer"])),
            ask,
            "a wider ask"
        );
        assert_eq!(consent(app, &["keyboard"], store(&["yes", "pointer"])), ask);
        assert_eq!(
            consent(app, &["pointer"], store(&["yes"])),
            ask,
            "a bare yes grants no device"
        );
        assert_eq!(consent(app, &["pointer"], store(&["no", "pointer"])), ask);
    }

    #[test]
    fn a_host_program_s_remembered_allow_does_not_cover_a_sandbox_with_its_id() {
        let app = "org.deskflow.deskflow";
        let ask = Consent::Ask {
            offer_remember: true,
        };
        let sandboxed = held_for(&["pointer"], true);
        assert_eq!(consent(app, &sandboxed, store(&["yes", "pointer"])), ask);
        assert_eq!(
            consent(app, &sandboxed, store(&["yes", "pointer", "sandboxed"])),
            Consent::Remembered,
            "the sandbox's own Allow"
        );
        assert_eq!(
            consent(
                app,
                &held_for(&["pointer"], false),
                store(&["yes", "pointer"])
            ),
            Consent::Remembered
        );
    }

    #[test]
    fn no_stored_yes_asks_with_remember() {
        let ask = Consent::Ask {
            offer_remember: true,
        };
        assert_eq!(consent("org.deskflow.deskflow", &[], || Ok(None)), ask);
        assert_eq!(consent("org.deskflow.deskflow", &[], store(&["no"])), ask);
        assert_eq!(consent("org.deskflow.deskflow", &[], store(&["ask"])), ask);
        assert_eq!(consent("org.deskflow.deskflow", &[], store(&[])), ask);
    }

    #[test]
    fn an_empty_app_id_asks_without_remember_and_without_a_lookup() {
        let lookup = || -> zbus::Result<Option<Vec<String>>> { panic!("looked up") };
        assert_eq!(
            consent("", &[], lookup),
            Consent::Ask {
                offer_remember: false
            }
        );
    }

    #[test]
    fn an_unreachable_store_asks_without_remember() {
        let lookup = || Err(zbus::Error::Failure("no store".into()));
        assert_eq!(
            consent("org.deskflow.deskflow", &[], lookup),
            Consent::Ask {
                offer_remember: false
            }
        );
    }
}
