//! A Secret Service for tests: one collection, at the default alias, holding items in memory,
//! whose prompts complete at once or stay up until dismissed. Objects are served up front, so no
//! handler adds one to the object server.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use reprisebus::testbus::{connect, serve};
use zbus::object_server::SignalEmitter;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

pub const NAME: &str = "org.freedesktop.secrets";
const COLLECTION: &str = "/org/freedesktop/secrets/collection/login";
const ALIAS: &str = "/org/freedesktop/secrets/aliases/default";
const SESSION: &str = "/org/freedesktop/secrets/session/s1";
const PROMPTS: &str = "/org/freedesktop/secrets/prompt";
/// Items and prompts served.
const SLOTS: u32 = 16;

/// An item as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub label: String,
    pub attributes: HashMap<String, String>,
    pub secret: String,
}

/// What the collection's next prompt does when shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Shown {
    /// Unlocks the collection.
    #[default]
    Completes,
    /// Stays up until dismissed.
    Hangs,
}

#[derive(Default)]
pub struct State {
    pub items: BTreeMap<u32, Stored>,
    pub locked: bool,
    /// No collection holds the default alias.
    pub no_default: bool,
    pub shown: Shown,
    /// A completing prompt waits for a message or the close of this channel first.
    pub gate: Option<async_channel::Receiver<()>>,
    /// Each call, in order: the method's name, and the item's number for an item's.
    pub calls: Vec<String>,
    /// Each `SearchItems`' attributes.
    pub searches: Vec<HashMap<String, String>>,
    next_item: u32,
    /// Prompts handed out.
    prompts: usize,
}

impl State {
    pub fn with(items: &[Stored], locked: bool) -> State {
        let items: BTreeMap<u32, Stored> = (0..).zip(items.iter().cloned()).collect();
        State {
            next_item: items.len() as u32,
            items,
            locked,
            ..State::default()
        }
    }

    /// No collection holds the default alias; making one needs a prompt.
    pub fn without_default(self) -> State {
        State {
            no_default: true,
            ..self
        }
    }

    /// A completing prompt that waits for `gate` first.
    pub fn gated(self, gate: async_channel::Receiver<()>) -> State {
        State {
            gate: Some(gate),
            ..self
        }
    }

    /// Its prompts stay up until dismissed.
    pub fn hanging(self) -> State {
        State {
            shown: Shown::Hangs,
            ..self
        }
    }

    fn path(n: u32) -> OwnedObjectPath {
        OwnedObjectPath::try_from(format!("{COLLECTION}/{n}")).unwrap()
    }

    fn prompt(&mut self) -> OwnedObjectPath {
        let n = self.prompts;
        self.prompts += 1;
        OwnedObjectPath::try_from(format!("{PROMPTS}/{n}")).unwrap()
    }

    fn create(&mut self, item: Stored, replace: bool) -> u32 {
        let same = self
            .items
            .iter()
            .find(|(_, i)| i.attributes == item.attributes)
            .map(|(n, _)| *n);
        if let (true, Some(n)) = (replace, same) {
            self.items.insert(n, item);
            return n;
        }
        let n = self.next_item;
        self.next_item += 1;
        self.items.insert(n, item);
        n
    }

    /// The `setting-key` and secret of each item, sorted.
    pub fn keys(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .items
            .values()
            .map(|i| (i.attributes["setting-key"].clone(), i.secret.clone()))
            .collect();
        out.sort();
        out
    }
}

#[derive(Clone)]
pub struct Shared(Arc<Mutex<State>>);

impl Shared {
    pub fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn note(&self, what: &str) {
        drop(self.call(what));
    }

    fn call(&self, what: impl Into<String>) -> MutexGuard<'_, State> {
        let mut s = self.lock();
        s.calls.push(what.into());
        s
    }
}

struct Service(Shared);

