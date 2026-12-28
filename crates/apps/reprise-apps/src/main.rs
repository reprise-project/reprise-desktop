//! The installed binary behind every program: `/usr/bin/reprise-notepad` and the rest link here,
//! and the name it is started under (or its first argument) picks the program.

use reprisefs::multicall;
use std::ffi::OsString;

fn entry(program: &str) -> Option<fn(Vec<OsString>)> {
    Some(match program {
        "reprise-about" => reprise_about::main,
        "reprise-accounts" => reprise_accounts::main,
        "reprise-bluetooth" => reprise_bluetooth::main,
        "reprise-calc" => reprise_calc::main,
        "reprise-charmap" => reprise_charmap::main,
        "reprise-datetime" => reprise_datetime::main,
        "reprise-diskusage" => reprise_diskusage::main,
        "reprise-docview" => reprise_docview::main,
        "reprise-drives" => reprise_drives::main,
        "reprise-explorer" => reprise_explorer::main,
        "reprise-fonts" => reprise_fonts::main,
        "reprise-imageviewer" => reprise_imageviewer::main,
        "reprise-import" => reprise_import::main,
        "reprise-magnifier" => reprise_magnifier::main,
        "reprise-netagent" => reprise_netagent::main,
        "reprise-network" => reprise_network::main,
        "reprise-notepad" => reprise_notepad::main,
        "reprise-phone" => reprise_phone::main,
        "reprise-notes" => reprise_notes::main,
        "reprise-paint" => reprise_paint::main,
        "reprise-polkit" => reprise_polkit::main,
        "reprise-power" => reprise_power::main,
        "reprise-printers" => reprise_printers::main,
        "reprise-schedtasks" => reprise_schedtasks::main,
        "reprise-screenrecorder" => reprise_screenrecorder::main,
        "reprise-screenshot" => reprise_screenshot::main,
        "reprise-settings" => reprise_settings::main,
        "reprise-sound" => reprise_sound::main,
        "reprise-taskmgr" => reprise_taskmgr::main,
        "reprise-terminal" => reprise_terminal::main,
        "reprise-updates" => reprise_updates::main,
        "reprise-volume" => reprise_volume::main,
        "reprise-welcome" => reprise_welcome::main,
        _ => return None,
    })
}

fn version(program: &str, rest: &[OsString]) -> Option<String> {
    matches!(rest, [f] if f == "--version" || f == "-V")
        .then(|| format!("{program} {}", repriseapp::about::version()))
}

fn main() {
    repriseapp::about::set_build(option_env!("REPRISE_BUILD"));
    repriseapp::decode::draw_svg_icons_in_helper();
    repriseapp::start_icons();
    repriseapp::filedlg::connect_shares(reprise_explorer::gio_mount::start);
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(line) = multicall::split(&args).and_then(|(p, rest)| version(p, rest)) {
        println!("{line}");
        return;
    }
    let Some((main, rest)) =
        multicall::split(&args).and_then(|(p, rest)| Some((entry(p)?, rest.to_vec())))
    else {
        eprintln!(
            "usage: {} PROGRAM [ARGS...], or run it as PROGRAM; the programs are:",
            multicall::BINARY
        );
        for p in multicall::PROGRAMS {
            eprintln!("  {p}");
        }
        std::process::exit(2);
    };
    main(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_program_has_an_entry() {
        for p in multicall::PROGRAMS {
            assert!(entry(p).is_some(), "{p} has an entry");
        }
        assert!(entry(multicall::BINARY).is_none());
    }

    #[test]
    fn a_lone_version_flag_prints_the_program_and_version() {
        let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        repriseapp::about::set_build(Some("a1b2c3d"));
        let line = concat!("reprise-notepad ", env!("CARGO_PKG_VERSION"), " (a1b2c3d)");
        for flag in ["--version", "-V"] {
            assert_eq!(version("reprise-notepad", &args(&[flag])).as_deref(), Some(line));
        }
        assert_eq!(version("reprise-notepad", &args(&["--version", "a.txt"])), None);
        assert_eq!(version("reprise-notepad", &args(&["a.txt"])), None);
    }
}
