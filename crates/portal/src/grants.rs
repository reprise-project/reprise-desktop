//! The permissions to share the screen and to control the computer that the person remembered.
//!
//! xdg-desktop-portal keeps each as a token in the permission store, holds a copy while a session
//! uses it, and writes a screen share's copy back as the session ends, also where the person
//! forgot the permission meanwhile. So a token carries the id of the permission it belongs to,
//! and restores only while that id is listed here. Only an Allow with Remember lists one. A Forget
//! takes it off, and so does a token that comes back to the store after it left other than for a
//! start.
//!
//! One task owns the list. Before each question it takes in all the store said until then, so a
//! start and the token leaving the store for it are always seen in the bus's order.

use crate::stops::{Kind, Stops};
use crate::{SessionData, SessionKind, Sessions};
use futures_lite::{FutureExt, StreamExt};
use reprisebus::Signal;
use reprisebus::permissions::Entry;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use zbus::{OwnedVariant, Variant};

const STORE: &str = "org.freedesktop.impl.portal.PermissionStore";
const STORE_PATH: &str = "/org/freedesktop/impl/portal/PermissionStore";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Grant {
    kind: Kind,
    app: String,
    id: String,
    /// The persist mode the frontend keeps its token under, [`STORED`] or in its memory; 0 until
    /// a start was answered.
    persist: u32,
    /// Its token left the store and no start brought it yet.
    left: bool,
}

/// The persist mode of a token in the permission store.
const STORED: u32 = 2;

struct Book {
    list: Vec<Grant>,
    /// Where the list outlives the portal, a kind, an app id, an id and any `left` a line, between
    /// tabs; None keeps it in memory.
    file: Option<PathBuf>,
    /// `file` was not read yet, or could not be: it is not written over.
    unread: bool,
    /// What was forgotten while `unread`: a kind, an app and one grant's id, or None for each.
    missed: Vec<(Kind, String, Option<String>)>,
    unsaved: bool,
    /// The list was held against the store since the portal started; nothing restores before.
    swept: bool,
    /// Grants given up for another, whose tokens may be in the store: a kind, an app and an id.
    stale: Vec<(Kind, String, String)>,
}

const LEFT: &str = "left";

/// What `file` lists; a missing one lists nothing. Blocking.
fn read_list(file: &Path) -> std::io::Result<Vec<Grant>> {
    let text = match std::fs::read(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        read => read?,
    };
    let grant = |l: &str| {
        let mut parts = l.split('\t').map(String::from);
        Some(Grant {
            kind: Kind::from_word(&parts.next()?)?,
            app: parts.next()?,
            id: parts.next().filter(|id| !id.is_empty())?,
            persist: STORED,
            left: parts.next().is_some_and(|p| p == LEFT),
        })
    };
    let text = String::from_utf8_lossy(&text);
    Ok(text.lines().filter_map(grant).collect())
}

/// What the store's `Changed` carries: the table, the entry's id, whether it went, its data and
/// the apps it still allows.
type Changed = (
    String,
    String,
    bool,
    OwnedVariant,
    HashMap<String, Vec<String>>,
);

/// What a change in the store asks for besides the list's own.
#[derive(Debug, PartialEq, Eq)]
enum Then {
    Nothing,
    /// The app's remembered remote control left the store, for a Forget or a start of its own.
    ForbidPrompts(String),
    /// The entry restores nothing.
    Delete(Kind, String),
}

impl Book {
    fn new(file: Option<PathBuf>) -> Book {
        Book {
            list: Vec::new(),
            unread: file.is_some(),
            file,
            missed: Vec::new(),
            unsaved: false,
            swept: false,
            stale: Vec::new(),
        }
    }

    async fn read(&mut self) -> std::io::Result<()> {
        let Some(file) = self.file.clone().filter(|_| self.unread) else {
            return Ok(());
        };
        let mut listed = blocking::unblock(move || read_list(&file)).await?;
        for (kind, app, id) in std::mem::take(&mut self.missed) {
            let one = |g: &Grant| id.as_ref().is_none_or(|id| *id == g.id);
            listed.retain(|g| g.kind != kind || g.app != app || !one(g));
            self.unsaved = true;
        }
        self.list.append(&mut listed);
        self.unread = false;
        Ok(())
    }

    fn at(&mut self, kind: Kind, app: &str, id: &str) -> Option<&mut Grant> {
        (self.list.iter_mut()).find(|g| g.kind == kind && g.app == app && g.id == id)
    }

    fn stands(&mut self, kind: Kind, app: &str, id: &str) -> bool {
        self.swept && self.at(kind, app, id).is_some_and(|g| !g.left)
    }

    /// A start brings the token of grant `id`; whether it restores.
    fn claim(&mut self, kind: Kind, app: &str, id: &str) -> bool {
        if !self.swept {
            return false;
        }
        let Some(g) = self.at(kind, app, id) else {
            return false;
        };
        if std::mem::take(&mut g.left) {
            self.unsaved = true;
        }
        true
    }

