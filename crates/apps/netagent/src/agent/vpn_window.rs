//! A `GetSecrets` for a VPN whose plugin's auth dialog has no external UI mode: the dialog asks
//! in a window of its own ([`vpn::oldstyle`]), and the secrets it gives are the reply. It runs
//! until the user answers it, NetworkManager withdraws the request, the session may no longer
//! box it, or the request's deadline; each of the last three ends it and kills the dialog.

use std::ffi::OsString;

use super::*;
use crate::vpn::dialog::Failed;
use crate::vpn::oldstyle;
use crate::vpn::{SETTING, Secrets as VpnSecrets};
use reprise_network::vpnplugin::Program;

/// What the dialog runs with, and what its answer is for.
pub(super) struct Window<'a> {
    pub program: &'a Program,
    pub argv: Vec<OsString>,
    pub input: Zeroizing<Vec<u8>>,
    pub uuid: &'a str,
    pub network: &'a str,
    /// This session expected the connection.
    pub expected: bool,
    pub end: Instant,
}

/// How long the accessibility bus's address is waited for before the dialog runs without it.
const A11Y_MAX: Duration = Duration::from_secs(1);

enum Ended {
    Ran(Result<Zeroizing<Vec<u8>>, Failed>),
    Withdrawn,
    /// The session may no longer box the request.
    Lost,
    Late,
}

impl Agent {
    pub(super) async fn vpn_window(
        &self,
        watch: &Watch,
        w: Window<'_>,
    ) -> Result<VpnSecrets, Error> {
        let uuid = w.uuid;
        let allows = |e: &Expected| e.facts.map(|f| f.allow(w.expected));
        let ran = async {
            let a11y = a11y_address(&self.session).await;
            let env = oldstyle::env(std::env::vars_os(), a11y.as_deref());
            Ended::Ran(oldstyle::run(w.program, &w.argv, &env, &w.input).await)
        };
        let cancel = async {
            watch.ended().await;
            Ended::Withdrawn
        };
        let gone = async {
            lost(&self.expected, |e, _| allows(e) == Some(Ok(()))).await;
            Ended::Lost
        };
        let due = async {
            async_io::Timer::at(w.end).await;
            Ended::Late
        };
        log::info!(
            "{uuid} {SETTING}: {} asks in its own window",
            w.program.path.display()
        );
        use futures_lite::future::or;
        let out = match or(ran, or(cancel, or(gone, due))).await {
            Ended::Ran(Ok(out)) => out,
            // 126 and 127: the shell's or the loader's "cannot run it".
            Ended::Ran(Err(Failed::Exited(code))) if code != 126 && code != 127 => {
                log::info!("{uuid} {SETTING}: the plugin's window closed with {code}");
                return Err(Error::UserCanceled(
                    "cancelled in the plugin's window".into(),
                ));
            }
            Ended::Ran(Err(e)) => {
                log::warn!("{uuid} {SETTING}: {}: {e}", w.program.path.display());
                return Err(Error::Failed(format!("the auth dialog failed: {e}")));
            }
            Ended::Withdrawn => return Err(withdrawn()),
            Ended::Lost => {
                return Err(match allows(&lock(&self.expected)) {
                    Some(Err(Refusal::Locked)) => Error::UserCanceled(Refusal::Locked.to_string()),
                    Some(Err(r)) => r.into(),
                    Some(Ok(())) | None => Refusal::NoSession.into(),
                });
            }
            Ended::Late => {
                return Err(late(
                    w.network.to_owned(),
                    crate::wifi::icon_name(false),
                    remember::PASSWORD,
                ));
            }
        };
        let secrets = oldstyle::read(&out).map_err(|e| {
            log::warn!("{uuid} {SETTING}: {}: {e}", w.program.path.display());
            Error::Failed(format!("the auth dialog's answer is unreadable: {e}"))
        })?;
        drop(out);
        Ok(secrets)
    }
}

/// The accessibility bus's address, or None when `session` gives none within [`A11Y_MAX`].
async fn a11y_address(session: &zbus::Connection) -> Option<String> {
    let asked = async {
        (reprisebus::a11y::address(session).await)
            .inspect_err(|e| log::info!("accessibility bus: {e}"))
            .ok()
    };
    let late = async {
        async_io::Timer::after(A11Y_MAX).await;
        log::info!("accessibility bus: no address within {A11Y_MAX:?}");
        None
    };
    futures_lite::future::or(asked, late).await
}