type SecretStruct = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    fn open_session(
        &self,
        _algorithm: String,
        _input: OwnedVariant,
    ) -> (OwnedVariant, OwnedObjectPath) {
        self.0.note("OpenSession");
        let empty = OwnedVariant::try_from(Variant::from("")).unwrap();
        (empty, OwnedObjectPath::try_from(SESSION).unwrap())
    }

    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let mut s = self.0.call("SearchItems");
        s.searches.push(attributes.clone());
        let found: Vec<OwnedObjectPath> = s
            .items
            .iter()
            .filter(|(_, i)| {
                attributes
                    .iter()
                    .all(|(k, v)| i.attributes.get(k) == Some(v))
            })
            .map(|(n, _)| State::path(*n))
            .collect();
        match s.locked {
            true => (Vec::new(), found),
            false => (found, Vec::new()),
        }
    }

    fn unlock(&self, _objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        let mut s = self.0.call("Unlock");
        match s.locked {
            true => (Vec::new(), s.prompt()),
            false => (Vec::new(), OwnedObjectPath::try_from("/").unwrap()),
        }
    }

    fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
    ) -> HashMap<OwnedObjectPath, SecretStruct> {
        let s = self.0.call("GetSecrets");
        if s.locked {
            return HashMap::new();
        }
        let mut out = HashMap::new();
        for (n, item) in &s.items {
            let path = State::path(*n);
            if items.contains(&path) {
                let value = item.secret.as_bytes().to_vec();
                let secret = (session.clone(), Vec::new(), value, "text/plain".into());
                out.insert(path, secret);
            }
        }
        out
    }

    fn read_alias(&self, _name: String) -> OwnedObjectPath {
        let s = self.0.call("ReadAlias");
        OwnedObjectPath::try_from(if s.no_default { "/" } else { COLLECTION }).unwrap()
    }

    fn create_collection(
        &self,
        _properties: HashMap<String, OwnedVariant>,
        _alias: String,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        let mut s = self.0.call("CreateCollection");
        (OwnedObjectPath::try_from("/").unwrap(), s.prompt())
    }
}

struct Collection(Shared);

/// The service's refusal of a locked collection, as gnome-keyring gives it.
#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.Secret.Error")]
enum SecretError {
    IsLocked(String),
}

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    fn create_item(
        &self,
        properties: HashMap<String, OwnedVariant>,
        secret: SecretStruct,
        replace: bool,
    ) -> Result<(OwnedObjectPath, OwnedObjectPath), SecretError> {
        let mut s = self.0.call("CreateItem");
        if s.locked {
            return Err(SecretError::IsLocked(
                "Cannot create an item in a locked collection".into(),
            ));
        }
        let text = |k: &str| {
            let v = properties.get(k).map(|v| v.try_clone().unwrap());
            v.and_then(|v| String::try_from(v).ok()).unwrap_or_default()
        };
        let attributes = properties
            .get("org.freedesktop.Secret.Item.Attributes")
            .and_then(|v| HashMap::<String, String>::try_from(v.try_clone().unwrap()).ok())
            .unwrap_or_default();
        let item = Stored {
            label: text("org.freedesktop.Secret.Item.Label"),
            attributes,
            secret: String::from_utf8(secret.2).unwrap(),
        };
        let n = s.create(item, replace);
        Ok((State::path(n), OwnedObjectPath::try_from("/").unwrap()))
    }
}

struct Item(Shared, u32);

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    fn delete(&self) -> OwnedObjectPath {
        let mut s = self.0.call(format!("Delete {}", self.1));
        if s.locked {
            return s.prompt();
        }
        s.items.remove(&self.1);
        OwnedObjectPath::try_from("/").unwrap()
    }

    #[zbus(property)]
    fn attributes(&self) -> HashMap<String, String> {
        let s = self.0.lock();
        s.items
            .get(&self.1)
            .map(|i| i.attributes.clone())
            .unwrap_or_default()
    }
}

struct Session(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Session")]
impl Session {
    fn close(&self) {
        self.0.note("Close");
    }
}

struct Prompt(Shared);

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(
        &self,
        _window_id: String,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let gate = {
            let s = self.0.call("Prompt");
            if s.shown == Shown::Hangs {
                return Ok(());
            }
            s.gate.clone()
        };
        if let Some(gate) = gate {
            let _ = gate.recv().await;
        }
        self.0.lock().locked = false;
        let result = Variant::from(Vec::<OwnedObjectPath>::new());
        Prompt::completed(&e, false, result).await?;
        Ok(())
    }

    async fn dismiss(&self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) -> zbus::fdo::Result<()> {
        self.0.note("Dismiss");
        Prompt::completed(&e, true, Variant::from("")).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn completed(
        e: &SignalEmitter<'_>,
        dismissed: bool,
        result: Variant<'_>,
    ) -> zbus::Result<()>;
}

/// The service on the bus at `address`, holding [`NAME`].
pub struct Fake {
    pub state: Shared,
    _conn: zbus::Connection,
}

pub fn start(address: &str, state: State) -> Fake {
    let state = Shared(Arc::new(Mutex::new(state)));
    let conn = zbus::block_on(async {
        let conn = connect(address).await;
        let s = &state;
        serve(&conn, "/org/freedesktop/secrets", Service(s.clone())).await;
        serve(&conn, COLLECTION, Collection(s.clone())).await;
        serve(&conn, ALIAS, Collection(s.clone())).await;
        serve(&conn, SESSION, Session(s.clone())).await;
        for n in 0..SLOTS {
            serve(&conn, format!("{COLLECTION}/{n}"), Item(s.clone(), n)).await;
            serve(&conn, format!("{PROMPTS}/{n}"), Prompt(s.clone())).await;
        }
        conn.request_name(NAME).await.unwrap();
        conn
    });
    Fake { state, _conn: conn }
}