    /// The person allowed `app` with Remember: `prior`, which the start brought, if it still
    /// stands, else a new grant. None without random bytes for its id.
    fn give(&mut self, kind: Kind, app: &str, prior: Option<String>) -> Option<String> {
        if let Some(id) = prior.filter(|id| self.stands(kind, app, id)) {
            return Some(id);
        }
        let id = crate::shares::random_id()?;
        self.list.push(Grant {
            kind,
            app: app.to_string(),
            id: id.clone(),
            persist: 0,
            left: false,
        });
        self.unsaved = true;
        Some(id)
    }

    /// A start on grant `id` is answered under `persist`: the id its token carries, None once the
    /// grant was forgotten. A running session of the grant writes its own token to the store as it
    /// ends, so under another mode the frontend would hold one id there and in its memory, and the
    /// one in memory would outlive a removal of the other. The grant goes on under a new id then.
    fn keep(&mut self, kind: Kind, app: &str, id: &str, persist: u32) -> Option<String> {
        if !self.stands(kind, app, id) {
            return None;
        }
        let g = self.at(kind, app, id)?;
        if g.persist == 0 {
            g.persist = persist;
        }
        if persist == 0 || g.persist == persist {
            return Some(id.to_string());
        }
        let new = crate::shares::random_id()?;
        (g.id, g.persist) = (new.clone(), persist);
        self.stale.push((kind, app.to_string(), id.to_string()));
        self.unsaved = true;
        Some(new)
    }

    fn drop_one(&mut self, kind: Kind, app: &str, id: &str) {
        self.drop_where(|g| g.kind == kind && g.app == app && g.id == id);
        (self.stale).push((kind, app.to_string(), id.to_string()));
    }

    fn revoke(&mut self, kind: Kind, app: &str) {
        self.drop_where(|g| g.kind == kind && g.app == app);
        if self.unread {
            self.missed.push((kind, app.to_string(), None));
            self.unsaved = true;
        }
    }

    fn drop_where(&mut self, gone: impl Fn(&Grant) -> bool) {
        let before = self.list.len();
        self.list.retain(|g| !gone(g));
        self.unsaved |= self.list.len() != before;
    }

    fn hear(&mut self, (table, entry, deleted, data, apps): &Changed) -> Then {
        let Some(kind) = Kind::of_table(table).filter(|_| crate::is_ours(data)) else {
            return Then::Nothing;
        };
        let token = kept_token(data);
        let here = |app: &str| !deleted && apps.contains_key(app);
        if !self.swept && token.as_ref().is_none_or(|(app, _)| here(app)) {
            return Then::Nothing;
        }
        match token {
            Some((app, id)) if !here(&app) => {
                let unread = self.unread;
                let Some(g) = self.at(kind, &app, &id) else {
                    if unread {
                        self.missed.push((kind, app, Some(id)));
                    }
                    return Then::Nothing;
                };
                g.left = true;
                self.unsaved = true;
                match kind {
                    Kind::Control => Then::ForbidPrompts(app),
                    Kind::Screen => Then::Nothing,
                }
            }
            Some((app, id)) => {
                if self.stands(kind, &app, &id) {
                    return Then::Nothing;
                }
                log::info!("{table}: the permission of {app:?} was forgotten; its token goes");
                self.drop_where(|g| g.kind == kind && g.app == app && g.id == id);
                Then::Delete(kind, entry.clone())
            }
            None if *deleted => Then::Nothing,
            None => Then::Delete(kind, entry.clone()),
        }
    }

    /// Hold the list against all the store has. A grant whose token is not there was forgotten
    /// while no portal ran, or lived in the frontend's memory. Returns the entries that restore
    /// nothing.
    fn sweep(&mut self, found: Vec<(Kind, Entry)>) -> Vec<(Kind, String)> {
        let (mut stay, mut dead) = (HashSet::new(), Vec::new());
        for (kind, e) in found {
            if !crate::is_ours(&e.data) {
                continue;
            }
            let token = kept_token(&e.data).filter(|(app, _)| e.apps.contains_key(app));
            match token.and_then(|(app, id)| self.at(kind, &app, &id).cloned()) {
                Some(g) if !g.left => drop(stay.insert(g)),
                _ => dead.push((kind, e.id)),
            }
        }
        self.drop_where(|g| !stay.contains(g));
        self.swept = true;
        dead
    }

    async fn save(&mut self) {
        if self.unread || !std::mem::take(&mut self.unsaved) {
            return;
        }
        let Some(file) = self.file.clone() else {
            return;
        };
        let line = |g: &Grant| {
            let left = if g.left { "\tleft" } else { "" };
            format!("{}\t{}\t{}{left}\n", g.kind.word(), g.app, g.id)
        };
        let text: String = self.list.iter().map(line).collect();
        let saved = blocking::unblock(move || crate::stops::write_state(&file, &text)).await;
        self.unsaved = !saved;
    }
}

/// The app and the grant's id in the data of a token the person remembered.
fn kept_token(data: &Variant<'_>) -> Option<(String, String)> {
    let (app, id, _) = crate::stored_grant(data)?;
    Some((app.to_string(), id.to_string()))
}

