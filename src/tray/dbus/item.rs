use super::decoders::{Decoders, Limits};
use super::{Apps, ITEM_IFACE, Icons, Sizes, lock, sizes_now};
use crate::tray::{IconFiles, ItemIcon, TrayItem, decode_item_icons, item_pixmaps};
use reprisebus::bounded::{self, Refused};
use reprisebus::instance::Handoff;
use reprisebus::peer::{AppIdentity, Files, Identities};
use reprisebus::tray::ITEM_INTERFACE;
use reprisefs::apps::AppEntry;
use reprisefs::confined::Confined;
use reprisefs::names::shown_line;
use reprisekit::controls::tooltip::{TIP_CHARS, TIP_LINES};
use reprisekit::icon::IconSource;
use reprisekit::trayart::TrayArt;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use zbus::as_variant;
use zbus::message::Body;
use zbus::proxy::MethodFlags;
use zbus::{Connection, Proxy};
use zbus::{DynamicType, OwnedObjectPath};

async fn prop<T>(proxy: &Proxy<'_>, name: &str) -> Option<T>
where
    T: serde::de::DeserializeOwned + zbus::Type,
{
    bounded::property::<T>(proxy, name).await.ok()
}

pub(super) type Pixmaps<'a> = Vec<(i32, i32, &'a [u8])>;

pub(super) type ToolTip<'a> = (&'a str, Pixmaps<'a>, &'a str, &'a str);

/// Pixmaps are decoded in place from it, with [`as_variant::Deserialize`].
async fn prop_body(proxy: &Proxy<'_>, name: &str) -> Option<Body> {
    bounded::property_body(proxy, name).await.ok()
}

/// Past either time the item keeps the icons it had.
pub(super) const DECODE_LIMITS: Limits = Limits {
    threads: 6,
    per_app: 4,
    wait: Duration::from_secs(10),
    within: Duration::from_secs(2),
};

pub(super) static DECODERS: LazyLock<Decoders> = LazyLock::new(|| Decoders::new(DECODE_LIMITS));

/// On the shared [`DECODERS`] as the item's app. False when they weren't decoded.
pub(super) async fn decode_names(
    icons: &Icons,
    files: IconFiles,
    item: &mut TrayItem,
    sizes: &[i32],
) -> bool {
    let names = [
        named(&item.icon_name, &item.pixmaps),
        named(&item.attention.name, &item.attention.pixmaps),
        named(&item.overlay.name, &item.overlay.pixmaps),
    ];
    let decoded = match names.iter().all(Option::is_none) {
        true => Default::default(),
        false => {
            let (icons, theme, sizes) =
                (icons.clone(), item.icon_theme_path.clone(), sizes.to_vec());
            let decode = move || {
                let names = names.each_ref().map(Option::as_deref);
                decode_item_icons(&icons, &files, names, theme.as_deref(), &sizes)
            };
            match DECODERS.run(&item.key, decode).await {
                Some(decoded) => decoded,
                None => return false,
            }
        }
    };
    let [main, attention, overlay] = decoded.map(Arc::from);
    item.named = main;
    item.attention.named = attention;
    item.overlay.named = overlay;
    true
}

pub(super) fn named(name: &Option<String>, pixmaps: &[IconSource]) -> Option<String> {
    name.clone().filter(|_| pixmaps.is_empty())
}

/// The name keys the icon cache, so the `PATH_MAX` cap bounds it.
pub(super) fn icon_ref(name: Option<String>) -> Option<String> {
    name.filter(|s| !s.is_empty() && s.len() <= libc::PATH_MAX as usize)
}

fn pixmaps_of(body: &Option<Body>) -> Option<Pixmaps<'_>> {
    body.as_ref()
        .and_then(|b| b.deserialize::<as_variant::Deserialize<Pixmaps>>().ok())
        .map(|v| v.0)
}

pub(super) fn item_texts(title: Option<String>, tip: Option<ToolTip>) -> (String, String) {
    let title = shown_line(&title.unwrap_or_default(), TIP_CHARS);
    let tooltip = tip
        .map(|t| tip_text(t.2, t.3))
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| title.clone());
    (title, tooltip)
}

