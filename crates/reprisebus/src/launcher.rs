//! A program's progress on its task button through `com.canonical.Unity.LauncherEntry`, with
//! Reprise's own `progress-paused` key.

use reprisexdg::worker::Queue;
use std::collections::HashMap;
use std::sync::LazyLock;
use zbus::Variant;

pub const IFACE: &str = "com.canonical.Unity.LauncherEntry";
const PATH: &str = "/com/canonical/unity/launcherentry/reprise";

type Job = (String, Option<(f64, bool)>);

/// `app_id` is the desktop file without `.desktop`; `Some((fraction, paused))` shows progress,
/// `None` takes it away. Never blocks.
pub fn update(app_id: &str, progress: Option<(f64, bool)>) {
    static QUEUE: LazyLock<Queue<Job>> = LazyLock::new(|| {
        Queue::new("launcher-entry", |(app, p): Job| {
            if let Err(e) = send(&app, p) {
                log::info!("launcher entry for {app}: {e}");
            }
        })
    });
    let _ = QUEUE.send((app_id.to_string(), progress));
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
