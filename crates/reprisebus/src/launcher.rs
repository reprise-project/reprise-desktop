//! A program's progress on its task button through `com.canonical.Unity.LauncherEntry`, with
//! Reprise's own `progress-paused` key.

use crate::mutex::lock;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Sender};
use zbus::Variant;

pub const IFACE: &str = "com.canonical.Unity.LauncherEntry";
const PATH: &str = "/com/canonical/unity/launcherentry/reprise";

type Job = (String, Option<(f64, bool)>);

/// `app_id` is the desktop file without `.desktop`; `Some((fraction, paused))` shows progress,
/// `None` takes it away. Never blocks.
pub fn update(app_id: &str, progress: Option<(f64, bool)>) {
    static WORKER: Mutex<Option<Sender<Job>>> = Mutex::new(None);
    let mut worker = lock(&WORKER);
    let mut job = (app_id.to_string(), progress);
    if let Some(tx) = worker.as_ref() {
        match tx.send(job) {
            Ok(()) => return,
            Err(e) => job = e.0,
        }
    }
    let (tx, rx) = mpsc::channel::<Job>();
    if !crate::thread::start("launcher-entry", move || {
        for (app, p) in rx {
            if let Err(e) = send(&app, p) {
                log::info!("launcher entry for {app}: {e}");
            }
        }
    }) {
        return;
    }
    let _ = tx.send(job);
    *worker = Some(tx);
}

fn send(app_id: &str, progress: Option<(f64, bool)>) -> zbus::Result<()> {
    let conn = crate::session()?;
    let (fraction, paused) = progress.unwrap_or_default();
    let props: HashMap<&str, Variant<'_>> = HashMap::from([
        ("progress", Variant::from(fraction.clamp(0.0, 1.0))),
        ("progress-visible", Variant::from(progress.is_some())),
        ("progress-paused", Variant::from(paused)),
    ]);
    let uri = format!("application://{app_id}.desktop");
    crate::wait(conn.emit_signal(None::<&str>, PATH, IFACE, "Update", &(uri, props)))
}