struct Turn {
    act: Box<dyn FnOnce(&mut Book) + Send>,
    /// Told once the list is saved, or could not be.
    done: async_channel::Sender<bool>,
}

#[derive(Clone)]
pub(crate) struct Grants(async_channel::Sender<Turn>);

/// The list's task before it runs; questions wait until it does.
pub(crate) struct Keeper {
    book: Book,
    turns: async_channel::Receiver<Turn>,
}

impl Grants {
    pub(crate) fn kept() -> (Grants, Keeper) {
        let dir = reprisexdg::state_home().unwrap_or_default();
        Grants::kept_in(dir.join("reprise-portal/remembered"))
    }

    fn kept_in(file: PathBuf) -> (Grants, Keeper) {
        let (turns, asked) = async_channel::unbounded();
        let book = Book::new(Some(file));
        (Grants(turns), Keeper { book, turns: asked })
    }

    /// `act`'s answer and whether the list is saved after it; None when the task is gone.
    async fn turn<T: Send + 'static>(
        &self,
        act: impl FnOnce(&mut Book) -> T + Send + 'static,
    ) -> Option<(T, bool)> {
        let (answer, answered) = async_channel::bounded(1);
        let (done, saved) = async_channel::bounded(1);
        let act = Box::new(move |b: &mut Book| drop(answer.try_send(act(b))));
        self.0.send(Turn { act, done }).await.ok()?;
        let saved = saved.recv().await.ok()?;
        Some((answered.try_recv().ok()?, saved))
    }

    /// Wait until the list was held against the store. A session is not made before, so none of
    /// its tokens leaves the store under the look.
    pub(crate) async fn ready(&self) {
        self.turn(|_| ()).await;
    }

    /// Whether the token of grant `id` a start of `app` brings restores.
    pub(crate) async fn claim(&self, kind: Kind, app: &str, id: &str) -> bool {
        let (app, id) = (app.to_string(), id.to_string());
        (self.turn(move |b| b.claim(kind, &app, &id)).await).is_some_and(|(yes, _)| yes)
    }

    /// Whether nobody forgot grant `id` since its start claimed it.
    pub(crate) async fn stands(&self, kind: Kind, app: &str, id: &str) -> bool {
        let (app, id) = (app.to_string(), id.to_string());
        (self.turn(move |b| b.stands(kind, &app, &id)).await).is_some_and(|(yes, _)| yes)
    }

    /// See [`Book::keep`].
    pub(crate) async fn keep(
        &self,
        kind: Kind,
        app: &str,
        id: &str,
        persist: u32,
    ) -> Option<String> {
        let (app, id) = (app.to_string(), id.to_string());
        (self.turn(move |b| b.keep(kind, &app, &id, persist)).await)?.0
    }

    /// The id of the grant the person gave `app` with Allow and Remember, `prior` where the start
    /// brought one that stands.
    pub(crate) async fn give(
        &self,
        kind: Kind,
        app: &str,
        prior: Option<String>,
    ) -> Option<String> {
        let app = app.to_string();
        (self.turn(move |b| b.give(kind, &app, prior)).await)?.0
    }

    /// The person allowed a start without Remember where grant `id` had asked again.
    pub(crate) async fn drop_one(&self, kind: Kind, app: &str, id: &str) {
        let (app, id) = (app.to_string(), id.to_string());
        self.turn(move |b| b.drop_one(kind, &app, &id)).await;
    }

    /// No token of `app` restores any more; whether that is saved.
    pub(crate) async fn revoke(&self, kind: Kind, app: &str) -> bool {
        let app = app.to_string();
        (self.turn(move |b| b.revoke(kind, &app)).await).is_some_and(|(_, saved)| saved)
    }

    /// The list kept in memory, with a keeper to run on a test's bus.
    #[cfg(test)]
    pub(crate) fn in_memory() -> (Grants, Keeper) {
        let (turns, asked) = async_channel::unbounded();
        let book = Book::new(None);
        (Grants(turns), Keeper { book, turns: asked })
    }

    /// The list on a bus without a permission store.
    #[cfg(test)]
    pub(crate) fn alone() -> Grants {
        let (grants, Keeper { mut book, turns }) = Grants::in_memory();
        book.swept = true;
        let run = async move {
            while let Ok(t) = turns.recv().await {
                (t.act)(&mut book);
                let _ = t.done.try_send(true);
            }
        };
        zruntime::spawn(run).detach();
        grants
    }

    /// List grant `id`, as an earlier Allow with Remember left it.
    #[cfg(test)]
    pub(crate) async fn list(&self, kind: Kind, app: &str, id: &str) {
        let (app, id) = (app.to_string(), id.to_string());
        self.turn(move |b| {
            if b.at(kind, &app, &id).is_none() {
                b.list.push(Grant {
                    kind,
                    app,
                    id,
                    persist: STORED,
                    left: false,
                });
            }
        })
        .await;
    }
}

