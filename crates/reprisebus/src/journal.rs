//! The `log` logger of the compositor and every program: on a journal stream each line carries its
//! `<N>` syslog priority.

use std::io::Write as _;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};

pub use env_logger::Builder;

/// Reprise's own crates at info, dependencies at warn.
pub const PROGRAM_FILTER: &str = "warn,reprise=info";

/// `RUST_LOG` overrides `default_filter`.
pub fn init_logger(default_filter: &str) {
    builder(default_filter, on_stream()).init();
    log_panics();
}

/// [`init_logger`] writing to `out` instead of stderr.
pub fn init_logger_to(default_filter: &str, out: std::fs::File) {
    let prefixed = names(std::env::var("JOURNAL_STREAM").ok().as_deref(), out.as_fd());
    builder(default_filter, prefixed).target(env_logger::Target::Pipe(Box::new(out))).init();
    log_panics();
}

/// For [`init_logger`], with the prefixes chosen by the caller.
pub fn builder(default_filter: &str, prefixed: bool) -> Builder {
    let mut b =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_filter));
    // `tracing` logs a new span at the span's own level, and Smithay opens one at warn here for each
    // program that starts. After RUST_LOG, whose filter takes the place of the default one.
    b.filter_module("smithay::wayland::output::handlers", log::LevelFilter::Error);
    if prefixed {
        b.format(|buf, r| {
            let line = r.line().unwrap_or(0);
            buf.write_all(format(r.level(), r.target(), line, &r.args().to_string()).as_bytes())
        });
    }
    b
}

/// What the record after a panic's begins with, before the panic's place in the code. That record
/// holds only code: places and functions.
pub const BACKTRACE: &str = "backtrace of ";

/// Logs every panic, then its backtrace, then runs the hook set before. For a logger from
/// [`builder`], once it is up.
pub fn log_panics() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        log::error!("panic: {info}");
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        log::error!("{BACKTRACE}{at}:\n{backtrace}");
        previous(info);
    }));
}

/// What a program's `--version` prints after its name. `build` is the binary's
/// `option_env!("REPRISE_BUILD")`, so that a new one recompiles the binary alone.
pub fn version_line(build: Option<&str>) -> String {
    let version = env!("CARGO_PKG_VERSION");
    match build.filter(|b| !b.is_empty()) {
        Some(b) => format!("{version} ({b})"),
        None => version.to_string(),
    }
}

/// Which build of a service the lines after this one come from.
pub fn started(program: &str, build: Option<&str>) {
    log::info!("{program} {}, process {}", version_line(build), std::process::id());
}

/// True when stderr is the journal stream `JOURNAL_STREAM` names.
pub fn on_stream() -> bool {
    names(std::env::var("JOURNAL_STREAM").ok().as_deref(), std::io::stderr().as_fd())
}

fn names(journal_stream: Option<&str>, fd: BorrowedFd) -> bool {
    journal_stream.is_some_and(|v| Some(v) == stream_id(fd).as_deref())
}

/// `<dev>:<ino>`, as `JOURNAL_STREAM` names a stream.
pub fn stream_id(fd: BorrowedFd) -> Option<String> {
    // SAFETY: stat is plain data, valid zeroed.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fd is open for the borrow and fstat writes only into st.
    let ok = unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } == 0;
    ok.then(|| format!("{}:{}", st.st_dev, st.st_ino))
}

/// Prefixes each line with the record's syslog priority. The first names the module and `line`, the
/// place in the code, and only later ones begin with a space: [`place`] tells them apart.
pub fn format(level: log::Level, target: &str, line: u32, msg: &str) -> String {
    let p = priority(level);
    let mut out = String::new();
    for (i, text) in msg.split('\n').enumerate() {
        if i == 0 {
            out.push_str(&format!("<{p}>{target}:{line}: {text}\n"));
        } else {
            out.push_str(&format!("<{p}>  {text}\n"));
        }
    }
    out
}

/// The `module:line` that a journal entry of [`format`] begins with, and its message's first line.
/// None for a later line, and for text that another program wrote.
pub fn place(entry: &str) -> Option<(&str, &str)> {
    let (place, message) = entry.split_once(": ")?;
    let (module, line) = place.rsplit_once(':')?;
    let name =
        |s: &str| !s.is_empty() && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'));
    let ours = module.contains("::") || module.starts_with("reprise");
    let is_place = ours && module.split("::").all(name) && line.parse::<u32>().is_ok();
    is_place.then_some((place, message))
}

