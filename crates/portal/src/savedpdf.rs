//! The balloon for a file Save as PDF wrote. Its buttons work until its row leaves the
//! notification history, which may take the whole session, so the program that printed hands it to
//! the portal, where it costs a thread, and keeps it only when the portal can't take it.

use reprisebus::peer::HostOnly;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

pub struct SavedPdf {
    pub host_only: HostOnly,
    /// `print::follow_saved` outside tests: program, document and file. Blocks until the balloon
    /// closes.
    pub follow: fn(&str, &str, &Path),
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
        let (follow, path) = (self.follow, PathBuf::from(OsString::from_vec(path)));
        std::thread::Builder::new()
            .name("saved-pdf".into())
            .spawn(move || follow(&app, &name, &path))
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    type Shown = (String, String, PathBuf);

    static FOLLOWED: Mutex<Option<mpsc::Sender<Shown>>> = Mutex::new(None);

    #[test]
    fn the_portal_takes_a_balloon_and_refuses_a_sandboxed_caller() {
        let bus = crate::lockmode::tests::bus();
        let (tx, followed) = mpsc::channel();
        *FOLLOWED.lock().unwrap() = Some(tx);
        let path = b"/tmp/\xff.pdf";
        let proc = tempfile::tempdir().unwrap();
        // A caller the empty proc shows nothing of counts as sandboxed.
        for (host_only, refused) in
            [(HostOnly::under(proc.path()), true), (HostOnly::default(), false)]
        {
            let handed = zbus::block_on(async {
                let (client, portal) = crate::tests::portal_with(&bus, |_| SavedPdf {
                    host_only,
                    follow: |app, name, path| {
                        let shown = (app.into(), name.into(), path.into());
                        FOLLOWED.lock().unwrap().as_ref().unwrap().send(shown).unwrap();
                    },
                })
                .await;
                let name = portal.unique_name().unwrap().to_string();
                let body = ("Notepad", "List", &path[..]);
                let shower = Some("org.reprise.SavedPdf");
                client.call_method(Some(name), crate::PATH, shower, "Show", &body).await
            });
            assert_eq!(handed.is_err(), refused, "{handed:?}");
            if refused {
                assert!(followed.try_recv().is_err(), "the caller shows it itself");
            } else {
                let path = PathBuf::from(OsString::from_vec(path.to_vec()));
                let got = followed.recv_timeout(Duration::from_secs(5));
                assert_eq!(got.unwrap(), ("Notepad".into(), "List".into(), path));
            }
        }
    }
}
