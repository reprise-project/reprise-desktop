//! reprise-magnifier: asks the compositor of its own session to turn the magnifier on at 2x
//! around the pointer, or off, and exits.

/// Runs the program; `args` are the command line after the program's name.
pub fn main(_args: Vec<std::ffi::OsString>) {
    if let Err(e) = reprisebus::tray::toggle_magnifier() {
        eprintln!("reprise-magnifier: {e}");
        std::process::exit(1);
    }
}
