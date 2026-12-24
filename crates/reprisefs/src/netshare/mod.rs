//! Network shares through gvfs: mounting through the caller's GIO mount, the mounted shares from
//! its mount tracker, and browsing. Nothing here reads inside a share, so a dead server holds only its caller.

pub mod browse;
pub mod mount;
pub(crate) mod silent;

pub(crate) use silent::is_silent;
pub use silent::{met, silent};

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use reprisebus::mutex::lock;
use reprisekit::tr;
use zbus::{OwnedObjectPath, OwnedVariant};
use zeroize::Zeroizing;

const DAEMON: &str = "org.gtk.vfs.Daemon";
const TRACKER_PATH: &str = "/org/gtk/vfs/mounttracker";
const TRACKER: &str = "org.gtk.vfs.MountTracker";
/// A burst of mounts and unmounts costs one read after this pause.
const SETTLE: Duration = Duration::from_millis(150);
/// How long a `gio info` or `gio mount -u` gets before it is killed.
const GIO_WAIT: Duration = Duration::from_secs(30);

/// The schemes Connect to Server takes. `ssh` is read as `sftp`.
pub const SCHEMES: &[&str] = &["smb", "sftp", "ftp", "ftps", "dav", "davs", "nfs", "afp"];

/// A server address: `scheme://[user[:password]@]host[:port][/path]`, or `\\host\share\path`
/// for SMB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub scheme: String,
    pub user: Option<String>,
    /// Kept out of [`Address::uri`] and the log, and given as the answer to the first password
    /// request.
    pub password: Option<Password>,
    pub host: String,
    pub port: Option<u16>,
    /// Starts with `/`, or is empty.
    pub path: String,
}

impl Address {
    /// `text` as an address: one of [`SCHEMES`] (case-insensitive) with a host, or a UNC path.
    pub fn parse(text: &str) -> Option<Address> {
        let text = text.trim();
        if let Some(unc) = text.strip_prefix("\\\\") {
            let unc = unc.replace('\\', "/");
            return Address::parse(&format!("smb://{unc}"));
        }
        let (scheme, rest) = text.split_once("://")?;
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "ssh" => "sftp".to_string(),
            s if SCHEMES.contains(&s) => s.to_string(),
            _ => return None,
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        let (userinfo, hostport) = match authority.rsplit_once('@') {
            Some((u, h)) => (Some(u), h),
            None => (None, authority),
        };
        let (user, password) = match userinfo.map(|u| u.split_once(':').ok_or(u)) {
            Some(Ok((u, pw))) => (u, Some(pw)),
            Some(Err(u)) => (u, None),
            None => ("", None),
        };
        let user = Some(user.to_string()).filter(|u| !u.is_empty());
        let password = password.filter(|p| !p.is_empty()).map(|p| {
            let bytes = Zeroizing::new(crate::trash::percent_decode(p));
            Password(Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()))
        });
        let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
            let (h, after) = v6.split_once(']')?;
            let port = match after.strip_prefix(':') {
                Some(p) => Some(p.parse().ok()?),
                None if after.is_empty() => None,
                None => return None,
            };
            (format!("[{h}]"), port)
        } else {
            match hostport.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), Some(p.parse().ok()?)),
                None => (hostport.to_string(), None),
            }
        };
        // A host starting with `-` would reach gio's and ssh's command lines as an option.
        if host.is_empty() || host.starts_with('-') || host.contains(char::is_whitespace) {
            return None;
        }
        Some(Address {
            scheme,
            user,
            password,
            host,
            port,
            path: path.to_string(),
        })
    }

    pub fn uri(&self) -> String {
        let user = self
            .user
            .as_ref()
            .map_or(String::new(), |u| format!("{u}@"));
        let port = self.port.map_or(String::new(), |p| format!(":{p}"));
        let path = if self.path.is_empty() {
            "/"
        } else {
            &self.path
        };
        format!("{}://{user}{}{port}{path}", self.scheme, self.host)
    }

    /// An SMB share's name: the path's first segment.
    pub fn share(&self) -> Option<&str> {
        (self.scheme == "smb")
            .then(|| self.path.split('/').find(|s| !s.is_empty()))
            .flatten()
    }

    /// The domain, empty but for SMB's `DOMAIN;user`, and the user that it logs on as, their
    /// escapes decoded.
    fn login(&self) -> Option<(String, String)> {
        let user = crate::trash::percent_decode(self.user.as_deref()?);
        // GLib and D-Bus take no NUL in a string.
        let user = String::from_utf8_lossy(&user).replace('\0', "");
        Some(match user.split_once(';') {
            Some((domain, user)) if self.scheme == "smb" => (domain.into(), user.into()),
            _ => (String::new(), user),
        })
    }

    /// The path's last folder with its escapes decoded, else the user; None for a host's top level.
    pub fn named(&self) -> Option<String> {
        let last = self.path.split('/').rfind(|s| !s.is_empty());
        let decoded =
            last.map(|s| String::from_utf8_lossy(&crate::trash::percent_decode(s)).into());
        decoded.or_else(|| Some(self.login()?.1).filter(|user| !user.is_empty()))
    }

    /// The path's folders with their escapes decoded; None when a part names no folder of its own
    /// (`..`, or an escaped `/` or NUL), which as a path would lead out of the share.
    fn folders(&self) -> Option<Vec<OsString>> {
        (self.path.split('/').filter(|s| !s.is_empty()))
            .map(crate::trash::percent_decode)
            .map(|name| {
                let own = name != b"." && name != b".." && !name.iter().any(|b| b"/\0".contains(b));
                own.then(|| OsString::from_vec(name))
            })
            .collect()
    }

    fn same_server(&self, other: &Address) -> bool {
        self.scheme == other.scheme
            && self.host.eq_ignore_ascii_case(&other.host)
            && self.port == other.port
    }

    /// "public on nas", "user on host"; a host's top level by the host alone.
    pub fn name_on_host(&self) -> String {
        match self.named() {
            Some(name) => tr!("share-on-host", name = name, host = self.host.as_str()),
            None => self.host.clone(),
        }
    }

    /// The folders from `top` down to the one it names; None when that is not in `top`. SMB takes a
    /// share's name in any case, and an address without a user is on any user's mount.
    fn below(&self, top: &Address) -> Option<Vec<OsString>> {
        let (mut folders, tops) = (self.folders()?, top.folders()?);
        let on = |(i, (a, b)): (usize, (&OsString, &OsString))| match i {
            0 if self.scheme == "smb" => a.eq_ignore_ascii_case(b),
            _ => a == b,
        };
        let holds = self.same_server(top)
            && (self.user.is_none() || self.user == top.user)
            && folders.len() >= tops.len()
            && folders.iter().zip(&tops).enumerate().all(on);
        holds.then(|| folders.split_off(tops.len()))
    }

    /// Whether it opens the folder `other` names, however each is spelled.
    pub fn leads_to(&self, other: &Address) -> bool {
        self.below(other).is_some_and(|rest| rest.is_empty())
    }

    /// The name of the folder it is on below its share or server; None for the top of one.
    pub fn folder_name(&self) -> Option<String> {
        let mut folders = self.folders()?;
        let top = usize::from(matches!(self.scheme.as_str(), "smb" | "afp"));
        let last = folders.pop().filter(|_| folders.len() >= top)?;
        Some(last.to_string_lossy().into_owned())
    }

    /// It lists its shares in the Network place rather than opening as a folder.
    pub fn is_server(&self) -> bool {
        self.scheme == "smb" && self.share().is_none()
    }

    /// The ports it can mean by naming none, its scheme's own first.
    fn usual_ports(&self) -> &'static [u16] {
        match self.scheme.as_str() {
            "smb" => &[445, 139],
            "sftp" => &[22],
            "ftp" | "ftps" => &[21],
            "dav" => &[80],
            "davs" => &[443],
            "afp" => &[548],
            "nfs" => &[2049],
            _ => &[],
        }
    }

    /// Whether the login with the attributes `kept` is for its port, no port being the scheme's
    /// own, and is no passphrase of an SSH key, which gvfs keeps under the server's name too.
    fn takes_login(&self, kept: &HashMap<String, String>) -> bool {
        let own = self.usual_ports().first().copied();
        let port = kept.get("port").map_or(own, |p| p.parse().ok());
        let password = kept.get("authtype").is_none_or(|t| t == "password");
        password && port.is_some() && port == self.port.or(own)
    }

    /// The attributes its password is kept under, in the schema other desktops use, the server's
    /// name in small letters as gvfs writes it in the address of a mounted share.
    fn secret_attributes(&self) -> HashMap<&'static str, String> {
        let mut a = HashMap::from([
            (
                "xdg:schema",
                "org.gnome.keyring.NetworkPassword".to_string(),
            ),
            ("protocol", self.scheme.clone()),
            ("server", self.host.to_ascii_lowercase()),
        ]);
        let own = self.usual_ports().first();
        if let Some(port) = self.port.filter(|p| own != Some(p)) {
            a.insert("port", port.to_string());
        }
        let (domain, user) = self.login().unwrap_or_default();
        let named = [("domain", domain), ("user", user)];
        a.extend(named.into_iter().filter(|(_, v)| !v.is_empty()));
        a
    }
}