/// Far more than [`TIP_LINES`] lines show.
const TIP_TEXT_CHARS: usize = 64 << 10;

/// At most [`TIP_LINES`] lines of [`TIP_CHARS`] chars; `description` may hold markup.
fn tip_text(title: &str, description: &str) -> String {
    let body = crate::tray::notify::plain_text(description, TIP_TEXT_CHARS);
    let lines: Vec<String> = (title.split('\n'))
        .chain(body.trim_end().split('\n').filter(|_| !body.trim().is_empty()))
        .take(TIP_LINES)
        .map(|l| shown_line(l, TIP_CHARS))
        .collect();
    lines.join("\n").trim_end().to_string()
}

/// With whether its named icons were decoded: when not, it has none. Waits for a program that is
/// too busy to answer; None when it serves no item there.
pub(super) async fn fetch_item(
    conn: &Connection,
    icons: &Icons,
    sizes: &Sizes,
    identities: &Identities,
    apps: &Apps,
    bus: &str,
    path: &str,
) -> Option<(TrayItem, bool)> {
    let (mut item, files, sizes) = loop {
        let apps = lock(apps).clone();
        match read_item(conn, sizes, identities, &apps, bus, path).await {
            Ok(read) => break read,
            Err(NoItem::Silent) => answered(conn, bus, path).await,
            Err(NoItem::NotServed) => return None,
        }
    };
    let decoded = decode_names(icons, files, &mut item, &sizes).await;
    Some((item, decoded))
}

/// Returns once the program at `bus` answers a read or is gone. One call without a time limit, so
/// none pile up at a stopped program.
async fn answered(conn: &Connection, bus: &str, path: &str) {
    if let Ok(proxy) = reprisebus::uncached(conn, bus, path, reprisebus::PROPERTIES).await {
        let get = (ITEM_IFACE, "Title");
        let _ = proxy.call_with_flags::<_, _, ()>("Get", MethodFlags::NO_AUTO_START, &get).await;
    }
}

enum NoItem {
    /// None of the reads that make an item came back in time.
    Silent,
    NotServed,
}

