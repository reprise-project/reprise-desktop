//! `org.freedesktop.impl.portal.AppChooser`: the Open With chooser over
//! the caller's list of programs, run as our own child
//! (`reprise-portal --appchoose`, see `appchoose`). The child's stdin
//! stays open while it runs, so `UpdateChoices` refills a dialog that is
//! already up (`dialog::run_live`).

use crate::dialog;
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
    pub modal: bool,
    pub file: String,
    /// The target is a URI other than `file:`: the chooser's heading calls it a link.
    #[serde(default)]
    pub link: bool,
    /// The host a link names ([`uri_host`]), else empty.
    #[serde(default)]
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

/// What the chooser answers. A killed or failed child reads as the
/// default: nothing picked.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub choice: Option<String>,
    /// The activation token asked for on the pick itself.
    pub token: Option<String>,
}

pub struct AppChooser {
    live: Arc<Mutex<HashMap<String, Sender<String>>>>,
    frontend: crate::Frontend,
    /// Exports an `x11:` parent window (`dialog::Parent`).
    link: Option<crate::inputlink::Link>,
}

impl AppChooser {
    pub fn new(frontend: crate::Frontend, link: Option<crate::inputlink::Link>) -> Self {
        AppChooser {
            live: Arc::default(),
            frontend,
            link,
        }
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
        choices: Vec<String>,
        options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, HashMap<String, OwnedVariant>)> {
        let asker = self.frontend.check(&hdr).await?;
        if choices.is_empty() {
            log::info!("AppChooser for {app_id:?}: no choices");
            let Some((path, input)) = no_program(&options, reprisefs::wine::entry) else {
                return Ok((crate::RESPONSE_OTHER, HashMap::new()));
            };
            let owner = (&self.link, parent_window.as_str());
            let shown = crate::with_owned_request(
                server,
                &handle,
                &asker,
                &app_id,
                owner,
                move |parent, cancel| {
                    crate::access::ask(&crate::access::Input { parent, ..input }, None, cancel)
                        .granted
                },
            )
            .await?;
            if shown {
                show_in_folder(&path);
            }
            return Ok((crate::RESPONSE_CANCELLED, HashMap::new()));
        }
        let mut input = Input::from_call(None, choices, &options);
        let token = match options.get("activation_token") {
            Some(Variant::Str(s)) => Some(s.to_string()),
            _ => None,
        };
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
        match toml::to_string(&Update { choices }) {
            Ok(doc) => {
                let _ = tx.send(doc);
            }
            Err(e) => log::warn!("UpdateChoices: {e}"),
        }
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
        let string = |k: &str| match options.get(k) {
            Some(Variant::Str(s)) if !s.is_empty() => Some(s.to_string()),
            _ => None,
        };
        let uri = string("uri");
        let link = (uri.as_deref().and_then(|u| u.split_once(':')))
            .is_some_and(|(scheme, _)| is_scheme(scheme) && !scheme.eq_ignore_ascii_case("file"));
        let file = match uri.as_deref() {
            Some(uri) if link => middle_cut(&reprisekit::text::shown_exact(uri)),
            uri => (string("filename"))
                .or_else(|| uri.map(uri_name))
                .unwrap_or_default(),
        };
        let host = (uri.as_deref().filter(|_| link))
            .and_then(uri_host)
            .map_or_else(String::new, |h| reprisekit::text::shown_exact(&h));
        Input {
            parent,
            host,
            modal: !matches!(options.get("modal"), Some(Variant::Bool(false))),
            file,
            link,
            content_type: string("content_type"),
            choices,
            last_choice: string("last_choice"),
        }
    }
}

