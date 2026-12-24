//! Restart Into: the boot loader entries logind lists (`BootLoaderEntries`) and firmware setup,
//! offered when logind can set them. A pick restarts through [`crate::sessionend::begin_into`],
//! which clears a target of the other kind logind still holds, sets the one-shot target just before
//! the reboot and clears it when the reboot does not happen; any other power action but Stand By
//! first clears what logind still holds ([`aimed`]).
//!
//! logind lists entry ids only. A type #1 entry's title is read from its file on the boot partition
//! when the user may read it; anything else shows its id tidied up ([`pretty`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::compositor::State;
use crate::dialog::Dialog;
use crate::menuview::{MenuFrom, MenuKind};
use crate::startmenu::MenuItem;
use reprisekit::tr;

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";
const CALL_TIMEOUT: Duration = Duration::from_secs(2);
/// The password prompt included: logind gives up on it after 25 s but leaves it open, and either
/// timeout withdraws it.
const ASK_TIMEOUT: Duration = Duration::from_secs(30);

/// Mount points per the Boot Loader Specification.
const ENTRY_ROOTS: [&str; 3] = ["/efi", "/boot", "/boot/efi"];

/// Read for the title, at most.
const ENTRY_READ: u64 = 64 * 1024;

/// systemd-boot's own entries that a restart has no use for: firmware setup has its own row.
const HIDDEN: [&str; 3] = [
    "auto-reboot-to-firmware-setup",
    "auto-poweroff",
    "auto-reboot",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootTarget {
    /// The boot loader entry id; None for firmware setup.
    pub entry: Option<String>,
    pub title: String,
    /// polkit asks for a password before logind sets it.
    pub password: bool,
}

impl BootTarget {
    pub(crate) fn firmware(password: bool) -> BootTarget {
        BootTarget {
            entry: None,
            title: tr!("pow-firmware-setup"),
            password,
        }
    }

    pub fn kind(&self) -> Kind {
        match self.entry {
            Some(_) => Kind::Entry,
            None => Kind::Firmware,
        }
    }
}

/// logind holds one one-shot target of each kind; a set firmware flag wins over a set entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Entry,
    Firmware,
}

/// What logind holds for the next boot, per kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Aimed {
    Set(BootTarget),
    /// logind could not say.
    Unknown(Kind),
}

impl Aimed {
    pub fn kind(&self) -> Kind {
        match self {
            Aimed::Set(t) => t.kind(),
            Aimed::Unknown(k) => *k,
        }
    }
}

/// A `Can*` answer that offers the action, and whether it asks for a password.
fn offered(answer: &str) -> Option<bool> {
    match answer {
        "yes" => Some(false),
        "challenge" => Some(true),
        _ => None,
    }
}

/// Not for an answer that asks for a password or is new to this build.
fn refused(answer: &str) -> bool {
    matches!(answer, "no" | "na")
}

/// The entries, then firmware setup.
pub async fn offer(conn: &zbus::Connection) -> zbus::Result<Vec<BootTarget>> {
    let proxy = manager(conn).await?;
    let can = async |method: &str| {
        let answer: String = proxy.call(method, &()).await?;
        zbus::Result::Ok(offered(&answer))
    };
    let mut out = Vec::new();
    if let Some(password) = can("CanRebootToBootLoaderEntry").await? {
        let ids: Vec<String> = proxy.get_property("BootLoaderEntries").await?;
        out = entries(&ids, password, &ENTRY_ROOTS.map(PathBuf::from));
    }
    if let Some(password) = can("CanRebootToFirmwareSetup").await? {
        out.push(BootTarget::firmware(password));
    }
    Ok(out)
}

pub(crate) async fn manager(conn: &zbus::Connection) -> zbus::Result<zbus::Proxy<'static>> {
    zbus::proxy::Builder::new(conn)
        .destination(LOGIND)
        .path(LOGIND_PATH)
        .interface(LOGIND_MANAGER)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
}

/// One-shot, for the next reboot.
pub async fn aim(
    conn: &zbus::Connection,
    target: &BootTarget,
    interactive: bool,
) -> zbus::Result<()> {
    let proxy = manager(conn).await?;
    let auth = auth(interactive);
    let call = async {
        match &target.entry {
            Some(id) => {
                (proxy.call_with_flags::<_, _, ()>("SetRebootToBootLoaderEntry", auth, &(id,)))
                    .await
            }
            None => {
                (proxy.call_with_flags::<_, _, ()>("SetRebootToFirmwareSetup", auth, &(true,)))
                    .await
            }
        }
    };
    reprisebus::polkit::asking(ASK_TIMEOUT, interactive, call).await?;
    Ok(())
}

