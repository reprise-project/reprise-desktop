//! A `DBusActivatable=true` desktop entry started through its running instance's
//! `org.freedesktop.Application` (the Desktop Entry spec's D-Bus activation), with the launch's
//! xdg-activation token in `platform-data`. The call never starts the program: an instance that
//! is not running is the caller's to start by `Exec`, in its app scope.

use crate::instance::Handoff;
use crate::peer::AppIdentity;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::{Connection, Proxy, Variant};

const IFACE: &str = "org.freedesktop.Application";

/// How long a running instance has to answer before the caller starts the program by `Exec`.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// The well-known bus name of the desktop file id `stem` (without `.desktop`), when the id is one.
pub fn bus_name(stem: &str) -> Option<String> {
    zbus::names::WellKnownName::try_from(stem)
        .ok()
        .map(|n| n.to_string())
}

/// The spec's object path for bus name `name`: `/` and the name, `.` as `/` and `-` as `_`.
pub fn object_path(name: &str) -> String {
    let path: String = name
        .chars()
        .map(|c| match c {
            '.' => '/',
            '-' => '_',
            c => c,
        })
        .collect();
    format!("/{path}")
}

/// `handoff` as `platform-data`: [`Handoff::platform_data`], the token also as
/// `desktop-startup-id`.
pub fn platform_data(handoff: &Handoff) -> HashMap<&'static str, Variant<'static>> {
    let mut data = handoff.platform_data();
    if let Some(t) = &handoff.token {
        data.insert("desktop-startup-id", Variant::from(t.clone()));
    }
    data
}

/// What became of a start handed to a running instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The instance took it, or may still: an error reply of its own, or no answer within
    /// [`TIMEOUT`] while it is still on the bus. Starting the program by `Exec` as well could act
    /// twice.
    Handed,
    /// Nothing took it: no instance runs, its owner may not have the start, serves no
    /// `org.freedesktop.Application`, or left the bus without answering. The caller starts the
    /// program by `Exec`.
    NotThere,
}

/// `Activate` on bus name `name`'s running instance, or `Open` with `uris` when there are any,
/// sent to the owner's unique name once checked. An owner outside any sandbox takes either; a
/// sandboxed owner only `Activate`, and only as the Flatpak app `name` is
/// ([`crate::peer::scoped_flatpak_app`]), since a host path in `Open` skips the document portal.
pub async fn activate(
    conn: &Connection,
    name: &str,
    uris: &[String],
    handoff: &Handoff,
) -> Outcome {
    activate_under(conn, name, uris, handoff, Path::new("/proc"), TIMEOUT).await
}

async fn activate_under(
    conn: &Connection,
    name: &str,
    uris: &[String],
    handoff: &Handoff,
    proc: &Path,
    timeout: Duration,
) -> Outcome {
    let Some(owner) = crate::peer::owner(conn, name).await else {
        return Outcome::NotThere;
    };
    match crate::peer::granted_identity_under(conn, &owner, proc).await {
        AppIdentity::Host { .. } => {}
        AppIdentity::Sandboxed { app_id } if app_id == name && uris.is_empty() => {}
        other => {
            log::info!("{name}: its owner {owner} ({other:?}) takes no start");
            return Outcome::NotThere;
        }
    }
    let proxy = zbus::proxy::Builder::<Proxy>::new(conn)
        .destination(owner.as_str())
        .path(object_path(name))
        .interface(IFACE)
        .cache_properties(CacheProperties::No)
        .build()
        .await;
    let proxy = match proxy {
        Ok(p) => p,
        Err(e) => {
            log::info!("{name}: no proxy for {owner}: {e}");
            return Outcome::NotThere;
        }
    };
    let data = platform_data(handoff);
    let flags = MethodFlags::NO_AUTO_START;
    let call = async {
        match uris.is_empty() {
            true => {
                proxy
                    .call_with_flags::<_, _, ()>("Activate", flags, &(data,))
                    .await
            }
            false => {
                proxy
                    .call_with_flags::<_, _, ()>("Open", flags, &(uris, data))
                    .await
            }
        }
    };
    match crate::within(timeout, call).await {
        Ok(_) => Outcome::Handed,
        Err(e) if nothing_took(&e) || left_unanswered(conn, &owner, &e).await => {
            log::info!("{name}: {e}");
            Outcome::NotThere
        }
        Err(e) => {
            log::info!("{name}: {e}; taken as handed");
            Outcome::Handed
        }
    }
}

/// Whether error `e` proves no handler saw the call.
pub(crate) fn nothing_took(e: &zbus::Error) -> bool {
    const UNHANDLED: [&str; 5] = [
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "org.freedesktop.DBus.Error.NameHasNoOwner",
        "org.freedesktop.DBus.Error.UnknownObject",
        "org.freedesktop.DBus.Error.UnknownInterface",
        "org.freedesktop.DBus.Error.UnknownMethod",
    ];
    crate::error::name(e).is_some_and(|n| UNHANDLED.contains(&n.as_str()))
}