/// The box for a file no program opens, and the file its Show in Folder button selects. The box
/// never starts the file: Explorer asks before it runs a program, an AppImage or a file for `wine`
/// ([`reprisefs::wine::entry`]). None for a link.
fn no_program(
    options: &HashMap<String, Variant<'_>>,
    wine: impl FnOnce() -> Option<reprisefs::apps::AppEntry>,
) -> Option<(PathBuf, crate::access::Input)> {
    let input = Input::from_call(None, Vec::new(), options);
    let Some(Variant::Str(uri)) = options.get("uri") else {
        return None;
    };
    let path = reprisefs::dropdata::file_uri_path(uri)?;
    let runs = (input.content_type.as_deref()).is_some_and(|t| {
        t.contains("appimage") || wine().is_some_and(|w| reprisefs::wine::runs(&w, t))
    });
    let name = shown_name(&uri_name(uri));
    let ask = crate::access::Input {
        modal: input.modal,
        title: tr!("noprogram-title"),
        subtitle: tr!("noprogram-prompt", file = name.as_str()),
        body: match runs {
            true => tr!("noprogram-runs"),
            false => tr!("noprogram-body"),
        },
        icon: Some("dialog-information".into()),
        grant_label: Some(tr!("noprogram-show")),
        deny_label: Some(tr!("noprogram-close")),
        ..Default::default()
    };
    Some((path, ask))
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

fn show_in_folder(path: &Path) {
    let argv = ["reprise-explorer".into(), "--select".into(), path.into()];
    let app = reprisefs::apps::AppId::new("reprise-explorer").expect("a plain id");
    if let Err(e) = crate::email::start(&argv, &app, None) {
        log::warn!("showing {}: {e}", path.display());
    }
}

/// Whether `s` is a URI scheme: a letter, then letters, digits, `+`, `-` and `.` (RFC 3986).
fn is_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The most characters a link shows; a longer one loses its middle.
const LINK_CHARS: usize = 240;
/// Of those, how many of its end.
const LINK_END: usize = 80;

fn middle_cut(link: &str) -> String {
    let n = link.chars().count();
    if n <= LINK_CHARS {
        return link.into();
    }
    let start: String = link.chars().take(LINK_CHARS - LINK_END - 3).collect();
    let end: String = link.chars().skip(n - LINK_END).collect();
    format!("{start}...{end}")
}

/// The host the link `uri` leads to, as a browser reads it: past a user name and its `@`, before a
/// port, with `\` for `/` and any number of slashes where the scheme is a web address's, tabs and
/// line breaks dropped. None for a link that names none, as `mailto:`.
fn uri_host(uri: &str) -> Option<String> {
    let uri = uri.replace(['\t', '\n', '\r'], "");
    let (scheme, rest) = uri.trim().split_once(':')?;
    let web = ["http", "https", "ws", "wss", "ftp"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s));
    let (rest, ends): (_, &[char]) = match web {
        true => (rest.trim_start_matches(['/', '\\']), &['/', '\\', '?', '#']),
        false => (rest.strip_prefix("//")?, &['/', '?', '#']),
    };
    let authority = rest.split(ends).next()?;
    let host = authority.rsplit('@').next()?;
    let port = host.rfind(':').filter(|&i| {
        let digits = host[i + 1..].bytes().all(|b| b.is_ascii_digit());
        digits && !host[i..].contains(']')
    });
    let host = &host[..port.unwrap_or(host.len())];
    (!host.is_empty()).then(|| host.to_string())
}

/// The file line for a URI: its path's last segment, unescaped, without
/// the query or fragment; empty when the path names nothing
/// ("file:///", "https://host/").
fn uri_name(uri: &str) -> String {
    let uri = uri.split(['?', '#']).next().unwrap_or_default();
    // Past "scheme://authority" only the path is left.
    let path = match uri.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |i| &rest[i..]),
        None => uri.split_once(':').map_or(uri, |(_, p)| p),
    };
    let last = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    String::from_utf8_lossy(&reprisefs::trash::percent_decode(last)).into_owned()
}

fn ask(input: &Input, updates: mpsc::Receiver<String>, cancel: Arc<AtomicBool>) -> Output {
    let Ok(text) = toml::to_string(input).map_err(|e| log::warn!("appchoose input: {e}")) else {
        return Output::default();
    };
    dialog::run_live(&["--appchoose"], &text, updates, &cancel)
        .and_then(|out| {
            toml::from_str(&out)
                .map_err(|e| log::warn!("appchoose answer: {e}"))
                .ok()
        })
        .unwrap_or_default()
}

