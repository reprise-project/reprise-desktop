//! `org.freedesktop.impl.portal.GlobalShortcuts` version 2. A session holds the compositor's
//! `reprise_shortcuts_v1` for the app, so its `[[global_shortcuts]]` chords are live while the
//! session is open; a sandboxed app's session holds it only once the app owns the entries
//! (`owns`). The permit answer is kept in config.toml (`shortcutconf`).

use crate::inputlink::{Link, ShortcutEvent, ShortcutsHandle};
use crate::permit::Answer;
use crate::shortcutconf::{self, Entry, Wanted};
use crate::{RESPONSE_CANCELLED, RESPONSE_OK, RESPONSE_OTHER, Results, SessionKind, Sessions};
use reprisebus::inputlimits::SHORTCUTS;
use reprisekit::controls::hotkey::Chord;
use reprisekit::tr;
use std::collections::{HashMap, HashSet};
use zbus::object_server::SignalEmitter;
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

type Shortcuts = Vec<(String, HashMap<String, OwnedVariant>)>;

/// The sessions one app may hold, well under what the compositor takes.
const MAX_SESSIONS_PER_APP: usize = 4;
const _: () = assert!(MAX_SESSIONS_PER_APP < SHORTCUTS);

pub(crate) struct ShortcutsSession {
    app: String,
    /// The app may run in a sandbox ([`crate::Frontend::sandboxed_app`]).
    sandboxed: bool,
    ids: Vec<String>,
    /// None until the session owns the app's entries ([`owns`]): the compositor takes an app's
    /// chords, and reports them, only while an object for it lives.
    live: Option<Live>,
}

struct Live {
    _handle: ShortcutsHandle,
    _relay: zruntime::Task<(), zruntime::Shared>,
}

pub struct GlobalShortcuts {
    pub sessions: Sessions,
    pub link: Link,
    pub frontend: crate::Frontend,
    pub config: Config,
    pub balloons: crate::email::Balloons,
    pub starts: crate::email::Starts,
}

/// config.toml, [`shortcutconf::read`] outside tests. Blocking.
pub type Config = fn() -> Result<toml_edit::DocumentMut, String>;

fn string_opt(opts: &HashMap<String, OwnedVariant>, key: &str) -> String {
    opts.get(key).and_then(|v| String::try_from(v.clone()).ok()).unwrap_or_default()
}

