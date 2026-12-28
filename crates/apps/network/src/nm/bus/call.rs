use super::*;
use reprisebus::polkit::{self, Told};
use reprisekit::tr;
use zbus::{ObjectPath, Proxy};

pub(super) fn cmd_device(cmd: &Cmd) -> Option<&str> {
    match cmd {
        Cmd::Connect { device, .. }
        | Cmd::Disconnect(device)
        | Cmd::Disable(device)
        | Cmd::Enable(device)
        | Cmd::Repair(device)
        | Cmd::Rescan(device)
        | Cmd::Scan(device)
        | Cmd::StopHotspot(device)
        | Cmd::Hotspot { device, .. }
        | Cmd::Forget { device, .. }
        | Cmd::SaveWifi { device, .. }
        | Cmd::SaveIp4 { device, .. }
        | Cmd::RenameProfile { device, .. } => Some(device),
        Cmd::VpnUp { .. }
        | Cmd::VpnDown(_)
        | Cmd::KeepIp6 { .. }
        | Cmd::LoadVpn(_)
        | Cmd::SaveWireGuard { .. }
        | Cmd::SavePluginVpn { .. }
        | Cmd::DeleteVpn { .. }
        | Cmd::Import { .. }
        | Cmd::Airplane(_)
        | Cmd::WifiRadio(_)
        | Cmd::Refresh
        | Cmd::LoadKeys
        | Cmd::RemoveKeys(_) => None,
    }
}

pub(super) fn failure_title(device: Option<&str>, snapshot: &Snapshot) -> String {
    device
        .and_then(|p| snapshot.devices.iter().find(|d| d.path == p))
        .map(|d| d.name().to_string())
        .unwrap_or_else(|| tr!("network-title"))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    /// The admin password prompt was dismissed.
    Dismissed,
    /// The prompt was open too long.
    Told(Told),
    Text(String),
}

impl From<String> for Failure {
    fn from(text: String) -> Failure {
        Failure::Text(text)
    }
}

impl From<reprisebus::airplane::Failed> for Failure {
    fn from(failed: reprisebus::airplane::Failed) -> Failure {
        Failure::Text(repriseapp::airplane::why(failed))
    }
}

impl From<&str> for Failure {
    fn from(text: &str) -> Failure {
        Failure::Text(text.into())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Dismissed => f.write_str("the password prompt was dismissed"),
            Failure::Told(told) => f.write_str(&reprisebus::told_text!(told.clone())),
            Failure::Text(text) => f.write_str(text),
        }
    }
}

/// A sentence for a common NetworkManager error, logged raw, else the text without its bus name.
pub(super) fn clean(e: impl std::fmt::Display) -> Failure {
    let raw = e.to_string();
    if let Some(said) = plain(&raw) {
        log::warn!("{raw}");
        return Failure::Text(said);
    }
    let said = match raw.split_once(": ") {
        Some((name, said)) if name.starts_with("org.freedesktop.") => said,
        _ => &raw,
    };
    // Its keyfile could not be written.
    let unwritten = ["failed to update connection: ", "failure adding connection: "];
    Failure::Text(match unwritten.iter().find_map(|p| said.strip_prefix(p)) {
        Some(why) => tr!("nm-not-written", why = why),
        None => said.to_string(),
    })
}

const SHARE: &str = r#"nmcli connection modify "NAME" connection.permissions """#;

/// `raw` is a zbus error's `name: message`.
fn plain(raw: &str) -> Option<String> {
    let (name, msg) = raw.split_once(": ").unwrap_or((raw, ""));
    let short = name.rsplit('.').next().unwrap_or(name);
    match short {
        "PermissionDenied" | "AccessDenied" | "NotAuthorized" => {
            Some(reprisekit::kit_tr!("polkit-not-allowed"))
        }
        _ if msg.to_ascii_lowercase().starts_with("not authorized") => {
            Some(reprisekit::kit_tr!("polkit-not-allowed"))
        }
        // Only the start of a VPN fails with this name, never for the adapter.
        "ConnectionNotAvailable"
            if msg.ends_with("plugin doesn't support private connections.") =>
        {
            Some(tr!("nm-vpn-not-private", command = SHARE))
        }
        "UnknownDevice" => Some(tr!("nm-not-ready")),
        _ if msg.contains("because device") => Some(tr!("nm-not-ready")),
        "NoSecrets" => Some(tr!("nm-no-secret")),
        "ServiceUnknown" | "NameHasNoOwner" => Some(reprisekit::kit_tr!("polkit-no-service")),
        _ => None,
    }
}

/// NetworkManager answers `PermissionDenied` for a dismissed prompt and a refused password alike.
pub(super) fn auth_failure(e: zbus::Error, dismissed: impl FnOnce() -> bool) -> Failure {
    let refused = |n: &str| n.ends_with(".PermissionDenied");
    match polkit::told(&e, refused, dismissed) {
        None => Failure::Dismissed,
        Some(Told::Text(_) | Told::NotAllowed) => clean(e),
        Some(told) => Failure::Told(told),
    }
}

pub(super) fn opath(path: &str) -> Result<ObjectPath<'_>, Failure> {
    ObjectPath::try_from(path).map_err(clean)
}

pub(super) async fn proxy(
    conn: &Connection,
    path: &str,
    iface: &str,
) -> Result<Proxy<'static>, Failure> {
    proxy_on(conn, NAME, path, iface).await
}

pub(super) async fn proxy_on(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
) -> Result<Proxy<'static>, Failure> {
    reprisebus::uncached(conn, dest, path, iface).await.map_err(clean)
}

/// Carries allow-interactive-authorization, without which polkit refuses outright, and gives up
/// after [`reprisebus::polkit::PROMPT_TIMEOUT`].
pub(super) async fn call_auth<B, R>(p: &Proxy<'_>, method: &str, body: &B) -> Result<R, Failure>
where
    B: zbus::export::serde::Serialize + zbus::DynamicType,
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    (polkit::call(p, method, body, polkit::PROMPT_TIMEOUT).await)
        .map_err(|e| auth_failure(e, polkit::dismissed))
}

/// "/" means "any". Answers the active connection's path.
pub(super) async fn activate(
    conn: &Connection,
    connection: &str,
    device: &str,
    ap: &str,
) -> Result<String, Failure> {
    let manager = proxy(conn, MANAGER_PATH, NAME).await?;
    call_auth::<_, zbus::OwnedObjectPath>(
        &manager,
        "ActivateConnection",
        &(opath(connection)?, opath(device)?, opath(ap)?),
    )
    .await
    .map(|p| p.as_str().to_string())
}
