//! `org.freedesktop.impl.portal.AppChooser`: the Open With chooser over the caller's programs, run
//! as our own child (see `appchoose`). Its stdin stays open, so `UpdateChoices` refills a dialog
//! that is already up (`dialog::run_live`).

use crate::dialog;
use reprisefs::apps::{AppEntry, DesktopId};
use reprisefs::dropdata::{file_uri_path, uri_host};
use reprisekit::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use zbus::{ObjectPath, OwnedVariant, Variant};

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Input {
    pub parent: Option<String>,
    pub file: String,
    /// The target is a URI other than `file:`: the chooser's heading calls it a link.
    pub link: bool,
    /// The host a link names ([`uri_host`]), else empty.
    pub host: String,
    pub content_type: Option<String>,
    /// Desktop-file ids, without `.desktop` or with it, as the caller sent them.
    pub choices: Vec<String>,
    pub last_choice: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Update {
    pub choices: Vec<String>,
}

/// What the chooser answers. A killed or failed child reads as the default: nothing picked.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub choice: Option<String>,
    /// The activation token asked for on the pick itself.
    pub token: Option<String>,
}

pub struct AppChooser {
    live: Arc<Mutex<HashMap<String, Sender<String>>>>,
    frontend: crate::Frontend,
    link: crate::inputlink::Link,
}

