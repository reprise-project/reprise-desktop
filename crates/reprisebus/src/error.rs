//! The name and message of a D-Bus error reply, which zbus reports as `Error::FDO` for
//! `org.freedesktop.DBus.Error.*` and as `Error::MethodError` for any other name.

use crate::polkit::Told;
use zbus::DBusError;
use zbus::names::ErrorName;

/// The connection's method timeout or the bus's `NoReply`: the peer may still answer later.
pub fn timed_out(e: &zbus::Error) -> bool {
    matches!(e, zbus::Error::InputOutput(io) if io.kind() == std::io::ErrorKind::TimedOut)
        || name(e).is_some_and(|n| n == "org.freedesktop.DBus.Error.NoReply")
}

/// The bus has nothing that could start the service.
pub fn not_installed(e: &zbus::Error) -> bool {
    name(e).is_some_and(|n| n == "org.freedesktop.DBus.Error.ServiceUnknown")
}

/// The service does not run and is [`not_installed`], or dbus-broker could not start it.
pub fn no_service(e: &zbus::Error) -> bool {
    name(e).is_some_and(|n| {
        matches!(
            n.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
        )
    })
}

/// None when `e` is no error reply.
pub fn name(e: &zbus::Error) -> Option<ErrorName<'_>> {
    match e {
        zbus::Error::MethodError(name, _, _) => Some(name.as_ref()),
        zbus::Error::FDO(e) => Some(e.name()),
        zbus::Error::DBus(e) => Some(e.name()),
        _ => None,
    }
}

/// None when it is empty or `e` is no error reply.
pub fn message(e: &zbus::Error) -> Option<&str> {
    match e {
        zbus::Error::MethodError(_, detail, _) => detail.as_deref(),
        zbus::Error::FDO(e) => e.description(),
        zbus::Error::DBus(e) => e.description(),
        _ => None,
    }
    .filter(|m| !m.is_empty())
}

/// None when `dismissed` (usually [`crate::polkit::dismissed`]) says the user dismissed the
/// password prompt. A refusal and a failed call read alike, so the prompt is asked about first.
pub fn to_tell(e: zbus::Error, dismissed: impl FnOnce() -> bool) -> Option<Told> {
    if crate::polkit::unanswered(&e) {
        return Some(Told::TimedOut);
    }
    if crate::polkit::gave_up(&e) {
        return Some(Told::GaveUp);
    }
    if name(&e).is_some() && dismissed() {
        return None;
    }
    Some(words(&e))
}

/// For a call that no prompt and no time limit ended.
pub(crate) fn words(e: &zbus::Error) -> Told {
    match no_service(e) {
        true => Told::NoService,
        false => Told::Text(message(e).map_or_else(|| e.to_string(), String::from)),
    }
}

/// For tests: the error of a call answered with this error reply. Panics on an invalid name.
pub fn reply(name: &str, message: &str) -> zbus::Error {
    let call = zbus::Message::method_call("/", "M").build(&()).expect("a method call");
    let reply =
        zbus::Message::error(&call.header(), name).build(&(message,)).expect("an error reply");
    zbus::Error::from(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_keeps_its_name_and_message_in_and_out_of_the_dbus_namespace() {
        for n in [
            "org.freedesktop.DBus.Error.AccessDenied",
            "org.freedesktop.DBus.Error.NoReply",
            "org.freedesktop.DBus.Error.UnknownMethod",
            "org.freedesktop.login1.NoSuchSession",
        ] {
            let e = reply(n, "Permission denied");
            assert_eq!(name(&e).as_deref(), Some(n), "{n} is read back from its reply");
            assert_eq!(message(&e), Some("Permission denied"), "{n} keeps its message");
        }
        assert_eq!(message(&reply("org.freedesktop.DBus.Error.Failed", "")), None);
        assert_eq!(name(&zbus::Error::InvalidReply), None);
    }

    #[test]
    fn a_service_that_is_not_there_is_told_from_one_that_failed() {
        let lost = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        assert!(!no_service(&lost));
        for (n, gone, missing) in [
            ("ServiceUnknown", true, true),
            ("NameHasNoOwner", true, false),
            ("NoReply", false, false),
            ("AccessDenied", false, false),
        ] {
            let e = reply(&format!("org.freedesktop.DBus.Error.{n}"), "");
            assert_eq!((no_service(&e), not_installed(&e)), (gone, missing), "{n}");
        }
    }

    #[test]
    fn an_error_reply_asks_about_the_prompt_and_tells_its_message() {
        let unknown = || {
            reply(
                "org.freedesktop.DBus.Error.UnknownMethod",
                "No such method \u{201c}EnableChargeThreshold\u{201d}",
            )
        };
        assert_eq!(to_tell(unknown(), || true), None);
        assert_eq!(
            to_tell(unknown(), || false),
            Some(Told::Text("No such method \u{201c}EnableChargeThreshold\u{201d}".into()))
        );
        let gone =
            reply("org.freedesktop.DBus.Error.ServiceUnknown", "The name is not activatable");
        assert_eq!(to_tell(gone, || false), Some(Told::NoService));
        let lost = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::ConnectionReset));
        let told = to_tell(lost, || panic!("only an error reply follows a prompt"));
        assert!(told.is_some());
    }

    #[test]
    fn a_call_that_gave_up_says_the_change_may_not_have_been_made() {
        let late = zbus::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut));
        let told = to_tell(late, || panic!("a timeout is no dismissal"));
        assert_eq!(told, Some(Told::GaveUp));
        let quit = reply("org.freedesktop.DBus.Error.NoReply", "Remote peer disconnected");
        let told = to_tell(quit, || false);
        assert_eq!(told, Some(Told::Text("Remote peer disconnected".into())));
    }
}
