//! The Secret Service: search, store and delete passwords by attributes. The service's own prompt
//! unlocks a locked collection or makes a missing one, only for a caller that passes an [`Until`].
//! It ends with the person's answer, when the service leaves the bus, or when the `Until` ends,
//! which dismisses it.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt;
use std::pin::{Pin, pin};
use std::time::Duration;

use futures_util::StreamExt;
use zbus::Connection;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};
use zeroize::Zeroizing;

const NAME: &str = "org.freedesktop.secrets";
const PATH: &str = "/org/freedesktop/secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const SESSION: &str = "org.freedesktop.Secret.Session";
const PROMPT: &str = "org.freedesktop.Secret.Prompt";

/// How long one call to the service may take. A prompt's wait is not a call.
pub const CALL: Duration = Duration::from_secs(5);

/// How long the blocking [`Secrets::lookup`] and [`Secrets::store`] wait on the keyring's
/// prompt: time to type a keyring password, after which a prompt nobody answers frees the thread.
pub const PROMPT_WAIT: Duration = Duration::from_secs(120);
pub const APPEAR_POLL: Duration = Duration::from_millis(100);

/// The compositor view that gives each keyring prompt the keyboard, and the turn its prompts take
/// one at a time, as gnome-keyring shows them, so the window a grant focuses is that prompt's.
/// Built once per view; every [`Secrets`] armed with a clone shares the turn.
#[derive(Clone)]
pub struct Arming {
    view: String,
    /// The compositor's pid: each arm goes to the view name's owner only when it is this process.
    compositor: u32,
    turn: std::sync::Arc<futures_util::lock::Mutex<()>>,
}

impl Arming {
    pub fn new(view: String, compositor: u32) -> Arming {
        Arming {
            view,
            compositor,
            turn: Default::default(),
        }
    }
}

/// Ends a wait on the service's prompt early; the prompt is then dismissed.
pub type Until<'a> = Pin<&'a mut (dyn Future<Output = ()> + Send)>;

/// `(session, parameters, value, content type)`, the spec's Secret struct.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[derive(Debug)]
pub enum Error {
    /// A call failed or took longer than [`CALL`].
    Bus(zbus::Error),
    /// The service wants its prompt, and the caller allowed none.
    Locked,
    /// The prompt was dismissed or ended early, or the service left the bus during it.
    Dismissed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Bus(e) => write!(f, "{e}"),
            Error::Locked => f.write_str("the keyring is locked"),
            Error::Dismissed => f.write_str("the keyring's prompt was dismissed"),
        }
    }
}

impl From<zbus::Error> for Error {
    fn from(e: zbus::Error) -> Error {
        Error::Bus(e)
    }
}

pub struct Found {
    pub attributes: HashMap<String, String>,
    pub secret: Zeroizing<String>,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub path: OwnedObjectPath,
    /// Empty for a locked item whose attributes the service would not give.
    pub attributes: HashMap<String, String>,
    /// Its collection is locked: its secret can't be read, nor the item deleted.
    pub locked: bool,
}

/// What [`Secrets::drop_others`] leaves under the attributes it was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Nothing,
    /// The secret it was given alone.
    Same,
    /// Maybe another secret: a locked item, one that could not be read or deleted, or no answer.
    Other,
}

/// A session with the Secret Service. The secret travels in the clear over the session bus
/// (the spec's `plain` algorithm), which only this user's processes can reach.
pub struct Secrets {
    conn: Connection,
    session: OwnedObjectPath,
    /// Asked to give each prompt the keyboard before it shows; its turn is held from the arm to
    /// the disarm.
    arm: Option<Arming>,
}

/// Whether a Secret Service is running or can be started on the session bus.
pub fn available() -> bool {
    let Ok(conn) = crate::session() else {
        return false;
    };
    let call = |method: &str| -> Option<zbus::Message> {
        crate::wait(conn.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            method,
            &(),
        ))
        .ok()
    };
    ["ListNames", "ListActivatableNames"].iter().any(|m| {
        call(m)
            .and_then(|r| r.body().deserialize::<Vec<String>>().ok())
            .is_some_and(|names| names.iter().any(|n| n == NAME))
    })
}

/// Whether the default collection exists and is unlocked, so a store needs no prompt. False too
/// when a call fails or takes longer than [`CALL`].
pub async fn default_unlocked(conn: &Connection) -> bool {
    let alias = async {
        let call = conn.call_method(Some(NAME), PATH, Some(SERVICE), "ReadAlias", &("default",));
        let path: OwnedObjectPath = crate::within(CALL, call).await?.body().deserialize()?;
        if path.as_str() == "/" {
            return Ok(false);
        }
        let get = (COLLECTION, "Locked");
        let call = conn.call_method(
            Some(NAME),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &get,
        );
        let locked: OwnedVariant = crate::within(CALL, call).await?.body().deserialize()?;
        Ok::<_, zbus::Error>(bool::try_from(locked).is_ok_and(|l| !l))
    };
    alias
        .await
        .inspect_err(|e| log::info!("no unlocked keyring ({e})"))
        .unwrap_or(false)
}

/// The service refused a call on a locked collection instead of offering its prompt.
fn is_locked(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::MethodError(name, ..)
        if name.as_str() == "org.freedesktop.Secret.Error.IsLocked")
}

impl Secrets {
    /// A session with the service, started if it is not running. `None` without one.
    pub fn open() -> Option<Secrets> {
        let conn = crate::session().ok()?;
        crate::wait(Secrets::connect(conn))
            .inspect_err(|e| log::info!("no Secret Service ({e})"))
            .ok()
    }

    /// A session with the service on `conn`, started if it is not running.
    pub async fn connect(conn: Connection) -> zbus::Result<Secrets> {
        let body = ("plain", Variant::from(""));
        let call = conn.call_method(Some(NAME), PATH, Some(SERVICE), "OpenSession", &body);
        let reply = crate::within(CALL, call).await?;
        let (_, session): (OwnedVariant, OwnedObjectPath) = reply.body().deserialize()?;
        Ok(Secrets {
            conn,
            session,
            arm: None,
        })
    }

    /// Asks the compositor `arming` names to give each prompt's window the keyboard while that
    /// prompt is up ([`crate::view::arm_keyring_prompt`]).
    pub fn arming(self, arming: Arming) -> Secrets {
        Secrets {
            arm: Some(arming),
            ..self
        }
    }

