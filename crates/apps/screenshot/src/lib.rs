//! reprise-screenshot: asks the compositor of its own session to open the screenshot picker, and
//! exits. The picker and the picture are the compositor's, as for the screenshot-region bind.

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    if let Err(e) = reprisebus::tray::show_screenshot_picker() {
        eprintln!("reprise-screenshot: {e}");
        std::process::exit(1);
    }
}
