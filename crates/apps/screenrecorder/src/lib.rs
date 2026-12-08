//! reprise-screenrecorder: asks the compositor of its own session to start a recording of the
//! screen under the pointer, or to stop the one running, and exits. The recording itself is the
//! compositor's (`screenrecord.rs`), as for the record-screen bind.

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    if let Err(e) = reprisebus::tray::toggle_screen_recording() {
        eprintln!("reprise-screenrecorder: {e}");
        std::process::exit(1);
    }
}