/// Without the named icons, with where those may be opened from and the sizes read for. Every reply
/// body is dropped on return.
async fn read_item(
    conn: &Connection,
    sizes: &Sizes,
    identities: &Identities,
    apps: &[AppEntry],
    bus: &str,
    path: &str,
) -> Result<(TrayItem, IconFiles, Vec<i32>), NoItem> {
    let proxy = reprisebus::uncached(conn, bus, path, ITEM_IFACE).await;
    let proxy = proxy.map_err(|_| NoItem::NotServed)?;
    // Concurrent, so a silent peer costs one METHOD_TIMEOUT, not one per property.
    let (
        sni_id,
        title,
        icon_name,
        theme_path,
        pixmaps,
        menu,
        is_menu,
        status,
        tip,
        pid,
        attention_name,
        attention_pixmaps,
        overlay_name,
        overlay_pixmaps,
        identity,
        art,
    ) = futures_util::join!(
        prop::<String>(&proxy, "Id"),
        bounded::property::<String>(&proxy, "Title"),
        bounded::property::<String>(&proxy, "IconName"),
        prop::<String>(&proxy, "IconThemePath"),
        bounded::property_body(&proxy, "IconPixmap"),
        bounded::property::<OwnedObjectPath>(&proxy, "Menu"),
        prop::<bool>(&proxy, "ItemIsMenu"),
        prop::<String>(&proxy, "Status"),
        prop_body(&proxy, "ToolTip"),
        owner_pid(conn, bus),
        prop::<String>(&proxy, "AttentionIconName"),
        prop_body(&proxy, "AttentionIconPixmap"),
        prop::<String>(&proxy, "OverlayIconName"),
        prop_body(&proxy, "OverlayIconPixmap"),
        identities.of(conn, bus),
        art_of(conn, bus, path),
    );
    // `IconThemePath` is left out, as plenty of well-behaved items omit it.
    let errors = [
        title.as_ref().err(),
        icon_name.as_ref().err(),
        pixmaps.as_ref().err(),
        menu.as_ref().err(),
    ];
    if errors.iter().all(Option::is_some) {
        log::warn!("tray: {bus}{path} answered none of Title/IconName/IconPixmap/Menu");
        // Our own limit alone: a program may send `NoReply` itself, at once and each time.
        let late = |e: &Refused| match e {
            Refused::Bus(zbus::Error::InputOutput(e)) => e.kind() == std::io::ErrorKind::TimedOut,
            _ => false,
        };
        return Err(match errors.into_iter().flatten().any(late) {
            true => NoItem::Silent,
            false => NoItem::NotServed,
        });
    }
    let (title, icon_name, menu) = (title.ok(), icon_name.ok(), menu.ok());
    let pixmaps = pixmaps.ok();
    let pixmaps = pixmaps_of(&pixmaps);
    let tip = tip
        .as_ref()
        .and_then(|b| b.deserialize::<as_variant::Deserialize<ToolTip>>().ok())
        .map(|v| v.0);
    // After the properties, so a size change during the read counts.
    let sizes = sizes_now(sizes);
    let pixmaps: Arc<[IconSource]> = item_pixmaps(&pixmaps.unwrap_or_default(), &sizes).into();
    let attention = ItemIcon {
        name: icon_ref(attention_name),
        pixmaps: item_pixmaps(&pixmaps_of(&attention_pixmaps).unwrap_or_default(), &sizes).into(),
        named: Arc::from([]),
    };
    let overlay = ItemIcon {
        name: icon_ref(overlay_name),
        pixmaps: item_pixmaps(&pixmaps_of(&overlay_pixmaps).unwrap_or_default(), &sizes).into(),
        named: Arc::from([]),
    };
    let icon_name = icon_ref(icon_name);
    let has_names = [
        named(&icon_name, &pixmaps),
        named(&attention.name, &attention.pixmaps),
        named(&overlay.name, &overlay.pixmaps),
    ]
    .iter()
    .any(Option::is_some);
    // A sandboxed app's item goes under its own app, whatever `Id` and `Title` say.
    let (key, title, files, saved_icon) = match &identity {
        AppIdentity::Host { .. } => {
            let program = pid.and_then(program_name);
            let key = item_key(sni_id.as_deref(), program.as_deref(), title.as_deref(), bus);
            let title = host_title(title, sni_id.as_deref(), program.as_deref(), apps);
            (key, title, IconFiles::Host, icon_name.clone())
        }
        AppIdentity::Sandboxed { app_id } => {
            let entry = super::notifications::desktop_entry(apps, app_id);
            let files = match has_names {
                true => sandbox_files(identities.files(conn, bus).await, app_id),
                false => IconFiles::Refused,
            };
            let (name, icon) = entry.map_or((app_id.clone(), None), |e| (e.name, e.icon));
            (app_id.clone(), Some(name), files, icon)
        }
        AppIdentity::Unknown => (item_key(None, None, None, bus), None, IconFiles::Refused, None),
    };
    let ours = matches!(identity, AppIdentity::Host { .. })
        && crate::tray::place::REPRISE_ITEMS.contains(&key.as_str())
        && pid.is_some_and(|p| crate::inputproto::runs_installed(p, &key));
    let (title, tooltip) = item_texts(title, tip);
    let item = TrayItem {
        id: format!("{bus}{path}"),
        key,
        service: bus.to_string(),
        path: path.to_string(),
        title,
        tooltip,
        icon_name,
        icon_theme_path: icon_ref(theme_path).map(PathBuf::from),
        saved_icon,
        pixmaps,
        named: Arc::from([]),
        menu_path: menu.map(|p| p.as_str().to_string()).filter(|p| p != "/"),
        is_menu: is_menu == Some(true),
        passive: status.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("Passive")),
        pid,
        app_id: super::notifications::app_id_of(&identity, apps),
        sandboxed: matches!(identity, AppIdentity::Sandboxed { .. }),
        needs_attention: status.is_some_and(|s| s.eq_ignore_ascii_case("NeedsAttention")),
        attention,
        overlay,
        art,
        ours,
    };
    Ok((item, files, sizes))
}

