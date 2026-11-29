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
        "reprise-drives" => reprise_drives::main,
        "reprise-explorer" => reprise_explorer::main,
        "reprise-fonts" => reprise_fonts::main,
        "reprise-imageviewer" => reprise_imageviewer::main,
        "reprise-import" => reprise_import::main,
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

fn main() {
    repriseapp::about::set_build(option_env!("REPRISE_BUILD"));
    let args: Vec<OsString> = std::env::args_os().collect();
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
}
