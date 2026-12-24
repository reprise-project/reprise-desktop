//! reprise-screenrecorder: asks its session's compositor to start or stop recording the screen
//! under the pointer, and exits. The recording is the compositor's (`screenrecord.rs`).

pub fn main(_args: Vec<std::ffi::OsString>) {
    if let Err(e) = reprisebus::tray::toggle_screen_recording() {
        eprintln!("reprise-screenrecorder: {e}");
        std::process::exit(1);
    }
}
