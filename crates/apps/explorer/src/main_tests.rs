use super::*;
use crate::cli::read_start;
use crate::commands::{Command, LayoutPart};
use reprisebus::instance::Handoff;
use reprisebus::testbus::until;
use reprisefs::ops::DropOp;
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

/// Holds the tests' config, terminal and `xdg-open`, away from the session's home, which tests list.
pub(crate) fn scratch() -> PathBuf {
    std::env::temp_dir().join("reprise-explorer-tests")
}

/// A temp folder that the tree shows: the default name starts with a dot.
pub(crate) fn shown_dir() -> tempfile::TempDir {
    tempfile::Builder::new().prefix("tree").tempdir().expect("a temp dir")
}

/// Leaves the Recycle Bin no drives and default settings: once per process by [`test_env`], and
/// again by a test that pointed it elsewhere, as it ends.
pub(crate) fn scratch_bin() {
    reprisefs::trash::set_mount_table(Some("/dev/null".into()));
    reprisefs::configfile::set_path(Some(scratch().join("config.toml")));
}

/// `$XDG_DATA_HOME` is process-wide, so tests that point the trash elsewhere and tests that trash
/// into the session's take turns. An Undo that takes back a copy or an extract trashes too.
pub(crate) static TRASH_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Puts the mount table, the config, the terminal and `xdg-open` in place, once per process.
pub(crate) fn test_env() {
    static SCRATCH: std::sync::Once = std::sync::Once::new();
    SCRATCH.call_once(|| {
        let state = scratch();
        scratch_bin();
        // A script opened in a test runs under this terminal, which records its arguments; started
        // with none, it leaves the token it was handed (`none` without one) in the folder it opened
        // in.
        std::fs::create_dir_all(&state).expect("mkdir");
        let argv = state.join("term-argv");
        let body = format!(
            "[ $# -eq 0 ] && printf %s \"${{XDG_ACTIVATION_TOKEN-none}}\" >opened && \
             exec mv opened opened-here\n\
             printf '%s\\n' \"$@\" >'{}'\nshift\nexec \"$@\"",
            argv.display()
        );
        reprisebus::testbus::script(&state, "term", &body);
        stand_in_xdg_open(&state.join("bin"));
        let config = state.join("config.toml");
        write_config(&config, "# None set.\n");
        reprisefs::configfile::set_path(Some(config));
    });
}

/// Puts an `xdg-open` that does nothing in `bin`, first on the process's `PATH`, so a document
/// shortcut plans on a machine without xdg-utils and a test never opens a real file.
fn stand_in_xdg_open(bin: &Path) {
    std::fs::create_dir_all(bin).expect("mkdir");
    reprisebus::testbus::script(bin, "xdg-open", "");
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path));
    let path = std::env::join_paths(dirs).expect("a PATH");
    // SAFETY: std serialises its own env access, and the callers wait on the `Once` of `test_env`.
    unsafe { std::env::set_var("PATH", path) };
}

/// [`test_env`]'s terminal, then `rest`: every config a test points the process at carries that
/// terminal, since another test's thread may start it meanwhile.
pub(crate) fn write_config(path: &Path, rest: &str) {
    let term = scratch().join("term");
    replace_file(path, &format!("terminal = \"{}\"\n{rest}", term.display()));
}

/// Through a rename, so a test reading it on another thread never sees it half written.
fn replace_file(path: &Path, text: &str) {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
    std::fs::write(&new, text).expect("write");
    std::fs::rename(&new, path).expect("rename");
}

pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
    let mut c = reprisekit::raster::Canvas::new(w, h);
    c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(0x20, 0x80, 0x40));
    reprisekit::raster::to_png(&c)
}

