//! logind's view of a process and its user, read from the files `sd-login` reads.

/// The logind session a `/proc/<pid>/cgroup` listing puts the process in: the first unit below
/// the slices being `session-<id>.scope`, as `sd_pid_get_session` reads it.
pub fn session_of_cgroup(cgroup: &str) -> Option<&str> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let unit = path
        .split('/')
        .find(|c| !c.is_empty() && !c.ends_with(".slice"))?;
    unit.strip_prefix("session-")?.strip_suffix(".scope")
}

/// `ONLINE_SESSIONS=` of logind's record of a user (`/run/systemd/users/<uid>`): the user's
/// sessions that are not closing.
pub fn online_sessions(record: &str) -> Vec<&str> {
    (record.lines())
        .find_map(|l| l.strip_prefix("ONLINE_SESSIONS="))
        .map_or_else(Vec::new, |v| v.split_whitespace().collect())
}

/// `ACTIVE_SEATS=` of logind's record of a user: the seats where one of the user's sessions is
/// in front, which `sd_uid_get_seats` with `require_active` reads.
pub fn active_seats(record: &str) -> Vec<&str> {
    (record.lines())
        .find_map(|l| l.strip_prefix("ACTIVE_SEATS="))
        .map_or_else(Vec::new, |v| v.split_whitespace().collect())
}

/// `DISPLAY=` of logind's record of a user (`/run/systemd/users/<uid>`), which
/// `sd_uid_get_display` reads.
pub fn display_of_user(record: &str) -> Option<&str> {
    let display = record.lines().find_map(|l| l.strip_prefix("DISPLAY="))?;
    (!display.is_empty()).then_some(display)
}

/// `SERVICE=` of logind's record of a session (`/run/systemd/sessions/<id>`): the PAM service
/// that opened it.
pub fn service_of_session(record: &str) -> Option<&str> {
    let service = record.lines().find_map(|l| l.strip_prefix("SERVICE="))?;
    (!service.is_empty()).then_some(service)
}

/// `TYPE=` of logind's record of a session, its current type: a text login running Reprise reads
/// "wayland" here and "tty" in `ORIGINAL_TYPE=`.
pub fn type_of_session(record: &str) -> Option<&str> {
    let kind = record.lines().find_map(|l| l.strip_prefix("TYPE="))?;
    (!kind.is_empty()).then_some(kind)
}

/// The type a session opened as: `ORIGINAL_TYPE=` of logind's record once its controller changed
/// `TYPE=` (logind's `SetType`), else `TYPE=`. A text login stays "tty".
pub fn opened_type_of_session(record: &str) -> Option<&str> {
    let original = record
        .lines()
        .find_map(|l| l.strip_prefix("ORIGINAL_TYPE="));
    original
        .filter(|t| !t.is_empty())
        .or_else(|| type_of_session(record))
}

/// `DESKTOP=` of logind's record of a session: the desktop its login manager started, as the
/// session file's `DesktopNames` names it.
pub fn desktop_of_session(record: &str) -> Option<&str> {
    let desktop = record.lines().find_map(|l| l.strip_prefix("DESKTOP="))?;
    (!desktop.is_empty()).then_some(desktop)
}

/// `UID=` of logind's record of a session: the user it belongs to.
pub fn uid_of_session(record: &str) -> Option<u32> {
    let uid = record.lines().find_map(|l| l.strip_prefix("UID="))?;
    uid.parse().ok()
}

/// Whether logind's record of a session has `REMOTE=1`: PAM gave it a remote host.
pub fn is_remote_session(record: &str) -> bool {
    record.lines().any(|l| l == "REMOTE=1")
}

/// Whether logind's record of a session has `CLASS=user` or a variant of it: a session a person
/// logged on with, not a login screen's or a user manager's.
pub fn is_person_session(record: &str) -> bool {
    (record.lines()).any(|l| {
        l.strip_prefix("CLASS=")
            .is_some_and(|c| c.starts_with("user"))
    })
}

/// `MONOTONIC=` of logind's record of a session: when it opened, in µs of `CLOCK_MONOTONIC`.
pub fn opened_of_session(record: &str) -> Option<u64> {
    let opened = record.lines().find_map(|l| l.strip_prefix("MONOTONIC="))?;
    opened.parse().ok()
}

/// logind's record of session `id`; empty when there is none.
pub fn session_record(id: &str) -> String {
    std::fs::read_to_string(format!("/run/systemd/sessions/{id}")).unwrap_or_default()
}

/// This process's `/proc/self/cgroup` listing; empty when unreadable.
pub fn own_cgroup() -> String {
    std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default()
}