enum Next {
    Heard(Option<Signal>),
    Asked(Result<Turn, async_channel::RecvError>),
}

impl Keeper {
    #[cfg(test)]
    pub(crate) fn list(&mut self, kind: Kind, app: &str, id: &str) {
        self.book.list.push(Grant {
            kind,
            app: app.to_string(),
            id: id.to_string(),
            persist: STORED,
            left: false,
        });
    }

    /// Runs for as long as the connection does.
    pub(crate) async fn run(self, conn: zbus::Connection, sessions: Sessions) {
        let Keeper { mut book, turns } = self;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(STORE)
            .path(STORE_PATH)
            .member("Changed")
            .build()
            .map(Into::into);
        let heard = match rule {
            Ok(rule) => reprisebus::required_signals(&conn, STORE, vec![rule]).await,
            Err(e) => Err(e),
        };
        let mut heard = match heard {
            Ok(h) => h,
            Err(e) => {
                log::warn!("remembered permissions: {e}; every start asks");
                return;
            }
        };
        let hear = |book: &mut Book, s: Signal| {
            let Signal::Message(m) = s else { return };
            let Ok(changed) = m.body().deserialize::<Changed>() else {
                return;
            };
            match book.hear(&changed) {
                Then::Nothing => {}
                Then::ForbidPrompts(app) => forbid_prompts(&sessions, &app),
                Then::Delete(kind, id) => {
                    zruntime::spawn(delete(conn.clone(), kind, id)).detach();
                }
            }
        };
        let mut asked: Option<Turn> = None;
        loop {
            // Also right before each answer, which would else rest on an earlier look that failed.
            if !book.swept {
                let mut early = Vec::new();
                let found = match book.read().await {
                    Ok(()) => {
                        let look = reprisebus::within(reprisebus::METHOD_TIMEOUT, stored(&conn));
                        reprisebus::draining(&mut heard, look, |s| early.push(s)).await
                    }
                    Err(e) => Err(e.into()),
                };
                match found {
                    Ok(found) => {
                        for (kind, id) in book.sweep(found) {
                            log::info!("{}: a token that restores nothing goes", kind.table());
                            zruntime::spawn(delete(conn.clone(), kind, id)).detach();
                        }
                    }
                    Err(e) => log::warn!("remembered permissions: {e}; every start asks"),
                }
                early.into_iter().for_each(|s| hear(&mut book, s));
            }
            let done = asked.take().map(|t| {
                (t.act)(&mut book);
                t.done
            });
            let stale = std::mem::take(&mut book.stale);
            if !stale.is_empty() {
                zruntime::spawn(delete_stale(conn.clone(), stale)).detach();
            }
            book.save().await;
            if let Some(done) = done {
                let _ = done.try_send(!book.unsaved);
            }
            let next = async { Next::Asked(turns.recv().await) }
                .or(async { Next::Heard(heard.next().await) })
                .await;
            match next {
                Next::Asked(Ok(t)) => asked = Some(t),
                Next::Heard(Some(s)) => hear(&mut book, s),
                Next::Asked(Err(_)) | Next::Heard(None) => return,
            }
            while let Some(Some(s)) = futures_lite::future::poll_once(heard.next()).await {
                hear(&mut book, s);
            }
        }
    }
}

/// Every token in the store, of both kinds.
async fn stored(conn: &zbus::Connection) -> zbus::Result<Vec<(Kind, Entry)>> {
    let mut found = Vec::new();
    for kind in Kind::ALL {
        let entries = reprisebus::permissions::entries(conn, kind.table()).await?;
        found.extend(entries.into_iter().map(|e| (kind, e)));
    }
    Ok(found)
}

/// Delete token `id`, which the frontend stores for one app alone.
async fn delete_entry(conn: &zbus::Connection, kind: Kind, id: &str) -> zbus::Result<()> {
    let body = (kind.table(), id);
    conn.call_method(Some(STORE), STORE_PATH, Some(STORE), "Delete", &body)
        .await?;
    Ok(())
}

async fn delete(conn: zbus::Connection, kind: Kind, id: String) {
    if let Err(e) = delete_entry(&conn, kind, &id).await {
        log::warn!("{}: a token stays: {e}", kind.table());
    }
}

/// Delete what the store has of the grants `stale`.
async fn delete_stale(conn: zbus::Connection, stale: Vec<(Kind, String, String)>) {
    let found = match stored(&conn).await {
        Ok(f) => f,
        Err(e) => return log::warn!("remembered permissions: old tokens may stay: {e}"),
    };
    for (kind, e) in found {
        let old = kept_token(&e.data).map(|(app, id)| (kind, app, id));
        if old.is_some_and(|t| stale.contains(&t)) {
            delete(conn.clone(), kind, e.id).await;
        }
    }
}

/// `app`'s running sessions may answer permission prompts no more; they go on.
fn forbid_prompts(sessions: &Sessions, app: &str) {
    let mut sessions = sessions.lock().unwrap();
    for s in sessions.values_mut().filter_map(SessionData::remote_mut) {
        if s.prompts && s.app_id == app {
            log::info!("RemoteDesktop: {app:?} may answer prompts no more");
            s.forbid_prompts();
        }
    }
}

