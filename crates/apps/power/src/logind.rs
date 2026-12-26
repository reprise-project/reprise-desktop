use std::time::Duration;

use crate::settings::Commands;
use crate::sheet::Sleeps;

const TIMEOUT: Duration = Duration::from_secs(2);

/// "yes", "no", "challenge" or "na"; None when logind does not answer. Blocks for up to `TIMEOUT`.
pub fn can(method: &str) -> Option<String> {
    zbus::block_on(ask(method)).map_err(|e| log::warn!("logind {method} unanswered: {e}")).ok()
}

/// Blocks for up to twice [`TIMEOUT`].
pub fn sleeps(commands: &Commands) -> Sleeps {
    Sleeps {
        no_standby: commands.cannot("standby", can),
        no_hibernation: commands.cannot("hibernate", can),
    }
}

async fn ask(method: &str) -> zbus::Result<String> {
    let conn = zbus::connection::Builder::system().method_timeout(TIMEOUT).build().await?;
    let reply = conn
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            method,
            &(),
        )
        .await?;
    reply.body().deserialize()
}