/// Whether error `e` is the bus's `NoReply` for `owner` having left: it saw the call, if at all,
/// in a process that is gone.
async fn left_unanswered(conn: &Connection, owner: &str, e: &zbus::Error) -> bool {
    let no_reply = crate::error::name(e).is_some_and(|n| n == "org.freedesktop.DBus.Error.NoReply");
    no_reply && crate::peer::owner(conn, owner).await.is_none()
}

/// [`activate`] on the program's session bus connection, waiting for it. No bus is
/// [`Outcome::NotThere`].
pub fn activate_blocking(name: &str, uris: &[String], handoff: &Handoff) -> Outcome {
    match crate::session() {
        Ok(conn) => crate::wait(activate(&conn, name, uris, handoff)),
        Err(e) => {
            log::info!("{name}: no session bus: {e}");
            Outcome::NotThere
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbus::{bus, connect, serve};
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_desktop_id_is_its_bus_name_and_its_path_swaps_dots_and_dashes() {
        assert_eq!(
            bus_name("org.gnome.TextEditor").as_deref(),
            Some("org.gnome.TextEditor")
        );
        assert_eq!(object_path("org.gnome.TextEditor"), "/org/gnome/TextEditor");
        assert_eq!(object_path("org.example.my-app_2"), "/org/example/my_app_2");
        for not_a_name in ["firefox", "org..x", "org.3d.app", "org.x y.z", ":1.2", ""] {
            assert_eq!(bus_name(not_a_name), None, "{not_a_name:?}");
        }
    }

    #[test]
    fn the_token_goes_in_as_activation_token_and_startup_id() {
        let data = platform_data(&handoff("t1"));
        assert_eq!(data.len(), 2);
        assert_eq!(data["activation-token"], Variant::from("t1"));
        assert_eq!(data["desktop-startup-id"], Variant::from("t1"));
        assert!(platform_data(&Handoff::default()).is_empty());
    }

    fn handoff(token: &str) -> Handoff {
        Handoff {
            token: Some(token.into()),
            by_key: false,
        }
    }

    /// Each call: the method, its URIs, its token and the name it was sent to.
    type Calls = Arc<Mutex<Vec<(String, Vec<String>, Option<String>, String)>>>;

    /// How [`FakeApp`] answers `Activate`.
    #[derive(Clone, Copy)]
    enum Answer {
        Done,
        Fails,
        Never,
        Leaves,
    }

    struct FakeApp {
        calls: Calls,
        answer: Answer,
    }

    fn token_of(data: &HashMap<String, zbus::OwnedVariant>) -> Option<String> {
        Handoff::from_platform_data(data).token
    }

    fn sent_to(hdr: &zbus::message::Header<'_>) -> String {
        hdr.destination().map(|d| d.to_string()).unwrap_or_default()
    }

    #[zbus::interface(name = "org.freedesktop.Application")]
    impl FakeApp {
        async fn activate(
            &self,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &Connection,
            data: HashMap<String, zbus::OwnedVariant>,
        ) -> zbus::fdo::Result<()> {
            let call = (
                "Activate".into(),
                Vec::new(),
                token_of(&data),
                sent_to(&hdr),
            );
            self.calls.lock().unwrap().push(call);
            match self.answer {
                Answer::Done => Ok(()),
                Answer::Fails => Err(zbus::fdo::Error::Failed("busy".into())),
                Answer::Never => std::future::pending().await,
                Answer::Leaves => {
                    let _ = conn.clone().close().await;
                    std::future::pending().await
                }
            }
        }

        fn open(
            &self,
            #[zbus(header)] hdr: zbus::message::Header<'_>,
            uris: Vec<String>,
            data: HashMap<String, zbus::OwnedVariant>,
        ) {
            let call = ("Open".into(), uris, token_of(&data), sent_to(&hdr));
            self.calls.lock().unwrap().push(call);
        }
    }

    const NAME: &str = "org.example.my-app";
    const USER: &str = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";

    /// A `proc` showing this process outside any sandbox.
    fn host() -> tempfile::TempDir {
        crate::peer::tests::proc_showing(&[
            ("cgroup", &format!("{USER}/app-reprise-x-s1.scope\n")),
            ("status", "NSpid:\t4242\n"),
        ])
    }

    /// A `proc` showing this process as Flatpak app `app_id`.
    fn flatpak(app_id: &str) -> tempfile::TempDir {
        crate::peer::tests::proc_showing(&[
            (
                "root/.flatpak-info",
                &format!("[Application]\nname={app_id}\n"),
            ),
            ("cgroup", &format!("{USER}/app-flatpak-{app_id}-42.scope\n")),
            ("status", "NSpid:\t4242\t2\n"),
        ])
    }

    /// Runs `body` with a caller on a private bus and `NAME` owned by an app serving `FakeApp` at
    /// `path`, whose unique name it is handed.
    fn with_app<F: Future<Output = ()>>(
        path: &str,
        answer: Answer,
        body: impl FnOnce(Connection, String, Calls) -> F,
    ) {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let app = connect(&bus.1).await;
            let calls = Calls::default();
            serve(
                &app,
                path,
                FakeApp {
                    calls: calls.clone(),
                    answer,
                },
            )
            .await;
            app.request_name(NAME).await.unwrap();
            let unique = app.unique_name().unwrap().to_string();
            body(connect(&bus.1).await, unique, calls).await;
        });
    }

    #[test]
    fn a_host_owner_gets_activate_or_open_with_the_token_on_its_unique_name() {
        with_app(
            "/org/example/my_app",
            Answer::Done,
            |conn, unique, calls| async move {
                let proc = host();
                let uris = ["file:///tmp/a.txt".to_string()];
                for (uris, token) in [(&[][..], "t1"), (&uris[..], "t2")] {
                    let got =
                        activate_under(&conn, NAME, uris, &handoff(token), proc.path(), TIMEOUT)
                            .await;
                    assert_eq!(got, Outcome::Handed);
                }
                assert_eq!(
                    *calls.lock().unwrap(),
                    [
                        ("Activate".into(), vec![], Some("t1".into()), unique.clone()),
                        ("Open".into(), uris.to_vec(), Some("t2".into()), unique),
                    ]
                );
            },
        );
    }

    #[test]
    fn a_sandboxed_owner_of_another_app_gets_nothing() {
        with_app(
            "/org/example/my_app",
            Answer::Done,
            |conn, _, calls| async move {
                let proc = flatpak("org.example.Squatter");
                let got =
                    activate_under(&conn, NAME, &[], &handoff("t"), proc.path(), TIMEOUT).await;
                assert_eq!(got, Outcome::NotThere, "the caller starts it by Exec");
                assert!(calls.lock().unwrap().is_empty());
            },
        );
    }

    #[test]
    fn the_entrys_own_sandboxed_app_gets_activate_but_no_files() {
        with_app(
            "/org/example/my_app",
            Answer::Done,
            |conn, _, calls| async move {
                let proc = flatpak(NAME);
                let uris = ["file:///tmp/a.txt".to_string()];
                let open =
                    activate_under(&conn, NAME, &uris, &handoff("t1"), proc.path(), TIMEOUT).await;
                assert_eq!(
                    open,
                    Outcome::NotThere,
                    "files go by Exec and the document portal"
                );
                let plain =
                    activate_under(&conn, NAME, &[], &handoff("t2"), proc.path(), TIMEOUT).await;
                assert_eq!(plain, Outcome::Handed);
                let methods: Vec<_> = calls.lock().unwrap().iter().map(|c| c.0.clone()).collect();
                assert_eq!(methods, ["Activate"]);
            },
        );
    }

    #[test]
    fn no_owner_or_no_application_object_is_not_there() {
        let Some(bus) = bus() else {
            return;
        };
        zbus::block_on(async {
            let conn = connect(&bus.1).await;
            let proc = host();
            let name = "org.example.NotRunning";
            let got = activate_under(&conn, name, &[], &handoff("t"), proc.path(), TIMEOUT).await;
            assert_eq!(got, Outcome::NotThere);
        });
        with_app("/somewhere/else", Answer::Done, |conn, _, _| async move {
            let proc = host();
            let got = activate_under(&conn, NAME, &[], &handoff("t"), proc.path(), TIMEOUT).await;
            assert_eq!(got, Outcome::NotThere, "UnknownObject: nothing saw it");
        });
    }

    #[test]
    fn an_error_reply_of_the_app_counts_as_handed() {
        with_app(
            "/org/example/my_app",
            Answer::Fails,
            |conn, _, calls| async move {
                let proc = host();
                let got =
                    activate_under(&conn, NAME, &[], &handoff("t"), proc.path(), TIMEOUT).await;
                assert_eq!(got, Outcome::Handed, "the app saw it; Exec could act twice");
                assert_eq!(calls.lock().unwrap().len(), 1);
            },
        );
    }

    #[test]
    fn no_answer_in_time_counts_as_handed() {
        with_app(
            "/org/example/my_app",
            Answer::Never,
            |conn, _, calls| async move {
                let proc = host();
                let short = Duration::from_millis(50);
                let got = activate_under(&conn, NAME, &[], &handoff("t"), proc.path(), short).await;
                assert_eq!(got, Outcome::Handed, "the app may still act on it");
                crate::testbus::until("the app got the call", || !calls.lock().unwrap().is_empty());
                assert_eq!(calls.lock().unwrap().len(), 1);
            },
        );
    }

    #[test]
    fn an_owner_leaving_without_an_answer_is_not_there() {
        with_app(
            "/org/example/my_app",
            Answer::Leaves,
            |conn, _, calls| async move {
                let proc = host();
                let got =
                    activate_under(&conn, NAME, &[], &handoff("t"), proc.path(), TIMEOUT).await;
                assert_eq!(got, Outcome::NotThere, "the caller starts it by Exec");
                assert_eq!(calls.lock().unwrap().len(), 1);
            },
        );
    }
}
