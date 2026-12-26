//! The command line of a service, which runs without words or with one of its own modes.

use std::ffi::OsString;

/// Prints what `args` ask for, or the usage line for a first word that is none of `modes`. Returns
/// the exit status; None when the program goes on.
pub fn answered(program: &str, version: &str, modes: &[&str], args: &[OsString]) -> Option<u8> {
    let first = args.first()?.to_str().unwrap_or_default();
    if modes.contains(&first) {
        return None;
    }
    let usage = format!("usage: {program} [--version | --help]");
    match first {
        "--version" | "-V" => println!("{program} {version}"),
        "--help" | "-h" => println!("{usage}"),
        _ => {
            eprintln!("{usage}");
            return Some(2);
        }
    }
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_no_word_or_a_mode_runs_the_program() {
        for (words, status) in [
            (&[][..], None),
            (&["--probe", "/dev/dri/renderD128"], None),
            (&["--version"], Some(0)),
            (&["-V"], Some(0)),
            (&["--help"], Some(0)),
            (&["-h"], Some(0)),
            (&["x"], Some(2)),
            (&["x", "--probe"], Some(2)),
        ] {
            let args: Vec<OsString> = words.iter().map(OsString::from).collect();
            assert_eq!(answered("reprise-x", "1.0", &["--probe"], &args), status, "{words:?}");
        }
    }
}