    pub async fn close(self) {
        if let Err(e) = self
            .call(self.session.as_str(), SESSION, "Close", &())
            .await
        {
            log::debug!("cannot close the Secret Service session: {e}");
        }
    }

    async fn call<B>(
        &self,
        path: &str,
        iface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<zbus::Message>
    where
        B: serde::ser::Serialize + zbus::DynamicType,
    {
        let call = self
            .conn
            .call_method(Some(NAME), path, Some(iface), method, body);
        crate::within(CALL, call).await
    }

    /// The unlocked item saved last (then with fewest attributes) that `fits` takes, from the first
    /// of `queries` with one. If every match is locked the unlock prompt comes first, until `stop`.
    pub fn lookup(
        &self,
        queries: &[HashMap<&str, &str>],
        fits: impl Fn(&HashMap<String, String>) -> bool,
        stop: impl Future<Output = ()> + Send,
    ) -> Option<Found> {
        crate::wait(async {
            let mut until: Until<'_> = pin!(futures_lite::future::or(stop, prompt_wait()));
            for attributes in queries {
                let items = self.search(attributes, Some(until.as_mut())).await.ok()?;
                let dismissed = !items.is_empty() && items.iter().all(|i| i.locked);
                let mut newest: Option<((u64, Reverse<usize>), Item)> = None;
                for item in items {
                    if item.locked || !fits(&item.attributes) {
                        continue;
                    }
                    let at = self.modified(&item.path).await.unwrap_or_else(|e| {
                        log::info!("no Modified of {} ({e})", item.path.as_str());
                        0
                    });
                    let rank = (at, Reverse(item.attributes.len()));
                    if newest.as_ref().is_none_or(|(best, _)| rank > *best) {
                        newest = Some((rank, item));
                    }
                }
                if let Some((_, item)) = newest {
                    let secret = self.secret(&item).await.ok()?;
                    return Some(Found {
                        attributes: item.attributes,
                        secret,
                    });
                }
                // The next query would ask again.
                if dismissed {
                    return None;
                }
            }
            None
        })
    }

    /// [`Self::write`], blocking, after which [`Self::lookup`] takes this item for the newest. The
    /// service's prompt ends after [`PROMPT_WAIT`].
    pub fn store(
        &self,
        label: &str,
        attributes: &HashMap<&str, &str>,
        secret: &str,
    ) -> Result<(), String> {
        let mut until: Until<'_> = pin!(prompt_wait());
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        crate::wait(async {
            let written = self.write(label, attributes, secret, Some(until.as_mut()));
            let Some(item) = written.await? else {
                return Ok(());
            };
            // gnome-keyring leaves the date of an item that gets the secret it has.
            if self.modified(&item).await.is_ok_and(|at| at < since)
                && let Err(e) = (self.renew(&item, label, attributes, secret, until)).await
            {
                log::info!("cannot renew the date of a password saved again ({e})");
            }
            Ok(())
        })
        .map_err(|e: Error| e.to_string())
    }

    /// Puts a new item in the place of `old`, which goes last so that a failure loses nothing.
    async fn renew(
        &self,
        old: &OwnedObjectPath,
        label: &str,
        attributes: &HashMap<&str, &str>,
        secret: &str,
        until: Until<'_>,
    ) -> Result<(), Error> {
        let made = self.create(label, attributes, secret, false, Some(until));
        match made.await? {
            Some(new) if new != *old => self.delete_at(old).await,
            _ => Ok(()),
        }
    }

    /// The items whose attributes include every one of `attributes`. When every match is locked
    /// and `unlock` is given, the service's prompt unlocks them first; dismissed, they stay
    /// locked.
    pub async fn search(
        &self,
        attributes: &HashMap<&str, &str>,
        unlock: Option<Until<'_>>,
    ) -> Result<Vec<Item>, Error> {
        let (mut unlocked, mut locked) = self.paths(attributes).await?;
        if let Some(mut until) = unlock
            && unlocked.is_empty()
            && !locked.is_empty()
        {
            match self.unlock(&locked, &mut until).await {
                Ok(()) => (unlocked, locked) = self.paths(attributes).await?,
                Err(Error::Dismissed) => {}
                Err(e) => return Err(e),
            }
        }
        let mut items = Vec::with_capacity(unlocked.len() + locked.len());
        let tagged = unlocked.into_iter().map(|p| (p, false));
        for (path, locked) in tagged.chain(locked.into_iter().map(|p| (p, true))) {
            let attributes = match self.attributes(&path).await {
                Ok(a) => a,
                // Kept, so a delete still finds it locked.
                Err(e) if locked => {
                    log::debug!("no attributes for the locked {}: {e}", path.as_str());
                    HashMap::new()
                }
                Err(e) => {
                    log::info!(
                        "skipping {}: cannot read its attributes ({e})",
                        path.as_str()
                    );
                    continue;
                }
            };
            items.push(Item {
                path,
                attributes,
                locked,
            });
        }
        Ok(items)
    }

    /// The secret of `item`, which must be unlocked, as text.
    pub async fn secret(&self, item: &Item) -> Result<Zeroizing<String>, Error> {
        self.secret_at(&item.path).await
    }

    async fn secret_at(&self, item: &OwnedObjectPath) -> Result<Zeroizing<String>, Error> {
        let body = (vec![item], &self.session);
        let reply = self.call(PATH, SERVICE, "GetSecrets", &body).await?;
        let secrets: HashMap<OwnedObjectPath, Secret> = reply.body().deserialize()?;
        let mut text = None;
        for (path, (_, _, value, _)) in secrets {
            let value = Zeroizing::new(value);
            if path == *item {
                text = std::str::from_utf8(&value)
                    .ok()
                    .map(|t| Zeroizing::new(t.to_owned()));
            }
        }
        text.ok_or_else(|| Error::Bus(zbus::Error::Failure("no text secret".into())))
    }

    /// Deletes `item`. [`Error::Locked`] when the service wants its prompt for that, which is
    /// dismissed unshown.
    pub async fn delete(&self, item: &Item) -> Result<(), Error> {
        self.delete_at(&item.path).await
    }

    async fn delete_at(&self, item: &OwnedObjectPath) -> Result<(), Error> {
        let reply = self.call(item.as_str(), ITEM, "Delete", &()).await?;
        let shown: OwnedObjectPath = reply.body().deserialize()?;
        if shown.as_str() == "/" {
            return Ok(());
        }
        self.dismiss(&shown, None).await;
        Err(Error::Locked)
    }

    /// Stores `secret` in the default collection, replacing an item with the same `attributes`. The
    /// service's `prompt` unlocks a locked collection or makes a missing one; without it that is
    /// [`Error::Locked`]. The new item's path, when the service names it.
    pub async fn write(
        &self,
        label: &str,
        attributes: &HashMap<&str, &str>,
        secret: &str,
        prompt: Option<Until<'_>>,
    ) -> Result<Option<OwnedObjectPath>, Error> {
        self.create(label, attributes, secret, true, prompt).await
    }

    /// [`Self::write`]; without `replace` an item with the same attributes stays beside the new.
    async fn create(
        &self,
        label: &str,
        attributes: &HashMap<&str, &str>,
        secret: &str,
        replace: bool,
        mut prompt: Option<Until<'_>>,
    ) -> Result<Option<OwnedObjectPath>, Error> {
        let collection = match self.default_collection().await? {
            Some(c) => c,
            None => self.create_default(prompt.as_mut()).await?,
        };
        let props: HashMap<&str, Variant> = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Variant::from(label)),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Variant::from(attributes.clone()),
            ),
        ]);
        let value = Zeroizing::new(secret.as_bytes().to_vec());
        let secret = (
            &self.session,
            Vec::<u8>::new(),
            value.as_slice(),
            "text/plain",
        );
        let body = (props, secret, replace);
        let create = || self.call(collection.as_str(), COLLECTION, "CreateItem", &body);
        let reply = match create().await {
            Err(e) if is_locked(&e) => {
                let Some(until) = prompt.as_mut() else {
                    return Err(Error::Locked);
                };
                self.unlock(std::slice::from_ref(&collection), until)
                    .await?;
                create().await?
            }
            r => r?,
        };
        let (item, shown): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize()?;
        if shown.as_str() == "/" {
            return Ok(Some(item));
        }
        let result = self.prompt(&shown, prompt.as_mut()).await?;
        Ok(OwnedObjectPath::try_from(result).ok())
    }

    /// Whether an unlocked item with `attributes` holds `secret` within `wait`: a store by another
    /// process, such as a secret agent's SaveSecrets, lands after the call that caused it returns.
    pub async fn holds(
        &self,
        attributes: &HashMap<&str, &str>,
        secret: &str,
        since: u64,
        wait: Duration,
    ) -> bool {
        let end = std::time::Instant::now() + wait;
        // Read when first seen and at the end only: a read leaves the secret in the reply's buffer,
        // and a service may tell the person of each one.
        let mut read = Vec::new();
        loop {
            let last = std::time::Instant::now() >= end;
            match self.paths(attributes).await {
                Ok((unlocked, _)) => {
                    for item in unlocked {
                        if self.written(&item, since).await {
                            return true;
                        }
                        if !last && read.contains(&item) {
                            continue;
                        }
                        if self.equals(&item, secret).await {
                            return true;
                        }
                        read.push(item);
                    }
                }
                Err(e) => log::info!("no search of the keyring ({e})"),
            }
            if last {
                return false;
            }
            async_io::Timer::after(APPEAR_POLL).await;
        }
    }

    /// `Modified` at or after `since` (Unix seconds) is a yes unread, as what stored the secret may
    /// have rewritten it. An older one says nothing: gnome-keyring keeps it for an equal secret.
    async fn written(&self, item: &OwnedObjectPath, since: u64) -> bool {
        match self.modified(item).await {
            Ok(at) => at >= since,
            Err(e) => {
                log::info!("no Modified of {} ({e})", item.as_str());
                false
            }
        }
    }

    async fn equals(&self, item: &OwnedObjectPath, secret: &str) -> bool {
        match self.secret_at(item).await {
            Ok(held) => same(&held, secret),
            Err(e) => {
                log::info!("no secret of {} ({e})", item.as_str());
                false
            }
        }
    }

    /// Deletes each unlocked item with `attributes` whose secret was read and is not `secret`.
    pub async fn drop_others(&self, attributes: &HashMap<&str, &str>, secret: &str) -> Left {
        let (unlocked, locked) = match self.paths(attributes).await {
            Ok(found) => found,
            Err(e) => {
                log::info!("no search of the keyring ({e})");
                return Left::Other;
            }
        };
        let (mut kept, mut other) = (false, !locked.is_empty());
        for item in &unlocked {
            let gone = match self.secret_at(item).await {
                Ok(held) if same(&held, secret) => {
                    kept = true;
                    continue;
                }
                Ok(_) => self.delete_at(item).await,
                Err(e) => Err(e),
            };
            if let Err(e) = gone {
                log::warn!("{} stays: {e}", item.as_str());
                other = true;
            }
        }
        match (other, kept) {
            (true, _) => Left::Other,
            (false, true) => Left::Same,
            (false, false) => Left::Nothing,
        }
    }

    async fn paths(
        &self,
        attributes: &HashMap<&str, &str>,
    ) -> Result<(Vec<OwnedObjectPath>, Vec<OwnedObjectPath>), Error> {
        let reply = self
            .call(PATH, SERVICE, "SearchItems", &(attributes,))
            .await?;
        Ok(reply.body().deserialize()?)
    }

    async fn modified(&self, item: &OwnedObjectPath) -> Result<u64, Error> {
        let body = (ITEM, "Modified");
        let reply = self
            .call(
                item.as_str(),
                "org.freedesktop.DBus.Properties",
                "Get",
                &body,
            )
            .await?;
        let at: OwnedVariant = reply.body().deserialize()?;
        Ok(u64::try_from(at)?)
    }

    async fn attributes(&self, item: &OwnedObjectPath) -> Result<HashMap<String, String>, Error> {
        let body = (ITEM, "Attributes");
        let reply = self
            .call(
                item.as_str(),
                "org.freedesktop.DBus.Properties",
                "Get",
                &body,
            )
            .await?;
        let attrs: OwnedVariant = reply.body().deserialize()?;
        Ok(HashMap::<String, String>::try_from(attrs)?)
    }

    /// The collection the default alias names. An item made in it gets a path of the form a
    /// search reports; made through the alias, gnome-keyring names it under the alias.
    async fn default_collection(&self) -> Result<Option<OwnedObjectPath>, Error> {
        let reply = self.call(PATH, SERVICE, "ReadAlias", &("default",)).await?;
        let path: OwnedObjectPath = reply.body().deserialize()?;
        Ok((path.as_str() != "/").then_some(path))
    }

    async fn create_default(
        &self,
        prompt: Option<&mut Until<'_>>,
    ) -> Result<OwnedObjectPath, Error> {
        if prompt.is_none() {
            return Err(Error::Locked);
        }
        let props: HashMap<&str, Variant> = HashMap::from([(
            "org.freedesktop.Secret.Collection.Label",
            Variant::from("Default keyring"),
        )]);
        let reply = self
            .call(PATH, SERVICE, "CreateCollection", &(props, "default"))
            .await?;
        let (made, shown): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize()?;
        if made.as_str() != "/" {
            return Ok(made);
        }
        let result = self.prompt(&shown, prompt).await?;
        Ok(OwnedObjectPath::try_from(result)?)
    }

    async fn unlock(&self, items: &[OwnedObjectPath], until: &mut Until<'_>) -> Result<(), Error> {
        let reply = self.call(PATH, SERVICE, "Unlock", &(items,)).await?;
        let (_, shown): (Vec<OwnedObjectPath>, OwnedObjectPath) = reply.body().deserialize()?;
        self.prompt(&shown, Some(until)).await.map(drop)
    }

    /// Runs the service's prompt at `shown` ("/" is none) once it holds [`Arming`]'s turn, and
    /// waits for the person's answer. [`Error::Locked`] without `until`; [`Error::Dismissed`] when
    /// dismissed, when `until` ended first, or when the service left the bus.
    async fn prompt(
        &self,
        shown: &OwnedObjectPath,
        until: Option<&mut Until<'_>>,
    ) -> Result<OwnedVariant, Error> {
        if shown.as_str() == "/" {
            return Ok(OwnedVariant::from(true));
        }
        let Some(until) = until else {
            return Err(Error::Locked);
        };
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(shown.as_str())
            .interface(PROMPT)
            .member("Completed")
            .build()?;
        // A service may address Completed to the caller alone instead of broadcasting it.
        let stream = crate::owner_signals(&self.conn, NAME, vec![rule.into()]).await;
        let _turn = match &self.arm {
            Some(arming) => {
                let turn = async { Some(arming.turn.lock().await) };
                let ended = async {
                    until.as_mut().await;
                    None
                };
                let Some(turn) = futures_lite::future::or(turn, ended).await else {
                    return Err(Error::Dismissed);
                };
                Some(turn)
            }
            None => None,
        };
        // An arm the compositor holds may outlast `until`; then the prompt is never shown.
        let armed = async { Some(self.arm().await) };
        let ended = async {
            until.as_mut().await;
            None
        };
        let Some(armed) = futures_lite::future::or(armed, ended).await else {
            return Err(Error::Dismissed);
        };
        let armed = armed
            .as_ref()
            .map(|(owner, serial)| (owner.as_str(), *serial));
        let answer = self.answer(shown, stream, until, armed).await;
        if let Some((owner, serial)) = armed
            && let Err(e) = crate::view::disarm_keyring_prompt(&self.conn, owner, serial).await
        {
            log::info!("cannot end the prompt's grant ({owner}: {e})");
        }
        answer
    }

    /// The unique name of the compositor that gave the next prompt the keyboard and the grant's
    /// serial, if one did. Its disarm and close go to that name, never to whoever holds the view
    /// name by then.
    async fn arm(&self) -> Option<(String, u64)> {
        let arming = self.arm.as_ref()?;
        let view = arming.view.as_str();
        let owner = match crate::view::owner(&self.conn, view, arming.compositor).await {
            Ok(owner) => owner,
            Err(e) => {
                log::info!("the prompt maps without the keyboard ({e})");
                return None;
            }
        };
        match crate::view::arm_keyring_prompt(&self.conn, &owner).await {
            Ok(serial) => Some((owner, serial)),
            Err(e) => {
                log::info!("the prompt maps without the keyboard ({view} at {owner}: {e})");
                None
            }
        }
    }

    /// Shows the prompt at `shown` and waits on `stream` for its Completed ([`Self::prompt`]),
    /// with the grant `armed` ([`Self::arm`]).
    async fn answer(
        &self,
        shown: &OwnedObjectPath,
        mut stream: futures_util::stream::BoxStream<'static, crate::Signal>,
        until: &mut Until<'_>,
        armed: Option<(&str, u64)>,
    ) -> Result<OwnedVariant, Error> {
        if futures_lite::future::poll_once(until.as_mut())
            .await
            .is_some()
        {
            return Err(Error::Dismissed);
        }
        if let Err(e) = self.call(shown.as_str(), PROMPT, "Prompt", &("",)).await {
            self.dismiss(shown, armed.filter(|_| may_show(&e))).await;
            return Err(e.into());
        }
        let completed = async { Some(stream.next().await) };
        let ended = async {
            until.as_mut().await;
            None
        };
        match futures_lite::future::or(completed, ended).await {
            Some(Some(crate::Signal::Message(msg))) => {
                let (dismissed, result): (bool, OwnedVariant) = msg.body().deserialize()?;
                if dismissed {
                    Err(Error::Dismissed)
                } else {
                    Ok(result)
                }
            }
            Some(_) => {
                log::info!("the Secret Service left the bus during its prompt");
                Err(Error::Dismissed)
            }
            None => {
                self.dismiss(shown, armed).await;
                Err(Error::Dismissed)
            }
        }
    }

    /// Withdraws the prompt at `shown`, and has the compositor close grant `armed`'s prompt window
    /// ([`crate::view::close_keyring_prompt`]).
    async fn dismiss(&self, shown: &OwnedObjectPath, armed: Option<(&str, u64)>) {
        if let Err(e) = self.call(shown.as_str(), PROMPT, "Dismiss", &()).await {
            log::info!("cannot dismiss the keyring's prompt: {e}");
        }
        if let Some((owner, serial)) = armed
            && let Err(e) = crate::view::close_keyring_prompt(&self.conn, owner, serial).await
        {
            log::info!("cannot close the prompt's window ({owner}: {e})");
        }
    }
}