pub async fn unaim(conn: &zbus::Connection, kind: Kind, interactive: bool) -> zbus::Result<()> {
    let proxy = manager(conn).await?;
    let auth = auth(interactive);
    let call = async {
        match kind {
            Kind::Entry => {
                (proxy.call_with_flags::<_, _, ()>("SetRebootToBootLoaderEntry", auth, &("",)))
                    .await
            }
            Kind::Firmware => {
                (proxy.call_with_flags::<_, _, ()>("SetRebootToFirmwareSetup", auth, &(false,)))
                    .await
            }
        }
    };
    reprisebus::polkit::asking(ASK_TIMEOUT, interactive, call).await?;
    Ok(())
}

fn auth(interactive: bool) -> zbus::proxy::MethodFlags {
    match interactive {
        true => zbus::proxy::MethodFlags::ALLOW_INTERACTIVE_AUTH,
        false => zbus::proxy::MethodFlags::empty(),
    }
}

/// What logind holds for the next boot, whoever set it, and the kinds it could not say about.
pub async fn aimed(conn: &zbus::Connection) -> Vec<Aimed> {
    let unknown = vec![Aimed::Unknown(Kind::Entry), Aimed::Unknown(Kind::Firmware)];
    let proxy = match manager(conn).await {
        Ok(p) => p,
        Err(e) => {
            log::warn!("restart into: logind: {e}");
            return unknown;
        }
    };
    let mut out = Vec::new();
    match proxy
        .get_property::<String>("RebootToBootLoaderEntry")
        .await
    {
        Ok(id) if id.is_empty() => {}
        Ok(id) => out.push(Aimed::Set(BootTarget {
            title: title_under(&ENTRY_ROOTS.map(PathBuf::from), &id).unwrap_or_else(|| pretty(&id)),
            entry: Some(id),
            password: false,
        })),
        Err(e) => {
            log::warn!("restart into: RebootToBootLoaderEntry: {e}");
            out.push(Aimed::Unknown(Kind::Entry));
        }
    }
    match proxy.get_property::<bool>("RebootToFirmwareSetup").await {
        Ok(on) => out.extend(on.then(|| Aimed::Set(BootTarget::firmware(false)))),
        Err(e) => {
            log::warn!("restart into: RebootToFirmwareSetup: {e}");
            out.push(Aimed::Unknown(Kind::Firmware));
        }
    }
    out
}

/// `ids` as targets, titled from their files under `roots`; titles two entries share carry the id.
fn entries(ids: &[String], password: bool, roots: &[PathBuf]) -> Vec<BootTarget> {
    let shown: Vec<&String> = ids
        .iter()
        .filter(|id| !HIDDEN.contains(&id.as_str()))
        .collect();
    let titles: Vec<String> = (shown.iter())
        .map(|id| title_under(roots, id).unwrap_or_else(|| pretty(id)))
        .collect();
    (shown.iter().zip(&titles))
        .map(|(id, title)| {
            let shared = titles.iter().filter(|t| *t == title).count() > 1;
            BootTarget {
                entry: Some(id.to_string()),
                title: match shared {
                    true => tr!(
                        "pow-boot-entry-shared",
                        title = title.as_str(),
                        id = id.as_str()
                    ),
                    false => title.clone(),
                },
                password,
            }
        })
        .collect()
}

/// The `title` of type #1 entry `id` from the first of `roots` whose `loader/entries` holds it.
fn title_under(roots: &[PathBuf], id: &str) -> Option<String> {
    if !id.ends_with(".conf") || id.contains('/') {
        return None;
    }
    roots
        .iter()
        .map(|r| r.join("loader/entries").join(id))
        .find_map(|p| read_title(&p))
}

/// Only from a regular file (a FIFO would block the job) and only its first [`ENTRY_READ`] bytes.
fn read_title(path: &Path) -> Option<String> {
    use std::io::Read;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    (std::fs::File::open(path).ok()?.take(ENTRY_READ))
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    text.lines().find_map(|l| {
        let (key, value) = l.trim().split_once(char::is_whitespace)?;
        let value = value.trim();
        (key == "title" && !value.is_empty()).then(|| value.to_string())
    })
}

