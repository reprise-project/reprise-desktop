//! scripts/affected-crates decides what a pull request tests, so nothing that a change can break may
//! be missing from its answer.

use std::path::{Path, PathBuf};
use std::process::Command;

fn stdout(what: &mut Command) -> String {
    let out = what.output().expect("the program runs");
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{what:?}: {errors}");
    String::from_utf8(out.stdout).expect("UTF-8 output")
}

/// Every line but the spared crates, an affected crate as its name.
fn reach(root: &Path, args: &[&str]) -> Vec<String> {
    let out = stdout(
        Command::new("python3").arg("-I").arg(root.join("scripts/affected-crates")).args(args),
    );
    let words = |l: &str| l.split(' ').map(str::to_owned).collect::<Vec<_>>();
    out.lines()
        .map(words)
        .filter(|l| l[0] != "spared")
        .map(|l| match &*l[0] {
            "affected" => l[1].clone(),
            _ => l.join(" "),
        })
        .collect()
}

/// A workspace whose crates read each other's files in every way the script knows.
struct Workspace(PathBuf);

impl Workspace {
    fn new(test: &str) -> Workspace {
        let ws = Workspace(
            std::env::temp_dir().join(format!("reprise-reach-{test}-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&ws.0);
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/affected-crates");
        ws.write("scripts/affected-crates", "");
        std::fs::copy(script, ws.0.join("scripts/affected-crates")).expect("the script copies");
        ws.write(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n[package]\nname = \"top\"\n\
             [dependencies]\nkit = { path = \"crates/kit\" }\n",
        );
        ws.write("src/main.rs", r#"fn f() { crate_dir!().join("crates/names/words.txt"); }"#);
        for (name, lib) in [
            ("kit", ""),
            ("names", r#"fn f() { assert!(["", "..", "../.."].iter().all(bad)); }"#),
            ("includes", r#"const A: &str = include_str!("../../names/words.txt");"#),
            (
                "concats",
                "const A: &str = include_str!(concat!(\n    env!(\"CARGO_MANIFEST_DIR\"),\n    \
                 \"/../names/words.txt\"\n));",
            ),
            ("steps", r#"fn f() { crate_dir!().join("..").join("..").join("docs/read.md"); }"#),
            ("paths", "#[path = \"../../names/src/old.rs\"]\nmod old;"),
            ("reads", r#"fn f() { Path::new(env!("CARGO_MANIFEST_DIR")).join("../names/pins"); }"#),
            ("links", ""),
            ("walks", ""),
        ] {
            ws.write(
                &format!("crates/{name}/Cargo.toml"),
                &format!("[package]\nname = \"{name}\"\n"),
            );
            ws.write(&format!("crates/{name}/src/lib.rs"), lib);
        }
        ws.write("crates/names/words.txt", "");
        ws.write("crates/links/notes.txt", "one line that git can follow to its new place\n");
        std::os::unix::fs::symlink("../names/words.txt", ws.0.join("crates/links/words.txt"))
            .expect("a link");
        ws.write(
            "crates/walks/tests/tree.rs",
            r#"fn f() { crate_dir!().join("../..").join("docs/read.md"); }"#,
        );
        ws.write(".cargo/config.toml", "");
        ws.git(&["init", "-q"]);
        ws
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    fn git(&self, args: &[&str]) -> String {
        let me = ["-c", "user.name=t", "-c", "user.email=t", "-c", "commit.gpgsign=false"];
        stdout(Command::new("git").arg("-C").arg(&self.0).args(me).args(args))
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "c"]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_changed_file_reaches_each_crate_and_test_that_reads_it() {
    let ws = Workspace::new("files");
    let walks = "scanner walks tree";
    for (file, want) in [
        ("crates/kit/src/lib.rs", &["kit", "steps", "top", walks][..]),
        (
            "crates/names/words.txt",
            &["concats", "includes", "links", "names", "steps", "top", walks],
        ),
        ("crates/names/src/old.rs", &["names", "paths", "steps", walks]),
        ("crates/names/pins/a.txt", &["names", "reads", "steps", walks]),
        ("locale/en.ftl", &["steps", "top", walks]),
        ("packaging/deb/control", &["steps", walks]),
        ("docs/read.md", &["steps", walks]),
        ("docs/other.md", &[]),
    ] {
        assert_eq!(reach(&ws.0, &["--changed", file]), want, "{file}");
    }
    let everything = reach(&ws.0, &["--changed", "deny.toml"]);
    assert_eq!((&*everything[0], everything.len()), ("all deny.toml", 11));
}

#[test]
fn build_settings_count_once_they_are_committed_and_a_moved_file_counts_for_both_crates() {
    let ws = Workspace::new("commits");
    let base = ws.commit();
    ws.write(".cargo/config.toml", "[build]\nincremental = false\n");
    assert_eq!(reach(&ws.0, &[&base]), [""; 0]);
    let settings = ws.commit();
    assert_eq!(reach(&ws.0, &[&base])[0], "all .cargo/config.toml");
    ws.git(&["mv", "crates/links/notes.txt", "crates/kit/notes.txt"]);
    assert_eq!(reach(&ws.0, &[&settings]), ["kit", "links", "steps", "top", "scanner walks tree"]);
}

#[test]
fn a_change_in_one_program_leaves_the_rest_of_the_workspace_alone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut reached = reach(&root, &["--changed", "crates/apps/notepad/src/lib.rs"]);
    reached.retain(|l| !l.starts_with("scanner "));
    assert_eq!(
        reached,
        ["reprise-apps", "reprise-notepad"],
        "a test that reads the whole tree goes in its crate's tests/, where it runs alone"
    );
}
