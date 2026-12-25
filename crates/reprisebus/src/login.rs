//! Whether reprise-login runs this machine's logins.

/// Who reprise-login's logind inhibitors name; the compositor looks for it to tell that a remote
/// client works in another session.
pub const LOGIN_MANAGER_WHO: &str = "Reprise login manager";

const UNIT: &str = "reprise-login.service";
const SYSTEMD: &str = "org.freedesktop.systemd1";

/// Whether the system manager has [`UNIT`] active, blocking; false when the bus fails.
pub fn manager_runs() -> bool {
    manager() == Manager::Running
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Missing,
    Stopped,
    Running,
}

/// [`Manager`] for [`UNIT`], blocking; a bus that fails reads as stopped.
pub fn manager() -> Manager {
    let read = async {
        let system = crate::system()?;
        let path: zbus::OwnedObjectPath = system
            .call_method(
                Some(SYSTEMD),
                "/org/freedesktop/systemd1",
                Some("org.freedesktop.systemd1.Manager"),
                "LoadUnit",
                &(UNIT,),
            )
            .await?
            .body()
            .deserialize()?;
        let unit = crate::props(&system, SYSTEMD, path.as_str(), "org.freedesktop.systemd1.Unit");
        let unit = unit.await?;
        let text = |k| crate::prop::<String>(&unit, k).ok_or(zbus::Error::MissingField);
        zbus::Result::Ok(manager_of(&text("LoadState")?, &text("ActiveState")?))
    };
    crate::wait(read).unwrap_or_else(|e| {
        log::debug!("{UNIT}: {e}");
        Manager::Stopped
    })
}

fn manager_of(load: &str, active: &str) -> Manager {
    match (load, counts(active)) {
        ("not-found", _) => Manager::Missing,
        (_, true) => Manager::Running,
        (_, false) => Manager::Stopped,
    }
}

fn counts(state: &str) -> bool {
    state == "active"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_active_unit_counts() {
        assert!(counts("active"));
        for state in ["activating", "inactive", ""] {
            assert!(!counts(state), "{state:?}");
        }
    }

    #[test]
    fn a_unit_not_found_is_missing_and_a_loaded_one_runs_while_active() {
        assert_eq!(manager_of("not-found", "inactive"), Manager::Missing);
        assert_eq!(manager_of("loaded", "active"), Manager::Running);
        assert_eq!(manager_of("loaded", "inactive"), Manager::Stopped);
        assert_eq!(manager_of("masked", "inactive"), Manager::Stopped);
    }
}