/// `line` with the password cut out of each address in it: a server's as [`Address::parse`] reads
/// the whole line, and any `scheme://user:password@host` word.
pub fn without_password(line: &str) -> String {
    let server = Address::parse(line).filter(|a| a.password.is_some());
    let line = server.map_or_else(|| line.to_string(), |a| a.uri());
    let mut kept = String::new();
    let mut rest = line.as_str();
    while let Some(at) = rest.find("://") {
        let (scheme, after) = rest.split_at(at + "://".len());
        let ends = |c: char| "/?#".contains(c) || c.is_whitespace();
        let (authority, path) = after.split_at(after.find(ends).unwrap_or(after.len()));
        kept.push_str(scheme);
        match authority.rsplit_once('@') {
            Some((userinfo, host)) => {
                let user = userinfo.split_once(':').map_or(userinfo, |(user, _)| user);
                kept.push_str(&format!("{user}@{host}"));
            }
            None => kept.push_str(authority),
        }
        rest = path;
    }
    kept + rest
}

/// A password, wiped when dropped and never printed by `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(pub Zeroizing<String>);

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    /// gvfs's name for it: "public on nas", "user on host".
    pub name: String,
    /// The first name of gvfs's themed icon, `folder-remote` when it gives none.
    pub icon: String,
    /// Its FUSE folder under `$XDG_RUNTIME_DIR/gvfs`.
    pub path: PathBuf,
    /// Its mount spec's `type`: `smb-share`, `sftp`, `mtp`.
    pub backend: String,
    /// Its mount spec's `host`; empty when the spec has none.
    pub host: String,
}

impl Share {
    /// A phone or camera ([`crate::portable`]), which Computer lists as a device.
    pub fn is_portable(&self) -> bool {
        crate::portable::SCHEMES.contains(&self.backend.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// `gio` is installed, so Connect to Server can mount.
    pub gio: bool,
    pub shares: Vec<Share>,
}

impl Snapshot {
    pub fn share_at(&self, path: &Path) -> Option<&Share> {
        self.shares.iter().find(|s| s.path == path)
    }
}

pub(crate) fn gio() -> Option<&'static Path> {
    static GIO: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIO.get_or_init(|| {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|d| d.join("gio"))
            .find(|p| p.is_absolute() && p.is_file())
    })
    .as_deref()
}