/// What forgets a permission: Settings over the bus, and the balloon of a remembered start.
#[derive(Clone)]
pub(crate) struct Forget {
    pub(crate) grants: Grants,
    pub(crate) sessions: Sessions,
    /// None without the compositor's input link.
    pub(crate) stops: Option<Stops>,
    pub(crate) host_only: reprisebus::peer::HostOnly,
}

impl Forget {
    /// `app`'s next start of `kind` asks, whatever token it brings; its running session goes on.
    pub(crate) async fn forget(
        &self,
        conn: &zbus::Connection,
        kind: Kind,
        app: &str,
    ) -> zbus::Result<()> {
        let saved = self.grants.revoke(kind, app).await;
        if kind == Kind::Control {
            forbid_prompts(&self.sessions, app);
        }
        if let Some(stops) = &self.stops {
            stops.hold(kind, app, None);
        }
        for e in reprisebus::permissions::entries(conn, kind.table()).await? {
            if crate::is_ours(&e.data) && e.apps.contains_key(app) {
                delete_entry(conn, kind, &e.id).await?;
            }
        }
        match saved {
            true => Ok(()),
            false => Err(zbus::Error::Failure("the list was not saved".into())),
        }
    }

    /// Whether `app` shares the screen, or controls the computer, right now.
    fn runs(&self, kind: Kind, app: &str) -> bool {
        (self.sessions.lock().unwrap().values()).any(|s| match (&s.kind, kind) {
            (SessionKind::ScreenCast(c), Kind::Screen) => c.app_id == app && !c.casts.is_empty(),
            (SessionKind::RemoteDesktop(r), Kind::Control) => r.app_id == app && r.started(),
            _ => false,
        })
    }
}

