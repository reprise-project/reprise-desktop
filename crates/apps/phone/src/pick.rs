//! Files picked through the desktop portal's FileChooser; the call blocks its thread until the
//! dialog closes.

use reprisebus::portal;
use std::collections::HashMap;
use zbus::{Connection, OwnedVariant, Variant};

const CHOOSER: &str = "org.freedesktop.portal.FileChooser";

fn uris(results: &HashMap<String, OwnedVariant>) -> Vec<String> {
    (results.get("uris").cloned()).and_then(|v| Vec::<String>::try_from(v).ok()).unwrap_or_default()
}

/// File URIs; none when the dialog was cancelled.
pub async fn files(
    conn: &Connection,
    title: &str,
    accept: &str,
) -> Result<Vec<String>, portal::Error> {
    let picked = portal::request(conn, CHOOSER, "OpenFile", None, |mut options| {
        options.insert("multiple", Variant::from(true));
        options.insert("accept_label", Variant::from(accept.to_string()));
        ("", title, options)
    })
    .await;
    match picked {
        Ok(results) => Ok(uris(&results)),
        Err(portal::Error::Cancelled) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}