/// `gio` with untranslated errors, which [`run_gio`] reads.
fn gio_command() -> Option<Command> {
    let mut c = Command::new(gio()?);
    c.env("LC_ALL", "C.UTF-8");
    Some(c)
}

/// gio's error text without its `gio: URI: ` lead.
fn gio_error(stderr: &str) -> String {
    let last = stderr.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("");
    let text = last.strip_prefix("gio: ").unwrap_or(last);
    // The URI itself holds `:`, so the message starts after the last `: ` before any text.
    let text = match text.find(": ") {
        Some(i) if text[..i].contains("://") || text.starts_with('/') => &text[i + 2..],
        _ => text,
    };
    text.trim().to_string()
}

/// Why gio could not reach, mount or unmount a server, share or device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    NoGio,
    UnknownHost,
    Refused,
    /// The server turned down the user name or password.
    Denied,
    NoAnswer,
    /// Connected, but gvfs gives the share or device no FUSE folder (gvfsd-fuse is not running).
    NoFolder,
    /// Anything else, in gio's words.
    Other(String),
}

impl Problem {
    /// Only the gio client's own lines are untranslated: the rest come from the gvfs daemons in the
    /// session's language, which outside English reads as [`Problem::Other`].
    pub(crate) fn of_gio(stderr: &str) -> Problem {
        let text = gio_error(stderr);
        let t = text.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
        if has(&[
            "resolv",
            "hostname not known",
            "name or service not known",
            "host not found",
            "unknown host",
        ]) {
            Problem::UnknownHost
        } else if has(&["refused"]) {
            Problem::Refused
        } else if has(&["timed out", "timeout", "no route to host", "unreachable"]) {
            Problem::NoAnswer
        } else if has(&[
            "permission denied",
            "access denied",
            "login failed",
            "logon failure",
            "authentication failed",
        ]) {
            Problem::Denied
        } else {
            Problem::Other(text)
        }
    }

    /// Whether the failed unmount may still go through forced. A busy share is not told apart by
    /// its text, which the gvfs daemons write in the session's language.
    pub fn may_be_in_use(&self) -> bool {
        !matches!(self, Problem::NoGio | Problem::NoAnswer)
    }
}

/// Runs `gio args`, killed after `wait`: its standard output, or the problem its error names.
pub(crate) fn run_gio(args: &[impl AsRef<OsStr>], wait: Duration) -> Result<String, Problem> {
    let Some(mut cmd) = gio_command() else {
        return Err(Problem::NoGio);
    };
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match crate::subprocess::run(&mut cmd, wait) {
        Ok(ran) if ran.status.success() => Ok(ran.stdout),
        Ok(ran) => Err(Problem::of_gio(&ran.stderr)),
        Err(crate::subprocess::Error::Timeout) => Err(Problem::NoAnswer),
        Err(e) => Err(Problem::Other(e.to_string())),
    }
}

