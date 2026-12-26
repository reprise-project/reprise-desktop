//! The look a running program follows, from the compositor's Settings portal backend: asked there
//! and not through the portal's frontend, which a program at log on would start for this alone. A
//! program starts with the look in its environment and hears every change after that here.

use zbus::OwnedVariant;
use zbus::{Connection, Proxy};

pub const SETTINGS_NAME: &str = "org.freedesktop.impl.portal.desktop.reprise-settings";
pub const SETTINGS_PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE: &str = "org.freedesktop.impl.portal.Settings";

pub const NAMESPACE: &str = "org.reprise.appearance";
/// The one key of [`NAMESPACE`]: `repriseconf::look`'s text.
pub const KEY: &str = "look";

/// Calls `changed` from its own thread with the look in force, then on every change. Without a
/// Reprise session on the bus there are no calls.
pub fn watch(mut changed: impl FnMut(String) + Send + 'static) {
    let run = move || {
        if let Err(e) = crate::session().and_then(|conn| follow(&conn, &mut changed)) {
            log::info!("appearance: {e}; the look stays as the program started");
        }
    };
    crate::thread::start("appearance", run);
}

/// The look in force; an error without a Reprise session on the bus.
pub fn now() -> zbus::Result<String> {
    read(&proxy(&crate::session()?)?)
}

fn proxy(conn: &Connection) -> zbus::Result<Proxy<'static>> {
    crate::wait(Proxy::new(conn, SETTINGS_NAME, SETTINGS_PATH, IFACE))
}

fn follow(conn: &Connection, changed: &mut impl FnMut(String)) -> zbus::Result<()> {
    let proxy = proxy(conn)?;
    // Subscribed before the read, so a change in between is not lost.
    let signals = crate::wait(proxy.receive_signal("SettingChanged"))?;
    match read(&proxy) {
        Ok(look) => changed(look),
        Err(e) => log::debug!("ReadOne: {e}"),
    }
    for msg in crate::blocking_iter(signals) {
        let Ok((namespace, key, value)) =
            msg.body().deserialize::<(String, String, OwnedVariant)>()
        else {
            continue;
        };
        if namespace == NAMESPACE
            && key == KEY
            && let Ok(look) = String::try_from(value)
        {
            changed(look);
        }
    }
    Ok(())
}

fn read(proxy: &Proxy) -> zbus::Result<String> {
    let value: OwnedVariant = crate::wait(proxy.call("ReadOne", &(NAMESPACE, KEY)))?;
    value.try_into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{CEILING, bus_with_no_services, connect, serve};
    use std::sync::mpsc::channel;
    use zbus::object_server::SignalEmitter;

    /// Another look is set while it answers.
    struct Backend;

    #[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
    impl Backend {
        async fn read_one(
            &self,
            #[zbus(signal_emitter)] at: SignalEmitter<'_>,
            namespace: String,
            key: String,
        ) -> OwnedVariant {
            for (key, value) in [("another", "a key"), (KEY, "the next look")] {
                Backend::setting_changed(&at, NAMESPACE, key, value.into()).await.unwrap();
            }
            zbus::Variant::from(format!("{namespace} {key}")).try_into().unwrap()
        }

        #[zbus(signal)]
        async fn setting_changed(
            at: &SignalEmitter<'_>,
            namespace: &str,
            key: &str,
            value: zbus::Variant<'_>,
        ) -> zbus::Result<()>;
    }

    #[test]
    fn a_program_reads_its_look_and_misses_no_change_meanwhile() {
        let bus = bus_with_no_services();
        let backend = zbus::block_on(async {
            let conn = connect(&bus.1).await;
            serve(&conn, SETTINGS_PATH, Backend).await;
            conn.request_name(SETTINGS_NAME).await.unwrap();
            conn
        });
        let program = zbus::block_on(connect(&bus.1));
        let (tx, heard) = channel();
        std::thread::spawn(move || {
            follow(&program, &mut |look| {
                let _ = tx.send(look);
            })
        });
        let next = || heard.recv_timeout(CEILING).expect("a look");
        assert_eq!(next(), "org.reprise.appearance look");
        assert_eq!(next(), "the next look");
        drop(backend);
    }
}