fn priority(level: log::Level) -> u8 {
    match level {
        log::Level::Error => 3,
        log::Level::Warn => 4,
        log::Level::Info => 6,
        log::Level::Debug | log::Level::Trace => 7,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Log as _;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn logged(prefixed: bool, level: log::Level, msg: &str) -> String {
        let sink = Sink::default();
        let logger = builder("info", prefixed)
            .parse_filters("trace")
            .target(env_logger::Target::Pipe(Box::new(sink.clone())))
            .build();
        logger.log(
            &log::Record::builder()
                .level(level)
                .target("reprise_sound")
                .line(Some(12))
                .args(format_args!("{msg}"))
                .build(),
        );
        String::from_utf8(sink.0.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn log_levels_map_to_syslog_priorities() {
        assert_eq!(format(log::Level::Error, "t", 1, "m"), "<3>t:1: m\n");
        assert_eq!(format(log::Level::Warn, "t", 1, "m"), "<4>t:1: m\n");
        assert_eq!(format(log::Level::Info, "t", 1, "m"), "<6>t:1: m\n");
        assert_eq!(format(log::Level::Debug, "t", 1, "m"), "<7>t:1: m\n");
        assert_eq!(format(log::Level::Trace, "t", 1, "m"), "<7>t:1: m\n");
    }

    #[test]
    fn a_prefixed_logger_writes_priority_lines() {
        assert_eq!(
            logged(true, log::Level::Warn, "no sink\nusing default"),
            "<4>reprise_sound:12: no sink\n<4>  using default\n"
        );
        assert_eq!(logged(true, log::Level::Info, "ready"), "<6>reprise_sound:12: ready\n");
    }

    #[test]
    fn only_the_first_line_of_a_record_reads_as_a_place_in_the_code() {
        let record =
            format(log::Level::Warn, "reprisefs::ops", 7, "copy: failed\nreprisefs::a:9: b");
        let mut lines = record.lines().map(|l| place(l.strip_prefix("<4>").unwrap()));
        assert_eq!(lines.next().unwrap(), Some(("reprisefs::ops:7", "copy: failed")));
        assert_eq!(lines.next().unwrap(), None, "a later line of the message");
        for other in
            ["letter to anna:12: no", "taxes:12: no", "reprise: no", "::x:1: no", "MESA: no"]
        {
            assert_eq!(place(other), None, "{other}");
        }
        assert_eq!(place("reprise:3: x: y"), Some(("reprise:3", "x: y")));
    }

    #[test]
    fn a_plain_logger_writes_env_loggers_format() {
        let out = logged(false, log::Level::Warn, "no sink");
        assert!(!out.starts_with('<'), "plain line has no prefix: {out:?}");
        assert!(out.contains("WARN") && out.ends_with("reprise_sound] no sink\n"), "{out:?}");
    }

    #[test]
    fn programs_log_their_own_info_and_dependencies_warnings() {
        let logger = builder(PROGRAM_FILTER, false).parse_filters(PROGRAM_FILTER).build();
        let on = |level, target| {
            logger.enabled(&log::Metadata::builder().level(level).target(target).build())
        };
        for own in ["reprise_updates::fwupd", "repriseapp", "reprisekit::text", "reprisebus"] {
            assert!(on(log::Level::Info, own), "{own} logs at info");
            assert!(!on(log::Level::Debug, own), "{own} does not log at debug");
        }
        for dep in ["zbus::connection", "tracing::span"] {
            assert!(on(log::Level::Warn, dep), "{dep} logs warnings");
            assert!(!on(log::Level::Info, dep), "{dep} does not log at info");
        }
        let output = "smithay::wayland::output::handlers";
        assert!(!on(log::Level::Warn, output), "each program that starts would log a span");
    }

    #[test]
    fn the_version_names_the_build_a_package_compiles_in() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(version_line(Some("c46251825")), format!("{version} (c46251825)"));
        for plain in [None, Some("")] {
            assert_eq!(version_line(plain), version, "a plain cargo build: {plain:?}");
        }
    }

    #[test]
    fn only_the_stream_journal_stream_names_counts() {
        let file = tempfile::tempfile().unwrap();
        let id = stream_id(file.as_fd()).unwrap();
        assert!(names(Some(&id), file.as_fd()));
        assert!(!names(Some("1:2"), file.as_fd()));
        assert!(!names(None, file.as_fd()));
    }

    #[test]
    fn a_program_that_starts_the_logger_logs_its_panic() {
        const CHILD: &str = "REPRISE_TEST_PANICS";
        if std::env::var_os(CHILD).is_some() {
            init_logger("info");
            panic!("the program broke");
        }
        let test = "journal::tests::a_program_that_starts_the_logger_logs_its_panic";
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&child.stderr);
        assert_eq!(err.matches("panic: ").count(), 1, "{err}");
    }

    #[test]
    fn a_panic_logs_its_message_and_a_backtrace_through_the_logger() {
        crate::testbus::logged();
        let before = std::panic::take_hook();
        log_panics();
        let caught = std::panic::catch_unwind(|| panic!("panic hook test"));
        std::panic::set_hook(before);
        assert!(caught.is_err());
        let lines = crate::testbus::logged();
        let said =
            lines.iter().position(|l| l.contains("panic hook test")).expect("the panic was logged");
        assert!(lines[said].starts_with("ERROR panic: "), "{}", lines[said]);
        let code = lines[said + 1].strip_prefix("ERROR ").and_then(|l| l.strip_prefix(BACKTRACE));
        let code = code.expect("the backtrace has a record of its own");
        assert!(code.contains("src/journal.rs:"), "it names the panic's place: {code}");
        assert!(
            code.contains("a_panic_logs_its_message_and_a_backtrace_through_the_logger"),
            "it names the test function: {code}"
        );
        assert!(!code.contains("panic hook test"), "and not what the panic said: {code}");
    }
}
