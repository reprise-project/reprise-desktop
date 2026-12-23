//! Navigation command tests over a temporary folder; kept out of `main.rs` to keep it under 800 lines.

use super::*;
use crate::commands::Command;
use reprisekit::controls::treeview::{self, Node};
use reprisekit::theme::FontConfig;

#[path = "main_tests/actions.rs"]
mod actions;
#[path = "main_tests/address.rs"]
mod address;
#[path = "main_tests/archive.rs"]
mod archive;
#[path = "main_tests/commandbar.rs"]
mod commandbar;
#[path = "main_tests/computer.rs"]
mod computer;
#[path = "main_tests/desktop.rs"]
mod desktop;
#[path = "main_tests/items.rs"]
mod items;
#[path = "main_tests/listing.rs"]
mod listing;
#[path = "main_tests/opening.rs"]
mod opening;
#[path = "main_tests/picker.rs"]
mod picker;
#[path = "main_tests/picker_folders.rs"]
mod picker_folders;
#[path = "main_tests/pointer.rs"]
mod pointer;
#[path = "main_tests/renaming.rs"]
mod renaming;
#[path = "main_tests/search_terms.rs"]
mod search_terms;
#[path = "main_tests/shell.rs"]
mod shell;
#[path = "main_tests/sizes.rs"]
mod sizes;
#[path = "main_tests/startup.rs"]
mod startup;
#[path = "main_tests/text_fit.rs"]
mod text_fit;

/// The process's scratch home for tests: state, cache, data (the Recycle Bin) and config.
pub(crate) fn scratch() -> PathBuf {
    std::env::temp_dir().join("reprise-explorer-tests")
}

/// Point the Recycle Bin at the scratch home's trash, with no drives and default settings, so a
/// test that deletes or lists the bin never reaches the developer's own. Run once per process by
/// [`test_env`], and again by a test that pointed it elsewhere, as it ends.
pub(crate) fn scratch_bin() {
    reprisefs::trash::set_mount_table(Some("/dev/null".into()));
    reprisefs::configfile::set_path(Some(scratch().join("config.toml")));
}

/// `$XDG_DATA_HOME` is process-wide, so tests that point the trash at a temporary home take turns,
/// and so do the tests that trash into the scratch one ([`scratch_bin`]), whose bin would
/// otherwise be the other test's. An Undo that takes back a copy or an extract trashes too.
pub(crate) static TRASH_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Saves land in a scratch state dir, thumbnails in a scratch cache dir and the Recycle Bin in
/// [`scratch_bin`], never the developer's own, and `xdg-open` is a stand-in
/// ([`stand_in_xdg_open`]); set once per process, before a test changes them.
pub(crate) fn test_env() {
    static SCRATCH: std::sync::Once = std::sync::Once::new();
    SCRATCH.call_once(|| {
        let state = scratch();
        // SAFETY: tests run on parallel threads, but std serialises its own
        // env access and the other `test_env` callers wait on the `Once`.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", &state);
            std::env::set_var("XDG_CACHE_HOME", state.join("cache"));
            std::env::set_var("XDG_DATA_HOME", state.join("data"));
        }
        scratch_bin();
        // A script opened in a test runs under this terminal, which records its arguments; started
        // with none, it leaves the token it was handed (`none` without one) in the folder it opened
        // in.
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(&state).expect("mkdir");
        let term = state.join("term");
        let argv = state.join("term-argv");
        let script = format!(
            "#!/bin/sh\n[ $# -eq 0 ] && printf %s \"${{XDG_ACTIVATION_TOKEN-none}}\" >opened && \
             exec mv opened opened-here\n\
             printf '%s\\n' \"$@\" >'{}'\nshift\nexec \"$@\"\n",
            argv.display()
        );
        replace_file(&term, &script);
        std::fs::set_permissions(&term, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        stand_in_xdg_open(&state.join("bin"));
        let config = state.join("config.toml");
        write_config(&config, "");
        reprisefs::configfile::set_path(Some(config));
    });
}

/// Puts an `xdg-open` that does nothing in `bin`, first on the process's `PATH`, so a document
/// shortcut plans on a machine without xdg-utils and a test never opens a real file.
fn stand_in_xdg_open(bin: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin).expect("mkdir");
    // Written whole under a name of its own, as other test processes share the folder.
    let new = bin.join(format!("xdg-open.{}", std::process::id()));
    std::fs::write(&new, "#!/bin/sh\n").expect("write");
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    std::fs::rename(&new, bin.join("xdg-open")).expect("rename");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path));
    let path = std::env::join_paths(dirs).expect("a PATH");
    // SAFETY: as in `test_env`, whose `Once` the other callers wait on.
    unsafe { std::env::set_var("PATH", path) };
}