impl AppChooser {
    pub fn new(frontend: crate::Frontend, link: crate::inputlink::Link) -> Self {
        AppChooser { live: Arc::default(), frontend, link }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.AppChooser")]
impl AppChooser {
    #[allow(clippy::too_many_arguments)]
    async fn choose_application(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        app_id: String,
        parent_window: String,
        mut choices: Vec<String>,
        options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let asker = self.frontend.check(&hdr).await?;
        if choices.is_empty() {
            let mime = crate::text(&options, "content_type");
            let (apps, default) = crate::appchoose::installed(mime.as_deref());
            add_own(&mut choices, &apps, mime.as_deref(), default.as_ref());
            let path = crate::text(&options, "uri").and_then(|u| file_uri_path(&u));
            if let Some((mime, path)) = mime.zip(path) {
                let (listed, token) = (choices.clone(), crate::text(&options, "activation_token"));
                let open = move || open_in_sole(&listed, &apps, &mime, &path, token.as_deref());
                if blocking::unblock(open).await {
                    log::info!("AppChooser for {app_id:?}: opened in {choices:?}");
                    return Ok((crate::RESPONSE_OK, HashMap::new()));
                }
            }
        }
        if choices.is_empty() {
            log::info!("AppChooser for {app_id:?}: no choices");
            let Some((path, input)) = no_program(&options, reprisefs::wine::entry) else {
                return Ok((crate::RESPONSE_OTHER, HashMap::new()));
            };
            let appimage = path.clone().filter(|_| is_appimage(&options));
            let owner = (&self.link, parent_window.as_str());
            let (pick, token) = crate::with_owned_request(
                server,
                &handle,
                &asker,
                &app_id,
                owner,
                crate::OnLeave::Stay,
                move |parent, cancel| {
                    let mut input = crate::access::Input { parent, ..input };
                    if let Some(file) = appimage {
                        input = offering(&file, input);
                    }
                    let out = crate::access::ask(&input, None, cancel);
                    (Pick::of(&out), out.token)
                },
            )
            .await?;
            if let Some((flag, path)) = pick.flag().zip(path) {
                start_explorer(flag, &path, token.as_deref());
            }
            return Ok((crate::RESPONSE_CANCELLED, HashMap::new()));
        }
        let mut input = Input::from_call(None, choices, &options);
        let token = crate::text(&options, "activation_token");
        let (tx, rx) = mpsc::channel();
        let key = handle.to_string();
        self.live.lock().unwrap().insert(key.clone(), tx);
        let owner = (&self.link, parent_window.as_str());
        let out = crate::with_owned_request(
            server,
            &handle,
            &asker,
            &app_id,
            owner,
            crate::OnLeave::Stay,
            move |parent, cancel| {
                input.parent = parent;
                ask(&input, rx, cancel)
            },
        )
        .await;
        self.live.lock().unwrap().remove(&key);
        let out = out?;
        log::info!("AppChooser for {app_id:?}: {:?}", out.choice);
        Ok(reply(&out, token))
    }

    async fn update_choices(
        &self,
        handle: ObjectPath<'_>,
        choices: Vec<String>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let Some(tx) = self.live.lock().unwrap().get(handle.as_str()).cloned() else {
            log::info!("UpdateChoices for {handle}: no chooser up");
            return Ok(());
        };
        let _ = tx.send(toml::to_string(&Update { choices }).expect("strings, numbers and lists"));
        Ok(())
    }
}

impl Input {
    /// The chooser for one `ChooseApplication` call. `modal` defaults to
    /// true; a `uri` with a scheme other than `file` is a link, shown whole; the file line of any
    /// other is `filename`, else the URI's name (`uri_name`), else empty.
    fn from_call(
        parent: Option<String>,
        choices: Vec<String>,
        options: &HashMap<String, Variant<'_>>,
    ) -> Input {
        let string = |k: &str| crate::text(options, k).filter(|s| !s.is_empty());
        let uri = string("uri");
        let link = (uri.as_deref().and_then(|u| u.split_once(':')))
            .is_some_and(|(scheme, _)| !scheme.eq_ignore_ascii_case("file"));
        let file = match uri.as_deref() {
            Some(uri) if link => middle_cut(&reprisekit::text::shown_exact(uri)),
            uri => (string("filename")).or_else(|| uri.map(uri_name)).unwrap_or_default(),
        };
        let host = (uri.as_deref().filter(|_| link))
            .and_then(uri_host)
            .map_or_else(String::new, |h| reprisekit::text::shown_exact(&h));
        Input {
            parent,
            host,
            file,
            link,
            content_type: string("content_type"),
            choices,
            last_choice: string("last_choice"),
        }
    }
}

/// Adds Reprise's own programs that open `content_type`, its `default` also when Start does not
/// show it: the portal asks GIO, which does not read [`reprisefs::apps::OWN_TYPES_KEY`].
pub fn add_own(
    choices: &mut Vec<String>,
    apps: &[AppEntry],
    content_type: Option<&str>,
    default: Option<&DesktopId>,
) {
    let Some(mime) = content_type else {
        return;
    };
    let declared = reprisefs::apps::declares(apps, mime);
    for id in declared.iter().map(|&i| &apps[i].id).chain(default) {
        let known = choices.iter().any(|c| DesktopId::named(c).as_ref() == Some(id));
        if id.stem().starts_with("reprise-") && !known {
            choices.push(id.stem().to_string());
        }
    }
}

/// Reprise's program that needs no box, as the portal starts a type's only program with none.
/// None with a pick `kept` in the portal's store, which can say to ask each time.
fn sole<'a>(
    choices: &[String],
    apps: &'a [AppEntry],
    kept: zbus::Result<Vec<(String, Vec<String>)>>,
) -> Option<&'a AppEntry> {
    let ([only], true) = (choices, kept.is_ok_and(|k| k.is_empty())) else {
        return None;
    };
    let id = DesktopId::named(only).filter(|id| reprisefs::apps::maker(id).is_some())?;
    apps.iter().find(|a| a.id == id)
}

/// Whether the file at `path` was opened in its [`sole`] program. The portal does not start it, as
/// it would count that as the person's pick and stay with it when another program comes. Blocking.
fn open_in_sole(
    choices: &[String],
    apps: &[AppEntry],
    mime: &str,
    path: &Path,
    token: Option<&str>,
) -> bool {
    let kept = reprisebus::permissions::answers("desktop-used-apps", mime);
    let Some(app) = sole(choices, apps, kept) else {
        return false;
    };
    let terminal = repriseconf::current().terminal.clone();
    let started = (reprisefs::props::open_file(path, app, &terminal).map_err(|e| e.to_string()))
        .and_then(|open| {
            crate::email::start(&open.argv, &app.id.app_id(), token).map_err(|e| e.to_string())
        });
    started.inspect_err(|e| log::warn!("{} {}: {e}", app.id, path.display())).is_ok()
}