/// Its icon theme is a name nothing carries, so every lookup answers `None`.
pub(crate) fn test_ctx() -> Ctx {
    test_env();
    Ctx::new(
        Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size((792, 573))
}

pub(crate) fn glass(dark: bool) -> Ctx {
    glass_in(reprisekit::glass::Style::Glass, dark)
}

fn glass_in(style: reprisekit::glass::Style, dark: bool) -> Ctx {
    let mut ctx = test_ctx();
    let g = reprisekit::glass::Settings {
        mode: match dark {
            true => reprisekit::glass::Mode::Dark,
            false => reprisekit::glass::Mode::Light,
        },
        style,
        ..Default::default()
    };
    ctx.theme = reprisekit::interfaces::glass(&g);
    ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
    ctx
}

fn plain(look: reprisekit::interface::Interface) -> Ctx {
    let mut ctx = test_ctx();
    ctx.theme = reprisekit::interfaces::theme_for(look);
    ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
    ctx
}

pub(crate) fn space_drive(mount: &str, device: &str, removable: bool) -> reprisefs::places::Drive {
    reprisefs::places::Drive {
        mount: PathBuf::from(mount),
        device: device.into(),
        fs: "ext4".into(),
        removable,
        ..reprisefs::places::Drive::default()
    }
}

/// Hands `ex` the token one of its replies asked for ([`Reply::handoffs`]), as the host does.
pub(crate) fn hand(ex: &mut Explorer, token: Option<&str>, ctx: &mut Ctx) -> Reply {
    let handoff = Handoff { token: token.map(str::to_string), by_key: false };
    ex.event(MAIN, Event::Handoff(handoff), ctx)
}

pub(crate) fn test_explorer(start: Place, ctx: &mut Ctx) -> Explorer {
    Explorer::with_settings(start, Settings::default(), Vec::new().into(), None, ctx)
}

pub(crate) fn window_at(mut ctx: Ctx, start: Place) -> (Ctx, Explorer) {
    let ex = test_explorer(start, &mut ctx);
    (ctx, ex)
}

pub(crate) fn folder_window(at: impl Into<PathBuf>) -> (Ctx, Explorer) {
    window_at(test_ctx(), Place::Folder(at.into()))
}

/// Two folders of one temp dir, each with its files as (name, text).
pub(crate) fn two_folders(
    from: &[(&str, &str)],
    to: &[(&str, &str)],
) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let top = tempfile::tempdir().expect("a temp dir");
    let folder = |name: &str, files: &[(&str, &str)]| {
        let dir = top.path().join(name);
        std::fs::create_dir(&dir).expect("mkdir");
        for (file, text) in files {
            let file = dir.join(file);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("mkdir");
            std::fs::write(file, text).expect("write");
        }
        dir
    };
    let (from, to) = (folder("from", from), folder("to", to));
    (top, from, to)
}

/// Holds the reads of one of the window's gates back until it is let go or dropped.
pub(crate) struct Held {
    gate: &'static Arc<std::sync::RwLock<()>>,
    _shut: std::sync::RwLockWriteGuard<'static, ()>,
}

impl Held {
    fn at(slot: &mut Option<Arc<std::sync::RwLock<()>>>) -> Held {
        let gate: &'static Arc<std::sync::RwLock<()>> = Box::leak(Box::default());
        *slot = Some(gate.clone());
        Held { gate, _shut: gate.write().expect("a new lock") }
    }

    pub(crate) fn reads(ex: &mut Explorer) -> Held {
        Held::at(&mut ex.held)
    }

    pub(crate) fn listings(ex: &mut Explorer) -> Held {
        Held::at(&mut ex.held_listings)
    }

    /// Later reads are not held either.
    pub(crate) fn let_go(self, ex: &mut Explorer) {
        for slot in [&mut ex.held, &mut ex.held_listings] {
            slot.take_if(|gate| Arc::ptr_eq(gate, self.gate));
        }
    }

    /// [`Held::let_go`], then waits for the end of the work that the held reads started.
    pub(crate) fn run_out(self, ex: &mut Explorer) {
        let gate = self.gate;
        self.let_go(ex);
        until("the held reads end", || Arc::strong_count(gate) == 1);
    }
}