/// The D-Bus answer: 0 with `choice` when a program was picked, 1 otherwise. The pick's own
/// activation token goes with it, so the program picked opens in front though the caller sent
/// none; without one, the caller's (`token`) does.
fn reply(out: &Output, token: Option<String>) -> (u32, HashMap<String, OwnedVariant>) {
    let Some(choice) = &out.choice else {
        return (crate::RESPONSE_CANCELLED, HashMap::new());
    };
    let owned = |s: &str| Variant::from(s).try_to_owned().expect("a plain string");
    let mut r = HashMap::new();
    r.insert("choice".to_string(), owned(choice));
    if let Some(t) = out.token.clone().or(token) {
        r.insert("activation_token".to_string(), owned(&t));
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
        o.insert("modal".into(), Variant::Bool(false));
        let i = Input::from_call(Some("h1".into()), vec!["vim.desktop".into()], &o);
        assert_eq!(i.parent.as_deref(), Some("h1"));
        assert!(!i.modal);
        assert_eq!(i.file, "My Notes.txt", "the URI's last segment, unescaped");
        assert!(!i.link, "a file: URI is a file");
        assert_eq!(i.content_type.as_deref(), Some("text/plain"));
        assert_eq!(i.last_choice.as_deref(), Some("vim.desktop"));
    }

    #[test]
    fn a_file_no_program_opens_gets_a_box_that_offers_its_folder() {
        let options = |uri: &'static str, mime: &'static str| {
            HashMap::from([
                ("uri".to_string(), Variant::from(uri)),
                ("content_type".to_string(), Variant::from(mime)),
            ])
        };
        let app = options(
            "file:///home/u/Downloads/My%20App.AppImage",
            "application/vnd.appimage",
        );
        let wine = || {
            let text = "[Desktop Entry]\nType=Application\nName=Wine\nExec=wine %f\n\
                        MimeType=application/x-ms-dos-executable;\n";
            reprisefs::apps::parse_desktop(text, &"reprise-wine.desktop".parse().unwrap())
        };
        let (path, ask) = no_program(&app, || None).unwrap();
        assert_eq!(path, Path::new("/home/u/Downloads/My App.AppImage"));
        assert!(ask.subtitle.contains("My App.AppImage"));
        assert_eq!(ask.body, tr!("noprogram-runs"));
        let exe = options("file:///x/a.exe", "application/x-ms-dos-executable");
        let (_, ask) = no_program(&exe, wine).unwrap();
        assert_eq!(ask.body, tr!("noprogram-runs"));
        let (_, ask) = no_program(&exe, || None).unwrap();
        assert_eq!(ask.body, tr!("noprogram-body"), "no Wine to run it");
        let (_, ask) = no_program(&options("file:///x/a.xyz", "application/x-xyz"), wine).unwrap();
        assert_eq!(ask.body, tr!("noprogram-body"));
        assert!(no_program(&options("xyz://a/b", "x-scheme-handler/xyz"), wine).is_none());
        assert!(no_program(&HashMap::new(), wine).is_none());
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
        assert_eq!(
            uri_name("file:///x/what%3F.txt"),
            "what?.txt",
            "an escaped ?"
        );
        assert_eq!(uri_name("file:///"), "", "the root names nothing");
        assert_eq!(uri_name("https://host"), "", "nor does a bare host");
    }

    #[test]
    fn the_host_of_a_link_is_the_one_a_browser_goes_to() {
        let host = |uri: &str| uri_host(uri).unwrap_or_default();
        for (uri, shown) in [
            ("https://example.org/a?b=@c.example", "example.org"),
            (
                "https://bank.example:pass@evil.example:8443/",
                "evil.example",
            ),
            ("https://evil.example\\@bank.example/", "evil.example"),
            ("https:evil.example/x", "evil.example"),
            ("https:///evil.example", "evil.example"),
            ("ht\ntps://evil\t.example", "evil.example"),
            ("http://[::1]:80/", "[::1]"),
            ("http://[::1]/", "[::1]"),
            ("snap://openscad?channel=edge", "openscad"),
            ("mailto:someone@example.org", ""),
        ] {
            assert_eq!(host(uri), shown, "{uri}");
        }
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
            ("my notes:v2.txt", false),
            ("./notes:v2.txt", false),
            ("2024:notes", false),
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
    fn filename_wins_over_uri_and_modal_defaults_on() {
        let mut o: HashMap<String, Variant<'_>> = HashMap::new();
        o.insert("filename".into(), Variant::from("a.txt"));
        o.insert("uri".into(), Variant::from("file:///x/b.txt"));
        let i = Input::from_call(None, vec![], &o);
        assert_eq!(i.file, "a.txt");
        assert!(i.modal);
        assert_eq!(i.parent, None);
        assert_eq!(i.content_type, None);
    }

    #[test]
    fn input_and_update_survive_the_pipe() {
        let i = Input {
            parent: Some("h".into()),
            modal: true,
            file: "a b.txt".into(),
            link: true,
            host: "example.org".into(),
            content_type: Some("text/plain".into()),
            choices: vec!["x.desktop".into()],
            last_choice: None,
        };
        assert_eq!(
            toml::from_str::<Input>(&toml::to_string(&i).unwrap()).unwrap(),
            i
        );
        let u = Update {
            choices: vec!["y.desktop".into()],
        };
        assert_eq!(
            toml::from_str::<Update>(&toml::to_string(&u).unwrap()).unwrap(),
            u
        );
    }

    #[test]
    fn a_pick_answers_ok_with_the_choice_and_its_own_token_before_the_callers() {
        let token = |picks: Option<&str>, callers: Option<&str>| {
            let out = Output {
                choice: Some("vim.desktop".into()),
                token: picks.map(str::to_string),
            };
            let (_, r) = reply(&out, callers.map(str::to_string));
            (r.get("activation_token")).map(|v| String::try_from(v.clone()).unwrap())
        };
        assert_eq!(token(Some("own"), Some("tok")).as_deref(), Some("own"));
        assert_eq!(token(Some("own"), None).as_deref(), Some("own"));
        assert_eq!(token(None, None), None);
        let (code, r) = reply(
            &Output {
                choice: Some("vim.desktop".into()),
                token: None,
            },
            Some("tok".into()),
        );
        assert_eq!(code, crate::RESPONSE_OK);
        assert_eq!(
            r.get("choice")
                .map(|v| String::try_from(v.clone()).unwrap()),
            Some("vim.desktop".into())
        );
        assert_eq!(
            r.get("activation_token")
                .map(|v| String::try_from(v.clone()).unwrap()),
            Some("tok".into())
        );
    }

    #[test]
    fn a_dead_child_answers_cancelled() {
        let (code, r) = reply(&Output::default(), Some("tok".into()));
        assert_eq!(code, crate::RESPONSE_CANCELLED);
        assert!(r.is_empty(), "no choice and no token on cancel");
    }
}
