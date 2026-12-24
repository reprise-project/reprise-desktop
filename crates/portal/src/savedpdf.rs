//! The balloon for a file Save as PDF wrote. Its buttons work until its row leaves the
//! notification history, which may take the whole session, so `reprise-portal --saved-pdf` hands
//! it to the portal, where it costs a thread, and stays with it only when the portal can't take it.

use repriseapp::print::Saved;
use reprisebus::peer::HostOnly;
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::ffi::OsStringExt;

const INTERFACE: &str = "org.reprise.SavedPdf";

pub struct SavedPdf {
    pub host_only: HostOnly,
    /// [`follow`] outside tests. Blocks until the balloon closes.
    pub follow: fn(Saved),
}

#[zbus::interface(name = "org.reprise.SavedPdf")]
impl SavedPdf {
    /// Returns before the balloon shows. Sandboxed callers are refused.
    async fn show(
        &self,
        app: String,
        name: String,
        path: Vec<u8>,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        self.host_only.check(conn, &hdr).await?;
        let (follow, saved) = (self.follow, Saved { app, name, path });
        std::thread::Builder::new()
            .name("saved-pdf".into())
            .spawn(move || follow(saved))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(())
    }
}

pub fn follow(saved: Saved) {
    let path = std::path::PathBuf::from(OsString::from_vec(saved.path));
    repriseapp::print::follow_saved(&saved.app, &saved.name, &path);
}

/// `--saved-pdf`: the balloon for the file named on stdin as TOML ([`Saved`]).
pub fn run() {
    let mut text = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut text) {
        log::error!("--saved-pdf: reading the input: {e}");
        std::process::exit(1);
    }
    let saved: Saved = match toml::from_str(&text) {
        Ok(s) => s,
        Err(e) => {
            log::error!("--saved-pdf: input: {e}");
            std::process::exit(1);
        }
    };
    // Outside Reprise the call would start a portal that refuses the session.
    if crate::owner::connect().is_ok() {
        let handed =
            reprisebus::session().and_then(|c| reprisebus::wait(hand(&c, crate::BUS_NAME, &saved)));
        match handed {
            Ok(()) => return,
            Err(e) => log::warn!("--saved-pdf: the portal did not take the balloon: {e}"),
        }
    }
    follow(saved);
}

async fn hand(conn: &zbus::Connection, portal: &str, saved: &Saved) -> zbus::Result<()> {
    let body = (&saved.app, &saved.name, &saved.path);
    conn.call_method(Some(portal), crate::PATH, Some(INTERFACE), "Show", &body)
        .await
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    static FOLLOWED: Mutex<Option<mpsc::Sender<Saved>>> = Mutex::new(None);

    #[test]
    fn the_portal_takes_a_balloon_and_a_refused_caller_keeps_it() {
        let Some(bus) = crate::lockmode::tests::bus() else {
            reprisebus::testbus::skipped("no dbus-daemon");
            return;
        };
        let (tx, followed) = mpsc::channel();
        *FOLLOWED.lock().unwrap() = Some(tx);
        let saved = Saved {
            app: "Notepad".into(),
            name: "List".into(),
            path: b"/tmp/\xff.pdf".to_vec(),
        };
        let proc = tempfile::tempdir().unwrap();
        // A caller the empty proc shows nothing of counts as sandboxed.
        for (host_only, refused) in [
            (HostOnly::under(proc.path()), true),
            (HostOnly::default(), false),
        ] {
            let handed = zbus::block_on(async {
                let (client, portal) = crate::tests::portal_with(&bus, |_| SavedPdf {
                    host_only,
                    follow: |s| FOLLOWED.lock().unwrap().as_ref().unwrap().send(s).unwrap(),
                })
                .await;
                let name = portal.unique_name().unwrap().to_string();
                hand(&client, &name, &saved).await
            });
            assert_eq!(handed.is_err(), refused, "{handed:?}");
            if refused {
                assert!(followed.try_recv().is_err(), "the caller shows it itself");
            } else {
                let got = followed.recv_timeout(Duration::from_secs(5));
                assert_eq!(got.unwrap(), saved);
            }
        }
    }
}