#[zbus::interface(name = "org.reprise.Grants")]
impl Forget {
    /// Forget what `app_id` was allowed under the permission store's `table`, `screencast` or
    /// `remote-desktop`. Returns whether a session of it goes on now. Sandboxed callers are
    /// refused.
    #[zbus(name = "Forget")]
    async fn forget_table(
        &self,
        table: String,
        app_id: String,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<bool> {
        self.host_only.check(conn, &hdr).await?;
        let Some(kind) = Kind::of_table(&table) else {
            return Err(zbus::fdo::Error::InvalidArgs(format!("no table {table:?}")));
        };
        (self.forget(conn, kind, &app_id).await)
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        log::info!("{table}: the permission of {app_id:?} was forgotten");
        Ok(self.runs(kind, &app_id))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use zbus::object_server::SignalEmitter;

    /// The id of the grant a test's tokens carry.
    pub(crate) const ID: &str = "0123";
    const APP: &str = "org.example.A";
    const TOKEN: &str = "token";
    /// What a grant of each kind allows.
    const WHAT: [(Kind, &str); 2] = [
        (Kind::Screen, "output:DP-1"),
        (Kind::Control, "remote-desktop:3"),
    ];

    /// The store's entries by table and id: the apps with their values, and the data.
    pub(crate) type Rows =
        Arc<Mutex<BTreeMap<(String, String), (HashMap<String, Vec<String>>, OwnedVariant)>>>;
    type Row = (
        (String, String),
        (HashMap<String, Vec<String>>, OwnedVariant),
    );

    fn data(app: &str, id: &str, what: &str) -> OwnedVariant {
        let token = Variant::from(crate::kept_data(app, id, what));
        token.try_to_owned().unwrap()
    }

    fn yes(app: &str) -> HashMap<String, Vec<String>> {
        HashMap::from([(app.to_string(), vec!["yes".to_string()])])
    }

    /// `app`'s token `token` of `kind` for grant `id`, as the frontend stores it.
    pub(crate) fn row(kind: Kind, token: &str, app: &str, id: &str, what: &str) -> Row {
        let key = (kind.table().to_string(), token.to_string());
        (key, (yes(app), data(app, id, what)))
    }

    #[derive(Debug, zbus::DBusError)]
    #[zbus(prefix = "org.freedesktop.portal.Error")]
    enum StoreError {
        NotFound(String),
        #[zbus(error)]
        ZBus(zbus::Error),
    }

    /// The entry whose Lookup fails.
    const BROKEN: &str = "broken";

    /// xdg-desktop-portal's permission store.
    pub(crate) struct FakeStore(pub(crate) Rows);

    #[zbus::interface(name = "org.freedesktop.impl.portal.PermissionStore")]
    impl FakeStore {
        fn list(&self, table: String) -> Vec<String> {
            let rows = self.0.lock().unwrap();
            let ids = rows.keys().filter(|(t, _)| *t == table);
            ids.map(|(_, id)| id.clone()).collect()
        }

        fn lookup(
            &self,
            table: String,
            id: String,
        ) -> Result<(HashMap<String, Vec<String>>, OwnedVariant), StoreError> {
            if id == BROKEN {
                return Err(zbus::Error::Failure("no answer".into()).into());
            }
            let found = self.0.lock().unwrap().get(&(table, id)).cloned();
            found.ok_or_else(|| StoreError::NotFound("no such entry".into()))
        }

        async fn set(
            &self,
            table: String,
            _create: bool,
            id: String,
            apps: HashMap<String, Vec<String>>,
            data: OwnedVariant,
            #[zbus(signal_emitter)] to: SignalEmitter<'_>,
        ) -> Result<(), StoreError> {
            let row = (apps.clone(), data.clone());
            let key = (table.clone(), id.clone());
            self.0.lock().unwrap().insert(key, row);
            to.changed(&table, &id, false, &data, apps).await?;
            Ok(())
        }

        async fn delete(
            &self,
            table: String,
            id: String,
            #[zbus(signal_emitter)] to: SignalEmitter<'_>,
        ) -> Result<(), StoreError> {
            let gone = (self.0.lock().unwrap()).remove(&(table.clone(), id.clone()));
            let (_, data) = gone.ok_or_else(|| StoreError::NotFound("no such entry".into()))?;
            to.changed(&table, &id, true, &data, HashMap::new()).await?;
            Ok(())
        }

        #[zbus(signal)]
        async fn changed(
            to: &SignalEmitter<'_>,
            table: &str,
            id: &str,
            deleted: bool,
            data: &Variant<'_>,
            apps: HashMap<String, Vec<String>>,
        ) -> zbus::Result<()>;
    }

    /// A permission store and a portal's connection on a private bus. The portal keeps its list
    /// in `file`.
    struct Desk {
        _bus: crate::lockmode::tests::Bus,
        store: zbus::Connection,
        portal: zbus::Connection,
        rows: Rows,
        dir: tempfile::TempDir,
    }

    impl Desk {
        async fn new() -> Option<Desk> {
            let bus = crate::lockmode::tests::bus()?;
            let rows = Rows::default();
            let store = zbus::connection::Builder::address(bus.1.as_str())
                .serve_at(STORE_PATH, FakeStore(rows.clone()))
                .name(STORE)
                .build()
                .await
                .unwrap();
            let portal = crate::lockmode::tests::connect(&bus).await;
            Some(Desk {
                _bus: bus,
                store,
                portal,
                rows,
                dir: tempfile::tempdir().unwrap(),
            })
        }

        /// The list of a portal that starts now.
        fn start(&self) -> Forget {
            let (grants, keeper) = Grants::kept_in(self.dir.path().join("deep/remembered"));
            let sessions = Sessions::default();
            zruntime::spawn(keeper.run(self.portal.clone(), sessions.clone())).detach();
            Forget {
                grants,
                sessions,
                stops: None,
                host_only: Default::default(),
            }
        }

        /// The frontend writes `app`'s token for grant `id`. Called over the portal's own
        /// connection, so what the store says of it is there before the answer.
        async fn write(&self, kind: Kind, app: &str, id: &str, what: &str) {
            let body = (kind.table(), true, TOKEN, yes(app), data(app, id, what));
            let sent =
                (self.portal).call_method(Some(STORE), STORE_PATH, Some(STORE), "Set", &body);
            sent.await.unwrap();
        }

        /// The token leaves the store, for a start or by `flatpak permission-remove`.
        async fn remove(&self, kind: Kind) {
            delete_entry(&self.portal, kind, TOKEN).await.unwrap();
        }

        /// Whether the store loses its last token, within 5 s.
        async fn emptied(&self) -> bool {
            for _ in 0..500 {
                if self.rows.lock().unwrap().is_empty() {
                    return true;
                }
                async_io::Timer::after(std::time::Duration::from_millis(10)).await;
            }
            false
        }
    }

    /// Runs `$body` for a grant of each kind given to [`APP`] and its token in the store.
    macro_rules! each_kind {
        (|$desk:ident, $portal:ident, $kind:ident, $what:ident, $id:ident| $body:block) => {
            for ($kind, $what) in WHAT {
                zbus::block_on(async {
                    let Some($desk) = Desk::new().await else {
                        return;
                    };
                    let $portal = $desk.start();
                    let given = $portal.grants.give($kind, APP, None).await;
                    let $id = given.unwrap();
                    $desk.write($kind, APP, &$id, $what).await;
                    $body
                });
            }
        };
    }

    #[test]
    fn a_token_written_back_after_a_forget_restores_nothing_and_leaves_the_store() {
        each_kind!(|desk, portal, kind, what, id| {
            for way in ["Forget", "permission-remove"] {
                let id = match portal.grants.stands(kind, APP, &id).await {
                    true => id.clone(),
                    false => portal.grants.give(kind, APP, None).await.unwrap(),
                };
                desk.write(kind, APP, &id, what).await;
                match way {
                    "Forget" => portal.forget(&desk.portal, kind, APP).await.unwrap(),
                    _ => desk.remove(kind).await,
                }
                assert!(desk.rows.lock().unwrap().is_empty());
                desk.write(kind, APP, &id, what).await;
                assert!(!portal.grants.claim(kind, APP, &id).await, "{way} {kind:?}");
                assert!(desk.emptied().await, "{way} {kind:?}");
            }
        });
    }

    #[test]
    fn a_permission_given_after_a_forget_works_and_outlives_the_old_tokens_return() {
        each_kind!(|desk, portal, kind, what, id| {
            portal.forget(&desk.portal, kind, APP).await.unwrap();
            let new = portal.grants.give(kind, APP, Some(id.clone())).await;
            let new = new.unwrap();
            assert_ne!(new, id, "the forgotten one stays so");
            desk.write(kind, APP, &id, what).await;
            assert!(desk.emptied().await);
            desk.write(kind, APP, &new, what).await;
            let again = desk.start();
            for p in [&portal, &again] {
                assert!(p.grants.stands(kind, APP, &new).await, "{kind:?}");
                assert!(!p.grants.stands(kind, APP, &id).await, "{kind:?}");
            }
        });
    }

    #[test]
    fn a_start_takes_its_token_out_and_an_older_session_may_write_it_back() {
        each_kind!(|desk, portal, kind, what, id| {
            for _ in 0..2 {
                desk.remove(kind).await;
                assert!(portal.grants.claim(kind, APP, &id).await);
                desk.write(kind, APP, &id, what).await;
                assert!(portal.grants.stands(kind, APP, &id).await, "{kind:?}");
            }
            let other = "org.example.B";
            assert!(
                !portal.grants.claim(kind, other, &id).await,
                "another app's"
            );
            let wrong = Kind::ALL.into_iter().find(|k| *k != kind).unwrap();
            assert!(!portal.grants.claim(wrong, APP, &id).await);
        });
    }

    #[test]
    fn a_start_under_another_persist_mode_takes_the_grant_from_the_stored_token() {
        each_kind!(|desk, portal, kind, what, id| {
            let keep = |id: String, persist| {
                let grants = portal.grants.clone();
                async move { grants.keep(kind, APP, &id, persist).await }
            };
            assert_eq!(keep(id.clone(), 2).await.as_ref(), Some(&id));
            // A second start from the token, for as long as the program's connection lasts.
            desk.remove(kind).await;
            assert!(portal.grants.claim(kind, APP, &id).await);
            assert_eq!(keep(id.clone(), 0).await.as_ref(), Some(&id));
            // The first session ends before that start is answered.
            desk.write(kind, APP, &id, what).await;
            let once = keep(id.clone(), 1).await.unwrap();
            assert_ne!(once, id, "{kind:?}");
            assert!(desk.emptied().await, "{kind:?}");
            // Another session of the first grant ends, and the person removes what it wrote.
            desk.write(kind, APP, &id, what).await;
            let _ = delete_entry(&desk.portal, kind, TOKEN).await;
            assert!(!portal.grants.claim(kind, APP, &id).await, "{kind:?}");
            assert!(portal.grants.claim(kind, APP, &once).await, "{kind:?}");
            assert_eq!(keep(once.clone(), 1).await, Some(once));
        });
    }

    #[test]
    fn nothing_restores_or_goes_while_the_list_or_an_entry_cannot_be_read() {
        each_kind!(|desk, portal, kind, what, id| {
            portal.grants.ready().await;
            let file = desk.dir.path().join("deep/remembered");
            let aside = desk.dir.path().join("aside");
            let broken = (kind.table().to_string(), BROKEN.to_string());
            let token = (kind.table().to_string(), TOKEN.to_string());
            for way in ["the entry", "the list", "the list, and forgotten meanwhile"] {
                let list = way != "the entry";
                if list {
                    std::fs::rename(&file, &aside).unwrap();
                    std::fs::create_dir(&file).unwrap();
                } else {
                    let row = (yes(APP), data(APP, "other", what));
                    desk.rows.lock().unwrap().insert(broken.clone(), row);
                }
                let again = desk.start();
                assert!(!again.grants.claim(kind, APP, &id).await, "{way}");
                assert!(desk.rows.lock().unwrap().contains_key(&token), "{way}");
                let forgotten = way.ends_with("meanwhile");
                if forgotten {
                    let said = again.forget(&desk.portal, kind, APP).await;
                    assert!(said.is_err(), "not saved yet");
                    desk.write(kind, APP, &id, what).await;
                }
                if list {
                    std::fs::remove_dir(&file).unwrap();
                    std::fs::rename(&aside, &file).unwrap();
                } else {
                    desk.rows.lock().unwrap().remove(&broken);
                }
                assert_eq!(
                    again.grants.claim(kind, APP, &id).await,
                    !forgotten,
                    "{way}"
                );
            }
            assert!(desk.emptied().await);
        });
    }

    #[test]
    fn a_forget_leaves_the_apps_tokens_of_another_desktops_portal() {
        each_kind!(|desk, portal, kind, what, id| {
            assert!(!id.is_empty());
            let theirs = (kind.table().to_string(), "theirs".to_string());
            let data = Variant::from(("GNOME".to_string(), 1u32, Variant::from(what)));
            let row = (yes(APP), data.try_to_owned().unwrap());
            desk.rows.lock().unwrap().insert(theirs.clone(), row);
            portal.forget(&desk.portal, kind, APP).await.unwrap();
            let left: Vec<_> = desk.rows.lock().unwrap().keys().cloned().collect();
            assert_eq!(left, [theirs]);
        });
    }

    #[test]
    fn a_forget_lasts_over_a_restart_of_the_portal() {
        each_kind!(|desk, portal, kind, what, id| {
            let again = desk.start();
            assert!(again.grants.stands(kind, APP, &id).await, "kept otherwise");
            // The portal heard of the removal and died; the token came back before the next.
            desk.remove(kind).await;
            portal.grants.ready().await;
            desk.write(kind, "org.example.B", "other", what).await;
            let file = desk.dir.path().join("deep/remembered");
            let line = format!("{}\t{APP}\t{id}\tleft\n", kind.word());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), line);
            desk.rows.lock().unwrap().clear();
            let (key, back) = row(kind, TOKEN, APP, &id, what);
            desk.rows.lock().unwrap().insert(key, back);
            let again = desk.start();
            assert!(!again.grants.claim(kind, APP, &id).await, "{kind:?}");
            assert!(desk.emptied().await);
        });
    }

