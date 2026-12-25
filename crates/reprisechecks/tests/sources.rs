//! Rules on the text of every tracked `.rs` file.

use std::process::Command;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// Each integer literal in `code` with its value, skipping those too large for a u64.
fn literals(code: &str) -> Vec<(&str, u64)> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        if !bytes[i].is_ascii_digit() || (i > 0 && (word(bytes[i - 1]) || bytes[i - 1] == b'.')) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && word(bytes[i]) {
            i += 1;
        }
        let token = &code[start..i];
        let digits = token.replace('_', "");
        // A type suffix starts with `u` or `i`, neither a hex digit.
        let digits = digits.split(['u', 'i']).next().unwrap_or_default();
        let value = match digits.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16),
            None => digits.parse(),
        };
        if let Ok(v) = value {
            out.push((token, v));
        }
    }
    out
}

/// Each file's path and text. A file deleted but not yet committed is left out.
fn sources() -> Vec<(String, String)> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let out = Command::new("git")
        .args(["-C", root, "ls-files", "-z", "--", "*.rs"])
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git ls-files succeeds");
    let paths = String::from_utf8(out.stdout).expect("UTF-8 paths");
    (paths.split_terminator('\0'))
        .filter_map(|p| Some((p.to_owned(), std::fs::read_to_string(format!("{root}/{p}")).ok()?)))
        .collect()
}

/// Fails on every line outside the file `owner` that holds one of `banned`.
fn refuse(banned: &[&str], owner: &str, why: &str) {
    let mut hits = Vec::new();
    for (path, text) in sources().iter().filter(|(path, _)| path != owner) {
        for (n, line) in text.lines().enumerate() {
            if banned.iter().any(|b| line.contains(b)) {
                hits.push(format!("{path}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "{why}:\n{}", hits.join("\n"));
}

// The banned words are split so that this file does not match itself.

#[test]
fn only_desktop_id_takes_the_desktop_suffix_apart() {
    refuse(
        &[
            concat!("trim_end_matches", "(\".desktop\")"),
            concat!("strip_suffix", "(\".desktop\")"),
            concat!("ends_with", "(\".desktop\")"),
        ],
        "crates/reprisefs/src/apps/desktopid.rs",
        "every .desktop name goes through DesktopId::from_file_name or AppId::desktop_ids",
    );
}

#[test]
fn no_source_cites_an_incompatible_licence() {
    // A bare GPL-3.0 in parentheses leaves "or later" open; the named compositor is GPL-3.0 only.
    refuse(
        &[
            concat!("GPL-3.0", "-only"),
            concat!("GPL-2", ".0"),
            concat!("(GPL-3.0", ")"),
            concat!("cosmic", "-comp"),
        ],
        "",
        "every source is GPL-3.0-or-later compatible",
    );
}

#[test]
fn no_source_that_hashes_pixels_writes_a_hash_inline() {
    // Image hashes stand in tests/pins/*.txt, which `REPRISE_BLESS=1` rewrites, so a source that
    // hashes pixels with FNV-1a writes no other 64-bit literal.
    let mut hits = Vec::new();
    for (path, text) in sources() {
        let hashes = text.lines().any(|l| {
            let l = l.split("//").next().unwrap_or_default();
            l.contains("fnv") || literals(l).iter().any(|&(_, v)| v == FNV_OFFSET)
        });
        if !hashes {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            for (token, v) in literals(code) {
                if v >= 1 << 52 && v != FNV_OFFSET {
                    hits.push(format!("{path}:{}: {token}", n + 1));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "hashes go in tests/pins via reprisekit::pins::check_file, not inline:\n{}",
        hits.join("\n")
    );
}
