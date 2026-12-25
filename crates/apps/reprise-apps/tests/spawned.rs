//! The installed binary started again by itself. The names start with `spawned_` so a host run can
//! skip them (`cargo test -- --skip spawned_`).

#[allow(dead_code)]
#[path = "../../docview/src/fixture.rs"]
mod fixture;

use std::os::unix::process::CommandExt;
use std::process::Command;

/// Cargo's run-time value, else beside the test binary's `deps`: the compile-time path of a test
/// unit reused from another checkout names that checkout.
fn bin_path() -> std::path::PathBuf {
    std::env::var_os("CARGO_BIN_EXE_reprise-apps")
        .map(Into::into)
        .or_else(|| {
            let exe = std::env::current_exe().ok()?;
            Some(exe.parent()?.parent()?.join("reprise-apps"))
        })
        .expect("the reprise-apps program path")
}

#[test]
fn spawned_document_viewers_renderer_confines_itself_in_the_binary_of_every_program() {
    let dir = std::env::temp_dir().join(format!("reprise-apps-thumbnail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = (dir.join("in.pdf"), dir.join("out.png"));
    std::fs::write(&input, fixture::pages(&[(200, 100)])).unwrap();
    let ran = Command::new(bin_path())
        .arg0("reprise-docview")
        .args(["--thumbnail", "128"])
        .args([&input, &output])
        .output()
        .unwrap();
    let png = std::fs::read(&output).unwrap_or_default();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((side(16), side(20)), (128, 64), "the size its PNG header names");
}