/// The file, None for a link, is what the buttons act on. The portal never starts it, not for Run
/// ([`offering`]) either: Explorer asks before it runs one ([`reprisefs::wine::entry`]).
fn no_program(
    options: &HashMap<String, Variant<'_>>,
    wine: impl FnOnce() -> Option<reprisefs::apps::AppEntry>,
) -> Option<(Option<PathBuf>, crate::access::Input)> {
    let input = Input::from_call(None, Vec::new(), options);
    let Some(Variant::Str(uri)) = options.get("uri") else {
        return None;
    };
    if input.link {
        return Some((None, no_program_for_link(uri, &input)));
    }
    let path = file_uri_path(uri)?;
    let runs = is_appimage(options)
        || (input.content_type.as_deref())
            .is_some_and(|t| wine().is_some_and(|w| reprisefs::wine::runs(&w, t)));
    let name = shown_name(&uri_name(uri));
    let ask = crate::access::Input {
        modal: true,
        title: tr!("noprogram-title"),
        subtitle: tr!("noprogram-prompt", file = name.as_str()),
        body: match runs {
            true => tr!("noprogram-runs"),
            false => tr!("noprogram-body"),
        },
        icon: Some("dialog-information".into()),
        grant_label: Some(tr!("noprogram-show")),
        deny_label: Some(tr!("noprogram-close")),
        opens: true,
        ..Default::default()
    };
    Some((Some(path), ask))
}

fn no_program_for_link(uri: &str, input: &Input) -> crate::access::Input {
    let scheme = uri.split(':').next().unwrap_or_default().to_ascii_lowercase();
    let link = input.file.as_str();
    crate::access::Input {
        modal: true,
        title: tr!("noprogram-link-title"),
        subtitle: tr!("noprogram-link-prompt", scheme = shown_name(&scheme)),
        body: match input.host.as_str() {
            "" => tr!("noprogram-link-body", link = link),
            host => tr!("noprogram-web-link-body", link = link, host = host),
        },
        icon: Some("dialog-information".into()),
        deny_label: Some(tr!("noprogram-close")),
        tells: true,
        ..Default::default()
    }
}

/// The longest file name the box shows whole.
const NAME_CHARS: usize = 60;
/// How much of a longer one's end it shows, the extension with it.
const NAME_END: usize = 20;

/// File name `name` as the box shows it: one line without control or format characters, a long
/// one cut in its middle.
fn shown_name(name: &str) -> String {
    let name = reprisefs::names::shown_line(name, usize::MAX);
    let n = name.chars().count();
    if n <= NAME_CHARS {
        return name;
    }
    let start = name.chars().take(NAME_CHARS - NAME_END - 1);
    let end = name.chars().skip(n - NAME_END);
    start.chain(['\u{2026}']).chain(end).collect()
}

fn is_appimage(options: &HashMap<String, Variant<'_>>) -> bool {
    matches!(options.get("content_type"), Some(Variant::Str(t)) if t.contains("appimage"))
}

/// The box `input` about an AppImage with Run and Add to Start Menu, where it is this user's
/// ([`reprisefs::appimage::is_own_image`]). One the document portal exports keeps the box as it is:
/// its path ends with the grant. Reads the file at `path`.
fn offering(path: &Path, input: crate::access::Input) -> crate::access::Input {
    let exported = path.starts_with(reprisefs::dropdata::document_root());
    if exported || !reprisefs::appimage::is_own_image(path) {
        return input;
    }
    crate::access::Input {
        body: tr!("noprogram-appimage"),
        more: vec![tr!("noprogram-run"), tr!("noprogram-add")],
        ..input
    }
}

/// What the box's buttons do with its file; closing it, or losing it, does nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pick {
    #[default]
    Nothing,
    Show,
    Run,
    Add,
}