pub(crate) fn window(ex: Explorer) -> Lazy {
    Lazy { start: Start::at(ex.place.clone()), inner: Some(ex), units: TextUnits::ONE }
}

/// The Desktop folder is read once per process from the environment, so a test that acts on files
/// lists the rows over its own `dir`.
pub(crate) fn rows_over(dir: &Path, ctx: &mut Ctx) -> Explorer {
    let place = Place::Folder(dir.to_path_buf());
    let mut ex = test_explorer(place.clone(), ctx);
    let listed = place::desktop_listing(Some(dir), &reprisefs::apps::MimeDb::empty(), true);
    let sizes = shellview::listing_px(ex.sv.mode, ctx.theme.text);
    let icons = ReadIcons::read(&listed.items, sizes, ctx.icons.scale());
    let read = Read { place, listed, icons, sizes, templates: None };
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
    ex.key(key_in(sym), ctx)
}

fn item(name: &str, is_dir: bool, size: u64, kind: &str, modified: Option<i64>) -> Item {
    Item {
        name: name.to_string(),
        path: PathBuf::from("/tmp").join(name),
        is_dir,
        size,
        modified,
        kind: kind.to_string(),
        ..Item::default()
    }
}

pub(crate) fn key_in(sym: u32) -> repriseapp::KeyInput {
    repriseapp::KeyInput::pressed(sym, None, repriseapp::Mods::default())
}

/// A temp folder holding `a.txt`, selected, and the folder `sub`. `tempdir` names start with a dot,
/// so hidden entries show.
fn browse_fixture(mut ctx: Ctx) -> (Ctx, tempfile::TempDir, Explorer) {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "x").expect("write");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.folders.show_hidden = true;
    let a = ex.items.iter().position(|it| it.name == "a.txt").expect("a.txt");
    ex.sv.selection.set_only(Some(a));
    (ctx, dir, ex)
}

fn browse_state(
    ex: &Explorer,
    ctx: &Ctx,
) -> (reprisekit::controls::browsefolder::Layout, TreeView) {
    let Some(Dialog::Browse(b)) = ex.dialog() else {
        panic!("the Browse dialog is what is up");
    };
    let lay = b.bf.layout(&ex.dialog_text, ctx.base_px(), &ctx.theme.controls());
    (lay, b.bf.tree.clone())
}

/// Holds the scroll arrow at `at` of window `win` as the run loop does ([`repriseapp::App`]).
pub(crate) fn hold_arrow(
    ex: Explorer,
    win: WinId,
    at: (i32, i32),
    ctx: &mut Ctx,
    top: impl Fn(&Explorer) -> usize,
) {
    let (start, units) = (crate::Start::at(ex.place.clone()), ctx.theme.text);
    let mut app = crate::Lazy { start, inner: Some(ex), units };
    repriseapp::hold_arrow_for_tests(&mut app, win, at, ctx, |a| top(a.inner.as_ref().unwrap()));
}

pub(crate) fn press_input(x: i32, y: i32, time: u32) -> repriseapp::PointerInput {
    let mods = repriseapp::Mods::default();
    repriseapp::PointerInput::Press { x, y, button: BTN_LEFT, time, mods }
}

pub(crate) fn release_input(x: i32, y: i32) -> repriseapp::PointerInput {
    let mods = repriseapp::Mods::default();
    repriseapp::PointerInput::Release { x, y, button: BTN_LEFT, mods }
}

pub(crate) fn press_at(x: i32, y: i32, time: u32) -> Event {
    Event::Pointer(press_input(x, y, time))
}

pub(crate) fn release_at(x: i32, y: i32) -> Event {
    Event::Pointer(release_input(x, y))
}

fn click_at(ex: &mut Explorer, x: i32, y: i32, ctx: &mut Ctx) -> Reply {
    ex.dialog_event(press_at(x, y, 5000), ctx);
    ex.dialog_event(release_at(x, y), ctx)
}