/// logind's record of the user running this process; empty when there is none.
pub fn own_user_record() -> String {
    // SAFETY: getuid cannot fail and touches no memory.
    user_record(unsafe { libc::getuid() })
}

/// logind's record of user `uid`; empty when there is none.
pub fn user_record(uid: u32) -> String {
    std::fs::read_to_string(format!("/run/systemd/users/{uid}")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_in_a_session_scope_has_that_session_and_one_under_the_user_manager_none() {
        let session = "0::/user.slice/user-1000.slice/session-3.scope\n";
        assert_eq!(session_of_cgroup(session), Some("3"));
        let below = "0::/user.slice/user-1000.slice/session-c2.scope/payload\n";
        assert_eq!(session_of_cgroup(below), Some("c2"));
        let v1_first = "12:pids:/user.slice\n0::/user.slice/user-1000.slice/session-7.scope\n";
        assert_eq!(session_of_cgroup(v1_first), Some("7"));
        let app =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-reprise-x-1.scope";
        assert_eq!(session_of_cgroup(app), None);
        assert_eq!(session_of_cgroup("0::/init.scope\n"), None);
        assert_eq!(session_of_cgroup("0::/\n"), None);
    }

    #[test]
    fn the_display_session_is_the_users_logind_record_display_key() {
        let record = "NAME=ann\nSTATE=active\nDISPLAY=3\nSESSIONS=5 3\n";
        assert_eq!(display_of_user(record), Some("3"));
        assert_eq!(display_of_user("NAME=ann\nDISPLAY=\n"), None);
        assert_eq!(display_of_user("NAME=ann\nSESSIONS=5\n"), None);
    }

    #[test]
    fn the_online_sessions_are_the_users_logind_record_online_sessions_key() {
        let record = "NAME=ann\nSESSIONS=11 10 3\nACTIVE_SESSIONS=11 3\nONLINE_SESSIONS=11 3\n";
        assert_eq!(online_sessions(record), ["11", "3"]);
        assert!(online_sessions("NAME=ann\nONLINE_SESSIONS=\n").is_empty());
        assert!(online_sessions("NAME=ann\n").is_empty());
    }

    #[test]
    fn a_sessions_type_and_opening_time_are_its_logind_record_keys() {
        let record = "UID=1001\nTYPE=wayland\nREALTIME=1794209212031473\nMONOTONIC=10194893\n";
        assert_eq!(type_of_session(record), Some("wayland"));
        assert_eq!(opened_of_session(record), Some(10_194_893));
        assert_eq!(type_of_session("TYPE=\n"), None);
        assert_eq!(opened_of_session("UID=1001\n"), None);
    }

    #[test]
    fn a_sessions_desktop_is_its_logind_record_desktop_key() {
        assert_eq!(
            desktop_of_session("TYPE=wayland\nDESKTOP=reprise\n"),
            Some("reprise")
        );
        assert_eq!(desktop_of_session("TYPE=tty\nDESKTOP=\n"), None);
        assert_eq!(desktop_of_session("TYPE=tty\n"), None);
    }

    #[test]
    fn a_session_opened_as_tty_stays_tty_after_its_type_is_set_to_wayland() {
        let set = "TYPE=wayland\nORIGINAL_TYPE=tty\nSERVICE=login\n";
        assert_eq!(opened_type_of_session(set), Some("tty"));
        assert_eq!(opened_type_of_session("TYPE=wayland\n"), Some("wayland"));
        assert_eq!(
            opened_type_of_session("TYPE=tty\nORIGINAL_TYPE=\n"),
            Some("tty")
        );
        assert_eq!(opened_type_of_session(""), None);
    }

    #[test]
    fn a_sessions_user_and_remoteness_are_its_logind_record_keys() {
        let ssh = "UID=1000\nREMOTE=1\nSERVICE=sshd\n";
        assert_eq!(uid_of_session(ssh), Some(1000));
        assert!(is_remote_session(ssh));
        assert!(!is_remote_session("UID=1000\nREMOTE=0\n"));
        assert_eq!(uid_of_session("UID=\n"), None);
        assert_eq!(uid_of_session(""), None);
    }

    #[test]
    fn a_person_s_session_has_a_user_class() {
        assert!(is_person_session("UID=1001\nCLASS=user\n"));
        assert!(is_person_session("CLASS=user-early\n"));
        assert!(!is_person_session("CLASS=manager\n"), "the user manager's");
        assert!(!is_person_session("CLASS=greeter\n"));
        assert!(!is_person_session(""), "no record");
    }
}
