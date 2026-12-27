//! scripts/i18n-check holds the logic.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use fluent_bundle::{FluentBundle, FluentResource};
use reprisekit::i18n::{Catalog, Value};

#[test]
fn every_string_id_is_in_english_and_every_english_id_is_used() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("python3")
        .arg("-I")
        .arg(root.join("scripts/i18n-check"))
        .arg(&root)
        .output()
        .expect("python3 runs scripts/i18n-check");
    assert!(
        out.status.success(),
        "scripts/i18n-check:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_variable_one_side_lacks_and_a_text_in_the_code_fail_the_check() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("python3")
        .arg("-I")
        .arg(root.join("scripts/i18n-check"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/i18n-faults"))
        .output()
        .expect("python3 runs scripts/i18n-check");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert_eq!(
        stdout,
        "demo/src/lib.rs:21: \"Rename\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:21: \"Rename Again\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:22: \"days\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:22: \"Fi&nd:\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:22: \"OK\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:23: \"Cannot rename {typed}.\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:24: \"{typed} is a folder.\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:25: \"Type a new name.\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/speed_test.rs:1: \"Speed Test\" is written in the code: draw it with tr!, or list its function in DATA\n\
         demo/src/lib.rs:12: \"moved\" needs place, which the call does not give\n\
         demo/src/lib.rs:16: \"size\" needs kb, which the call does not give\n\
         demo/src/lib.rs:16: \"size\" has no $kib\n\
         data/locale/de/demo.ftl: \"size\" uses $kib, which the English message does not\n\
         data/locale/de/demo.ftl: \"window-title\" uses $nme, which the English message does not\n"
    );
}

fn ftl_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() && name != "target" && name != "tmp" && name != ".git" {
            ftl_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "ftl") {
            out.push(path);
        }
    }
}

#[test]
fn every_english_ftl_parses_without_errors() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    ftl_files(&root, &mut files);
    files.retain(|f| f.ends_with("locale/en.ftl"));
    assert!(files.contains(&root.join("locale/en.ftl")), "{files:?}");
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        if let Err((_, errors)) = FluentResource::try_new(text) {
            panic!("{}: {errors:?}", file.display());
        }
    }
}

#[test]
fn every_string_reads_as_in_its_file_parsed_whole() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (mut files, mut compared) = (Vec::new(), 0);
    ftl_files(&root, &mut files);
    for file in files {
        let text: &str = std::fs::read_to_string(&file).unwrap().leak();
        let catalog = Catalog::english(text);
        let resource = FluentResource::try_new(text.into()).unwrap_or_else(|(r, _)| r);
        let mut whole = FluentBundle::new(vec!["en".parse().unwrap()]);
        whole.set_use_isolating(false);
        whole.add_builtins().unwrap();
        let _ = whole.add_resource(resource);
        let variables: BTreeSet<&str> = (text.split('$').skip(1))
            .filter_map(|s| s.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next())
            .collect();
        let keys: BTreeSet<&str> =
            (text.split('[').skip(1)).filter_map(|s| s.split(']').next()).map(str::trim).collect();
        let numbers = [0, 1, 2, 5].map(Value::from);
        for value in numbers.into_iter().chain(keys.into_iter().map(Value::from)) {
            let args: Vec<_> = variables.iter().map(|v| (*v, value.clone())).collect();
            let fluent_args = args.iter().cloned().collect();
            for id in text.lines().filter_map(|l| l.split('=').next()) {
                let id = id.trim_end();
                let Some(pattern) = whole.get_message(id).and_then(|m| m.value()) else {
                    continue;
                };
                let want = whole.format_pattern(pattern, Some(&fluent_args), &mut Vec::new());
                let got = catalog.tr_args(id, &args);
                assert_eq!(got, want, "{}: {id} at {value:?}", file.display());
                compared += 1;
            }
        }
    }
    assert!(compared > 10_000, "the files are read: {compared}");
}