/// Through `gio rename`, which gvfs does in place. On a phone gvfs lets two entries share a name,
/// so the caller checks that `to` is free first. None without gio.
pub(crate) fn rename_in_place(path: &Path, to: &Path) -> Option<std::io::Result<()>> {
    use std::io::{Error, ErrorKind};
    let mut cmd = gio_command()?;
    let Some(name) = to.file_name().and_then(OsStr::to_str) else {
        return Some(Err(ErrorKind::InvalidFilename.into()));
    };
    cmd.args([
        "rename".as_ref(),
        "--".as_ref(),
        path.as_os_str(),
        name.as_ref(),
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    Some(match crate::subprocess::run(&mut cmd, GIO_WAIT) {
        Ok(ran) if ran.status.success() => Ok(()),
        Ok(ran) => Err(Error::other(gio_error(&ran.stderr))),
        Err(crate::subprocess::Error::Timeout) => Err(Error::new(
            ErrorKind::TimedOut,
            tr!("not-responding-may-change"),
        )),
        Err(e) => Err(Error::other(e.to_string())),
    })
}

/// The FUSE folder gvfs gives `uri` once it is mounted; None for one that climbs out of it.
pub fn local_path(uri: &str) -> Option<PathBuf> {
    let out = run_gio(&["info", "-a", "standard::name", "--", uri], GIO_WAIT).ok()?;
    out.lines()
        .find_map(|l| l.strip_prefix("local path: "))
        .map(PathBuf::from)
        .filter(|p| !p.components().any(|c| c == Component::ParentDir))
}

/// `gvfs` in the session's runtime folder, else `~/.gvfs`: where gvfs mounts shares and phones.
pub fn mounts_dir() -> PathBuf {
    let dir = |key: &str| (std::env::var_os(key).filter(|d| !d.is_empty())).map(PathBuf::from);
    match dir("XDG_RUNTIME_DIR") {
        Some(runtime) => runtime.join("gvfs"),
        None => dir("HOME").unwrap_or_default().join(".gvfs"),
    }
}

/// The folder right under `gvfs` that `path` is in; `path` itself outside gvfs's FUSE folder.
pub fn mount_of(path: &Path) -> &Path {
    gvfs_mount(path).unwrap_or(path)
}

fn gvfs_mount(path: &Path) -> Option<&Path> {
    let under = |p: &&Path| {
        let dir = p.parent().and_then(Path::file_name);
        dir.is_some_and(|n| n == "gvfs" || n == ".gvfs")
    };
    path.ancestors().filter(under).last()
}

/// The server address of folder `path` inside gvfs's FUSE folder, read off its mount's name
/// (`smb-share:server=nas,share=public`), so the share need not be mounted. None for a mount no
/// address of [`SCHEMES`] reaches, as a phone's. A user holding a password (`ann%3Asecret`) is left
/// out.
pub fn address_of(path: &Path) -> Option<String> {
    let mount = mount_of(path);
    let (backend, spec) = mount.file_name()?.to_str()?.split_once(':')?;
    let spec: HashMap<&str, &str> = spec.split(',').filter_map(|s| s.split_once('=')).collect();
    let get = |key: &str| spec.get(key).copied().filter(|v| !v.is_empty());
    let decoded = |v: &str| OsString::from_vec(crate::trash::percent_decode(v));
    let (scheme, host, top) = match backend {
        "smb-share" => ("smb", "server", decoded(get("share")?)),
        "afp-volume" => ("afp", "host", decoded(get("volume")?)),
        "dav" if get("ssl") == Some("true") => ("davs", "host", OsString::new()),
        "sftp" | "ftp" | "ftps" | "dav" | "nfs" => (backend, "host", OsString::new()),
        _ => return None,
    };
    // An address holds an IPv6 host in brackets, its `:` unescaped.
    let host = decoded(get(host)?).into_string().ok()?;
    let host = match host.contains(':') && !host.starts_with('[') {
        true => format!("[{host}]"),
        false => host,
    };
    let prefix = get("prefix").map(decoded).unwrap_or_default();
    let mut folder = PathBuf::from("/");
    for part in [Path::new(&prefix), Path::new(&top)] {
        folder.push(part.strip_prefix("/").unwrap_or(part));
    }
    folder.extend(path.strip_prefix(mount).ok()?);
    let user = get("user").filter(|u| !u.to_ascii_lowercase().contains("%3a"));
    let user = match (get("domain"), user) {
        (Some(d), Some(u)) => format!("{d};{u}@"),
        (None, Some(u)) => format!("{u}@"),
        (_, None) => String::new(),
    };
    let port = get("port").map_or(String::new(), |p| format!(":{p}"));
    let folder = crate::thumbnails::file_uri(&folder);
    let folder = folder.strip_prefix("file://")?;
    let uri = format!("{scheme}://{user}{host}{port}{folder}");
    // A host with a decoded `/` or `@` would read back as another one.
    (Address::parse(&uri).is_some_and(|a| a.host == host)).then_some(uri)
}

/// The names of the shares and phones seen mounted, by folder. One stays after its mount went, for
/// a message about what was on it.
static NAMES: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());

pub fn note_names(shares: &[Share]) {
    lock(&NAMES).extend(shares.iter().map(|s| (s.path.clone(), s.name.clone())));
}

/// On a share or phone its name and the path below ("public on nas/Letters"), else the path itself.
pub fn shown_path(path: &Path) -> String {
    let on_share =
        gvfs_mount(path).and_then(|m| Some((mount_name(m)?, path.strip_prefix(m).ok()?)));
    match on_share {
        Some((name, rest)) if rest.as_os_str().is_empty() => name,
        Some((name, rest)) => format!("{name}/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The folder holding `path` as Properties names it: Computer for a share or phone, else
/// [`shown_path`]. The user's folders are not named, as a read of them could hold Properties on a
/// dead home.
pub fn shown_location(path: &Path) -> String {
    match path.parent() {
        Some(_) if gvfs_mount(path) == Some(path) && mount_name(path).is_some() => {
            tr!("places-computer")
        }
        Some(dir) => shown_path(dir),
        None => String::new(),
    }
}

fn mount_name(mount: &Path) -> Option<String> {
    let noted = lock(&NAMES).get(mount).cloned();
    noted.or_else(|| Some(Address::parse(&address_of(mount)?)?.name_on_host()))
}

/// A server or share listed in Network has its URI as `path`. None for a folder's own path and for
/// an address [`SCHEMES`] does not reach.
pub fn address_in(path: &Path) -> Option<String> {
    let text = path.to_str().filter(|t| t.contains("://"))?;
    Address::parse(text).map(|a| a.uri())
}

/// The folder of the mounted `shares` that address `uri` names. An address without a user is on
/// whichever share of that server is mounted, one mounted without a user first.
pub fn folder_of(uri: &str, shares: &[Share]) -> Option<PathBuf> {
    let want = Address::parse(uri)?;
    let on = shares.iter().filter_map(|s| {
        let at = Address::parse(&address_of(&s.path)?)?;
        let mut path = s.path.clone();
        path.extend(want.below(&at)?);
        Some((at.user != want.user, path))
    });
    on.min_by_key(|(other_user, _)| *other_user)
        .map(|(_, path)| path)
}

fn unmount_uri(uri: &str) -> Result<(), Problem> {
    run_gio(&["mount", "-u", "--", uri], GIO_WAIT).map(|_| ())
}

/// `force` drops what is still open on it.
pub fn unmount(path: &Path, force: bool) -> Result<(), Problem> {
    let path = path.as_os_str();
    let args: &[&OsStr] = match force {
        true => &[
            "mount".as_ref(),
            "-f".as_ref(),
            "-u".as_ref(),
            "--".as_ref(),
            path,
        ],
        false => &["mount".as_ref(), "-u".as_ref(), "--".as_ref(), path],
    };
    run_gio(args, GIO_WAIT).map(|_| ())
}

/// `post` gets every mounted share at once and after each burst of mounts and unmounts, until it
/// says false; the last list again when gvfs does not answer. Never starts gvfs.
pub fn follow(post: impl FnMut(Snapshot) -> bool + Send + 'static) {
    if let Err(e) = std::thread::Builder::new()
        .name("gvfs-mounts".into())
        .spawn(move || zbus::block_on(run(post)))
    {
        log::warn!("could not start the gvfs mounts thread: {e}");
    }
}

async fn run(mut post: impl FnMut(Snapshot) -> bool) {
    match reprisebus::session() {
        Ok(conn) => run_on(&conn, post).await,
        Err(e) => {
            log::info!("no session bus ({e}); no network shares to follow");
            post(Snapshot {
                gio: gio().is_some(),
                ..Snapshot::default()
            });
        }
    }
}

async fn run_on(conn: &zbus::Connection, mut post: impl FnMut(Snapshot) -> bool) {
    let gio = gio().is_some();
    let mut rules = Vec::new();
    for member in ["Mounted", "Unmounted"] {
        match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DAEMON)
            .interface(TRACKER)
            .member(member)
            .build()
        {
            Ok(r) => rules.push(r.into()),
            Err(e) => log::warn!("no match rule for {member}: {e}"),
        }
    }
    let mut signals = reprisebus::signals(conn, DAEMON, rules).await;
    let mut reading = reprisebus::Reading::default();
    let mut shares = Vec::new();
    while let Some((read, again)) =
        reprisebus::while_reading(&mut signals, read(conn), |_| true).await
    {
        let failed = read.is_none();
        shares = read.unwrap_or(shares);
        if !post(Snapshot {
            gio,
            shares: shares.clone(),
        }) {
            return;
        }
        if !again && !reading.due(&mut signals, failed).await {
            break;
        }
        reprisebus::draining(&mut signals, async_io::Timer::after(SETTLE), |_| {}).await;
    }
    log::warn!("the gvfs signal streams all ended");
}

/// `(dbus_id, obj_path, display_name, stable_name, x_content_types, icon, symbolic_icon,
/// prefered_filename_encoding, user_visible, fuse_mountpoint, mount_spec, default_location)`.
type Mount = (
    String,
    OwnedObjectPath,
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    Vec<u8>,
    (Vec<u8>, HashMap<String, OwnedVariant>),
    Vec<u8>,
);

/// Asked only of a daemon already running: listing mounts never starts gvfs, and without it there
/// are none. None when it does not answer.
async fn read(conn: &zbus::Connection) -> Option<Vec<Share>> {
    let bus = "org.freedesktop.DBus";
    let owned = conn
        .call_method(
            Some(bus),
            "/org/freedesktop/DBus",
            Some(bus),
            "NameHasOwner",
            &(DAEMON,),
        )
        .await;
    match owned.and_then(|m| m.body().deserialize::<bool>()) {
        Ok(true) => {}
        Ok(false) => return Some(Vec::new()),
        Err(e) => {
            log::info!("the bus does not tell of gvfs ({e})");
            return None;
        }
    }
    let reply = conn
        .call_method(
            Some(DAEMON),
            TRACKER_PATH,
            Some(TRACKER),
            "ListMounts2",
            &(true,),
        )
        .await;
    match reply.and_then(|m| m.body().deserialize::<Vec<Mount>>()) {
        Ok(mounts) => Some(shares(mounts)),
        Err(e) => {
            log::info!("no gvfs mounts ({e})");
            None
        }
    }
}

fn shares(mounts: Vec<Mount>) -> Vec<Share> {
    use std::os::unix::ffi::OsStringExt;
    let mut out: Vec<Share> = mounts
        .into_iter()
        .filter(|m| m.8)
        .filter_map(|m| {
            let fuse = m.9.split(|&b| b == 0).next().unwrap_or_default().to_vec();
            (!fuse.is_empty()).then(|| Share {
                name: m.2,
                icon: themed_icon(&m.5).unwrap_or("folder-remote").to_string(),
                path: PathBuf::from(std::ffi::OsString::from_vec(fuse)),
                backend: spec_value(&m.10.1, "type"),
                host: spec_value(&m.10.1, "host"),
            })
        })
        .collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

/// A mount spec's `key`: gvfs sends each value as a NUL-terminated byte string.
fn spec_value(spec: &HashMap<String, OwnedVariant>, key: &str) -> String {
    let Some(bytes) = spec
        .get(key)
        .and_then(|v| Vec::<u8>::try_from(v.clone()).ok())
    else {
        return String::new();
    };
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    String::from_utf8_lossy(bytes).into_owned()
}

/// The first name of a serialized themed icon: `. GThemedIcon folder-remote folder`, or a lone
/// name as GIO writes an icon with one.
pub(crate) fn themed_icon(icon: &str) -> Option<&str> {
    let mut words = icon.split(' ');
    match (words.next(), words.next()) {
        (Some("."), Some("GThemedIcon")) => words.next(),
        (Some(name), None) if !name.starts_with('.') => Some(name),
        _ => None,
    }
    .filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    fn at(text: &str) -> Address {
        Address::parse(text).expect(text)
    }

    fn mount(name: &str, visible: bool, fuse: &[u8]) -> Mount {
        let spec = HashMap::from([
            ("type".to_string(), bytes(b"smb-share\0")),
            ("host".to_string(), bytes(b"nas\0")),
        ]);
        (
            ":1.1".into(),
            OwnedObjectPath::try_from("/org/gtk/vfs/mount/1").unwrap(),
            name.into(),
            String::new(),
            String::new(),
            ". GThemedIcon network-server network".into(),
            String::new(),
            String::new(),
            visible,
            fuse.to_vec(),
            (Vec::new(), spec),
            Vec::new(),
        )
    }

    /// Refuses its first `.0` listings.
    struct Busy(AtomicUsize);

    #[zbus::interface(name = "org.gtk.vfs.MountTracker")]
    impl Busy {
        fn list_mounts2(&self, _user_visible: bool) -> zbus::fdo::Result<Vec<Mount>> {
            let left = (self.0).try_update(SeqCst, SeqCst, |n| n.checked_sub(1));
            match left {
                Ok(_) => Err(zbus::fdo::Error::Failed("busy".into())),
                Err(_) => Ok(vec![mount("public on nas", true, b"/run/gvfs/x\0")]),
            }
        }
    }

    #[test]
    fn a_listing_that_failed_is_tried_again_and_is_told_from_a_gvfs_that_does_not_run() {
        use reprisebus::testbus;
        let Some(bus) = testbus::bus_with_no_services() else {
            return;
        };
        let (conn, _service) = zbus::block_on(async {
            let conn = testbus::connect(&bus.1).await;
            assert_eq!(read(&conn).await, Some(Vec::new()));
            let service = testbus::connect(&bus.1).await;
            testbus::serve(&service, TRACKER_PATH, Busy(AtomicUsize::new(2))).await;
            service.request_name(DAEMON).await.unwrap();
            assert_eq!(read(&conn).await, None);
            (conn, service)
        });
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            zbus::block_on(run_on(&conn, |s| tx.send(s.shares.len()).is_ok()));
        });
        let posted = [0, 1].map(|_| rx.recv_timeout(testbus::CEILING));
        assert_eq!(posted, [Ok(0), Ok(1)]);
    }

    #[test]
    fn a_path_on_a_share_or_phone_shows_as_the_address_bar_writes_it() {
        let gvfs = Path::new("/run/user/1000/gvfs");
        let shown = |p: &str| shown_path(&gvfs.join(p));
        let sftp = "sftp:host=localhost,port=2222,user=ann";
        assert_eq!(shown(sftp), "ann on localhost");
        let backup = format!("{sftp}/srv/nas/Backup/a.part");
        assert_eq!(shown(&backup), "ann on localhost/srv/nas/Backup/a.part");
        assert_eq!(
            shown("smb-share:server=nas,share=my%20files/x"),
            "my files on nas/x"
        );
        assert_eq!(shown("sftp:host=nas/etc"), "nas/etc");
        assert_eq!(shown_path(Path::new("/srv/a b")), "/srv/a b");
        assert_eq!(
            shown_path(Path::new("/srv/sftp:host=nas")),
            "/srv/sftp:host=nas"
        );

        let phone = gvfs.join("mtp:host=Shown_Phone_1");
        assert_eq!(shown_path(&phone), phone.display().to_string());
        note_names(&[Share {
            name: "Ann's Phone".into(),
            icon: "phone".into(),
            path: phone.clone(),
            backend: "mtp".into(),
            host: "Shown_Phone_1".into(),
        }]);
        assert_eq!(shown_path(&phone.join("DCIM")), "Ann's Phone/DCIM");

        assert_eq!(shown_location(&phone), "Computer");
        assert_eq!(shown_location(&gvfs.join(sftp)), "Computer");
        assert_eq!(
            shown_location(&gvfs.join(&backup)),
            "ann on localhost/srv/nas/Backup"
        );
        assert_eq!(shown_location(Path::new("/srv/a b")), "/srv");
    }

    #[test]
    fn an_address_reads_its_scheme_user_host_port_and_path() {
        let a = at("SMB://alice@nas:1445/public/music");
        assert_eq!(a.scheme, "smb");
        assert_eq!(a.user.as_deref(), Some("alice"));
        assert_eq!(a.host, "nas");
        assert_eq!(a.port, Some(1445));
        assert_eq!(a.path, "/public/music");
        assert_eq!(a.uri(), "smb://alice@nas:1445/public/music");
        assert_eq!(a.share(), Some("public"));
        assert!(!a.is_server());
    }

    #[test]
    fn a_folder_in_gvfs_is_on_the_mount_right_under_it() {
        let mount = Path::new("/run/user/1000/gvfs/smb-share:server=nas,share=public");
        assert_eq!(mount_of(&mount.join("Letters/gvfs/2026")), mount);
        assert_eq!(mount_of(mount), mount);
        assert_eq!(mount_of(Path::new("/srv/files")), Path::new("/srv/files"));
    }

    fn share(folder: &str) -> Share {
        Share {
            name: folder.into(),
            icon: "folder-remote".into(),
            path: Path::new("/run/user/1000/gvfs").join(folder),
            backend: folder.split(':').next().unwrap().into(),
            host: String::new(),
        }
    }

    #[test]
    fn a_share_folder_and_its_address_name_each_other() {
        for (folder, below, uri) in [
            ("smb-share:server=nas,share=public", "", "smb://nas/public"),
            (
                "smb-share:domain=WG,port=1445,server=nas,share=my%20docs,user=bob",
                "A b/c",
                "smb://WG;bob@nas:1445/my%20docs/A%20b/c",
            ),
            (
                "sftp:host=box,port=2222,user=bob",
                "home/ann",
                "sftp://bob@box:2222/home/ann",
            ),
            (
                "dav:host=cloud,ssl=true,prefix=%2Fremote",
                "x",
                "davs://cloud/remote/x",
            ),
            (
                "sftp:host=%5Bfe80%3A%3A1%5D,user=bob",
                "srv",
                "sftp://bob@[fe80::1]/srv",
            ),
            (
                "smb-share:server=%3A%3A1,share=public",
                "",
                "smb://[::1]/public",
            ),
        ] {
            let s = share(folder);
            let path: PathBuf = s
                .path
                .components()
                .chain(Path::new(below).components())
                .collect();
            assert_eq!(address_of(&path).as_deref(), Some(uri));
            assert_eq!(folder_of(uri, &[s]), Some(path), "{uri}");
        }
        assert_eq!(
            address_of(Path::new("/run/user/1000/gvfs/mtp:host=Pixel")),
            None
        );
        assert_eq!(address_of(Path::new("/home/u/a:b/c")), None);
        let other = share("sftp:host=nas%2Fx%40box").path;
        assert_eq!(address_of(&other), None, "no host");
        for user in ["ann%3Asecret", "ann%3asecret"] {
            let typed = share(&format!("sftp:host=nas,user={user}")).path;
            let address = address_of(&typed);
            assert_eq!(address.as_deref(), Some("sftp://nas/"), "{user}");
        }
    }

    #[test]
    fn an_address_is_on_a_share_of_its_server_and_user_only() {
        let bob = [share("smb-share:server=nas,share=public,user=bob")];
        let at = |uri| folder_of(uri, &bob).is_some();
        assert!(at("smb://NAS/Public/") && at("smb://bob@nas/public/Letters"));
        assert!(!at("smb://ann@nas/public") && !at("smb://nas/pub") && !at("smb://nas"));
        assert!(!at("sftp://nas/public") && !at("smb://nas/public/../x"));

        let ann_bob_guest = ["ann", "bob", ""].map(|user| match user {
            "" => share("smb-share:server=nas,share=public"),
            user => share(&format!("smb-share:server=nas,share=public,user={user}")),
        });
        for (uri, i) in [
            ("smb://nas/public", 2),
            ("smb://bob@nas/public", 1),
            ("smb://ann@nas/public", 0),
        ] {
            let path = Some(ann_bob_guest[i].path.clone());
            assert_eq!(folder_of(uri, &ann_bob_guest), path, "{uri}");
        }
    }

    #[test]
    fn an_address_that_climbs_out_of_its_share_is_no_folder() {
        let nas = [share("smb-share:server=nas,share=public")];
        for path in [
            "%2Fetc",
            "..%2F..%2Fx",
            "a/%2e%2e/%2E%2E/x",
            "a%00b",
            "x%2Fy",
        ] {
            let uri = format!("smb://nas/public/{path}");
            assert_eq!(folder_of(&uri, &nas), None, "{uri}");
            assert_eq!(at(&uri).folder_name(), None, "{uri}");
        }
        let encoded = folder_of("smb://nas/public/a%25b", &nas);
        assert_eq!(encoded, Some(nas[0].path.join("a%b")));
    }

    #[test]
    fn an_address_leads_to_a_folder_however_it_is_spelled() {
        let leads = |a: &str, b: &str| at(a).leads_to(&at(b));
        assert!(leads("smb://NAS/Public/a%20b/", "smb://nas/public/a b"));
        assert!(!leads("smb://nas/public/A", "smb://nas/public/a"));
        assert!(!leads("sftp://nas/Public", "sftp://nas/public"));
        assert!(leads("smb://nas/public", "smb://bob@nas/public"));
        assert!(!leads("smb://bob@nas/public", "smb://nas/public"));
        assert!(!leads("smb://ann@nas/public", "smb://bob@nas/public"));
        assert!(!leads("smb://nas/public/a", "smb://nas/public"));
    }

    #[test]
    fn a_password_in_the_address_stays_out_of_its_uri_and_debug_form() {
        let a = at("smb://alice:Secr%40t@nas/share");
        assert_eq!(a.user.as_deref(), Some("alice"));
        assert_eq!(a.password.as_ref().map(|p| p.0.as_str()), Some("Secr@t"));
        assert_eq!(a.uri(), "smb://alice@nas/share");
        assert!(!format!("{a:?}").contains("Secr"));
        assert_eq!(at("sftp://:pw@host").user, None);
        assert_eq!(at("sftp://bob:@host").password, None);
    }

    #[test]
    fn a_line_loses_the_password_of_every_address_in_it_and_nothing_else() {
        for (line, kept) in [
            ("smb://bob:p w@nas/a", "smb://bob@nas/a"),
            (r"\\bob:pw@nas\a", "smb://bob@nas/a"),
            ("sftp://bob:p%40w@host:22/a b", "sftp://bob@host:22/a b"),
            ("https://bob:p@w@host?a=b:c@d", "https://bob@host?a=b:c@d"),
            (
                "curl 'ftp://a:b@c/d' https://e:f@g",
                "curl 'ftp://a@c/d' https://e@g",
            ),
        ] {
            assert_eq!(without_password(line), kept);
            assert_eq!(without_password(kept), kept);
        }
        for line in [
            r"\\nas\a",
            "ssh://bob@host",
            "https://host:8080/@user",
            "notepad a:b@c",
        ] {
            assert_eq!(without_password(line), line);
        }
    }

    #[test]
    fn a_unc_path_and_ssh_read_as_smb_and_sftp() {
        assert_eq!(at(r"\\nas\public\music").uri(), "smb://nas/public/music");
        assert_eq!(at("ssh://host").uri(), "sftp://host/");
        assert_eq!(at("sftp://[fe80::1]:2222/srv").host, "[fe80::1]");
        assert_eq!(at("sftp://[fe80::1]:2222/srv").port, Some(2222));
    }

    #[test]
    fn an_address_is_named_by_its_last_folder_else_its_user() {
        assert_eq!(
            at("sftp://localhost/home/user").named().as_deref(),
            Some("user")
        );
        assert_eq!(at("smb://nas/public/").named().as_deref(), Some("public"));
        assert_eq!(
            at("smb://nas/My%20Music").named().as_deref(),
            Some("My Music")
        );
        assert_eq!(at("sftp://bob@host/").named().as_deref(), Some("bob"));
        let mail = at("davs://ann%40x.org@cloud/");
        assert_eq!(mail.named().as_deref(), Some("ann@x.org"));
        assert_eq!(at("ftp://host").named(), None);
    }

    #[test]
    fn an_smb_address_without_a_share_is_a_server() {
        assert!(at("smb://nas").is_server());
        assert!(at("smb://nas/").is_server());
        assert!(!at("sftp://nas/").is_server());
    }

    #[test]
    fn other_text_is_not_an_address() {
        for text in [
            "/home/u",
            "http://example.com",
            "smb://",
            "smb://host:port/x",
            "smb://a b/",
            "sftp://-oProxyCommand=x/srv",
            "smb://u@-nas/share",
            "Computer",
        ] {
            assert_eq!(Address::parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_password_is_kept_per_scheme_server_port_and_named_user() {
        let a = at("sftp://bob@Host.Local:2222/");
        let attrs = a.secret_attributes();
        assert_eq!(attrs["xdg:schema"], "org.gnome.keyring.NetworkPassword");
        assert_eq!(attrs["protocol"], "sftp");
        assert_eq!(attrs["server"], "host.local");
        assert_eq!(attrs["port"], "2222");
        assert_eq!(attrs["user"], "bob");
        for own_port in ["smb://nas/public", "smb://nas:445/public"] {
            let attrs = at(own_port).secret_attributes();
            assert!(!attrs.contains_key("user") && !attrs.contains_key("port"));
        }
        let login = |text| {
            let mut a = at(text).secret_attributes();
            (a.remove("domain"), a.remove("user"))
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            login("davs://ann%40x.org@cloud/"),
            (None, some("ann@x.org"))
        );
        assert_eq!(login("smb://WORK;bob@nas/s"), (some("WORK"), some("bob")));
        assert_eq!(
            login("sftp://a;b%00@nas/"),
            (None, some("a;b")),
            "SMB's alone"
        );
    }

    #[test]
    fn a_login_kept_for_another_port_or_for_a_key_is_not_taken() {
        for (address, kept, taken) in [
            ("sftp://nas/", ("port", "2222"), false),
            ("sftp://nas/", ("port", "22"), true),
            ("sftp://nas/", ("port", "many"), false),
            ("sftp://nas:2222/", ("port", "2222"), true),
            ("sftp://nas:2222/", ("user", "ann"), false),
            ("sftp://nas:22/", ("user", "ann"), true),
            ("sftp://nas/", ("authtype", "password"), true),
            ("sftp://nas/", ("authtype", "publickey"), false),
        ] {
            let attributes = HashMap::from([(kept.0.to_string(), kept.1.to_string())]);
            assert_eq!(
                at(address).takes_login(&attributes),
                taken,
                "{address} {kept:?}"
            );
        }
    }

    #[test]
    fn gio_errors_lose_the_program_and_the_uri() {
        assert_eq!(
            gio_error("gio: smb://localhost/private/: Anonymous access denied\n"),
            "Anonymous access denied"
        );
        assert_eq!(
            gio_error("gio: /run/user/1000/gvfs/smb-share:server=a,share=b: Device busy\n"),
            "Device busy"
        );
        assert_eq!(gio_error("Something broke\n"), "Something broke");
    }

    #[test]
    fn gio_errors_read_as_the_common_problems() {
        let of = |line: &str| Problem::of_gio(&format!("gio: smb://h/s/: {line}\n"));
        assert_eq!(
            Problem::of_gio("gio: sftp://nosuchhost/: Hostname not known\n"),
            Problem::UnknownHost
        );
        assert_eq!(
            of("Error resolving \u{201c}h\u{201d}: Name or service not known"),
            Problem::UnknownHost
        );
        assert_eq!(
            of("Failed to mount Windows share: Connection refused"),
            Problem::Refused
        );
        assert_eq!(
            of("Failed to mount Windows share: Connection timed out"),
            Problem::NoAnswer
        );
        assert_eq!(
            of("Failed to mount Windows share: Permission denied"),
            Problem::Denied
        );
        let busy_de = Problem::of_gio("gio: /run/user/1000/gvfs/x: Dateisystem ist beschäftigt\n");
        assert_eq!(
            busy_de,
            Problem::Other("Dateisystem ist beschäftigt".into())
        );
        assert!(
            busy_de.may_be_in_use(),
            "a daemon's German busy error still offers force"
        );
        assert!(!Problem::NoGio.may_be_in_use() && !Problem::NoAnswer.may_be_in_use());
        assert_eq!(
            of("Failed to mount Windows share: No such file or directory"),
            Problem::Other("Failed to mount Windows share: No such file or directory".into())
        );
    }

    #[test]
    fn mounts_list_as_visible_shares_with_their_fuse_folder_and_icon() {
        let got = shares(vec![
            mount(
                "public on nas",
                true,
                b"/run/user/1000/gvfs/smb-share:server=nas,share=public\0",
            ),
            mount("hidden", false, b"/run/user/1000/gvfs/x\0"),
            mount("no folder", true, b"\0"),
        ]);
        assert_eq!(
            got,
            vec![Share {
                name: "public on nas".into(),
                icon: "network-server".into(),
                path: PathBuf::from("/run/user/1000/gvfs/smb-share:server=nas,share=public"),
                backend: "smb-share".into(),
                host: "nas".into(),
            }]
        );
        assert!(!got[0].is_portable());
    }

    fn bytes(b: &[u8]) -> OwnedVariant {
        zbus::Variant::from(b.to_vec())
            .try_into()
            .expect("a byte string")
    }

    #[test]
    fn an_icon_is_read_from_its_themed_form_or_as_a_lone_name() {
        assert_eq!(
            themed_icon(". GThemedIcon phone multimedia-player"),
            Some("phone")
        );
        assert_eq!(themed_icon("camera-photo"), Some("camera-photo"));
        assert_eq!(themed_icon(". GFileIcon file:///x.png"), None);
        assert_eq!(themed_icon("two words"), None);
        assert_eq!(themed_icon(""), None);
    }

    #[test]
    fn an_mtp_mount_is_a_portable_device_and_its_host_loses_the_nul() {
        let spec = HashMap::from([
            ("type".to_string(), bytes(b"mtp\0")),
            ("host".to_string(), bytes(b"Google_Pixel_7_2A0F\0")),
        ]);
        assert_eq!(spec_value(&spec, "type"), "mtp");
        assert_eq!(spec_value(&spec, "host"), "Google_Pixel_7_2A0F");
        assert_eq!(spec_value(&spec, "share"), "");
    }
}