/// `org.reprise.TrayItem.Art`; None for an item without that interface.
async fn art_of(conn: &Connection, bus: &str, path: &str) -> Option<TrayArt> {
    let proxy = reprisebus::uncached(conn, bus, path, ITEM_INTERFACE).await.ok()?;
    TrayArt::from_item(&prop::<String>(&proxy, "Art").await?)
}

/// Refused unless `files`, read again now, is still `app_id`'s.
fn sandbox_files(files: Files, app_id: &str) -> IconFiles {
    match files {
        Files::Flatpak { app_id: a, root } if a == app_id => {
            IconFiles::Confined(Confined::Root(root))
        }
        Files::Snap { app_id: a, snap } if a == app_id => {
            IconFiles::Confined(Confined::snap(&snap))
        }
        _ => IconFiles::Refused,
    }
}

/// A host item's `Id`, else its program's name, else its bus name. An `Id` that names no app goes
/// with the program's name, else the title.
pub(super) fn item_key(
    sni_id: Option<&str>,
    program: Option<&str>,
    title: Option<&str>,
    bus: &str,
) -> String {
    let key = match given(sni_id) {
        Some(id) if shared_id(id) => match given(program).or(given(title)) {
            Some(app) => format!("{app} {id}"),
            None => id.to_string(),
        },
        Some(id) => id.to_string(),
        None => given(program).unwrap_or(bus).to_string(),
    };
    key.chars().take(TIP_CHARS).collect()
}

/// A host item's `Title`, else the name of the desktop entry its `Id` or program names.
fn host_title(
    title: Option<String>,
    sni_id: Option<&str>,
    program: Option<&str>,
    apps: &[AppEntry],
) -> Option<String> {
    if given(title.as_deref()).is_some() {
        return title;
    }
    [sni_id, program]
        .into_iter()
        .filter_map(given)
        .find_map(|hint| super::notifications::desktop_entry(apps, hint))
        .map(|e| e.name)
        .or(title)
}

fn given(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// `chrome_status_icon_<n>`, which Chromium and every Electron app count from 1 in each process.
fn shared_id(id: &str) -> bool {
    id.strip_prefix("chrome_status_icon_")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn program_name(pid: i32) -> Option<String> {
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(comm.trim_end().to_string()).filter(|s| !s.is_empty())
}

pub(super) async fn owner_pid(conn: &Connection, bus: &str) -> Option<i32> {
    conn.unique_name()?;
    reprisebus::process_id(conn, bus).await.ok()?.try_into().ok()
}

/// A failure is logged and handed back.
pub(super) async fn call_item<B>(
    conn: &Connection,
    item: &TrayItem,
    method: &str,
    body: &B,
) -> zbus::Result<()>
where
    B: serde::Serialize + DynamicType,
{
    let proxy = reprisebus::uncached(conn, &item.service, &item.path, ITEM_IFACE).await?;
    (proxy.call_method(method, body).await)
        .inspect_err(|e| log::debug!("tray: {method} on {} failed: {e}", item.id))
        .map(drop)
}

/// So the window the item's next `Activate` or menu row shows can take focus. Items without the
/// method ignore it.
pub(super) async fn provide_token(conn: &Connection, item: &TrayItem, token: &str) {
    let _ = call_item(conn, item, "ProvideXdgActivationToken", &(token,)).await;
}

/// The item's next `Activate` came from a key, so what it opens shows its keyboard cues at once.
/// Only Reprise's items serve this.
pub(super) async fn provide_by_key(conn: &Connection, item: &TrayItem, token: Option<String>) {
    let data = Handoff { token, by_key: true }.platform_data();
    if let Ok(proxy) = reprisebus::uncached(conn, &item.service, &item.path, ITEM_INTERFACE).await
        && let Err(e) = proxy.call_method("ProvidePlatformData", &(data,)).await
    {
        log::debug!("tray: ProvidePlatformData on {} failed: {e}", item.id);
    }
}