    #[test]
    fn a_token_removed_while_no_portal_runs_restores_nothing_once_it_is_back() {
        each_kind!(|desk, portal, kind, what, id| {
            portal.grants.ready().await;
            desk.rows.lock().unwrap().clear();
            let again = desk.start();
            again.grants.ready().await;
            desk.write(kind, APP, &id, what).await;
            assert!(!again.grants.claim(kind, APP, &id).await, "{kind:?}");
        });
    }

    #[test]
    fn settings_forgets_over_the_bus_and_a_sandboxed_caller_may_not() {
        each_kind!(|desk, portal, kind, what, id| {
            assert!(!what.is_empty());
            let nowhere = reprisebus::peer::HostOnly::under(desk.dir.path());
            for (host_only, refused) in [(nowhere, true), (Default::default(), false)] {
                let forget = Forget {
                    host_only,
                    ..portal.clone()
                };
                reprisebus::testbus::serve(&desk.portal, crate::PATH, forget).await;
                let portal_name = desk.portal.unique_name().map(|n| n.to_string());
                let body = (kind.table(), APP);
                let iface = Some("org.reprise.Grants");
                let sent = (desk.store)
                    .call_method(portal_name.as_deref(), crate::PATH, iface, "Forget", &body)
                    .await;
                let goes_on = sent.ok().map(|r| r.body().deserialize::<bool>().unwrap());
                assert_eq!(goes_on, (!refused).then_some(false));
                assert_eq!(portal.grants.stands(kind, APP, &id).await, refused);
                let server = desk.portal.object_server();
                server.remove::<Forget, _>(crate::PATH).await.unwrap();
            }
            assert!(desk.rows.lock().unwrap().is_empty());
        });
    }