impl Pick {
    fn of(out: &crate::access::Output) -> Pick {
        match (out.granted, out.more) {
            (true, _) => Pick::Show,
            (false, Some(0)) => Pick::Run,
            (false, Some(1)) => Pick::Add,
            (false, _) => Pick::Nothing,
        }
    }

    /// The Explorer option that does it.
    fn flag(self) -> Option<&'static str> {
        match self {
            Pick::Nothing => None,
            Pick::Show => Some("--select"),
            Pick::Run => Some(reprisefs::appimage::RUN_FLAG),
            Pick::Add => Some(reprisefs::appimage::ADD_FLAG),
        }
    }
}

fn start_explorer(flag: &str, path: &Path, token: Option<&str>) {
    let argv = ["reprise-explorer".into(), flag.into(), path.into()];
    let app = reprisefs::apps::AppId::new("reprise-explorer").expect("a plain id");
    if let Err(e) = crate::email::start(&argv, &app, token) {
        log::warn!("reprise-explorer {flag} {}: {e}", path.display());
    }
}

/// The most characters a link shows; a longer one loses its middle.
const LINK_CHARS: usize = 240;
/// Of those, how many of its end.
const LINK_END: usize = 80;

pub(crate) fn middle_cut(link: &str) -> String {
    reprisekit::elide::cut_middle(link, LINK_CHARS, LINK_END).into()
}

/// The file line for a URI: its path's last segment, unescaped, without the query or fragment;
/// empty when the path names nothing ("file:///", "https://host/").
fn uri_name(uri: &str) -> String {
    let uri = uri.split(['?', '#']).next().unwrap_or_default();
    // Past "scheme://authority" only the path is left.
    let path = match uri.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |i| &rest[i..]),
        None => uri.split_once(':').map_or(uri, |(_, p)| p),
    };
    let last = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    String::from_utf8_lossy(&reprisefs::trash::percent_decode(last)).into_owned()
}

fn ask(input: &Input, updates: mpsc::Receiver<String>, cancel: Arc<AtomicBool>) -> Output {
    dialog::run_live(&["--appchoose"], input, updates, &cancel).unwrap_or_default()
}

