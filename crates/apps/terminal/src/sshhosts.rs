//! The `Host` names of `~/.ssh/config` that the new-tab menu offers.

use std::path::{Path, PathBuf};

/// Skips patterns (`*`, `?`) and negations (`!`).
pub fn parse(text: &str) -> Vec<String> {
    scan(text).0
}

/// Follows `Include` lines one level (relative to `dir`, `~/` from its parent, globs within one
/// directory).
pub fn read(dir: &Path) -> Vec<String> {
    let (mut hosts, includes) = scan(&text(&dir.join("config")));
    for path in includes.iter().flat_map(|i| expand(dir, i)) {
        hosts.extend(parse(&text(&path)));
    }
    let mut seen = std::collections::HashSet::new();
    hosts.retain(|h| seen.insert(h.clone()));
    hosts
}

/// The most of one file read, in bytes.
const FILE_MAX: u64 = 1 << 20;

/// Empty for a file that is not there or cannot be read.
fn text(path: &Path) -> String {
    match reprisefs::ops::read_regular(path, FILE_MAX) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("{}: {e}; its hosts are not listed", path.display());
            }
            String::new()
        }
    }
}

/// Double quotes hold a word with spaces, and a bare word that starts with `#` ends the line.
fn words(mut line: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        line = line.trim_start();
        if let Some(quoted) = line.strip_prefix('"') {
            let (word, rest) = quoted.split_once('"')?;
            line = rest;
            return Some(word);
        }
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let end = line.find(char::is_whitespace).unwrap_or(line.len());
        let (word, rest) = line.split_at(end);
        line = rest;
        Some(word)
    })
}

/// A pattern is no host, and neither is a name that ssh would not get as the file spells it.
fn is_host(word: &str) -> bool {
    let unlisted = |c: char| c.is_whitespace() || matches!(c, '*' | '?' | '"' | '\'' | '\u{fffd}');
    !word.is_empty() && !word.starts_with(['!', '-']) && !word.contains(unlisted)
}

fn scan(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut hosts, mut includes) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with('#') {
            continue;
        }
        let end = line
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(line.len());
        let (key, rest) = line.split_at(end);
        let words = words(rest.trim_start_matches(|c: char| c.is_whitespace() || c == '='));
        if key.eq_ignore_ascii_case("host") {
            hosts.extend(words.filter(|w| is_host(w)).map(str::to_owned));
        } else if key.eq_ignore_ascii_case("include") {
            includes.extend(words.map(str::to_owned));
        }
    }
    (hosts, includes)
}

/// A pattern's files come in name order.
fn expand(dir: &Path, pattern: &str) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => dir.parent().unwrap_or(dir).join(rest),
        None => dir.join(pattern),
    };
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return Vec::new();
    };
    if !name.contains(['*', '?']) {
        return vec![path.clone()];
    }
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| repriseconf::glob::glob(name, n))
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn ssh_hosts_skip_wildcards() {
        for (text, hosts) in [
            ("Host a b *.lan !x\n  User me\nHost ?ab\n", &["a", "b"][..]),
            (
                "Match host c exec true\n  Port 2\n# Host d\nhost=e\n",
                &["e"],
            ),
            ("Host box # my server\nHost a#b\n", &["box", "a#b"]),
            (r#"Host "one" "build box" b"x" it's "open"#, &["one"]),
            ("Host caf\u{fffd} ok\n", &["ok"]),
        ] {
            assert_eq!(parse(text), hosts, "{text}");
        }
    }

    #[test]
    fn a_host_word_starting_with_a_dash_is_skipped() {
        assert_eq!(parse("Host -oProxyCommand=x box\n"), ["box"]);
    }

    #[test]
    fn ssh_hosts_follow_include_one_level() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join(".ssh");
        std::fs::create_dir_all(d.join("config.d")).unwrap();
        let config = b"# caf\xe9\nInclude \"config.d/*\" # work\nHost top\n";
        std::fs::write(d.join("config"), config).unwrap();
        std::fs::write(d.join("config.d/1-work"), "Host work\nInclude deeper\n").unwrap();
        std::fs::write(d.join("config.d/2-home"), "Host home top\n").unwrap();
        std::fs::write(d.join("deeper"), "Host never\n").unwrap();
        let fifo = std::ffi::CString::new(d.join("config.d/0-fifo").into_os_string().into_vec());
        // SAFETY: the path is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(fifo.unwrap().as_ptr(), 0o600) }, 0);
        assert_eq!(read(&d), ["top", "work", "home"]);
    }

    #[test]
    fn ssh_hosts_include_from_home_and_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join(".ssh");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(dir.path().join("extra"), "Host fromhome\n").unwrap();
        let abs = dir.path().join("abs");
        std::fs::write(&abs, "Host fromabs\n").unwrap();
        let config = format!("Include ~/extra {}\n", abs.display());
        std::fs::write(d.join("config"), config).unwrap();
        assert_eq!(read(&d), ["fromhome", "fromabs"]);
    }

    #[test]
    fn ssh_hosts_missing_file_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(&dir.path().join(".ssh")).is_empty());
    }
}