/// Writes a config for the process to read at `path`: [`test_env`]'s terminal, then `rest`. Every
/// config a test points the process at carries that terminal, since another test's thread may
/// start it meanwhile.
pub(crate) fn write_config(path: &Path, rest: &str) {
    let term = scratch().join("term");
    replace_file(path, &format!("terminal = \"{}\"\n{rest}", term.display()));
}

/// Writes `path` whole through a rename, so a test reading it on another thread never sees it
/// half written.
fn replace_file(path: &Path, text: &str) {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
    std::fs::write(&new, text).expect("write");
    std::fs::rename(&new, path).expect("rename");
}

/// A `Ctx` for the navigation commands, in [`test_env`]; its icon theme is a name nothing carries,
/// so every lookup answers `None`.
pub(crate) fn test_ctx() -> Ctx {
    test_env();
    Ctx::new(
        Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size((792, 573))
}

/// Hands `ex` the token one of its replies asked for ([`Reply::handoffs`]), as the host does.
pub(crate) fn hand(ex: &mut Explorer, token: Option<&str>, ctx: &mut Ctx) -> Reply {
    let handoff = Handoff {
        token: token.map(str::to_string),
        by_key: false,
    };
    ex.event(MAIN, Event::Handoff(handoff), ctx)
}

/// An Explorer on default settings and no `.desktop` index.
/// An executable script `name` in `dir`, for a launcher to run by its path.
pub(crate) fn program_in(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, "#!/bin/sh\n").expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

pub(crate) fn test_explorer(start: Place, ctx: &mut Ctx) -> Explorer {
    Explorer::with_settings(start, Settings::default(), Vec::new().into(), None, ctx)
}

/// `ex` as the program its host runs.
pub(crate) fn window(ex: Explorer) -> Lazy {
    Lazy {
        start: Start {
            place: ex.place.clone(),
            dir: None,
            select: Vec::new(),
            alone: None,
            connect: None,
            search: None,
            tabs: None,
        },
        inner: Some(ex),
        units: TextUnits::ONE,
    }
}

/// The Desktop's listing over `dir`, shown as the place `dir`: the Desktop folder is read once
/// per process from the environment, so a test that acts on files lists the rows over its own.
pub(crate) fn rows_over(dir: &Path, ctx: &mut Ctx) -> Explorer {
    let place = Place::Folder(dir.to_path_buf());
    let mut ex = test_explorer(place.clone(), ctx);
    let listed = place::desktop_listing(Some(dir), &reprisefs::apps::MimeDb::empty(), true);
    let sizes = shellview::listing_px(ex.sv.mode, ctx.theme.text);
    let icons = ReadIcons::read(&listed.items, sizes, ctx.icons.scale());
    let read = Read {
        place,
        listed,
        icons,
        sizes,
        tree: Vec::new(),
        late: None,
        templates: None,
    };
    ex.show_read(read, ctx);
    ex
}

/// One program that opens text, pictures and `.exe` files, for tests that open a file.
pub(crate) fn opener_index() -> AppIndex {
    let text = "[Desktop Entry]\nType=Application\nName=Opener\nExec=opener %f\n\
                MimeType=text/plain;image/png;application/x-msdownload;\n";
    vec![
        reprisefs::apps::parse_desktop(text, &"opener.desktop".parse().unwrap()).expect("an entry"),
    ]
    .into()
}

fn press(ex: &mut Explorer, sym: u32, ctx: &mut Ctx) -> Reply {
    ex.key(
        repriseapp::KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: reprisekit::textedit::key_for(sym, false, false, None),
        },
        ctx,
    )
}

/// A bare `Item` for the pure sorting and Details tests.
fn item(name: &str, is_dir: bool, size: u64, kind: &str, modified: Option<i64>) -> Item {
    Item {
        name: name.to_string(),
        path: PathBuf::from("/tmp").join(name),
        is_dir,
        is_link: false,
        broken_link: false,
        exec: false,
        program: None,
        hidden: false,
        size,
        modified,
        mime: None,
        kind: kind.to_string(),
        describing: None,
        drive: None,
        mount_root: false,
        takes_writes: false,
        has_password: false,
        allow_launching: false,
        changed: None,
        folder_sized: false,
        trashed: None,
        shortcut: None,
    }
}