/// Without `auto-` and the file extension, words apart, the first capitalised.
fn pretty(id: &str) -> String {
    let stem = id.strip_prefix("auto-").unwrap_or(id);
    let stem = (stem.strip_suffix(".conf"))
        .or_else(|| stem.strip_suffix(".efi"))
        .unwrap_or(stem);
    let words = stem.replace(['-', '_'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => id.to_string(),
    }
}

/// Off the loop. An open Turn Off Computer panel shows or drops Restart Into... with the answer; a
/// call that fails keeps what was known.
pub fn refresh(state: &mut State) {
    state.spawn_job(|| {
        let (targets, hibernation) = zbus::block_on(async {
            let conn = zbus::connection::Builder::system()
                .method_timeout(CALL_TIMEOUT)
                .build()
                .await;
            match conn {
                Ok(conn) => (offer(&conn).await, hibernation(&conn).await),
                Err(e) => (Err(e.clone()), Err(e)),
            }
        });
        Box::new(move |state: &mut State| {
            match hibernation {
                Ok(answer) => state.no_hibernation = refused(&answer),
                Err(e) => log::info!("hibernation: logind: {e}"),
            }
            match targets {
                Ok(targets) => answered(state, targets),
                Err(e) => log::info!("restart into: logind: {e}"),
            }
        })
    });
}

async fn hibernation(conn: &zbus::Connection) -> zbus::Result<String> {
    manager(conn).await?.call("CanHibernate", &()).await
}

fn answered(state: &mut State, targets: Vec<BootTarget>) {
    if state.boot_targets == targets {
        return;
    }
    log::info!("restart into: {} targets", targets.len());
    state.boot_targets = targets;
    let on = !state.boot_targets.is_empty();
    for i in 0..state.dialogs.views.len() {
        if state.dialogs.views[i].dialog.offer_restart_into(on) {
            state.refit_dialog(i);
            state.redraw_dialog(i);
        }
    }
}

impl State {
    pub fn hibernate_offered(&self) -> bool {
        let cmd = &self.config.power.hibernate;
        let cannot = self.no_hibernation && crate::sessionend::hibernates_by_logind(cmd);
        !cmd.trim().is_empty() && !cannot
    }

    /// As the last answers of logind and PackageKit have it; asks both again for the next one.
    pub fn turn_off_dialog(&mut self) -> Dialog {
        let disconnect = crate::console::disconnect_offered(self);
        let mut power = self.config.power.clone();
        if !self.hibernate_offered() {
            power.hibernate.clear();
        }
        let mut d = Dialog::turn_off(&power, disconnect);
        d.offer_restart_into(!self.boot_targets.is_empty());
        d.offer_updates(self.offline.known.prepared, false);
        refresh(self);
        crate::offlineupdate::refresh(self);
        d
    }
}

/// The entries, then firmware setup under a separator.
pub fn menu_items(targets: &[BootTarget]) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for t in targets {
        if t.entry.is_none() && !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.push(MenuItem::entry(t.title.clone()));
    }
    items
}

/// The menu's row `idx`, counting the separator [`menu_items`] puts in.
pub fn target_at(targets: &[BootTarget], idx: usize) -> Option<BootTarget> {
    let mut row = 0;
    for (i, t) in targets.iter().enumerate() {
        if t.entry.is_none() && i > 0 {
            row += 1;
        }
        if row == idx {
            return Some(t.clone());
        }
        row += 1;
    }
    None
}

/// Under the top dialog's Restart Into..., the first row lit when the keyboard pressed it.
pub fn open_menu(state: &mut State, keys: bool) {
    let Some(v) = state.dialogs.views.last() else {
        return;
    };
    let Some(r) = v.dialog.restart_into_at(&v.layout) else {
        return;
    };
    if state.boot_targets.is_empty() {
        return;
    }
    let at = (v.x + r.x, v.y + r.bottom());
    let targets = state.boot_targets.clone();
    state.close_menu();
    let items = menu_items(&targets);
    state.push_context_menu(
        at,
        items,
        MenuKind::RestartInto(targets),
        MenuFrom::Elsewhere,
    );
    if keys && !state.menus.is_empty() {
        state.enter_menu_keys();
    }
}

/// The panel `target` came from closes, and its Install updates check box counts.
pub fn pick(state: &mut State, target: BootTarget) {
    let from = (state.dialogs.views.last()).filter(|v| {
        (v.dialog.buttons.iter()).any(|b| b.action == crate::dialog::DialogAction::RestartInto)
    });
    let updates = from.map(|v| v.dialog.updates());
    if updates.is_some() {
        state.apply_dialog(crate::dialog::Outcome::Close);
    }
    log::info!("restart into: {:?}", target.entry);
    let cmd = state.config.power.reboot.clone();
    let updates = updates.unwrap_or(reprisekit::powerpanel::Updates::Leave);
    crate::sessionend::begin_into(state, cmd, target, updates);
}

#[cfg(test)]
pub(crate) mod tests;
