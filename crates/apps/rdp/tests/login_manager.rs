//! The built program on a bus where the test plays the system manager.

use reprisebus::remote::{NAME, NAME_HELD};
use reprisebus::{services, testbus};
use repriseconfine::testing::bin_path;
use zbus::OwnedObjectPath;

reprisebus::test_session!();

const LOGIN: &str = "/org/freedesktop/systemd1/unit/reprise_2dlogin_2eservice";

struct Manager;

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn load_unit(&self, name: &str) -> zbus::fdo::Result<OwnedObjectPath> {
        match name {
            "reprise-login.service" => Ok(LOGIN.try_into().unwrap()),
            other => Err(zbus::fdo::Error::UnknownObject(other.into())),
        }
    }
}

/// The login manager's unit in this state.
struct Unit(&'static str);

#[zbus::interface(name = "org.freedesktop.systemd1.Unit")]
impl Unit {
    #[zbus(property)]
    fn load_state(&self) -> &str {
        "loaded"
    }

    #[zbus(property)]
    fn active_state(&self) -> &str {
        self.0
    }
}

#[test]
fn the_server_starts_only_where_the_login_manager_does_not_run() {
    let certificate = reprisexdg::data_home().unwrap().join("reprise/rdp");
    // A held name ends the server that does start, once it has its certificate.
    for (state, status, starts) in [("active", 0, false), ("inactive", NAME_HELD, true)] {
        let bus = testbus::bus_with_no_services();
        let _systemd = zbus::block_on(testbus::service(&bus.1, services::DEST, |b| {
            b.serve_at("/org/freedesktop/systemd1", Manager).serve_at(LOGIN, Unit(state))
        }));
        let _held =
            zbus::block_on(testbus::service(&bus.1, NAME, |b| b.allow_name_replacements(false)));
        let ended = std::process::Command::new(bin_path("reprise-rdp"))
            .env("USER", "alice")
            .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.1)
            .env("DBUS_SESSION_BUS_ADDRESS", &bus.1)
            .status()
            .unwrap();
        assert_eq!(ended.code(), Some(status.into()), "{state}");
        assert_eq!(certificate.exists(), starts, "{state}");
    }
}