/// A key as the seat delivers it, with the edit key the toolkit derives
/// from it.
fn key_in(sym: u32) -> repriseapp::KeyInput {
    repriseapp::KeyInput {
        sym,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: reprisekit::textedit::key_for(sym, false, false, None),
    }
}

/// An Explorer on a temp folder holding `a.txt` and the folder `sub`,
/// with `a.txt` selected. `tempdir` names start with a dot, so hidden
/// entries show and the picker's tree can walk down to it.
fn browse_fixture(ctx: &mut Ctx) -> (tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), ctx);
    ex.folders.show_hidden = true;
    let a = ex
        .items
        .iter()
        .position(|it| it.name == "a.txt")
        .expect("a.txt");
    ex.sv.selection.set_only(Some(a));
    (dir, ex)
}

/// The picker's layout and a copy of its tree, for a test to aim at.
fn browse_state(
    ex: &Explorer,
    ctx: &Ctx,
) -> (reprisekit::controls::browsefolder::Layout, TreeView) {
    let Some(Dialog::Browse(b)) = ex.dialog() else {
        panic!("the Browse dialog is what is up");
    };
    let lay =
        b.bf.layout(&ex.dialog_text, ex.dialog_px, &ctx.theme.controls());
    (lay, b.bf.tree.clone())
}

fn press_at(x: i32, y: i32, time: u32) -> Event {
    Event::Pointer(repriseapp::PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time,
        mods: repriseapp::Mods::default(),
    })
}

fn release_at(x: i32, y: i32) -> Event {
    Event::Pointer(repriseapp::PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: repriseapp::Mods::default(),
    })
}

/// A left click on the picker at (`x`, `y`): the press, then the release
/// a button acts on.
fn click_at(ex: &mut Explorer, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
    ex.dialog_event(press_at(x, y, 5000), ctx);
    ex.dialog_event(release_at(x, y), ctx)
}

/// Wakes `ex` until `done` holds, for a read let go of on a listing thread. The read can queue
/// behind other tests' reads in the process-wide listing pool, so it gets a whole [`LIST_WAIT`].
#[track_caller]
pub(crate) fn wake_until(ex: &mut Explorer, ctx: &mut Ctx, done: impl Fn(&Explorer) -> bool) {
    wake_until_seen(ex, ctx, done, |_| "nothing named".into());
}

/// [`wake_until`], failing with what `seen` reads off `ex` when the wait runs out.
#[track_caller]
pub(crate) fn wake_until_seen(
    ex: &mut Explorer,
    ctx: &mut Ctx,
    done: impl Fn(&Explorer) -> bool,
    seen: impl Fn(&Explorer) -> String,
) {
    let end = std::time::Instant::now() + LIST_WAIT;
    while !done(ex) {
        assert!(
            std::time::Instant::now() < end,
            "the read landed; saw {}",
            seen(ex)
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        ex.wake(ctx);
    }
}

/// Navigate to the typed `text`, waking `ex` until the check of it answered: the replies of both.
/// The check waits only the listing wait, which a starved test thread can miss.
#[track_caller]
pub(crate) fn navigate(ex: &mut Explorer, text: &str, ctx: &mut Ctx) -> Reply {
    let mut reply = ex.run(Command::Navigate(text.into()), ctx);
    let end = std::time::Instant::now() + LIST_WAIT;
    while ex.checking.is_some() {
        assert!(
            std::time::Instant::now() < end,
            "the typed address was checked"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        reply = reply.and(ex.wake(ctx));
    }
    reply
}

/// Alt with `c`.
fn alt(c: char) -> Event {
    Event::Key(repriseapp::KeyInput {
        sym: c as u32,
        utf8: Some(c.into()),
        mods: repriseapp::Mods {
            alt: true,
            ..Default::default()
        },
        edit: Some(reprisekit::textedit::EditKey::Insert(c.into())),
    })
}

/// Whether `reply` spawns something that opens `path`.
fn opens(reply: &Reply, path: &std::path::Path) -> bool {
    reply
        .spawn
        .iter()
        .any(|argv| argv.iter().any(|a| std::path::Path::new(a) == path))
}