    #[test]
    fn only_this_portals_tokens_are_deleted_at_its_start() {
        zbus::block_on(async {
            let Some(desk) = Desk::new().await else {
                return;
            };
            let token = |vendor: &str, version: u32| {
                let text = Variant::from(format!("{APP}:output:DP-1"));
                let token = (vendor.to_string(), version, text.try_to_owned().unwrap());
                Variant::from(token).try_to_owned().unwrap()
            };
            let rows = [
                ("earlier", token(crate::RESTORE_VENDOR, 3)),
                ("theirs", token("GNOME", 1)),
            ];
            for (id, data) in rows {
                let key = (Kind::Screen.table().to_string(), id.to_string());
                desk.rows.lock().unwrap().insert(key, (yes(APP), data));
            }
            desk.start().grants.ready().await;
            for _ in 0..500 {
                if desk.rows.lock().unwrap().len() == 1 {
                    break;
                }
                async_io::Timer::after(std::time::Duration::from_millis(10)).await;
            }
            let left: Vec<_> = desk.rows.lock().unwrap().keys().cloned().collect();
            assert_eq!(left, [("screencast".to_string(), "theirs".to_string())]);
        });
    }

    #[test]
    fn nothing_restores_or_is_deleted_while_the_store_does_not_answer() {
        let mut book = Book::new(None);
        let id = book.give(Kind::Screen, APP, None).unwrap();
        assert!(!book.claim(Kind::Screen, APP, &id));
        let ((table, token), (apps, data)) = row(Kind::Screen, TOKEN, APP, &id, "output:DP-1");
        let written = (table, token, false, data, apps);
        assert_eq!(book.hear(&written), Then::Nothing);
        let entry = Entry {
            id: TOKEN.into(),
            apps: yes(APP),
            data: written.3,
        };
        assert_eq!(book.sweep(vec![(Kind::Screen, entry)]), []);
        assert!(book.claim(Kind::Screen, APP, &id));
    }
}