/// The D-Bus answer: 0 with `choice` when a program was picked, 1 otherwise. The pick's own
/// activation token goes with it, so the program picked opens in front though the caller sent
/// none; without one, the caller's (`token`) does.
fn reply(out: &Output, token: Option<String>) -> (u32, HashMap<String, OwnedVariant>) {
    let Some(choice) = &out.choice else {
        return (crate::RESPONSE_CANCELLED, HashMap::new());
    };
    let mut r = HashMap::new();
    r.insert("choice".to_string(), crate::owned(choice));
    if let Some(t) = out.token.clone().or(token) {
        r.insert("activation_token".to_string(), crate::owned(t));
    }
    (crate::RESPONSE_OK, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_becomes_input() {
        let mut o: HashMap<String, Variant<'_>> = HashMap::new();
        o.insert("last_choice".into(), Variant::from("vim.desktop"));
        o.insert("content_type".into(), Variant::from("text/plain"));
        o.insert("uri".into(), Variant::from("file:///home/u/My%20Notes.txt"));
        let i = Input::from_call(Some("h1".into()), vec!["vim.desktop".into()], &o);
        assert_eq!(i.parent.as_deref(), Some("h1"));
        assert_eq!(i.file, "My Notes.txt", "the URI's last segment, unescaped");
        assert!(!i.link, "a file: URI is a file");
        assert_eq!(i.content_type.as_deref(), Some("text/plain"));
        assert_eq!(i.last_choice.as_deref(), Some("vim.desktop"));
        o.insert("filename".into(), Variant::from("a.txt"));
        let i = Input::from_call(None, vec![], &o);
        assert_eq!(i.file, "a.txt", "the filename wins over the URI");
    }

    #[test]
    fn only_a_single_program_of_reprises_opens_a_file_with_no_box() {
        let ids = ["reprise-docview", "reprise-install", "reprise-userapp-x", "evince"];
        let apps = ids.map(|id| AppEntry::new(format!("{id}.desktop").parse().unwrap(), id, ""));
        let sole = |choices: &[&str], kept| {
            let choices: Vec<String> = choices.iter().map(|c| c.to_string()).collect();
            super::sole(&choices, &apps, kept).map(|a| a.id.stem().to_string())
        };
        for id in &ids[..2] {
            assert_eq!(sole(&[id], Ok(Vec::new())).as_deref(), Some(*id));
        }
        for choices in [&[][..], &ids[..2], &ids[2..3], &ids[3..]] {
            assert_eq!(sole(choices, Ok(Vec::new())), None, "{choices:?}");
        }
        let pick = ["reprise-docview", "0", "2147483647"].map(str::to_string).to_vec();
        assert_eq!(sole(&ids[..1], Ok(vec![("org.a.App".into(), pick)])), None, "asks each time");
        assert_eq!(sole(&ids[..1], Err(zbus::Error::Failure("no answer".into()))), None);
    }

    #[test]
    fn a_file_no_program_opens_gets_a_box_that_offers_its_folder() {
        let options = |uri: &'static str, mime: &'static str| {
            HashMap::from([
                ("uri".to_string(), Variant::from(uri)),
                ("content_type".to_string(), Variant::from(mime)),
            ])
        };
        let app = options("file:///home/u/Downloads/My%20App.AppImage", "application/vnd.appimage");
        let wine = || {
            let text = "[Desktop Entry]\nType=Application\nName=Wine\nExec=wine %f\n\
                        MimeType=application/x-ms-dos-executable;\n";
            reprisefs::apps::parse_desktop(text, &"reprise-wine.desktop".parse().unwrap())
        };
        let (path, ask) = no_program(&app, || None).unwrap();
        assert_eq!(path.as_deref(), Some(Path::new("/home/u/Downloads/My App.AppImage")));
        assert!(ask.subtitle.contains("My App.AppImage"));
        assert_eq!(ask.body, tr!("noprogram-runs"));
        assert!(ask.opens, "Show in Folder opens Explorer in front");
        let exe = options("file:///x/a.exe", "application/x-ms-dos-executable");
        let (_, ask) = no_program(&exe, wine).unwrap();
        assert_eq!(ask.body, tr!("noprogram-runs"));
        let (_, ask) = no_program(&exe, || None).unwrap();
        assert_eq!(ask.body, tr!("noprogram-body"), "no Wine to run it");
        let (_, ask) = no_program(&options("file:///x/a.xyz", "application/x-xyz"), wine).unwrap();
        assert_eq!(ask.body, tr!("noprogram-body"));
        assert!(no_program(&HashMap::new(), wine).is_none());
    }

    fn link_box(uri: &str) -> crate::access::Input {
        let options = HashMap::from([("uri".to_string(), Variant::from(uri))]);
        let (file, ask) = no_program(&options, || None).unwrap();
        assert_eq!(file, None, "no button starts Explorer");
        ask
    }

    #[test]
    fn a_link_no_program_opens_gets_a_box_that_shows_it_whole_and_only_closes() {
        let ask = link_box("Magnet:?xt=urn:btih:abc&dn=a%20b");
        assert_eq!(ask.subtitle, "No installed program opens magnet links.");
        assert_eq!(
            ask.body,
            "Magnet:?xt=urn:btih:abc&dn=a%20b\n\n\
             Install a program for this kind of link, then click the link again."
        );
        let web = link_box("https://bank.example:x@evil.example/");
        assert!(web.body.contains("\nOpens: evil.example\n"), "{}", web.body);
        let long = link_box(&format!("{}:{}", "s".repeat(4000), "x".repeat(4000)));
        for ask in [ask, web, long] {
            let over = crate::dialog::overflows(|theme, text| {
                let form = crate::access::build_form(&ask, text, theme.fonts.size_px, theme.text).0;
                assert!(form.item("allow").is_none() && form.item("deny").is_some());
                assert!(!form.lines("body").unwrap().last().unwrap().ends_with("..."));
                form
            });
            assert!(over.is_empty(), "{}", over.join("\n"));
        }
    }

    fn boxed(path: &Path, content_type: &str) -> crate::access::Input {
        let uri = format!("file://{}", path.display());
        let options = HashMap::from([
            ("uri".to_string(), Variant::from(uri)),
            ("content_type".to_string(), Variant::from(content_type)),
        ]);
        let (path, ask) = no_program(&options, || None).unwrap();
        match is_appimage(&options) {
            true => offering(&path.unwrap(), ask),
            false => ask,
        }
    }

    #[test]
    fn only_an_own_appimage_can_be_run_or_added_from_the_box() {
        const TYPE: &str = "application/vnd.appimage";
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, magic: &[u8]| {
            let mut bytes = vec![0u8; 64];
            bytes[..6].copy_from_slice(b"\x7fELF\x02\x01");
            bytes[0x28] = 64;
            bytes.extend(magic);
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let real = file("a.AppImage", b"hsqs");
        let ask = boxed(&real, TYPE);
        assert_eq!(ask.more, [tr!("noprogram-run"), tr!("noprogram-add")]);
        assert_eq!(ask.body, tr!("noprogram-appimage"));
        assert!(ask.opens, "Explorer's question opens in front");

        let link = dir.path().join("link.AppImage");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let other = file("other.AppImage", b"none");
        let gone = dir.path().join("gone.AppImage");
        for path in [&link, &other, &gone] {
            let ask = boxed(path, TYPE);
            assert!(ask.more.is_empty(), "{}", path.display());
            assert_eq!(ask.body, tr!("noprogram-runs"));
        }
        let ask = boxed(&real, "application/x-xyz");
        assert!(ask.more.is_empty(), "the caller calls it something else");
    }

    #[test]
    fn the_box_is_answered_with_alt_and_a_letter_and_no_plain_key_opens_the_folder() {
        use reprisekit::controls::form::{Event, Form, Key};
        let form = |input: &crate::access::Input| -> Form {
            let theme = reprisekit::theme::Theme::default();
            let text = reprisekit::text::TextRenderer::load(&theme.fonts);
            crate::access::build_form(input, &text, 11, reprisekit::theme::TextUnits::ONE).0
        };
        let plain = boxed(Path::new("/x/a.xyz"), "application/x-xyz");
        let press = |on: &str, key: &Key| {
            let mut f = form(&plain);
            f.focus_id(on);
            f.key(key.clone())
        };
        for on in ["allow", "deny"] {
            assert_eq!(press(on, &Key::Access('s')), Event::Pressed("allow"));
            assert_eq!(press(on, &Key::Access('c')), Event::Pressed("deny"));
            for key in [Key::Enter, Key::Space, Key::Char('s')] {
                assert_ne!(press(on, &key), Event::Pressed("allow"), "{key:?} on {on}");
            }
        }
        let appimage = crate::access::Input {
            more: vec![tr!("noprogram-run"), tr!("noprogram-add")],
            ..plain.clone()
        };
        for (letter, id) in [('r', "more0"), ('a', "more1"), ('s', "allow"), ('c', "deny")] {
            let pressed = form(&appimage).key(Key::Access(letter));
            assert_eq!(pressed, Event::Pressed(id), "Alt+{letter}");
        }
    }

    #[test]
    fn the_box_does_nothing_unless_a_button_says_so() {
        use crate::access::Output;
        let flag = |granted, more| {
            let out = Output { granted, more, ..Default::default() };
            Pick::of(&out).flag()
        };
        assert_eq!(flag(false, None), None);
        assert_eq!(flag(false, Some(2)), None);
        assert_eq!(flag(true, None), Some("--select"));
        assert_eq!(flag(false, Some(0)), Some("--appimage-run"));
        assert_eq!(flag(false, Some(1)), Some("--appimage-add"));
        assert_eq!(Pick::default().flag(), None, "a box that was lost");
    }

    #[test]
    fn a_shown_name_hides_nothing_and_keeps_its_end() {
        assert_eq!(shown_name("a\n\u{202e}gpj.AppImage"), "agpj.AppImage");
        let long = shown_name(&format!("{}.pdf.AppImage", "a".repeat(300)));
        assert_eq!(long.chars().count(), NAME_CHARS);
        assert!(long.contains('\u{2026}') && long.ends_with(".pdf.AppImage"));
    }

    #[test]
    fn a_uri_names_its_last_segment_without_query_or_fragment() {
        assert_eq!(uri_name("file:///x/b.txt?x=1"), "b.txt");
        assert_eq!(uri_name("https://host/d/a%20b.pdf#page=2"), "a b.pdf");
        assert_eq!(uri_name("file:///x/dir/"), "dir", "a trailing slash");
        assert_eq!(uri_name("file:///x/what%3F.txt"), "what?.txt", "an escaped ?");
        assert_eq!(uri_name("file:///"), "", "the root names nothing");
        assert_eq!(uri_name("https://host"), "", "nor does a bare host");
    }

    #[test]
    fn a_long_link_loses_its_middle_and_still_names_its_host() {
        let uri = format!("https://bank.example:{}@evil.example/end", "a".repeat(4000));
        let mut o: HashMap<String, Variant<'_>> = HashMap::new();
        o.insert("uri".into(), Variant::from(uri.as_str()));
        let input = Input::from_call(None, vec![], &o);
        assert_eq!(input.host, "evil.example");
        assert_eq!(input.file.chars().count(), LINK_CHARS);
        assert!(input.file.starts_with("https://bank.example:"));
        assert!(input.file.ends_with("@evil.example/end"));
    }

    #[test]
    fn a_uri_with_another_scheme_is_a_link() {
        for (uri, link) in [
            ("https://example.com/", true),
            ("https://example.com/page.html", true),
            ("mailto:someone@example.com", true),
            ("FILE:///x/b.txt", false),
        ] {
            let mut o: HashMap<String, Variant<'_>> = HashMap::new();
            o.insert("uri".into(), Variant::from(uri));
            o.insert("filename".into(), Variant::from("harmless.txt"));
            let input = Input::from_call(None, vec![], &o);
            assert_eq!(input.link, link, "{uri}");
            let shown = if link { uri } else { "harmless.txt" };
            assert_eq!(input.file, shown, "a link shows itself");
        }
        let i = Input::from_call(None, vec![], &HashMap::new());
        assert!(!i.link, "no URI is no link");
    }

    #[test]
    fn a_pick_answers_ok_with_the_choice_and_its_own_token_before_the_callers() {
        let token = |picks: Option<&str>, callers: Option<&str>| {
            let out =
                Output { choice: Some("vim.desktop".into()), token: picks.map(str::to_string) };
            let (_, r) = reply(&out, callers.map(str::to_string));
            (r.get("activation_token")).map(|v| String::try_from(v.clone()).unwrap())
        };
        assert_eq!(token(Some("own"), Some("tok")).as_deref(), Some("own"));
        assert_eq!(token(Some("own"), None).as_deref(), Some("own"));
        assert_eq!(token(None, None), None);
        let (code, r) =
            reply(&Output { choice: Some("vim.desktop".into()), token: None }, Some("tok".into()));
        assert_eq!(code, crate::RESPONSE_OK);
        assert_eq!(
            r.get("choice").map(|v| String::try_from(v.clone()).unwrap()),
            Some("vim.desktop".into())
        );
        assert_eq!(
            r.get("activation_token").map(|v| String::try_from(v.clone()).unwrap()),
            Some("tok".into())
        );
    }

    #[test]
    fn a_dead_child_answers_cancelled() {
        let (code, r) = reply(&Output::default(), Some("tok".into()));
        assert_eq!(code, crate::RESPONSE_CANCELLED);
        assert!(r.is_empty());
    }
}