/// The first of each id that fits, at most [`shortcutconf::MAX_PER_APP`].
fn wanted(shortcuts: Shortcuts) -> Vec<Wanted> {
    let mut seen = HashSet::new();
    shortcuts
        .into_iter()
        .filter(|(id, _)| shortcutconf::id_fits(id) && seen.insert(id.clone()))
        .take(shortcutconf::MAX_PER_APP)
        .map(|(id, o)| Wanted {
            description: string_opt(&o, "description"),
            trigger: string_opt(&o, "preferred_trigger"),
            id,
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Refused,
    /// A first bind that adds no shortcuts: an empty OK, nothing asked or written,
    /// so the app is asked once it binds something.
    Nothing,
    /// The permit prompt, listing `new`: every shortcut on a first bind (`first`), else only the
    /// ids an allowed app has not bound before.
    Ask {
        first: bool,
        new: Vec<String>,
    },
    /// A sandboxed app whose entries a host program wrote last ([`shortcutconf::bound_sandboxed`]):
    /// the prompt lists every shortcut, and only an Allow writes.
    AskAll(Vec<String>),
    Write,
}

/// Err as [`shortcutconf::bind`]'s, before anything is asked.
fn step(
    doc: &toml_edit::DocumentMut,
    app: &str,
    sandboxed: bool,
    wanted: &[Wanted],
) -> Result<Step, String> {
    if shortcutconf::is_denied(doc, app) {
        return Ok(Step::Refused);
    }
    let first = shortcutconf::entries(doc, app).is_empty();
    if sandboxed && !first && !shortcutconf::bound_sandboxed(doc, app) {
        // A bind naming no id hands nothing over, so it asks nothing.
        if wanted.is_empty() {
            return Ok(Step::Nothing);
        }
        return Ok(match shortcutconf::preview(doc, app, wanted, true)? {
            all if all.is_empty() => Step::Nothing,
            all => Step::AskAll(all),
        });
    }
    let new = shortcutconf::preview(doc, app, wanted, false)?;
    Ok(match (first, new.is_empty()) {
        (true, true) => Step::Nothing,
        (false, true) => Step::Write,
        (_, false) => Step::Ask { first, new },
    })
}

/// What an allowed app's bind writes after the prompt for the ids not in `had`, its entries:
/// all of `wanted` on Allow; on Deny the new ids with no key, so they are not asked about
/// again; with no answer only the ids it had, so the next bind asks again.
fn granted(had: &[Entry], wanted: &[Wanted], answer: Answer) -> Vec<Wanted> {
    let known = |w: &Wanted| had.iter().any(|e| e.id == w.id);
    match answer {
        Answer::Allow { .. } => wanted.to_vec(),
        Answer::Deny => (wanted.iter())
            .map(|w| Wanted {
                trigger: if known(w) { w.trigger.clone() } else { String::new() },
                ..w.clone()
            })
            .collect(),
        Answer::Dismissed => wanted.iter().filter(|w| known(w)).cloned().collect(),
    }
}

/// `keys` as a person reads them, when the compositor gives them to the program: never a
/// modifier-only or a mouse chord.
fn trigger(keys: &str) -> String {
    let live = repriseconf::keybind::check(keys).is_ok()
        && !repriseconf::keybind::modifier_only(keys)
        && repriseconf::keybind::mouse(keys).is_none();
    Chord::parse(keys).filter(|_| live).map(|c| c.shown()).unwrap_or_default()
}

fn described(entries: &[Entry]) -> Shortcuts {
    entries
        .iter()
        .map(|e| {
            let o = HashMap::from([
                ("description".into(), crate::owned(e.description.as_str())),
                ("trigger_description".into(), crate::owned(trigger(&e.keys))),
            ]);
            (e.id.clone(), o)
        })
        .collect()
}

fn results(entries: &[Entry]) -> Results {
    Results::from([("shortcuts".into(), crate::owned(described(entries)))])
}

/// Whether a session of `app` owns its entries: a host program's does, a sandboxed app's only
/// once a sandboxed app wrote them last ([`shortcutconf::bound_sandboxed`]).
fn owns(doc: &toml_edit::DocumentMut, app: &str, sandboxed: bool) -> bool {
    !sandboxed || shortcutconf::bound_sandboxed(doc, app)
}

/// The compositor object for `app`'s session at `session`, its events relayed as the
/// session's signals; None while [`SHORTCUTS`] are live.
fn go_live(
    link: &Link,
    conn: &zbus::Connection,
    sessions: &Sessions,
    session: &str,
    app: &str,
    config: Config,
) -> Option<Live> {
    let h = link.create_shortcuts(app)?;
    let path = OwnedObjectPath::try_from(session).ok()?;
    // The task dies with the session's data.
    let relay = zruntime::spawn(relay(conn.clone(), sessions.clone(), path, h.events(), config));
    Some(Live { _handle: h, _relay: relay })
}

/// A host program wrote `app`'s entries: its sandboxed sessions no longer own them, so they let
/// go of the compositor object that takes and reports the chords.
fn disown(sessions: &Sessions, app: &str) {
    for d in sessions.lock().unwrap().values_mut() {
        if let SessionKind::GlobalShortcuts(g) = &mut d.kind
            && g.app == app
            && g.sandboxed
        {
            g.live = None;
        }
    }
}

fn session_of(sessions: &Sessions, session: &str) -> Option<(String, Vec<String>, bool)> {
    let s = sessions.lock().unwrap();
    match &s.get(session)?.kind {
        SessionKind::GlobalShortcuts(g) => Some((g.app.clone(), g.ids.clone(), g.sandboxed)),
        _ => None,
    }
}

/// `config` read in the blocking pool: the file may sit on a slow home. While it cannot be read no
/// app has entries, so a sandboxed one owns none.
async fn read(config: Config) -> toml_edit::DocumentMut {
    blocking::unblock(config).await.unwrap_or_default()
}

/// [`shortcutconf::update`] in the blocking pool, where waiting on the edit lock stalls no call.
async fn update<T: Send + 'static>(
    f: impl FnOnce(&mut toml_edit::DocumentMut) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    blocking::unblock(move || shortcutconf::update(f)).await
}

/// Whether `app`, holding `open` sessions, may open one more: not when the user denied it, nor
/// past its share of the compositor's pool, which one app would otherwise drain for all.
fn may_open(doc: &toml_edit::DocumentMut, app: &str, open: usize) -> bool {
    !shortcutconf::is_denied(doc, app) && open < MAX_SESSIONS_PER_APP
}

fn sessions_of(sessions: &Sessions, app: &str) -> usize {
    (sessions.lock().unwrap().values())
        .filter(|s| matches!(&s.kind, SessionKind::GlobalShortcuts(g) if g.app == app))
        .count()
}

async fn current(config: Config, app: &str, ids: &[String]) -> Vec<Entry> {
    let all = shortcutconf::entries(&read(config).await, app);
    ids.iter().filter_map(|id| all.iter().find(|e| &e.id == id).cloned()).collect()
}

impl GlobalShortcuts {
    /// `app` gets no shortcut, as the compositor takes them from config.toml.
    async fn not_saved(&self, app: &str, why: String) -> (u32, Results) {
        log::warn!("{app:?} gets no shortcuts: {why}");
        let words = move |who: &str| {
            (
                tr!("shortcuts-not-saved"),
                tr!("shortcuts-not-saved-body", who = who, why = why.as_str()),
            )
        };
        self.balloons.tell(app, "input-keyboard", words).await;
        (RESPONSE_OTHER, Results::new())
    }

    async fn bind(
        &self,
        conn: &zbus::Connection,
        request: &crate::Served<'_>,
        key: &str,
        app: String,
        wanted: Vec<Wanted>,
        parent_window: String,
    ) -> (u32, Results) {
        // A session gone meanwhile counts as sandboxed: nothing is handed over unasked.
        let sandboxed = session_of(&self.sessions, key).is_none_or(|(_, _, s)| s);
        let step = blocking::unblock(self.config).await;
        let step = step.and_then(|doc| self::step(&doc, &app, sandboxed, &wanted));
        let (first, all, items) = match step {
            Ok(Step::Refused) => return (RESPONSE_CANCELLED, Results::new()),
            Ok(Step::Nothing) => return (RESPONSE_OK, results(&[])),
            Ok(Step::Ask { first, new }) => (first, false, Some(new)),
            Ok(Step::AskAll(lines)) => (false, true, Some(lines)),
            Ok(Step::Write) => (false, false, None),
            Err(why) => return self.not_saved(&app, why).await,
        };
        let answer = match items {
            None => Answer::Allow { remember: false },
            Some(items) => {
                let owner = crate::dialog::Parent::resolve(
                    &self.frontend,
                    &self.link,
                    request.handle(),
                    &parent_window,
                )
                .await;
                let (id, parent) = (app.clone(), owner.handle.clone());
                let kind = match all {
                    true => crate::permit::Kind::HostShortcuts,
                    false => crate::permit::Kind::Shortcuts,
                };
                let session = Some((&self.sessions, key));
                let asked = request
                    .ask(session, move |c| crate::permit::ask(kind, &id, items, false, parent, c));
                asked.await.unwrap_or(Answer::Dismissed)
            }
        };
        if request.closed() {
            log::info!("GlobalShortcuts.BindShortcuts for {app:?}: closed");
            return (RESPONSE_CANCELLED, Results::new());
        }
        if !answer.allowed() {
            request.refused();
        }
        if all && !answer.allowed() {
            log::info!("GlobalShortcuts.BindShortcuts for sandboxed {app:?}: {answer:?}");
            return (RESPONSE_CANCELLED, Results::new());
        }
        match answer {
            Answer::Allow { .. } => {}
            Answer::Deny if first => {
                log::info!("GlobalShortcuts.BindShortcuts for {app:?} denied");
                let denied = app.clone();
                let deny = move |d: &mut toml_edit::DocumentMut| {
                    shortcutconf::deny(d, &denied);
                    Ok(())
                };
                if let Err(why) = update(deny).await {
                    log::warn!("the refusal of {app:?} is not kept: {why}");
                    let words = move |who: &str| {
                        let body =
                            tr!("shortcuts-refusal-not-saved-body", who = who, why = why.as_str());
                        (tr!("shortcuts-refusal-not-saved"), body)
                    };
                    self.balloons.tell(&app, "input-keyboard", words).await;
                }
                return (RESPONSE_CANCELLED, Results::new());
            }
            Answer::Dismissed if first => {
                log::info!("GlobalShortcuts.BindShortcuts for {app:?}: no answer");
                return (RESPONSE_CANCELLED, Results::new());
            }
            Answer::Deny | Answer::Dismissed => {
                log::info!("GlobalShortcuts.BindShortcuts for {app:?}: new shortcuts {answer:?}");
            }
        }
        // A sandboxed session owns the entries once its own Allow writes them.
        let unowned = (self.sessions.lock().unwrap().get(key)).is_some_and(
            |d| matches!(&d.kind, SessionKind::GlobalShortcuts(g) if g.live.is_none()),
        );
        let attach = match unowned {
            true => {
                let made = go_live(&self.link, conn, &self.sessions, key, &app, self.config);
                if made.is_none() {
                    log::warn!("{app:?} binds with no compositor object: {SHORTCUTS} are open");
                    return (RESPONSE_OTHER, Results::new());
                }
                made
            }
            false => None,
        };
        let bound = app.clone();
        let written = update(move |d| {
            let had = shortcutconf::entries(d, &bound);
            let wanted = granted(&had, &wanted, answer);
            let ids: Vec<String> = wanted.iter().map(|w| w.id.clone()).collect();
            let known = (wanted.iter()).any(|w| had.iter().any(|e| e.id == w.id));
            let entries = shortcutconf::bind(d, &bound, &wanted)?;
            shortcutconf::set_sandboxed(d, &bound, sandboxed);
            Ok((ids, known, entries))
        });
        let (ids, known, entries) = match written.await {
            Ok(w) => w,
            Err(why) => return self.not_saved(&app, why).await,
        };
        if !sandboxed {
            disown(&self.sessions, &app);
        }
        // A refusal that leaves the session none of the shortcuts it already had is Cancelled.
        if !answer.allowed() && !known {
            return (RESPONSE_CANCELLED, Results::new());
        }
        if let Some(d) = self.sessions.lock().unwrap().get_mut(key)
            && let SessionKind::GlobalShortcuts(g) = &mut d.kind
        {
            g.ids = ids;
            if attach.is_some() {
                g.live = attach;
            }
        }
        (RESPONSE_OK, results(&entries))
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.GlobalShortcuts")]
impl GlobalShortcuts {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    async fn create_session(
        &self,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        app_id: String,
        _options: HashMap<String, Variant<'_>>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(u32, Results)> {
        self.frontend.check(&hdr).await?;
        crate::check_session(&session_handle)?;
        // Bindings are kept per app id; a program without one has nowhere to keep them.
        if app_id.is_empty() {
            log::warn!("GlobalShortcuts: refusing a program with no app id");
            return Ok((RESPONSE_OTHER, Results::new()));
        }
        let doc = read(self.config).await;
        let sandboxed = self.frontend.sandboxed_app(session_handle.as_str()).await;
        // No await from the count until the session is stored, so calls sent at once count each other.
        if !may_open(&doc, &app_id, sessions_of(&self.sessions, &app_id)) {
            log::warn!(
                "GlobalShortcuts: refusing {app_id:?}: it is in shortcuts_denied or holds {MAX_SESSIONS_PER_APP} sessions"
            );
            return Ok((RESPONSE_OTHER, Results::new()));
        }
        let key = session_handle.as_str();
        let live = match owns(&doc, &app_id, sandboxed) {
            true => match go_live(&self.link, conn, &self.sessions, key, &app_id, self.config) {
                Some(l) => Some(l),
                None => {
                    log::warn!(
                        "refusing {app_id:?}: {SHORTCUTS} sessions are open, the most the compositor keeps"
                    );
                    return Ok((RESPONSE_OTHER, Results::new()));
                }
            },
            false => None,
        };
        let kind = SessionKind::GlobalShortcuts(ShortcutsSession {
            app: app_id,
            sandboxed,
            ids: Vec::new(),
            live,
        });
        let opened = self.frontend.open_session(conn, &self.sessions, &hdr, &session_handle, kind);
        Ok((opened.await?, Results::new()))
    }

    /// Binds `shortcuts` for the session's app. The app's first bind asks the user; a Deny is kept,
    /// and later binds answer Cancelled without asking. Once allowed, a bind asks only about ids
    /// the app has not bound before (`granted`). A prompt closed without an answer asks again next
    /// time. A first bind that adds no shortcut answers OK with none and asks nothing.
    #[allow(clippy::too_many_arguments)]
    async fn bind_shortcuts(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
        shortcuts: Shortcuts,
        parent_window: String,
        _options: HashMap<String, Variant<'_>>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<(u32, Results)> {
        let asker = self.frontend.check(&hdr).await?;
        let key = session_handle.as_str();
        let Some((app, _, _)) = session_of(&self.sessions, key) else {
            return Ok((RESPONSE_OTHER, Results::new()));
        };
        let wanted = wanted(shortcuts);
        log::info!("GlobalShortcuts.BindShortcuts {key} for {app:?}: {} shortcuts", wanted.len());
        let request = crate::Served::new(server, &handle, &asker, &app).await?;
        let out = self.bind(conn, &request, key, app, wanted, parent_window).await;
        request.end().await;
        Ok(out)
    }

    async fn list_shortcuts(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        _handle: ObjectPath<'_>,
        session_handle: ObjectPath<'_>,
    ) -> zbus::fdo::Result<(u32, Results)> {
        self.frontend.check(&hdr).await?;
        match session_of(&self.sessions, session_handle.as_str()) {
            Some((app, ids, sandboxed)) if ids.is_empty() => {
                let doc = read(self.config).await;
                let entries = match owns(&doc, &app, sandboxed) {
                    true => shortcutconf::entries(&doc, &app),
                    false => Vec::new(),
                };
                Ok((RESPONSE_OK, results(&entries)))
            }
            Some((app, ids, _)) => {
                Ok((RESPONSE_OK, results(&current(self.config, &app, &ids).await)))
            }
            None => Ok((RESPONSE_OTHER, Results::new())),
        }
    }

    async fn configure_shortcuts(
        &self,
        session_handle: ObjectPath<'_>,
        _parent_window: String,
        options: HashMap<String, Variant<'_>>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        self.frontend.check(&hdr).await?;
        let Some((app, ..)) = session_of(&self.sessions, session_handle.as_str()) else {
            return Err(zbus::fdo::Error::InvalidArgs("no such session".into()));
        };
        self.starts.take(&app)?;
        let token = crate::email::activation_token(&options);
        let page = ["reprise-settings", "--page", "shortcuts"].map(Into::into);
        let settings = reprisefs::apps::AppId::from_static("reprise-settings");
        let started =
            blocking::unblock(move || crate::email::start(&page, &settings, token.as_deref()));
        started.await.map_err(|e| {
            log::warn!("reprise-settings: {e}");
            zbus::fdo::Error::Failed("Settings did not start".into())
        })
    }

    #[zbus(signal)]
    async fn activated(
        emitter: &SignalEmitter<'_>,
        session_handle: OwnedObjectPath,
        shortcut_id: String,
        timestamp: u64,
        options: Results,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn deactivated(
        emitter: &SignalEmitter<'_>,
        session_handle: OwnedObjectPath,
        shortcut_id: String,
        timestamp: u64,
        options: Results,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn shortcuts_changed(
        emitter: &SignalEmitter<'_>,
        session_handle: OwnedObjectPath,
        shortcuts: Shortcuts,
    ) -> zbus::Result<()>;
}

/// The compositor's events for one session as its signals, with the session path first. A key
/// change reaches a session only once it has bound something. Ends when the session's handle drops.
async fn relay(
    conn: zbus::Connection,
    sessions: Sessions,
    session: OwnedObjectPath,
    events: async_channel::Receiver<ShortcutEvent>,
    config: Config,
) {
    let Ok(emitter) = SignalEmitter::new(&conn, crate::PATH) else {
        return;
    };
    while let Ok(ev) = events.recv().await {
        let r = match ev {
            ShortcutEvent::Activated { id, time } => {
                GlobalShortcuts::activated(
                    &emitter,
                    session.clone(),
                    id,
                    time.into(),
                    Results::new(),
                )
                .await
            }
            ShortcutEvent::Deactivated { id, time } => {
                GlobalShortcuts::deactivated(
                    &emitter,
                    session.clone(),
                    id,
                    time.into(),
                    Results::new(),
                )
                .await
            }
            ShortcutEvent::Changed => {
                let Some((app, ids, _)) = session_of(&sessions, session.as_str()) else {
                    continue;
                };
                if ids.is_empty() {
                    continue;
                }
                let shortcuts = described(&current(config, &app, &ids).await);
                GlobalShortcuts::shortcuts_changed(&emitter, session.clone(), shortcuts).await
            }
        };
        if let Err(e) = r {
            log::warn!("GlobalShortcuts signal: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inputlink::tests::{fake_compositor, link_on, request};

    #[test]
    fn a_denied_app_or_one_at_its_session_share_opens_no_session() {
        let doc: toml_edit::DocumentMut = "[portal]\nshortcuts_denied = [\"t\"]\n".parse().unwrap();
        assert!(may_open(&doc, "o", 0));
        assert!(may_open(&doc, "o", MAX_SESSIONS_PER_APP - 1));
        assert!(!may_open(&doc, "o", MAX_SESSIONS_PER_APP), "the share is full");
        assert!(!may_open(&doc, "t", 0), "t is denied");
    }

    #[test]
    fn requested_shortcuts_read_their_description_and_trigger() {
        let mut opts = HashMap::new();
        opts.insert(
            "description".to_string(),
            OwnedVariant::try_from(Variant::from("Hold to talk")).unwrap(),
        );
        opts.insert(
            "preferred_trigger".to_string(),
            OwnedVariant::try_from(Variant::from("Pause")).unwrap(),
        );
        let bare = |id: &str| (id.to_string(), HashMap::new());
        let long = "x".repeat(257);
        let bad = ["", long.as_str(), "a\nb", "talk"].map(bare);
        let more = (0..shortcutconf::MAX_PER_APP + 1000).map(|i| bare(&i.to_string()));
        let asked = [("talk".into(), opts), bare("bare")].into_iter().chain(bad).chain(more);
        let got = wanted(asked.collect());
        assert_eq!(
            got[0],
            Wanted {
                id: "talk".into(),
                description: "Hold to talk".into(),
                trigger: "Pause".into()
            }
        );
        assert_eq!(
            got[1],
            Wanted { id: "bare".into(), description: String::new(), trigger: String::new() }
        );
        assert_eq!(got[2].id, "0", "no id that is empty, long, broken or there already");
        assert_eq!(got.len(), shortcutconf::MAX_PER_APP);
    }

    #[test]
    fn a_shortcut_names_its_trigger_unless_the_compositor_leaves_it_unassigned() {
        for (keys, trigger) in [
            ("Pause", "Pause"),
            ("Ctrl+Prior", "Ctrl+Page Up"),
            ("Ctrl+Shift_L", ""),
            ("Super+Nope", ""),
            ("", ""),
            ("Super+Back", ""),
        ] {
            let out = described(&[Entry {
                id: "talk".into(),
                description: "Hold to talk".into(),
                keys: keys.into(),
            }]);
            let text = |key: &str| String::try_from(out[0].1[key].clone()).unwrap();
            assert_eq!(out[0].0, "talk");
            assert_eq!(text("description"), "Hold to talk");
            assert_eq!(text("trigger_description"), trigger, "{keys:?}");
        }
    }

    fn w(id: &str, trigger: &str) -> Wanted {
        Wanted { id: id.into(), description: String::new(), trigger: trigger.into() }
    }

    fn step(doc: &toml_edit::DocumentMut, app: &str, sandboxed: bool, wanted: &[Wanted]) -> Step {
        super::step(doc, app, sandboxed, wanted).unwrap()
    }

    fn bound() -> toml_edit::DocumentMut {
        "[[global_shortcuts]]\napp = \"t\"\nid = \"talk\"\nkeys = \"Pause\"\n\
         [portal]\nshortcuts_denied = [\"no\"]\n"
            .parse()
            .unwrap()
    }

    #[test]
    fn a_first_bind_of_nothing_asks_nothing() {
        let none = toml_edit::DocumentMut::new();
        assert_eq!(step(&none, "t", false, &[]), Step::Nothing);
        assert_eq!(
            step(&none, "t", false, &[w("talk", "")]),
            Step::Ask { first: true, new: vec!["talk (no key)".into()] }
        );
        assert_eq!(step(&bound(), "t", false, &[]), Step::Write, "an allowed app binds");
        let denied: toml_edit::DocumentMut =
            "[portal]\nshortcuts_denied = [\"t\"]\n".parse().unwrap();
        assert_eq!(step(&denied, "t", false, &[]), Step::Refused);
        assert_eq!(step(&denied, "t", false, &[w("talk", "")]), Step::Refused);
        let table = "[global_shortcuts]\nkeys = \"F8\"\n".parse().unwrap();
        assert!(super::step(&table, "t", false, &[w("talk", "")]).is_err(), "it could not be kept");
    }

    #[test]
    fn a_rebind_of_known_ids_asks_nothing() {
        assert_eq!(step(&bound(), "t", false, &[w("talk", "F5")]), Step::Write);
    }

    #[test]
    fn a_rebind_with_a_new_id_asks_about_that_id_only() {
        assert_eq!(
            step(&bound(), "t", false, &[w("talk", "Pause"), w("mute", "CTRL+m")]),
            Step::Ask { first: false, new: vec!["Ctrl+M (programs use it too): mute".into()] }
        );
    }

    #[test]
    fn a_sandbox_with_the_app_id_of_a_host_program_s_shortcuts_is_asked_about_all_of_them() {
        assert_eq!(
            step(&bound(), "t", true, &[w("talk", "F5")]),
            Step::AskAll(vec!["Pause: talk".into()]),
            "the host program's chord is listed, not handed over"
        );
        assert_eq!(step(&bound(), "t", true, &[]), Step::Nothing);
        let mut own = bound();
        shortcutconf::set_sandboxed(&mut own, "t", true);
        assert_eq!(step(&own, "t", true, &[w("talk", "F5")]), Step::Write);
    }

    #[test]
    fn a_sandbox_asking_about_a_host_program_s_shortcuts_sees_the_ones_it_did_not_name() {
        let mut d = bound();
        shortcutconf::bind(&mut d, "t", &[w("record", "CTRL+r")]).unwrap();
        assert_eq!(
            step(&d, "t", true, &[w("talk", "F5")]),
            Step::AskAll(vec!["Ctrl+R (programs use it too): record".into(), "Pause: talk".into()]),
            "an Allow hands over record too"
        );
    }

    #[test]
    fn a_host_program_s_write_takes_the_chords_from_the_sandboxed_sessions_of_its_id() {
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            fake_compositor(&mut theirs, 2, 15);
            while request(&mut theirs).is_ok() {}
        });
        let link = link_on(ours);
        let sessions = Sessions::default();
        let session = |app: &str, sandboxed: bool| {
            let live = Live {
                _handle: link.create_shortcuts(app).unwrap(),
                _relay: zruntime::spawn(async {}),
            };
            let kind = SessionKind::GlobalShortcuts(ShortcutsSession {
                app: app.into(),
                sandboxed,
                ids: Vec::new(),
                live: Some(live),
            });
            crate::SessionData::new(String::new(), kind)
        };
        for (key, app, sandboxed) in
            [("host", "t", false), ("flatpak", "t", true), ("other", "o", true)]
        {
            sessions.lock().unwrap().insert(key.into(), session(app, sandboxed));
        }
        disown(&sessions, "t");
        let live = |key: &str| match &sessions.lock().unwrap()[key].kind {
            SessionKind::GlobalShortcuts(g) => g.live.is_some(),
            _ => unreachable!("a shortcuts session"),
        };
        assert!(!live("flatpak"), "the entries are the host program's now");
        assert!(live("host"));
        assert!(live("other"), "another app's session keeps its chords");
    }

    fn host_shortcuts() -> Result<toml_edit::DocumentMut, String> {
        Ok(bound())
    }

    #[test]
    fn a_sandbox_that_only_opens_a_session_over_a_host_program_s_shortcuts_gets_none_of_them() {
        let bus = crate::lockmode::tests::bus();
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            fake_compositor(&mut theirs, 2, 15);
            while request(&mut theirs).is_ok() {}
        });
        let link = link_on(ours);
        zbus::block_on(async {
            let sessions = Sessions::default();
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| GlobalShortcuts {
                sessions: sessions.clone(),
                link: link.clone(),
                frontend,
                config: host_shortcuts,
                balloons: Default::default(),
                starts: Default::default(),
            })
            .await;
            let create = |app: &'static str, session: String| {
                let (client, portal) = (client.clone(), portal.clone());
                async move {
                    let handle = format!("{}9_1/c", crate::REQUEST_PREFIX);
                    let handle = ObjectPath::try_from(handle.as_str()).unwrap();
                    let path = ObjectPath::try_from(session.as_str()).unwrap();
                    let none: HashMap<&str, Variant<'_>> = HashMap::new();
                    let body = (handle, path, app, none);
                    let reply = crate::tests::call_portal(
                        &client,
                        &portal,
                        "GlobalShortcuts",
                        "CreateSession",
                        &body,
                    );
                    let reply = reply.await.unwrap();
                    reply.body().deserialize::<(u32, Results)>().unwrap().0
                }
            };
            let live = |key: &str| match &sessions.lock().unwrap().get(key).unwrap().kind {
                SessionKind::GlobalShortcuts(g) => g.live.is_some(),
                _ => unreachable!("a shortcuts session"),
            };
            // A sender no longer on the bus is taken for a sandboxed one.
            let sandboxed = format!("{}9_999/s", crate::SESSION_PREFIX);
            assert_eq!(create("t", sandboxed.clone()).await, RESPONSE_OK);
            assert!(!live(&sandboxed), "no compositor object: no chord is taken or reported to it");
            let me = client.unique_name().unwrap().trim_start_matches(':').replace('.', "_");
            let host = format!("{}{me}/s", crate::SESSION_PREFIX);
            assert_eq!(create("t", host.clone()).await, RESPONSE_OK);
            assert!(live(&host), "a host program's session takes its chords");
            assert_eq!(create("no", format!("{host}2")).await, RESPONSE_OTHER, "denied before");
        });
    }

    #[test]
    fn settings_opens_for_a_session_of_ours_alone_and_not_twice_at_once() {
        let bus = crate::lockmode::tests::bus();
        zbus::block_on(async {
            let sessions = Sessions::default();
            let starts = crate::email::Starts::default();
            // Its last start is now, so that this test starts nothing.
            starts.take("t").unwrap();
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| GlobalShortcuts {
                sessions: sessions.clone(),
                link: crate::inputlink::tests::idle_link(),
                frontend,
                config: host_shortcuts,
                balloons: Default::default(),
                starts,
            })
            .await;
            let key = format!("{}1_1/s", crate::SESSION_PREFIX);
            let kind = SessionKind::GlobalShortcuts(ShortcutsSession {
                app: "t".into(),
                sandboxed: true,
                ids: Vec::new(),
                live: None,
            });
            sessions.lock().unwrap().insert(key.clone(), crate::SessionData::new("".into(), kind));
            for (session, refusal) in [(key.as_str(), "LimitsExceeded"), ("/other", "InvalidArgs")]
            {
                let none: HashMap<&str, Variant<'_>> = HashMap::new();
                let body = (ObjectPath::try_from(session).unwrap(), "", none);
                let reply = crate::tests::call_portal(
                    &client,
                    &portal,
                    "GlobalShortcuts",
                    "ConfigureShortcuts",
                    &body,
                );
                let refused = reply.await.unwrap_err().to_string();
                assert!(refused.contains(refusal), "{session}: {refused}");
            }
        });
    }

    fn rebind(answer: Answer) -> Vec<Entry> {
        let mut d = bound();
        let had = shortcutconf::entries(&d, "t");
        let g = granted(&had, &[w("talk", "F5"), w("mute", "CTRL+m")], answer);
        shortcutconf::bind(&mut d, "t", &g).unwrap();
        shortcutconf::entries(&d, "t")
    }

    fn e(id: &str, keys: &str) -> Entry {
        Entry { id: id.into(), description: String::new(), keys: keys.into() }
    }

    #[test]
    fn a_rebind_adds_the_new_id_as_the_answer_says() {
        for (answer, want) in [
            (Answer::Allow { remember: false }, &[e("talk", "Pause"), e("mute", "Ctrl+m")][..]),
            (Answer::Deny, &[e("talk", "Pause"), e("mute", "")]),
            (Answer::Dismissed, &[e("talk", "Pause")]),
        ] {
            assert_eq!(rebind(answer), want, "{answer:?}");
        }
    }

    #[test]
    fn results_carry_the_shortcuts_as_a_list_of_id_and_properties() {
        let r = results(&[Entry {
            id: "talk".into(),
            description: String::new(),
            keys: "Pause".into(),
        }]);
        assert_eq!(r["shortcuts"].value_signature().to_string(), "a(sa{sv})");
    }

    static CONFIG: crate::tests::Gate = crate::tests::Gate::new();

    fn config_held_open() -> Result<toml_edit::DocumentMut, String> {
        CONFIG.wait();
        Ok(toml_edit::DocumentMut::new())
    }

    static BOUND_CONFIG: crate::tests::Gate = crate::tests::Gate::new();

    /// config.toml with `talk` bound for org.example.App, so binding it again asks nothing.
    fn bound_config_held_open() -> Result<toml_edit::DocumentMut, String> {
        BOUND_CONFIG.wait();
        let mut doc = toml_edit::DocumentMut::new();
        let talk = Wanted { id: "talk".into(), description: "Talk".into(), trigger: String::new() };
        shortcutconf::bind(&mut doc, "org.example.App", &[talk]).unwrap();
        Ok(doc)
    }

    /// The answer to a BindShortcuts of `talk`, closed as the read of `config` waits on `gate`, and
    /// whether its Request is still served. No balloon comes up.
    fn bind_talk(
        config: Config,
        gate: Option<&'static crate::tests::Gate>,
    ) -> (u32, Results, bool) {
        let bus = crate::lockmode::tests::bus();
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            fake_compositor(&mut theirs, 2, 15);
            while request(&mut theirs).is_ok() {}
        });
        let link = link_on(ours);
        zbus::block_on(async {
            let sessions = Sessions::default();
            let balloons = crate::email::Balloons::default();
            for n in 0..crate::email::BALLOONS {
                assert!(balloons.due("org.example.App", &n.to_string()));
            }
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| GlobalShortcuts {
                sessions: sessions.clone(),
                link: crate::inputlink::tests::idle_link(),
                frontend,
                config,
                balloons,
                starts: Default::default(),
            })
            .await;
            let key = format!("{}1_1/g", crate::SESSION_PREFIX);
            let shortcuts = ShortcutsSession {
                app: "org.example.App".into(),
                sandboxed: false,
                ids: Vec::new(),
                live: Some(Live {
                    _handle: link.create_shortcuts("org.example.App").unwrap(),
                    _relay: zruntime::spawn(async {}),
                }),
            };
            let owner = client.unique_name().unwrap().to_string();
            let data = crate::SessionData::new(owner, SessionKind::GlobalShortcuts(shortcuts));
            sessions.lock().unwrap().insert(key.clone(), data);
            let handle = format!("{}1_1/b", crate::REQUEST_PREFIX);
            let bound = zruntime::spawn({
                let (client, portal, handle) = (client.clone(), portal.clone(), handle.clone());
                async move {
                    let mut talk = HashMap::new();
                    talk.insert("description", Variant::from("Talk"));
                    let none: HashMap<&str, Variant<'_>> = HashMap::new();
                    let handle = ObjectPath::try_from(handle.as_str()).unwrap();
                    let session = ObjectPath::try_from(key.as_str()).unwrap();
                    let body = (handle, session, vec![("talk", talk)], "", none);
                    let reply = crate::tests::call_portal(
                        &client,
                        &portal,
                        "GlobalShortcuts",
                        "BindShortcuts",
                        &body,
                    );
                    let reply = reply.await.unwrap();
                    reply.body().deserialize::<(u32, Results)>().unwrap()
                }
            });
            if let Some(gate) = gate {
                assert!(gate.reached().await, "the call reads config.toml");
                let closed = crate::tests::close_request(&client, &portal, &handle).await;
                assert!(closed.is_ok(), "the Close is answered: {closed:?}");
                gate.open();
            }
            let (code, results) = bound.await.unwrap();
            let served = crate::tests::request_served(&portal, &handle).await;
            (code, results, served)
        })
    }

    #[test]
    fn a_close_while_the_config_is_read_answers_cancelled_and_leaves_no_request() {
        let (code, results, served) = bind_talk(config_held_open, Some(&CONFIG));
        assert_eq!(code, RESPONSE_CANCELLED);
        assert!(results.is_empty());
        assert!(!served);
    }

    #[test]
    fn a_bind_over_a_config_that_cannot_be_read_asks_nothing() {
        // The box is the test program here, which ends without an answer: Cancelled.
        let (code, _, _) = bind_talk(|| Ok(toml_edit::DocumentMut::new()), None);
        assert_eq!(code, RESPONSE_CANCELLED, "without a config it asks");
        let (code, results, served) = bind_talk(|| Err("a mistake".into()), None);
        assert_eq!(code, RESPONSE_OTHER);
        assert!(results.is_empty());
        assert!(!served);
    }

    #[test]
    fn a_close_before_a_bind_that_asks_nothing_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.toml");
        reprisefs::configfile::set_path(Some(config.clone()));
        let (code, results, served) = bind_talk(bound_config_held_open, Some(&BOUND_CONFIG));
        reprisefs::configfile::set_path(None);
        assert_eq!(code, RESPONSE_CANCELLED);
        assert!(results.is_empty());
        assert!(!config.exists());
        assert!(!served);
    }
}
