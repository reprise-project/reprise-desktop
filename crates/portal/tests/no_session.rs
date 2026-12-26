use std::process::Command;

#[test]
fn started_with_no_reprise_session_it_fails_its_activation_and_the_unit_leaves_it() {
    let run = tempfile::tempdir().expect("a temp dir");
    let ended = Command::new(env!("CARGO_BIN_EXE_reprise-portal"))
        .env_clear()
        .env("XDG_RUNTIME_DIR", run.path())
        .env("WAYLAND_DISPLAY", "wayland-0")
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent")
        .status()
        .expect("the portal runs");
    let code = ended.code().expect("it exits");
    assert_ne!(code, 0, "dbus-broker waits for the name of a unit that ended well");
    let unit = include_str!("../../../data/systemd/user/reprise-portal.service");
    assert!(unit.contains(&format!("\nRestartPreventExitStatus={code}\n")), "{code}");
}