/// Whether a prompt whose `Prompt` call failed with `e` may still show its window: an error reply
/// (zbus reads the standard names as `FDO`) means the service never showed it; a timeout or a
/// broken connection leaves that open.
fn may_show(e: &zbus::Error) -> bool {
    !matches!(e, zbus::Error::MethodError(..) | zbus::Error::FDO(_))
}

/// Reads both to the end, so the time tells nothing of where they differ.
fn same(a: &str, b: &str) -> bool {
    let differ = (a.bytes().zip(b.bytes())).fold(0, |d, (a, b)| d | (a ^ b));
    a.len() == b.len() && differ == 0
}

/// Ends after [`PROMPT_WAIT`]: an [`Until`] for a prompt nothing else ends.
pub async fn prompt_wait() {
    async_io::Timer::after(PROMPT_WAIT).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::bus;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::mpsc;

    const PROMPT_PATH: &str = "/org/freedesktop/secrets/prompt/p1";

    /// Where a test's service and view report what they saw: `log` for the assertions, `tell`
    /// for an `until` to end on ([`told`]).
    #[derive(Clone)]
    struct Seen {
        log: mpsc::Sender<&'static str>,
        tell: async_channel::Sender<&'static str>,
    }

    impl Seen {
        fn new() -> (
            Seen,
            mpsc::Receiver<&'static str>,
            async_channel::Receiver<&'static str>,
        ) {
            let (log, logged) = mpsc::channel();
            let (tell, told) = async_channel::unbounded();
            (Seen { log, tell }, logged, told)
        }

        fn saw(&self, what: &'static str) {
            let _ = self.log.send(what);
            self.tell(what);
        }

        fn tell(&self, what: &'static str) {
            let _ = self.tell.try_send(what);
        }
    }

    /// An `until` that ends once the test's service or view tells `what`; fails the test after
    /// [`crate::testbus::CEILING`].
    async fn told(tell: &async_channel::Receiver<&'static str>, what: &str) {
        let heard = async {
            while tell.recv().await.is_ok_and(|t| t != what) {}
            true
        };
        let late = async {
            async_io::Timer::after(crate::testbus::CEILING).await;
            false
        };
        assert!(
            futures_lite::future::or(heard, late).await,
            "{what} within {:?}",
            crate::testbus::CEILING
        );
    }

    /// The next `n` things `seen` reports, each waited for up to [`WAIT`], then any already
    /// there: a disarm or close the prompt stopped waiting for still reports.
    fn next(seen: &mpsc::Receiver<&'static str>, n: usize) -> Vec<&'static str> {
        let mut got: Vec<_> = (0..n).map_while(|_| seen.recv_timeout(WAIT).ok()).collect();
        got.extend(seen.try_iter());
        got
    }

    /// A prompt that reports when it is up and when it is dismissed, and never completes. With
    /// `fails`, its `Prompt` call returns an error once it is up.
    struct Silent {
        seen: Seen,
        fails: bool,
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
    impl Silent {
        fn prompt(&self, _window_id: &str) -> zbus::fdo::Result<()> {
            self.seen.saw("shown");
            match self.fails {
                true => Err(zbus::fdo::Error::Failed("no window".into())),
                false => Ok(()),
            }
        }

        fn dismiss(&self) {
            self.seen.saw("dismissed");
        }
    }

    /// A service on `bus` holding the service's name with a [`Silent`] prompt at
    /// [`PROMPT_PATH`], a session with it, and what the prompt saw.
    fn silent(bus: &crate::testbus::Bus) -> (Connection, Secrets, mpsc::Receiver<&'static str>) {
        serving(bus, false)
    }

    fn serving(
        bus: &crate::testbus::Bus,
        fails: bool,
    ) -> (Connection, Secrets, mpsc::Receiver<&'static str>) {
        let (shown, seen, _) = Seen::new();
        let (service, secrets) = serving_to(bus, fails, shown);
        (service, secrets, seen)
    }

    fn serving_to(bus: &crate::testbus::Bus, fails: bool, shown: Seen) -> (Connection, Secrets) {
        let connect = |a: &str| crate::wait(crate::testbus::connect(a));
        let service = connect(&bus.1);
        let prompt = Silent { seen: shown, fails };
        crate::wait(crate::testbus::serve(&service, PROMPT_PATH, prompt));
        crate::wait(service.request_name(NAME)).unwrap();
        let secrets = Secrets {
            conn: connect(&bus.1),
            session: OwnedObjectPath::try_from("/").unwrap(),
            arm: None,
        };
        (service, secrets)
    }

    /// A service whose default alias is `alias`, its one collection there `locked`.
    struct Aliases(&'static str);

    #[zbus::interface(name = "org.freedesktop.Secret.Service")]
    impl Aliases {
        fn read_alias(&self, _name: &str) -> OwnedObjectPath {
            OwnedObjectPath::try_from(self.0).unwrap()
        }
    }

    struct Collection(bool);

    #[zbus::interface(name = "org.freedesktop.Secret.Collection")]
    impl Collection {
        #[zbus(property)]
        fn locked(&self) -> bool {
            self.0
        }
    }

    const FOUND: &str = "/org/freedesktop/secrets/collection/login/1";

    /// A service whose search finds [`FOUND`] from its `from`th call on (never with `None`),
    /// `locked` or not. It gives no secret when `secret` is None.
    struct Search {
        calls: std::sync::atomic::AtomicU32,
        from: Option<u32>,
        locked: bool,
        secret: Option<&'static str>,
        reads: std::sync::Arc<AtomicU64>,
    }

    impl Search {
        fn new(from: Option<u32>, locked: bool, secret: Option<&'static str>) -> Search {
            Search {
                calls: Default::default(),
                from,
                locked,
                secret,
                reads: Default::default(),
            }
        }
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Service")]
    impl Search {
        fn search_items(
            &self,
            _attributes: HashMap<String, String>,
        ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
            let n = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
            let found = self.from.is_some_and(|from| n >= from);
            let item = found.then(|| OwnedObjectPath::try_from(FOUND).unwrap());
            match self.locked {
                true => (Vec::new(), item.into_iter().collect()),
                false => (item.into_iter().collect(), Vec::new()),
            }
        }

        fn get_secrets(
            &self,
            items: Vec<OwnedObjectPath>,
            session: OwnedObjectPath,
        ) -> HashMap<OwnedObjectPath, Secret> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            let value = |s: &str| (session.clone(), Vec::new(), s.into(), "text/plain".into());
            (items.into_iter())
                .filter_map(|i| Some((i, value(self.secret.filter(|_| !self.locked)?))))
                .collect()
        }
    }

    /// An item `modified` then; `Delete` answers with `prompt`, "/" for none.
    struct Stored {
        modified: u64,
        prompt: &'static str,
        deletes: mpsc::Sender<()>,
    }

    #[zbus::interface(name = "org.freedesktop.Secret.Item")]
    impl Stored {
        #[zbus(property)]
        fn modified(&self) -> u64 {
            self.modified
        }

        fn delete(&self) -> OwnedObjectPath {
            self.deletes.send(()).unwrap();
            OwnedObjectPath::try_from(self.prompt).unwrap()
        }
    }

    fn holding(bus: &crate::testbus::Bus, search: Search, item: Stored) -> (Connection, Secrets) {
        let connect = |a: &str| crate::wait(crate::testbus::connect(a));
        let service = connect(&bus.1);
        crate::wait(crate::testbus::serve(&service, PATH, search));
        crate::wait(crate::testbus::serve(&service, FOUND, item));
        crate::wait(service.request_name(NAME)).unwrap();
        let secrets = Secrets {
            conn: connect(&bus.1),
            session: OwnedObjectPath::try_from("/").unwrap(),
            arm: None,
        };
        (service, secrets)
    }

    #[test]
    fn only_an_unlocked_item_with_the_secret_or_written_since_the_call_holds_it() {
        const SINCE: u64 = 1_800_000_000;
        const OLD: u64 = SINCE - 60;
        let (new, other) = (Some("new key"), Some("new kez"));
        for (from, locked, modified, secret, want, what) in [
            (Some(1), false, SINCE, None, true, "stored at once, unread"),
            (Some(4), false, OLD, new, true, "found by the fourth search"),
            (
                Some(1),
                false,
                OLD,
                new,
                true,
                "an equal secret, not stamped",
            ),
            (Some(1), false, OLD, other, false, "another secret"),
            (Some(1), false, OLD, Some("new"), false, "its beginning"),
            (Some(1), false, OLD, None, false, "an old secret not given"),
            (None, false, SINCE, new, false, "never stored"),
            (Some(1), true, SINCE, new, false, "a locked item"),
        ] {
            let Some(bus) = crate::testbus::bus_with_no_services() else {
                return;
            };
            let search = Search::new(from, locked, secret);
            let reads = search.reads.clone();
            let item = Stored {
                modified,
                prompt: "/",
                deletes: mpsc::channel().0,
            };
            let (_service, secrets) = holding(&bus, search, item);
            let attributes = HashMap::from([("connection-uuid", "u-1")]);
            // A miss waits out its whole wait; a find returns at once, however slow the searches.
            let wait = match want {
                true => crate::testbus::CEILING,
                false => Duration::from_millis(600),
            };
            assert_eq!(
                crate::wait(secrets.holds(&attributes, "new key", SINCE, wait)),
                want,
                "{what}"
            );
            let reads = reads.load(Ordering::Relaxed);
            assert!(reads <= 2, "{what}: read {reads} times");
        }
    }

    #[test]
    fn only_an_item_read_and_found_to_hold_another_secret_is_dropped() {
        for (from, locked, secret, prompt, deleted, left) in [
            (None, false, None, "/", false, Left::Nothing),
            (Some(1), false, Some("old key"), "/", true, Left::Nothing),
            (Some(1), false, Some("new key"), "/", false, Left::Same),
            (Some(1), true, Some("old key"), "/", false, Left::Other),
            (Some(1), false, None, "/", false, Left::Other),
            (
                Some(1),
                false,
                Some("old key"),
                PROMPT_PATH,
                true,
                Left::Other,
            ),
        ] {
            let what = format!("{secret:?}, locked {locked}, {prompt}");
            let Some(bus) = crate::testbus::bus_with_no_services() else {
                return;
            };
            let search = Search::new(from, locked, secret);
            let (deletes, seen) = mpsc::channel();
            let item = Stored {
                modified: 0,
                prompt,
                deletes,
            };
            let (_service, secrets) = holding(&bus, search, item);
            let attributes = HashMap::from([("connection-uuid", "u-1")]);
            assert_eq!(
                crate::wait(secrets.drop_others(&attributes, "new key")),
                left,
                "{what}"
            );
            assert_eq!(seen.try_recv().is_ok(), deleted, "{what}");
        }
    }

    #[test]
    fn only_an_unlocked_default_collection_takes_a_store_without_a_prompt() {
        const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
        for (alias, locked, want) in [
            (LOGIN, false, true),
            (LOGIN, true, false),
            ("/", false, false),
        ] {
            let Some(bus) = crate::testbus::bus_with_no_services() else {
                return;
            };
            let connect = |a: &str| crate::wait(crate::testbus::connect(a));
            let service = connect(&bus.1);
            crate::wait(crate::testbus::serve(&service, PATH, Aliases(alias)));
            crate::wait(crate::testbus::serve(&service, LOGIN, Collection(locked)));
            crate::wait(service.request_name(NAME)).unwrap();
            let me = connect(&bus.1);
            assert_eq!(
                crate::wait(default_unlocked(&me)),
                want,
                "{alias} locked {locked}"
            );
        }
        let Some(bus) = crate::testbus::bus_with_no_services() else {
            return;
        };
        let me = crate::wait(crate::testbus::connect(&bus.1));
        assert!(!crate::wait(default_unlocked(&me)), "no service");
    }

    fn prompt_path() -> OwnedObjectPath {
        OwnedObjectPath::try_from(PROMPT_PATH).unwrap()
    }

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_service_leaving_the_bus_during_its_prompt_reads_as_dismissed() {
        let Some(bus) = bus() else {
            return;
        };
        let (service, secrets, seen) = silent(&bus);
        let (tx, answered) = mpsc::channel();
        std::thread::spawn(move || {
            let mut forever: Until<'_> = pin!(std::future::pending());
            let _ = tx.send(crate::wait(
                secrets.prompt(&prompt_path(), Some(&mut forever)),
            ));
        });
        assert_eq!(seen.recv_timeout(WAIT), Ok("shown"), "the prompt is up");
        crate::wait(service.release_name(NAME)).unwrap();
        let answer = answered.recv_timeout(WAIT).expect("the wait ended");
        assert!(matches!(answer, Err(Error::Dismissed)), "{answer:?}");
    }

    #[test]
    fn a_prompt_still_up_when_its_until_ends_is_dismissed() {
        let Some(bus) = bus() else {
            return;
        };
        let (_service, secrets, seen) = silent(&bus);
        let mut until: Until<'_> = pin!(async {
            async_io::Timer::after(Duration::from_millis(200)).await;
        });
        let answer = crate::wait(secrets.prompt(&prompt_path(), Some(&mut until)));
        assert!(matches!(answer, Err(Error::Dismissed)), "{answer:?}");
        assert_eq!(seen.recv_timeout(WAIT), Ok("shown"));
        assert_eq!(seen.recv_timeout(WAIT), Ok("dismissed"));
    }

    /// A service whose one item is locked behind the prompt at [`PROMPT_PATH`].
    struct Locked;

    #[zbus::interface(name = "org.freedesktop.Secret.Service")]
    impl Locked {
        fn search_items(
            &self,
            _attributes: HashMap<String, String>,
        ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
            (Vec::new(), vec![OwnedObjectPath::try_from(FOUND).unwrap()])
        }

        fn unlock(&self, _items: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
            (Vec::new(), prompt_path())
        }
    }

    #[test]
    fn a_lookup_whose_unlock_prompt_ended_does_not_ask_again_for_its_next_query() {
        let Some(bus) = bus() else {
            return;
        };
        let (shown, seen, tell) = Seen::new();
        let (service, secrets) = serving_to(&bus, false, shown);
        crate::wait(crate::testbus::serve(&service, PATH, Locked));
        let queries = ["nas", "NAS"].map(|server| HashMap::from([("server", server)]));
        let found = secrets.lookup(&queries, |_| true, told(&tell, "shown"));
        assert!(found.is_none());
        assert_eq!(next(&seen, 2), ["shown", "dismissed"]);
    }

    #[test]
    fn a_prompt_without_an_until_is_never_shown() {
        let Some(bus) = bus() else {
            return;
        };
        let (_service, secrets, seen) = silent(&bus);
        let answer = crate::wait(secrets.prompt(&prompt_path(), None));
        assert!(matches!(answer, Err(Error::Locked)), "{answer:?}");
        assert!(seen.try_recv().is_err(), "no Prompt call");
    }

    #[test]
    fn a_prompt_whose_until_already_ended_is_never_shown() {
        let Some(bus) = bus() else {
            return;
        };
        let (_service, secrets, seen) = silent(&bus);
        let mut ended: Until<'_> = pin!(std::future::ready(()));
        let answer = crate::wait(secrets.prompt(&prompt_path(), Some(&mut ended)));
        assert!(matches!(answer, Err(Error::Dismissed)), "{answer:?}");
        assert!(seen.try_recv().is_err(), "no Prompt call");
    }

    /// How long an [`ArmingView`] holds each arm before it answers: for a while, or until the
    /// test drops the gate's sender.
    enum Hold {
        For(Duration),
        Until(async_channel::Receiver<()>),
    }

    /// A compositor's view that answers each arm with a new serial after its [`Hold`], tells when
    /// an arm is asked, and reports when a prompt is armed, disarmed and closed, and whether by the
    /// serial armed last. With `.3`, it lets go of the view name as it arms.
    struct ArmingView(Seen, AtomicU64, Hold, bool);

    #[zbus::interface(name = "reprise.View")]
    impl ArmingView {
        async fn arm_keyring_prompt(&self, #[zbus(connection)] conn: &Connection) -> u64 {
            self.0.tell("asked");
            match &self.2 {
                Hold::For(hold) => {
                    async_io::Timer::after(*hold).await;
                }
                Hold::Until(gate) => {
                    let _ = gate.recv().await;
                }
            }
            if self.3 {
                conn.release_name(VIEW).await.unwrap();
            }
            self.0.saw("armed");
            self.1.fetch_add(1, Ordering::SeqCst) + 1
        }

        fn disarm_keyring_prompt(&self, serial: u64) {
            let last = self.1.load(Ordering::SeqCst) == serial;
            self.0.saw(if last {
                "disarmed"
            } else {
                "another grant disarmed"
            });
        }

        fn close_keyring_prompt(&self, serial: u64) {
            let last = self.1.load(Ordering::SeqCst) == serial;
            self.0.saw(if last {
                "closed"
            } else {
                "another grant closed"
            });
        }
    }

    type Armed = (
        Connection,
        Connection,
        Secrets,
        mpsc::Receiver<&'static str>,
        async_channel::Receiver<&'static str>,
    );

    /// A session on `bus` whose prompts the compositor's [`ArmingView`] arms, with what the view
    /// and a prompt whose `Prompt` call `fails` logged and told.
    fn arming(bus: &crate::testbus::Bus, fails: bool) -> Armed {
        arming_held(bus, fails, Hold::For(Duration::ZERO))
    }

    const VIEW: &str = "reprise.view.session1";

    fn arming_held(bus: &crate::testbus::Bus, fails: bool, hold: Hold) -> Armed {
        arming_by(bus, fails, hold, false, std::process::id())
    }

    /// [`arming_held`], the view letting go of its name as it arms when `leaves`, and the session
    /// taking process `compositor` for the compositor.
    fn arming_by(
        bus: &crate::testbus::Bus,
        fails: bool,
        hold: Hold,
        leaves: bool,
        compositor: u32,
    ) -> Armed {
        let (shown, seen, tell) = Seen::new();
        let (service, secrets) = serving_to(bus, fails, shown.clone());
        let view = crate::wait(crate::testbus::connect(&bus.1));
        let arming = ArmingView(shown, AtomicU64::new(0), hold, leaves);
        crate::wait(crate::testbus::serve(&view, crate::view::PATH, arming));
        crate::wait(view.request_name(VIEW)).unwrap();
        (
            service,
            view,
            secrets.arming(super::Arming::new(VIEW.into(), compositor)),
            seen,
            tell,
        )
    }

    #[test]
    fn a_view_name_held_by_another_process_gets_no_arm() {
        let Some(bus) = bus() else {
            return;
        };
        let hold = Hold::For(Duration::ZERO);
        let (_service, _view, secrets, seen, tell) = arming_by(&bus, false, hold, false, 1);
        let mut until: Until<'_> = pin!(told(&tell, "shown"));
        let _ = crate::wait(secrets.prompt(&prompt_path(), Some(&mut until)));
        assert_eq!(
            next(&seen, 2),
            ["shown", "dismissed"],
            "the prompt shows unarmed, and its holder hears no arm, disarm or close"
        );
    }

    #[test]
    fn a_grant_ends_at_the_compositor_that_armed_it_though_its_name_moved_on() {
        let Some(bus) = bus() else {
            return;
        };
        let hold = Hold::For(Duration::ZERO);
        let id = std::process::id();
        let (_service, _view, secrets, seen, tell) = arming_by(&bus, false, hold, true, id);
        let (squatted, squatter_seen, _) = Seen::new();
        let squatter = crate::wait(crate::testbus::connect(&bus.1));
        let view = ArmingView(
            squatted,
            AtomicU64::new(0),
            Hold::For(Duration::ZERO),
            false,
        );
        crate::wait(crate::testbus::serve(&squatter, crate::view::PATH, view));
        let queued = zbus::fdo::RequestNameFlags::empty();
        crate::wait(squatter.request_name_with_flags(VIEW, queued)).unwrap();
        let mut until: Until<'_> = pin!(told(&tell, "shown"));
        let _ = crate::wait(secrets.prompt(&prompt_path(), Some(&mut until)));
        assert_eq!(next(&seen, ONE.len()), ONE);
        assert_eq!(
            squatter_seen.try_recv(),
            Err(mpsc::TryRecvError::Empty),
            "the name's next holder hears neither the close nor the disarm"
        );
    }

    const ONE: [&str; 5] = ["armed", "shown", "dismissed", "closed", "disarmed"];

    /// The first `n` reports of a prompt armed, shown and withdrawn, whose `Prompt` call may fail.
    fn armed_prompt(bus: &crate::testbus::Bus, fails: bool, n: usize) -> Vec<&'static str> {
        let (_service, _view, secrets, seen, tell) = arming(bus, fails);
        let mut until: Until<'_> = pin!(told(&tell, "shown"));
        let _ = crate::wait(secrets.prompt(&prompt_path(), Some(&mut until)));
        next(&seen, n)
    }

    #[test]
    fn the_compositor_arms_the_prompt_until_it_is_over() {
        let failed: &[&str] = &["armed", "shown", "dismissed", "disarmed"];
        for (fails, over, case) in [
            (false, &ONE[..], "withdrawn: its window closes"),
            (true, failed, "an error reply to Prompt: no window to close"),
        ] {
            let Some(bus) = bus() else {
                return;
            };
            assert_eq!(armed_prompt(&bus, fails, over.len()), over, "{case}");
        }
    }

    #[test]
    fn two_prompts_at_once_take_their_grants_one_after_the_other() {
        let Some(bus) = bus() else {
            return;
        };
        let (_service, _view, secrets, seen, tell) = arming(&bus, false);
        // Each prompt takes the turn only after a bus round trip, so the second starts once the
        // first asked for its arm, holding the turn.
        let first_armed = futures_util::lock::Mutex::new(());
        let unarmed = first_armed.try_lock().unwrap();
        let mut first: Until<'_> = pin!(async {
            told(&tell, "asked").await;
            drop(unarmed);
            told(&tell, "shown").await;
        });
        // The second's `until` also bounds its wait for the turn, so it starts once the first ended.
        let first_ended = futures_util::lock::Mutex::new(());
        let held = first_ended.try_lock().unwrap();
        let mut second: Until<'_> = pin!(async {
            let _ = first_ended.lock().await;
            told(&tell, "shown").await;
        });
        let _ = crate::wait(futures_lite::future::zip(
            async {
                let answer = secrets.prompt(&prompt_path(), Some(&mut first)).await;
                drop(held);
                answer
            },
            async {
                let _ = first_armed.lock().await;
                secrets.prompt(&prompt_path(), Some(&mut second)).await
            },
        ));
        assert_eq!(
            next(&seen, 2 * ONE.len()),
            [ONE, ONE].concat(),
            "the second arms after the first disarmed, each closing by its own serial"
        );
    }

    #[test]
    fn a_prompt_whose_until_ends_during_a_held_arm_is_never_shown() {
        let Some(bus) = bus() else {
            return;
        };
        let (release, gate) = async_channel::bounded(1);
        let (_service, _view, secrets, seen, tell) = arming_held(&bus, false, Hold::Until(gate));
        let mut until: Until<'_> = pin!(told(&tell, "asked"));
        let answer = crate::wait(secrets.prompt(&prompt_path(), Some(&mut until)));
        assert!(matches!(answer, Err(Error::Dismissed)), "{answer:?}");
        assert_eq!(
            seen.try_recv(),
            Err(mpsc::TryRecvError::Empty),
            "the prompt ends with its until, its arm still held"
        );
        drop(release);
        assert_eq!(seen.recv_timeout(WAIT), Ok("armed"));
        assert_eq!(
            seen.recv_timeout(Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Timeout),
            "nothing shown, closed or disarmed"
        );
    }

    #[test]
    fn a_prompt_call_that_timed_out_may_still_show_its_window() {
        let late = std::io::Error::from(std::io::ErrorKind::TimedOut);
        assert!(may_show(&zbus::Error::InputOutput(std::sync::Arc::new(
            late
        ))));
    }

    #[test]
    fn a_prompt_waits_while_the_compositor_holds_its_arm() {
        let Some(bus) = bus() else {
            return;
        };
        // Past a hold the view may make while an earlier withdrawn prompt's window can still come.
        let hold = Hold::For(Duration::from_millis(1500));
        let (_service, _view, secrets, seen, tell) = arming_held(&bus, false, hold);
        let mut until: Until<'_> = pin!(told(&tell, "shown"));
        let _ = crate::wait(secrets.prompt(&prompt_path(), Some(&mut until)));
        assert_eq!(
            next(&seen, ONE.len()),
            ONE,
            "the prompt shows once armed, and its close and disarm name the held arm's serial"
        );
    }

    #[test]
    fn a_failed_prompt_call_still_dismisses_it() {
        let Some(bus) = bus() else {
            return;
        };
        let (_service, secrets, seen) = serving(&bus, true);
        let mut forever: Until<'_> = pin!(std::future::pending());
        let answer = crate::wait(secrets.prompt(&prompt_path(), Some(&mut forever)));
        assert!(matches!(answer, Err(Error::Bus(_))), "{answer:?}");
        assert_eq!(seen.recv_timeout(WAIT), Ok("shown"));
        assert_eq!(seen.recv_timeout(WAIT), Ok("dismissed"));
    }
}