/// The read can queue behind other tests' reads in the process-wide listing pool, so it gets a
/// whole [`LIST_WAIT`].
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
        assert!(std::time::Instant::now() < end, "the read landed; saw {}", seen(ex));
        std::thread::sleep(std::time::Duration::from_millis(10));
        ex.wake(ctx);
    }
}

/// The check waits only the listing wait, which a starved test thread can miss.
#[track_caller]
pub(crate) fn navigate(ex: &mut Explorer, text: &str, ctx: &mut Ctx) -> Reply {
    let mut reply = ex.run(Command::Navigate(text.into()), ctx);
    let end = std::time::Instant::now() + LIST_WAIT;
    while ex.checking.is_some() {
        assert!(std::time::Instant::now() < end, "the typed address was checked");
        std::thread::sleep(std::time::Duration::from_millis(10));
        reply = reply.and(ex.wake(ctx));
    }
    reply
}

/// Undo while a link to the empty `away` stands in place of `folder`: a box says so, nothing goes
/// there, and once the folder is back Undo can be tried again.
pub(crate) fn undo_at_a_link(ex: &mut Explorer, (folder, away): (&Path, &Path), ctx: &mut Ctx) {
    let aside = folder.with_extension("aside");
    std::fs::rename(folder, &aside).unwrap();
    std::os::unix::fs::symlink(away, folder).unwrap();
    let undo = ex.undo;
    ex.run(Command::Undo, ctx);
    ex.finish_puts(ctx);
    let failed = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.answer_failed(reprisefs::progress::Decision::Abort, ctx).map(|(_, text)| text)
    };
    let mut told = failed(ex, ctx);
    if let (None, Some(Dialog::Confirm(_))) = (&told, ex.dialog()) {
        ex.dialog_event(alt('y'), ctx);
        ex.finish_puts(ctx);
        told = failed(ex, ctx);
    }
    while let Some(d) = ex.dialog() {
        if let Dialog::Message { text, .. } = d {
            told.get_or_insert(text.text.clone());
        }
        let reply = ex.dismiss_up(ctx);
        ex.raise_waiting(reply, ctx);
    }
    assert!(told.as_ref().is_some_and(|t| t.contains("a link took the place")), "{told:?}");
    assert_eq!(std::fs::read_dir(away).unwrap().count(), 0);
    std::fs::remove_file(folder).unwrap();
    std::fs::rename(&aside, folder).unwrap();
    assert!(undo.is_some() && ex.undo == undo);
}

pub(crate) fn alt(c: char) -> Event {
    Event::Key(repriseapp::KeyInput::pressed(c as u32, Some(&c.to_string()), repriseapp::Mods::ALT))
}

/// A search through `find`, which every system has, in place of plocate or fd.
fn find_search(
    q: &reprisefs::search::Query,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<reprisefs::search::Found, reprisefs::search::Unsearchable> {
    let mut find = std::process::Command::new("find");
    find.arg(&q.root).arg("-print0");
    Ok(reprisefs::search::collect(find, q, cancel).into())
}

/// The narrowed folder, its names sorted.
fn shown(ex: &Explorer) -> Vec<String> {
    let mut n: Vec<_> = ex.items.iter().map(|it| it.name.clone()).collect();
    n.sort();
    n
}

/// Types `text` into the Search field and lets it hold still.
fn narrow_to(ex: &mut Explorer, text: &str, ctx: &mut Ctx) -> Reply {
    ex.search_focus();
    ex.navrow.search.clear();
    ex.navrow.search.key(reprisekit::textedit::EditKey::Insert(text.into()));
    let t0 = std::time::Instant::now();
    ex.follow_search_text(t0, ctx);
    ex.follow_search_text(t0 + search::NARROW_AFTER, ctx).0
}

fn opens(reply: &Reply, path: &std::path::Path) -> bool {
    reply.spawn.iter().any(|argv| argv.iter().any(|a| std::path::Path::new(a) == path))
}
