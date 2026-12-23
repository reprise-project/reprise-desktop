//! Reprise Settings: a property sheet over `config.toml` and the XDG autostart directories.
//!
//! Pages are listed in `registry::GROUPS`. `--page night-light` opens on one (`--focus mouse_keys` then focuses a control there), else it opens on the page it was last left on (`winstate`), and a second start hands its page to the running sheet (`reprisebus::instance`). OK and Apply rewrite `config.toml` with `toml_edit` and the autostart files, save the Login Manager page through `pkexec` (`loginhost`) and the Region and Language page to locale.conf (`regionhost`); a change written elsewhere while the sheet is open is reread (`configwatch`). The Startup list's Add... and Remove, Quick Launch changes, the Privacy page's Forget, the Advanced page's Clear and the Backup page's Export... and Import... (`backup`, also `--export`/`--import FILE`) act at once. The Display page goes through wlr-output-management (`repriseapp::heads`); only a Yes on the Monitor Settings question writes `[[outputs]]`.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("settings");

mod additem;
mod airplanehost;
mod appearancepage;
mod apply;
mod applyjob;
mod autostart;
mod backgroundhost;
mod backgroundpage;
mod backup;
mod backuphost;
mod capturehost;
mod capturepage;
mod clipaccess;
mod colorhost;
mod configwatch;
mod contentshost;
mod cursors;
mod defaultshost;
mod defaultspage;
mod displayflow;
mod displayhost;
mod displaypage;
mod draw;
mod events;
mod eventshost;
mod filepick;
mod fonthost;
mod homeread;
pub mod import;
mod keyboardhost;
mod layoutdlg;
mod linkhost;
mod loginhost;
mod magnifierpage;
mod menuhost;
mod menupage;
mod model;
mod monitordlg;
mod navhost;
mod notifyhost;
mod notifypage;
mod outputwrite;
mod pages;
mod permissions;
mod promptsdlg;
mod providerpage;
mod proxyhost;
mod quickpage;
mod readerhost;
mod regionhost;
mod regionpage;
mod registry;
mod remotehost;
pub(crate) use reprisekit::controls::namebox as renamedlg;
mod ruledlg;
mod ruleshost;
mod rulespage;
mod saverdlg;
mod saverhost;
mod saverpage;
mod searchhost;
mod shortcutdlg;
mod sidelists;
mod soundhost;
mod startuphost;
mod tablethost;
mod tabletpage;
mod thunderbolthost;
mod wake;
mod wallpapers;
pub mod welcome;
mod windowrules;
mod winstate;

use crate::pages::Area;
use crate::registry::Page;
use filepick::Pick;
use permissions::{PermissionAnswer, PermissionList};
use repriseapp::asks::Asks;
use repriseapp::decode::Decoded;
use repriseapp::filedlg::Host;
use repriseapp::oneshot::NoticeBox;
use repriseapp::openwith::ChooserInput;
use reprisebus::instance::{self, Claim};
use repriseconf::pages::Entry;
use repriseconf::startmenu;
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{self, FileDlg};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview::{IconRows, ListView};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::openwith::{self, OpenWith};
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::icontheme::IconTheme;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, TextUnits, Theme};
use reprisekit::wallpapers::Builtin;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, TryRecvError};

use repriseapp::{App, Child, Ctx, DropForm, Event, FileDrop, PointerInput, Reply, Waker, WinId};
use reprisekit::tr;

/// The file dialog: Startup Add... and Background Browse....
const ADD_WIN: WinId = WinId::named("add");
const SHORTCUT_WIN: WinId = WinId::named("shortcut");
const COLOR_WIN: WinId = WinId::named("color");
const LAYOUT_WIN: WinId = WinId::named("layout");
const ADD_ITEM_WIN: WinId = WinId::named("add_item");
const RENAME_WIN: WinId = WinId::named("rename");
const SAVER_WIN: WinId = WinId::named("saver");
const FONT_WIN: WinId = WinId::named("font");
const RULE_WIN: WinId = WinId::named("window_rule");
const PROMPTS_WIN: WinId = WinId::named("password_prompts");

const CHOOSER_WIN: WinId = WinId::named("openwith");

/// What the program chooser picks a program for.
enum Choosing {
    /// Default Programs' Change...: the program for this file type.
    Default(String),
    /// Startup's Add...: a program to start at log on, each listed id with its desktop entry.
    Startup(Vec<(String, PathBuf)>),
}

struct Chooser {
    purpose: Choosing,
    /// The row listed for the type's `NoDisplay` default: OK on it keeps the default.
    stand_in: Option<reprisefs::apps::StandIn>,
    ow: OpenWith,
    input: ChooserInput,
    icon: Option<Canvas>,
    row_icons: Vec<Option<Canvas>>,
    icons_due: bool,
}

/// The icon themes the combo offers, under the icon roots.
fn icon_themes() -> Vec<registry::ThemeRow> {
    icon_themes_in(&IconTheme::default_roots())
}

/// Each theme folder under `roots` holding icons, by its name in the session's language
/// ([`reprisefs::icons::icon_theme_name`]), sorted; two of one name each add their folder. A folder
/// in an earlier root hides a later one.
fn icon_themes_in(roots: &[PathBuf]) -> Vec<registry::ThemeRow> {
    let locales = reprisekit::i18n::ui_locales();
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<registry::ThemeRow> = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(root) else {
            continue;
        };
        for e in rd.flatten() {
            let Some(id) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(e.path().join("index.theme")) else {
                continue;
            };
            if seen.contains(&id) {
                continue;
            }
            seen.push(id.clone());
            let index = String::from_utf8_lossy(&bytes);
            if let Some(name) = reprisefs::icons::icon_theme_name(&index, &id, locales) {
                out.push(registry::ThemeRow { id, name });
            }
        }
    }
    let names: Vec<String> = out.iter().map(|t| t.name.clone()).collect();
    for t in &mut out {
        if names.iter().filter(|n| **n == t.name).count() > 1 {
            t.name = tr!(
                "lib-icon-theme-row-with-folder",
                name = t.name.as_str(),
                folder = t.id.as_str()
            );
        }
    }
    out.sort_by_cached_key(|t| (t.name.to_lowercase(), t.id.clone()));
    out
}

/// Theme directories the compositor writes the generated GTK theme into (`GTK_SLOTS` in `src/toolkits.rs`).
const GENERATED_GTK_THEMES: [&str; 2] = ["Reprise", "Reprise-alt"];

fn qt_tools() -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).any(|d| d.join("qt6ct").is_file() || d.join("qt5ct").is_file())
}

/// The GTK themes the Programs combo offers; the generated ones stay out, the Reprise row stands for them.
fn gtk_themes() -> Vec<String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let user = reprisexdg::data_home().map(|d| d.join("themes"));
    let system = reprisexdg::data_dirs()
        .into_iter()
        .map(|d| d.join("themes"));
    let roots = (user.into_iter())
        .chain(home.map(|h| h.join(".themes")))
        .chain(system);
    let mut out = vec!["Adwaita".to_string()];
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.join("gtk-3.0").is_dir() && !p.join("gtk-4.0").is_dir() {
                continue;
            }
            if let Some(name) = e.file_name().to_str()
                && !GENERATED_GTK_THEMES.contains(&name)
                && !out.iter().any(|o| o == name)
            {
                out.push(name.to_string());
            }
        }
    }
    out.sort();
    out
}

/// The app ids of `s`'s programs.
fn program_ids(s: &model::Settings) -> Vec<String> {
    (s.programs.iter().map(|p| &p.app))
        .chain(&s.denied)
        .cloned()
        .collect()
}

/// Names of the programs `ids` name, from their `.desktop` files, which may lie under home; a
/// program without one shows as its app id.
fn app_names(ids: &[String]) -> HashMap<String, String> {
    if ids.is_empty() {
        return HashMap::new();
    }
    let entries = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
    ids.iter()
        .filter_map(|id| {
            let e = reprisefs::apps::AppId::new(id)
                .and_then(|a| reprisefs::apps::entry_for_app_id(&entries, &a, |_| true))?;
            Some((id.clone(), e.name.clone()))
        })
        .collect()
}

/// `config.toml`'s text as read from `path`, and the error message when it is unreadable or does
/// not parse; a missing file is the defaults.
fn read_config(path: &Path, text: std::io::Result<String>) -> (String, Option<String>) {
    let text = match text {
        Ok(t) => t,
        Err(e) => {
            log::warn!("read {}: {e}", path.display());
            return (
                String::new(),
                Some(tr!("lib-config-unreadable", why = e.to_string())),
            );
        }
    };
    let err = text.parse::<toml_edit::DocumentMut>().err().map(|e| {
        let line = e
            .span()
            .and_then(|r| text.get(..r.start))
            .map_or(1, |before| before.matches('\n').count() + 1);
        let what = e
            .message()
            .lines()
            .next()
            .unwrap_or("")
            .trim_end_matches('.');
        tr!(
            "lib-config-does-not-parse",
            line = line.to_string(),
            what = what.to_string()
        )
    });
    (text, err)
}

/// `config.toml`'s text; a missing file is empty.
fn config_text(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        read => read,
    }
}

/// `--page <name>` and `--focus <control id>`, in either order and with or without `=`. A name
/// a separate program took over gives that program, unless `--focus` names a control a page holds.
fn page_arg(mut args: impl Iterator<Item = String>) -> Option<(Entry, Option<String>)> {
    let (mut page, mut focus) = (None, None);
    while let Some(a) = args.next() {
        let (flag, value) = match a.split_once('=') {
            Some((f, v)) => (f.to_string(), Some(v.to_string())),
            None => (a, None),
        };
        let slot = match flag.as_str() {
            "--page" => &mut page,
            "--focus" => &mut focus,
            _ => continue,
        };
        *slot = value.or_else(|| args.next());
    }
    let name = page?;
    let Some(entry) = repriseconf::pages::named(&name) else {
        log::warn!("--page {name:?} names no page");
        return None;
    };
    let entry = match focus.as_deref() {
        Some(id) => holding(entry, id),
        None => entry,
    };
    Some((entry, focus))
}

/// `entry`, or the page whose search terms hold control `id` when `entry` is a program or a
/// page whose terms don't (a control that moved pages keeps its `--focus` callers).
fn holding(entry: Entry, id: &str) -> Entry {
    let holds = |p: &Page| p.terms().iter().any(|(i, _)| *i == id);
    if let Entry::Page(p) = entry
        && holds(&p)
    {
        return entry;
    }
    Page::all().find(holds).map_or(entry, Entry::Page)
}

/// A command line that gets the usage text instead of a window.
#[derive(Debug, PartialEq, Eq)]
enum Usage {
    Help,
    /// The first argument that is no option the program reads.
    Unknown(String),
}

/// `--help`, or an argument other than `--page`, `--focus`, `--export` and `--import` with their values.
fn usage_arg(args: &[String]) -> Option<Usage> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, joined) = a
            .split_once('=')
            .map_or((a.as_str(), false), |(f, _)| (f, true));
        match flag {
            "--help" | "-h" => return Some(Usage::Help),
            "--page" | "--focus" | "--export" | "--import" => {
                if !joined {
                    it.next();
                }
            }
            _ => return Some(Usage::Unknown(a.clone())),
        }
    }
    None
}

/// The usage text, listing every `--page` name.
fn usage() -> String {
    let pages: Vec<String> = Page::all().map(Page::slug).collect();
    tr!("lib-usage", pages = pages.join(", "))
}

#[derive(Debug, PartialEq, Eq)]
enum BackupVerb {
    Export(PathBuf),
    Import(PathBuf),
}

/// `--export FILE` or `--import FILE`, with or without `=`.
fn backup_arg(args: &[String]) -> Option<BackupVerb> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, value) = match a.split_once('=') {
            Some((f, v)) => (f, Some(v.to_string())),
            None => (a.as_str(), None),
        };
        let make = match flag {
            "--export" => BackupVerb::Export,
            "--import" => BackupVerb::Import,
            _ => continue,
        };
        return Some(make(PathBuf::from(value.or_else(|| it.next().cloned())?)));
    }
    None
}

/// Export or import without a window; the exit status.
fn run_backup(verb: BackupVerb) -> i32 {
    let roots = backup::Roots::current();
    let done = match &verb {
        BackupVerb::Export(file) => backup::export_to(file, &roots)
            .map(|()| tr!("lib-exported", path = file.display().to_string())),
        BackupVerb::Import(file) => backup::read(file).and_then(|bundle| {
            let kept = backup::import(&bundle, &roots)?;
            let list = |l: Vec<&backup::Entry>| l.iter().map(|e| (e.what)()).collect::<Vec<_>>();
            let removed = list(bundle.removes());
            let mut what = vec![list(bundle.replaces()).join(", ")];
            if !removed.is_empty() {
                what.push(tr!("lib-removed", list = removed.join(", ")));
            }
            what.retain(|w| !w.is_empty());
            let what = what.join("; ");
            Ok(tr!(
                "lib-imported",
                path = file.display().to_string(),
                what = what,
                kept = kept.display().to_string()
            ))
        }),
    };
    match done {
        Ok(line) => {
            println!("{line}");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

/// The bus name the running sheet owns; a later start sends it a `page` action.
const BUS_NAME: &str = "org.reprise.Settings";
const PAGE_ACTION: &str = "page";

/// A channel's next value; `Err` once the sender is gone.
fn take<T>(rx: &Receiver<T>) -> Result<Option<T>, ()> {
    match rx.try_recv() {
        Ok(v) => Ok(Some(v)),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err(()),
    }
}

/// What the Cursor preview was drawn for: theme, size, ground, scale and text size.
type PreviewKey = (String, i64, (Color, Color), i32, TextUnits);

struct SettingsApp {
    path: PathBuf,
    loaded: model::Settings,
    /// The keys `config.toml` sets as last read or written ([`model::keys_in`]), at any value:
    /// Restore Defaults takes a page's out even where they hold its defaults.
    in_file: Vec<repriseconf::Key>,
    /// `config.toml` as last read or written, for the keys it sets when the Interface or Style
    /// combo moves.
    config_text: String,
    want: model::Settings,
    sheet: PropSheet,
    /// Each page's hit for the search field's query (`searchhost`); empty while the field is.
    search_hits: Vec<Option<repriseconf::pages::Hit>>,
    /// The Mouse page's test folder.
    click_test: pages::ClickTest,

    entries: Vec<reprisefs::autostart::Entry>,
    /// The ids of the `entries` whose program is gone, which the list marks.
    startup_gone: std::collections::HashSet<String>,
    applied_checks: Vec<bool>,
    /// The programs the session's units start, whose entries the Startup list leaves out; read
    /// once off the loop at start (`units_reading`).
    session_units: std::collections::HashSet<PathBuf>,
    units_reading: Option<Receiver<std::collections::HashSet<PathBuf>>>,
    /// What the compositor filters `OnlyShowIn` / `NotShowIn` against.
    desktops: Vec<String>,
    /// The list's own `checks` are the pending state.
    list: ListView<IconRows>,
    /// The list width, bar width and text units the Startup columns were last filled to.
    list_fit: Option<(i32, i32, TextUnits)>,
    list_focus: bool,

    shortcuts: ListView<IconRows>,
    shortcuts_focus: bool,
    shortcut: Option<shortcutdlg::ShortcutDialog>,
    /// The Color dialog an Other... opened, with the page and the colour button it sets.
    color_dlg: Option<(repriseapp::colordlg::ColorDialog, usize, &'static str)>,
    /// The Color dialog's custom colours.
    custom_colors: [reprisekit::theme::Color; reprisekit::controls::colordlg::CUSTOM],
    /// The state file had not answered at start: what the sheet changed in it since.
    state_unread: Option<homeread::StateEdits>,
    shortcut_target: Option<model::Row>,
    app_names: HashMap<String, String>,
    /// Where desktop entries are looked up ([`linkhost::dirs`]).
    app_dirs: Vec<PathBuf>,
    /// The link rows' and page buttons' entries.
    links: linkhost::Links,

    defaults: Option<defaultspage::Defaults>,
    /// Reads and writes files under home, in order, off the loop ([`homeread`]).
    home: Option<reprisexdg::worker::Worker>,
    /// Looks for the Startup entries' programs ([`SettingsApp::programs`]).
    programs: Option<reprisexdg::worker::Worker>,
    /// The loop's waker for the workers' jobs, once the loop runs.
    home_wake: Arc<std::sync::OnceLock<Waker>>,
    /// config.toml did not answer at the start and has not been read since: the sheet shows the
    /// defaults.
    config_unread: bool,
    /// Reads on `home` that missed their wait, for the wake they land on.
    late: homeread::LateReads,
    /// The Default Programs page's read while it has not answered.
    defaults_read: Option<reprisexdg::worker::Answer<defaultspage::Defaults>>,
    /// The page's read panicked; it reads again once the page is opened again.
    defaults_panicked: bool,
    /// Default Programs' Apply writes still out, in order, each with the edits it carries; a
    /// close waits for them until `close_by`.
    defaults_writes: Vec<defaultshost::DefaultsWrite>,
    /// Writes on `home` nothing waits for; a close waits for them until `close_by`.
    writes: homeread::HomeWrites,
    /// A press's writes under home that missed their wait, until they land.
    late_writes: Option<applyjob::Late>,
    /// A close outlasted the wait for `late_writes` or a Startup Add... or reader at logon write
    /// and said so; the next close quits.
    late_told: bool,
    close_by: Option<std::time::Instant>,
    types: ListView<IconRows>,
    types_focus: bool,
    chooser: Option<Chooser>,

    permissions: ListView<IconRows>,
    permissions_focus: bool,
    permission_answers: Vec<PermissionAnswer>,
    /// Each permission row's icon name, looked up once `permission_icons_due`.
    permission_icons: Vec<Option<String>>,
    permission_icons_due: bool,
    /// Reprise's own location prompt's answers (`location.toml`).
    location_file: PathBuf,
    /// The permission list is read the first time the Privacy page shows, and again after a
    /// failed Forget; `reading_permissions` holds the read under way.
    permissions_due: bool,
    /// Set by the threads that follow the permission store and the location answers, which the
    /// list's first read starts.
    permissions_touched: Arc<AtomicBool>,
    permissions_followed: bool,
    reading_permissions: Option<Receiver<PermissionList>>,
    /// The Forget under way: the answer it drops and the job's reply.
    forgetting: Option<permissions::Forgetting>,

    /// The Flatpak installations the Clipboard Access list reads, the first time the Privacy page
    /// shows; `clip_reading` holds the read under way.
    flatpak_installs: Vec<PathBuf>,
    clip_installed: Option<Vec<clipaccess::Installed>>,
    clip_reading: Option<Receiver<Vec<clipaccess::Installed>>>,
    clip_rows: Vec<clipaccess::Row>,
    clip_icons_due: bool,

    pads: Vec<reprisebus::tray::Pad>,
    pad_picked: usize,
    pads_fresh: bool,

    /// The Notifications page's programs: those the compositor saw send notifications (asked each time
    /// the page opens, `notify_fresh`) and those the config lists.
    notify_programs: Vec<notifypage::Program>,
    notify_seen: Vec<(String, String)>,
    notify_reading: Option<Receiver<Vec<(String, String)>>>,
    /// The installed desktop entries' names of the listed programs not seen this session.
    notify_names: HashMap<String, String>,
    notify_fresh: bool,

    /// The Remote Desktop server as last read; `remote_job` holds the read or act under way,
    /// an act while `remote_acting`.
    remote: remotehost::Remote,
    remote_job: Option<Receiver<remotehost::Reading>>,
    remote_acting: bool,

    /// What `reprise-record --probe` found, asked once a run as Screen Capture first opens;
    /// `capture_job` holds the probe under way.
    capture_probe: capturepage::ProbeState,
    capture_job: Option<Receiver<capturepage::ProbeState>>,

    /// The screen reader as last read; `reader_job` holds the read or switch under way.
    reader: readerhost::Reader,
    reader_job: Option<Receiver<readerhost::Reading>>,
    reader_switching: bool,
    /// Start the screen reader when I log on as last ticked, while its writes are out on home.
    reader_logon_due: Option<bool>,

    airplane: airplanehost::Airplane,
    /// The Network page's proxy rows: the file as read and what the rows hold.
    proxy: proxyhost::Proxy,
    thunderbolt: thunderbolthost::Thunderbolt,

    /// The Region and Language page's locales and choices, read when it first opens; the account's
    /// locale.conf is `region_conf`.
    region: Option<regionhost::Region>,
    region_conf: PathBuf,
    region_read: Option<Receiver<regionhost::Reading>>,
    region_set: Option<Receiver<regionhost::Set>>,
    /// AccountsService taking the language Apply wrote; the sheet closes once it ends.
    language_set: Option<Receiver<()>>,
    quit_after_language: bool,
    /// The sheet closed while localed or boltd waits on a password prompt: the window is gone,
    /// and Settings ends once they answered and any error they brought is read.
    closing: bool,
    /// The page showed at the last look, so an opening is told from a stay.
    region_open: bool,
    contents: contentshost::Contents,
    providers: providerpage::Providers,
    events: eventshost::Events,

    /// The Login Manager page's machine settings, read when it first opens with the accounts
    /// `login_source` gives; `login_job` holds a save through `login_run` under way.
    login: Option<loginhost::Login>,
    login_files: loginhost::Files,
    login_source: fn() -> repriselogin::users::Source,
    login_run: loginhost::Run,
    /// What each event plays from each installed sound theme ([`homeread::Themes`]).
    sound_events: HashMap<String, repriseaudio::sounds::EventSounds>,
    sound_player: soundhost::Player,
    login_users: Option<Receiver<Vec<pages::AutoUser>>>,
    login_job: Option<loginhost::Saving>,
    /// The page's next read of the front's fingerprint.
    login_poll: Option<Receiver<Option<pages::Prints>>>,
    /// The pages this machine lacks the program for, kept out of the list ([`Page::installed`]).
    absent: Vec<Page>,

    xkb: Vec<reprisefs::xkb::Layout>,
    /// The layout an empty `[keyboard] layout` gives, read once at start.
    system_layout: String,
    /// What [`pages::smooth_w`] last measured.
    smooth_w: i32,
    add_layout: Option<layoutdlg::LayoutDialog>,

    add_item: Option<additem::AddItemDialog>,
    rename: Option<renamedlg::NameBox>,
    menu_icons_due: bool,
    /// Whether the Start Menu page showed the Classic tree when icons were last looked up: a
    /// page rebuilt with it needs them again.
    menu_tree: bool,
    saver_dlg: Option<saverdlg::SaverDialog>,
    prompts_dlg: Option<promptsdlg::PromptsDialog>,
    font_dlg: Option<fonthost::FontDialog>,
    /// The rule dialog, with the Window Rules row it opened on and the rule there (`None` adds one).
    rule_dlg: Option<(ruledlg::RuleDialog, Option<(usize, windowrules::Rule)>)>,
    /// The open windows as (app id, title), being asked of the compositor for the rule dialog.
    open_windows: Option<Receiver<Vec<(String, String)>>>,
    saver_preview: Option<(saverpage::Preview, std::time::Instant)>,
    saver_ticking: bool,
    /// BlueZ's paired devices, listed each time the Screen Saver and Lock page opens.
    away_devices: Vec<reprisebus::bluez::Device>,
    away_fresh: bool,
    away_reading: Option<Receiver<Vec<reprisebus::bluez::Device>>>,
    /// The Photos preview's folder and its pictures, listed once while the page stays open.
    saver_photos: Option<(String, saverhost::Photos)>,
    /// The Photos preview's next picture, decoding.
    saver_photo: Option<Receiver<Option<(PathBuf, Canvas)>>>,
    add_to_quick: bool,

    quick_dir: Option<PathBuf>,
    /// The config home whose autostart folder Startup lists and writes to.
    autostart_home: PathBuf,
    /// The system config folders whose autostart folders Startup lists.
    autostart_config_dirs: Vec<PathBuf>,
    /// Add... asked for the installed programs and the read has not landed: Add... is greyed.
    startup_reading: bool,
    /// The entry Add... wrote, by id, which the list picks and scrolls to once it shows it.
    startup_new: Option<String>,
    /// squeekboard is on `PATH`.
    osk_installed: bool,
    quick: Vec<quickpage::Launcher>,
    quick_icons_due: bool,
    controls: ControlMetrics,

    add: Option<FileDlg>,
    add_host: Host,
    add_for: Pick,

    error: NoticeBox,
    asking: Asks<backuphost::Then>,
    dialog_text: Rc<TextRenderer>,
    dialog_px: u32,
    err_icon: Option<Canvas>,
    info_icon: Option<Canvas>,
    /// The icon scale the box icons and `display.icon` were fetched at.
    icons_scale: i32,
    open_error: Option<String>,
    preview_for: Option<PreviewKey>,
    /// The Cursor preview's pointers as last read on `home`.
    pointers: Option<(cursors::Pointers, Vec<Option<Canvas>>)>,
    /// A Light or Dark preview radio was picked since the mode last moved: the Appearance sample
    /// keeps that face while a schedule turns.
    face_picked: bool,
    display: displayhost::DisplayHost,
    wallpapers: Vec<PathBuf>,
    picture: Option<backgroundpage::Picture>,
    wallpaper_icons: Option<backgroundpage::RowIcons>,
    /// The icon size the lists' and the Start menu tree's icons were last looked up at
    /// ([`reprisekit::controls::listbox::icon_px`]); None before the first.
    list_icon_px: Option<i32>,
    folder_icon: Option<Canvas>,
    /// What the Background list's last Picture fill listed, from [`backgroundpage::fill`].
    list_rows: backgroundpage::Listed,
    thumbs: Vec<(Builtin, Rc<Canvas>)>,
    thumbing: Option<Receiver<Vec<(Builtin, Canvas)>>>,
    /// The glass mode and the built-ins `thumbs` were drawn for, None before the first.
    thumbs_for: Option<(reprisekit::glass::Mode, Vec<Builtin>)>,
    /// The thumbnail worker for the Background list's own pictures, started with the first ask.
    picture_thumbs: Option<repriseapp::thumbs::Thumbs>,
    /// Those pictures' row icons, at `picture_icons_at`'s list icon size and scale.
    picture_icons: HashMap<PathBuf, Rc<Canvas>>,
    picture_icons_at: (i32, i32),
    /// The Advanced page's Clear, under way.
    clearing: Option<Receiver<reprisefs::thumbnails::Cleared>>,
    requests: Option<instance::Requests>,
    waker: Option<Waker>,
    /// Set by the `configwatch` thread when `config.toml` changed on disk.
    config_touched: Arc<AtomicBool>,
    /// Set by a `configwatch` thread when the compositor saved its layouts (`DisplayHost::layouts`).
    layouts_touched: Arc<AtomicBool>,
    scan: Option<Receiver<Vec<PathBuf>>>,
    /// The slideshow folder and its pictures, listed for the monitor.
    listed: Option<(PathBuf, Vec<PathBuf>)>,
    listing: Option<(PathBuf, Receiver<Vec<PathBuf>>)>,
    /// Follows the folder last listed; sets `slides_touched` when a file in it changes.
    folder_watch: Option<configwatch::FolderWatch>,
    slides_touched: Arc<AtomicBool>,
    /// The compositor's state file, followed for the picture its slideshow shows; None in tests.
    compositor_state: Option<PathBuf>,
    /// That file's [`repriseconf::SLIDESHOW_PICTURE`] as last read.
    slide_now: Option<PathBuf>,
    /// Set by a `configwatch` thread when the compositor's state file changed on disk.
    slide_moved: Arc<AtomicBool>,
    /// The slideshow folder picked before Picture was chosen; kept in the state file.
    last_slideshow: String,
    decoding: Option<(String, Receiver<Option<Decoded>>)>,
    state_path: Option<PathBuf>,
    /// The size the state file kept at start, which the window opens at for each text size.
    kept: winstate::Kept,
    /// The page the state file holds: the one the sheet opens on without `--page`.
    saved_page: Option<Page>,
    window: (i32, i32),
    window_dirty: bool,
    units: TextUnits,
    /// `[accessibility] text_size` now, kept beside the window size.
    text_size: u32,
    /// The control a page request named, and its page, which [`SettingsApp::take_pending_focus`]
    /// gives the keyboard and keeps in view; a key, a button press, the wheel or another page
    /// drops it.
    pending_focus: Option<wake::PendingFocus>,
    /// The open page's row still has to be scrolled into view at the first
    /// [`SettingsApp::fit_window`], once text size and window size are known.
    reveal_due: bool,
    /// A search picked a row of the open page's side list, which
    /// [`SettingsApp::show_found_row`] shows at the next draw.
    found_row_due: bool,
    /// The nav row's crumbs and the menus it opens, under a look whose glass runs under the
    /// client.
    nav: navhost::NavHost,
}

impl SettingsApp {
    fn new(
        page: Option<(Page, Option<String>)>,
        requests: Option<instance::Requests>,
    ) -> SettingsApp {
        let system = pages::system_layout(std::env::var("XKB_DEFAULT_LAYOUT").ok().as_deref());
        let mut app = SettingsApp::open(repriseconf::config_path(), system);
        app.shield_login_apply(reprisebus::polkit::is_admin());
        let state = winstate::path();
        let compositor = repriseconf::state_path();
        let (saved, slide_now) = app.read_state(state.clone(), compositor.clone());
        app.saved_page = saved.page;
        match (page, app.saved_page) {
            (Some((p, focus)), _) => _ = app.open_page(p, focus.as_deref()),
            (None, Some(p)) => _ = app.open_page(p, None),
            (None, None) => {}
        }
        app.sheet.forget_history();
        let forms = repriseapp::start_forms();
        app.sheet.set_row(navhost::glass(&forms), &forms.controls());
        app.requests = requests;
        app.text_size = repriseconf::current().accessibility.text_size;
        app.units = Theme::default().with_form_text(app.text_size).text;
        app.kept = saved.kept;
        app.window = app.initial_size();
        app.last_slideshow = saved.slideshow;
        app.custom_colors = saved.custom_colors;
        app.state_path = Some(state);
        app.slide_now = slide_now;
        app.compositor_state = Some(compositor);
        app
    }

    /// The display profiles and variable refresh config.toml keeps, as last read.
    fn saved_display_from_config(&mut self) {
        let text = &self.config_text;
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        (self.display.model).set_profiles_saved(outputwrite::read_profiles(text, home.as_deref()));
        self.display
            .model
            .set_vrr_saved(outputwrite::read_vrr(text));
    }

    /// The area the pages fill at the sheet's size now.
    fn area(&self) -> Area {
        Area::of(&self.sheet)
    }

    /// Lay the sheet out for a main window of client `size`: the sheet
    /// takes it (no smaller than its smallest), every page takes the
    /// layout its builder gives it there, and the Cursor preview is
    /// drawn again at its new size. What the controls hold stays. A window
    /// smaller than the smallest sheet shows it scrolled. True when
    /// anything moved.
    fn fit_window(&mut self, size: (i32, i32)) -> bool {
        let size = (size.0, size.1 - self.sheet.row_height());
        let (u, min) = (self.units, self.smallest_sheet());
        let shown = (u.within(size.0), u.within(size.1));
        let size = (shown.0.max(min.0), shown.1.max(min.1));
        let reveal = std::mem::take(&mut self.reveal_due);
        if size == self.sheet.size && Area::shown(&self.sheet, shown) == self.area() {
            if !self.sheet.fit(shown) && !reveal {
                return false;
            }
            // A shorter window shortens the page list too.
            self.sheet.reveal_open();
            return true;
        }
        self.sheet.resize(size);
        let a = Area::shown(&self.sheet, shown);
        let offset = self.sheet.page_offset();
        let src = registry::Sources {
            icon_themes: &[],
            gtk_themes: &[],
            qt_tools: false,
            cursor_themes: &[],
            sound_themes: &[],
            layouts: &[],
            models: &[],
            system_layout: &self.system_layout,
            heads: &[],
            smooth_w: self.smooth_w,
        };
        for p in Page::all() {
            // The pages built from what they show are built from it here
            // too, so the template has the controls the page has.
            let template = match p {
                Page::Appearance => appearancepage::page(&self.want, a),
                Page::ScreenCapture => {
                    let template = capturepage::page(&self.want, a);
                    capturepage::follow_foot(&mut self.sheet.pages[p.index()], &template);
                    template
                }
                Page::StartMenu => menupage::page(a, self.want.startmenu_style == "classic"),
                Page::Display => displaypage::page(&self.display.model, a),
                Page::Tablet => {
                    tabletpage::page(a, &self.pads, self.pad_picked, &self.want.tablet_pads)
                }
                Page::RemoteDesktop => {
                    let machine = self.remote.manager.then(pages::Prints::default);
                    pages::remote_desktop(a, None, false, machine.as_ref())
                }
                _ => registry::build(p, &src, a),
            };
            self.sheet.pages[p.index()].take_layout(&template, offset);
        }
        self.preview_for = None;
        self.sheet.fit(shown);
        self.sheet.reveal_open();
        true
    }

    /// Take the text size the forms draw at, and lay the sheet out at it before the next draw.
    fn follow_text(&mut self, ctx: &Ctx) {
        let forms = ctx.forms();
        self.units = forms.text;
        self.dialog_px = ctx.base_px();
        self.text_size = ctx.text_size;
        self.sheet.drawn_with(&Paint {
            s: 1,
            ..forms.paint()
        });
        self.sheet.fit_list(&ctx.text, forms.fonts.size_px);
        let smooth_w = pages::smooth_w(&ctx.text, &forms);
        if smooth_w != self.smooth_w {
            self.smooth_w = smooth_w;
            let page = pages::fonts_and_icons(self.area(), &[], &[], false, smooth_w);
            let offset = self.sheet.page_offset();
            self.sheet.pages[Page::FontsAndIcons.index()].take_layout(&page, offset);
        }
        self.sheet
            .set_row(navhost::glass(&ctx.theme), &forms.controls());
    }

    /// The sheet at its smallest, at 100%: the pages at [`Area::MIN`] beside the list.
    fn smallest_sheet(&self) -> (i32, i32) {
        Area::MIN.sheet_size(self.sheet.list_advance())
    }

    /// The smallest main window: the smallest sheet grown with the text, under the nav row.
    fn min_window(&self) -> (i32, i32) {
        let (w, h) = self.units.size(self.smallest_sheet());
        (w, h + self.sheet.row_height())
    }

    /// A dialog's forms theme on `base`: the dialog font at the text size.
    fn dialog_theme(&self, base: &Theme) -> Theme {
        let mut t = base.clone();
        t.text = self.units;
        t.fonts.size_px = self.units.px(self.dialog_px);
        t
    }

    /// The dialog an error raised now covers: the question, then Browse... over the chooser,
    /// then the one dialog the main window opened.
    fn dialog_up(&self) -> Option<WinId> {
        self.dialogs_up().next()
    }

    /// Every dialog up, in [`SettingsApp::dialog_up`]'s order.
    fn dialogs_up(&self) -> impl Iterator<Item = WinId> {
        let open = [
            (self.add.is_some(), ADD_WIN),
            (self.chooser.is_some(), CHOOSER_WIN),
            (
                self.display.flow.question.is_some(),
                displayhost::MONITOR_WIN,
            ),
            (self.color_dlg.is_some(), COLOR_WIN),
            (self.shortcut.is_some(), SHORTCUT_WIN),
            (self.add_layout.is_some(), LAYOUT_WIN),
            (self.add_item.is_some(), ADD_ITEM_WIN),
            (self.rename.is_some(), RENAME_WIN),
            (self.saver_dlg.is_some(), SAVER_WIN),
            (self.font_dlg.is_some(), FONT_WIN),
            (self.rule_dlg.is_some(), RULE_WIN),
            (self.prompts_dlg.is_some(), PROMPTS_WIN),
        ];
        (self.asking.win().into_iter())
            .chain(open.into_iter().filter(|&(up, _)| up).map(|(_, w)| w))
    }

    /// Keep the window's size and the page it shows for the next run, off the loop.
    fn save_window(&mut self) {
        let page = Page::all().nth(self.sheet.tabs.open);
        if page != self.saved_page
            && let Some(page) = page
        {
            self.keep_state(|e| e.page(page));
            self.saved_page = Some(page);
        }
        if !self.window_dirty {
            return;
        }
        self.window_dirty = false;
        let (window, text_size) = (self.window, self.text_size);
        self.keep_state(|e| e.window(window, text_size));
    }

    /// The app on the config at `path`; `system_layout` is what an empty `[keyboard] layout` gives.
    fn open(path: PathBuf, system_layout: String) -> SettingsApp {
        let home_wake = Arc::default();
        SettingsApp::open_on(homeread::worker(&home_wake), home_wake, path, system_layout)
    }

    /// [`SettingsApp::open`] reading the files under home on `home`, which wakes the loop
    /// through `home_wake`. config.toml and the theme folders are read within
    /// [`homeread::HOME_WAIT`]; past it the sheet opens on the defaults and no themes, and takes
    /// them in on the wake their read lands on.
    fn open_on(
        home: reprisexdg::worker::Worker,
        home_wake: Arc<std::sync::OnceLock<Waker>>,
        path: PathBuf,
        system_layout: String,
    ) -> SettingsApp {
        let late = homeread::LateReads::default();
        let config = {
            let path = path.clone();
            homeread::ask(
                &home,
                "config",
                homeread::HOME_WAIT,
                &late.config,
                move || (0, config_text(&path)),
            )
        };
        let config_unread = config.is_none();
        let (text, open_error) = match config {
            Some((_, text)) => read_config(&path, text),
            None => {
                log::warn!(
                    "{} does not answer; the sheet shows the defaults until it does",
                    path.display()
                );
                (String::new(), None)
            }
        };
        let themes = homeread::ask(
            &home,
            "themes",
            homeread::HOME_WAIT,
            &late.themes,
            homeread::Themes::read,
        )
        .unwrap_or_else(|| {
            log::warn!("the theme folders do not answer; their themes show once they do");
            homeread::Themes::default()
        });
        let loaded = model::load(&text);
        let in_file = model::keys_in(&text);
        let (xkb, models) = reprisefs::xkb::load_with_models("");
        let mut sheet = registry::sheet(
            &loaded,
            &registry::Sources {
                icon_themes: &themes.icons,
                gtk_themes: &themes.gtk,
                qt_tools: themes.qt_tools,
                cursor_themes: &themes.cursors,
                sound_themes: &themes.sounds,
                layouts: &xkb,
                models: &models,
                system_layout: &system_layout,
                heads: &[],
                smooth_w: pages::SMOOTH_W,
            },
        );
        let wallpapers: Vec<PathBuf> = wallpapers::expand(&loaded.wallpaper)
            .filter(|_| backgroundpage::builtin(&loaded.wallpaper).is_none())
            .into_iter()
            .collect();
        let list_rows = backgroundpage::fill(
            &mut sheet.pages[Page::Background.index()],
            &backgroundpage::Target::All,
            &wallpapers,
            &loaded.wallpaper,
            None,
            &[],
        );
        let dialog_text = repriseapp::start_text();
        let dialog_px = repriseapp::start_px();
        let mut app = SettingsApp {
            path,
            want: loaded.clone(),
            loaded,
            in_file,
            config_text: text.clone(),
            sheet,
            search_hits: Vec::new(),
            click_test: pages::ClickTest::default(),
            entries: Vec::new(),
            startup_gone: Default::default(),
            applied_checks: Vec::new(),
            session_units: Default::default(),
            units_reading: None,
            desktops: reprisefs::autostart::desktop_names(
                std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
            ),
            list: pages::new_list(),
            list_fit: None,
            list_focus: false,
            shortcuts: pages::new_shortcut_list(),
            shortcuts_focus: false,
            shortcut: None,
            color_dlg: None,
            custom_colors: [reprisekit::theme::Color::rgb(0xFF, 0xFF, 0xFF);
                reprisekit::controls::colordlg::CUSTOM],
            state_unread: None,
            shortcut_target: None,
            app_names: HashMap::new(),
            app_dirs: linkhost::dirs(),
            links: linkhost::Links::default(),
            defaults: None,
            home: Some(home),
            programs: None,
            home_wake,
            late,
            config_unread,
            defaults_read: None,
            defaults_panicked: false,
            defaults_writes: Vec::new(),
            writes: homeread::HomeWrites::default(),
            late_writes: None,
            late_told: false,
            close_by: None,
            pads: Vec::new(),
            pad_picked: 0,
            pads_fresh: false,
            notify_programs: Vec::new(),
            notify_seen: Vec::new(),
            notify_names: HashMap::new(),
            notify_fresh: false,
            notify_reading: None,
            remote: remotehost::Remote::default(),
            remote_job: None,
            remote_acting: false,
            capture_probe: capturepage::ProbeState::Unknown,
            capture_job: None,
            reader: readerhost::Reader::default(),
            reader_job: None,
            reader_switching: false,
            reader_logon_due: None,
            airplane: airplanehost::Airplane::default(),
            proxy: proxyhost::Proxy::session(),
            region: None,
            region_conf: reprisefs::region::user_conf(),
            region_read: None,
            region_set: None,
            language_set: None,
            quit_after_language: false,
            closing: false,
            region_open: false,
            contents: contentshost::Contents::default(),
            events: eventshost::Events::default(),
            thunderbolt: thunderbolthost::Thunderbolt::default(),
            providers: providerpage::Providers::default(),
            login: None,
            login_files: loginhost::Files::default(),
            login_source: loginhost::machine_users,
            login_run: loginhost::pkexec,
            sound_events: themes.sound_events.clone(),
            sound_player: repriseaudio::sounds::play,
            login_users: None,
            login_job: None,
            login_poll: None,
            absent: absent_pages(),
            types: defaultspage::new_list(),
            types_focus: false,
            chooser: None,
            permissions: pages::new_permission_list(),
            permissions_focus: false,
            permission_answers: Vec::new(),
            permission_icons: Vec::new(),
            permission_icons_due: false,
            location_file: repriseconf::location::path(),
            permissions_due: true,
            permissions_touched: Arc::default(),
            permissions_followed: false,
            reading_permissions: None,
            forgetting: None,
            flatpak_installs: if cfg!(test) {
                Vec::new()
            } else {
                reprisefs::flatpak::installations()
            },
            clip_installed: None,
            clip_reading: None,
            clip_rows: Vec::new(),
            clip_icons_due: false,
            xkb,
            system_layout,
            smooth_w: pages::SMOOTH_W,
            add_layout: None,
            add_item: None,
            rename: None,
            saver_dlg: None,
            prompts_dlg: None,
            font_dlg: None,
            rule_dlg: None,
            open_windows: None,
            saver_preview: None,
            saver_ticking: false,
            away_devices: Vec::new(),
            away_fresh: false,
            away_reading: None,
            saver_photos: None,
            saver_photo: None,
            menu_icons_due: true,
            menu_tree: false,
            add_to_quick: false,
            quick_dir: reprisefs::quicklaunch::dir(),
            autostart_home: reprisexdg::config_home().unwrap_or_default(),
            autostart_config_dirs: reprisexdg::config_dirs(),
            startup_reading: false,
            startup_new: None,
            osk_installed: themes.squeekboard,
            quick: Vec::new(),
            quick_icons_due: true,
            controls: ControlMetrics::CLASSIC,
            add: None,
            add_host: Host::default(),
            add_for: Pick::Autostart,
            error: NoticeBox::default(),
            asking: Asks::default(),
            dialog_text,
            dialog_px,
            err_icon: None,
            info_icon: None,
            icons_scale: 0,
            open_error,
            preview_for: None,
            pointers: None,
            face_picked: false,
            display: displayhost::DisplayHost {
                layouts: layouts_file(),
                ..Default::default()
            },
            wallpapers,
            picture: None,
            wallpaper_icons: None,
            list_icon_px: None,
            folder_icon: None,
            list_rows,
            thumbs: Vec::new(),
            thumbing: None,
            thumbs_for: None,
            picture_thumbs: None,
            picture_icons: HashMap::new(),
            picture_icons_at: (0, 0),
            clearing: None,
            requests: None,
            waker: None,
            config_touched: Arc::default(),
            layouts_touched: Arc::default(),
            scan: None,
            listed: None,
            listing: None,
            folder_watch: None,
            slides_touched: Arc::default(),
            compositor_state: None,
            slide_now: None,
            slide_moved: Arc::default(),
            last_slideshow: String::new(),
            decoding: None,
            state_path: None,
            kept: winstate::Kept {
                size: Area::MIN.sheet_size(pages::LIST_ADVANCE),
                text_size: None,
            },
            saved_page: None,
            window: Area::MIN.sheet_size(pages::LIST_ADVANCE),
            window_dirty: false,
            units: TextUnits::ONE,
            text_size: 100,
            pending_focus: None,
            reveal_due: true,
            found_row_due: false,
            nav: navhost::NavHost::default(),
        };
        app.saved_display_from_config();
        app.read_proxy();
        app.rescan();
        app.read_app_names();
        app.fill_shortcuts();
        app.sync_restore();
        app.quick_reload(None);
        app.show_monitor();
        app.find_links();
        app.search("");
        app
    }

    /// Looks up the names of the programs the sheet binds on the home worker. Past
    /// [`homeread::HOME_WAIT`] they show as their app ids until the names land.
    fn read_app_names(&mut self) {
        let ids = program_ids(&self.want);
        if ids.is_empty() {
            self.app_names.clear();
            return;
        }
        let read = move || app_names(&ids);
        if let Some(names) = self.ask_home("app-names", |l| &l.app_names, read) {
            self.app_names = names;
        }
    }

    fn refresh_preview(&mut self, ground: (Color, Color), scale: i32) {
        let key = (
            self.want.cursor_theme.clone(),
            self.want.cursor_size,
            ground,
            scale,
            self.units,
        );
        if self.preview_for.as_ref() == Some(&key) {
            return;
        }
        let size = pages::preview_size(self.area(), self.units);
        let want = cursors::Pointers::of(&key.0, key.1, size, scale);
        let read = match &self.pointers {
            Some((have, read)) if *have == want => Some(read.clone()),
            _ => {
                let p = want.clone();
                let read = self.ask_home(
                    "cursor-pointers",
                    |l| &l.pointers,
                    move || (p.clone(), p.load()),
                );
                read.map(|(p, read)| self.pointers.insert((p, read)).1.clone())
            }
        };
        let (area, rows) = (self.area(), want.rows_height(size));
        let page = &mut self.sheet.pages[Page::Cursor.index()];
        let size = pages::fit_preview(page, area, self.units, rows);
        let pic = want.draw(read.as_deref().unwrap_or_default(), size, ground);
        page.set_picture(pages::CURSOR_PREVIEW, pic);
        self.preview_for = Some(key);
    }

    fn edit_file(&self) -> Reply {
        let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
        let globs = reprisefs::apps::mime_globs();
        let open = reprisefs::props::open_in(&self.path, &globs, &apps, &self.want.terminal);
        // Settings has no Open With: a type with no program goes to xdg-open.
        let open = open.map(|open| {
            open.unwrap_or_else(|| reprisefs::props::Opening {
                argv: reprisefs::apps::open_argv_for(&self.path),
                app: None,
                dir: None,
            })
        });
        match open {
            Ok(open) => Reply {
                redraw: true,
                spawn: vec![open.argv],
                spawn_app: open.app.map(|a| a.app_id()),
                spawn_dir: open.dir,
                ..Default::default()
            },
            Err(refused) => {
                log::warn!("{refused}");
                Reply::none()
            }
        }
    }

    /// Remove drops a user entry's file at once; a system entry only unchecks.
    fn remove_selected(&mut self) -> Reply {
        let Some(e) = self
            .list
            .selection
            .picked()
            .and_then(|i| self.entries.get(i))
            .cloned()
        else {
            return Reply::none();
        };
        match autostart::remove(&self.user_autostart(), &e) {
            Ok(()) => self.rescan(),
            Err(err) => {
                log::warn!("remove {}: {err}", e.id);
                self.fail(&tr!(
                    "lib-cannot-remove",
                    name = e.name.to_string(),
                    why = err.to_string()
                ));
            }
        }
        self.sync_apply();
        Reply::redraw()
    }
}

impl App for SettingsApp {
    fn title(&self) -> String {
        tr!("lib-reprise-settings")
    }

    fn app_id(&self) -> String {
        "reprise.settings".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.kept.at(self.text_size, self.min_window())
    }

    fn children(&self) -> Vec<Child> {
        let mut kids = Vec::new();
        if self.add.is_some() {
            kids.push(Child {
                id: ADD_WIN,
                title: match self.add_for {
                    Pick::Autostart => tr!("lib-add"),
                    Pick::Wallpaper | Pick::LoginBackground => tr!("lib-browse"),
                    Pick::SlideFolder | Pick::SaverFolder => tr!("lib-browse-for-folder"),
                    Pick::Program | Pick::Prompt => tr!("lib-browse"),
                    Pick::Export => tr!("lib-export"),
                    Pick::Import => tr!("lib-import"),
                },
                size: self.add.as_ref().map_or(filedlg::CLIENT, |d| d.client()),
                fixed: false,
                modal: true,
            });
        }
        if let Some((d, ..)) = &self.color_dlg {
            kids.push(d.child(COLOR_WIN, self.units));
        }
        if let Some(d) = &self.shortcut {
            kids.push(Child {
                id: SHORTCUT_WIN,
                title: d.title.clone(),
                size: self.units.size(shortcutdlg::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if self.add_layout.is_some() {
            kids.push(Child {
                id: LAYOUT_WIN,
                title: tr!("lib-add-layout"),
                size: self.units.size(layoutdlg::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if self.add_item.is_some() {
            kids.push(Child {
                id: ADD_ITEM_WIN,
                title: tr!("lib-add-item"),
                size: self.units.size(additem::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if self.rename.is_some() {
            kids.push(Child {
                id: RENAME_WIN,
                title: tr!("lib-rename"),
                size: self.units.size(renamedlg::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if self.font_dlg.is_some() {
            kids.push(repriseapp::fontdlg::child(FONT_WIN, self.units));
        }
        if let Some(d) = &self.saver_dlg {
            kids.push(Child {
                id: SAVER_WIN,
                title: d.title(),
                size: self.units.size(d.client),
                fixed: true,
                modal: true,
            });
        }
        if let Some((d, _)) = &self.rule_dlg {
            kids.push(Child {
                id: RULE_WIN,
                title: d.title.clone(),
                size: self.units.size(ruledlg::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if let Some(d) = &self.prompts_dlg {
            kids.push(Child {
                id: PROMPTS_WIN,
                title: d.title(),
                size: self.units.size(promptsdlg::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if self.display.flow.question.is_some() {
            kids.push(Child {
                id: displayhost::MONITOR_WIN,
                title: tr!("lib-monitor-settings"),
                size: self.units.size(monitordlg::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if let Some(c) = &self.chooser {
            kids.push(Child {
                id: CHOOSER_WIN,
                title: match c.purpose {
                    Choosing::Default(_) => openwith::title(),
                    Choosing::Startup(_) => tr!("lib-add"),
                },
                size: self.units.size(openwith::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        kids.extend(
            self.asking
                .child(&self.dialog_text, &self.dialog_theme(&Theme::default())),
        );
        kids.extend(
            self.error
                .child(&self.dialog_text, &self.dialog_theme(&Theme::default())),
        );
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dialog_text = ctx.text.clone();
        self.controls = ctx.theme.look.controls_at_100();
        self.follow_text(ctx);
        let main = win == repriseapp::MAIN;
        let moved = main && self.fit_window(ctx.size);
        match ev {
            // A maximized window's size is the screen's and one at its pick the program's
            // (held inside the work area or not): neither is one to open at next time.
            Event::Resized if main && !ctx.maximized && !ctx.at_pick && ctx.size != self.window => {
                self.window = ctx.size;
                self.window_dirty = true;
            }
            Event::Focus(false) if main => self.save_window(),
            Event::Key(_)
            | Event::Pointer(
                PointerInput::Press { .. }
                | PointerInput::Scroll { .. }
                | PointerInput::ScrollAcross { .. },
            ) => self.pending_focus = None,
            Event::StartFailed { title, text } => {
                let icon = self.err_icon.clone();
                self.error.show(&title, text, icon);
                return Reply::redraw();
            }
            _ => {}
        }
        let focused = main && self.take_pending_focus(moved);
        self.prime_nav_icon(ctx);
        let mut reply = self.route(win, ev, ctx);
        if main {
            repriseapp::keys::note_tip(self.sheet.open().tip_waiting());
        }
        reply.redraw |= moved || focused;
        if let Some((m, under)) = self.nav.asked.take() {
            reply = reply.and(self.open_nav_menu(m, under, ctx));
        }
        self.sync_trail();
        if let Some(press) = self.display.pending.take() {
            let r = self.start_display(press, &mut ctx.heads);
            reply.quit |= r.quit;
            reply.redraw_all |= r.redraw_all;
        }
        self.ensure_defaults();
        self.ensure_permissions();
        self.ensure_remote();
        self.ensure_capture();
        self.ensure_reader();
        self.ensure_airplane();
        self.ensure_region();
        self.ensure_contents();
        self.ensure_events();
        self.ensure_sensor();
        self.ensure_thunderbolt();
        self.ensure_login();
        if win == repriseapp::MAIN
            && !self.saver_ticking
            && self.sheet.tabs.open == Page::ScreenSaverLock.index()
        {
            self.saver_ticking = true;
            reply.tick = true;
        }
        reply.redraw |= self.ensure_pads();
        reply.redraw |= self.ensure_notify_programs();
        reply.redraw |= self.ensure_clip_apps();
        reply.redraw |= self.ensure_providers();
        reply.redraw |= self.ensure_away_devices();
        self.prime_icons(ctx);
        reply.quit = self.quit_now(reply.quit || self.closed());
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = ctx.text.clone();
        self.follow_text(ctx);
        if !self.face_picked {
            appearancepage::follow_session(&mut self.sheet, &self.want);
        }
        self.thumbs_follow_mode(ctx);
        if win == repriseapp::MAIN {
            let moved = self.fit_window(ctx.size);
            self.ask_picture_thumbs(ctx);
            self.take_pending_focus(moved);
            self.show_found_row(ctx);
        }
        self.paint(win, c, ctx);
    }

    fn start(&mut self, waker: Waker) -> repriseapp::Start {
        if let Some(r) = &self.requests {
            let w = waker.clone();
            r.wake_with(move || w.wake());
            // For a request that came before the loop ran.
            waker.wake();
        }
        let w = waker.clone();
        let touched = self.config_touched.clone();
        configwatch::spawn("reprise-settings-config", &self.path, touched, move || {
            w.wake()
        });
        let w = waker.clone();
        let touched = self.layouts_touched.clone();
        let layouts = &self.display.layouts;
        configwatch::spawn("reprise-settings-layouts", layouts, touched, move || {
            w.wake()
        });
        if let Some(path) = &self.compositor_state {
            let w = waker.clone();
            let moved = self.slide_moved.clone();
            configwatch::spawn("reprise-settings-state", path, moved, move || w.wake());
        }
        let w = waker.clone();
        match configwatch::FolderWatch::spawn(self.slides_touched.clone(), move || w.wake()) {
            Ok(watch) => self.folder_watch = Some(watch),
            Err(e) => log::warn!("the slideshow folder is not watched: {e}"),
        }
        let _ = self.home_wake.set(waker.clone());
        if self.home.is_some() {
            // For a read on home that landed before the loop ran.
            waker.wake();
        }
        self.waker = Some(waker);
        self.units_reading = Some(self.spawn(reprisebus::units::session_programs));
        let had = self.wallpapers.clone();
        self.scan = Some(self.spawn(move || {
            wallpapers::merge(
                wallpapers::scan(&wallpapers::dirs(), &wallpapers::skipped()),
                &had,
            )
        }));
        self.want_preview();
        self.scan_profiles();
        repriseapp::Start::Continue
    }
}

impl repriseapp::Extended for SettingsApp {
    /// The page the sheet shows.
    fn reopen(&self, win: WinId) -> Option<String> {
        let page = Page::all()
            .nth(self.sheet.tabs.open)
            .filter(|_| win == repriseapp::MAIN)?;
        Some(format!("--page={}", page.slug()))
    }

    /// The nav row names the page, so the caption shows neither the icon nor the title.
    fn bare_caption(&self, win: WinId, theme: &Theme) -> bool {
        win == repriseapp::MAIN && navhost::glass(theme)
    }

    /// The pages are laid out at 100% and grow by their sheet's own units over a 100% theme
    /// (`units().px(theme px)`); a theme already at the text size would grow them twice.
    fn text_sized(&self) -> bool {
        false
    }

    fn follow_scale(&mut self, win: WinId, _scale: i32, ctx: &mut Ctx) {
        if win == repriseapp::MAIN {
            self.prime_nav_icon(ctx);
        }
    }

    fn hidden(&self) -> bool {
        self.closing
    }

    fn caption(&self, win: WinId) -> repriseapp::Caption {
        match win {
            CHOOSER_WIN => repriseapp::Caption::Help,
            _ => repriseapp::Caption::Window,
        }
    }

    /// Ended from outside (SIGTERM, a lost connection): the window's size and page are kept as a
    /// close keeps them, waiting for the writes on home nothing waited for as long as the rescue
    /// allows. Unapplied changes are not written, and an Apply still landing is not waited for.
    fn emergency(&mut self) {
        self.save_window();
        self.flush_writes(std::time::Instant::now() + repriseapp::rescue_wait());
    }

    /// Browse... and Add... cover the chooser, the screen saver settings or Password Prompts they
    /// came from. An error covers the dialog that was up when it was raised, or once that dialog
    /// has closed, the window that dialog covered.
    fn parent(&self, win: WinId) -> Option<WinId> {
        if win == ADD_WIN
            && matches!(self.add_for, Pick::Program | Pick::Autostart)
            && self.chooser.is_some()
        {
            return Some(CHOOSER_WIN);
        }
        if win == ADD_WIN && self.add_for == Pick::SaverFolder && self.saver_dlg.is_some() {
            return Some(SAVER_WIN);
        }
        if win == ADD_WIN && self.add_for == Pick::Prompt && self.prompts_dlg.is_some() {
            return Some(PROMPTS_WIN);
        }
        if let Some(over) = self.error.parent(win) {
            if over == repriseapp::MAIN || self.dialogs_up().any(|w| w == over) {
                return Some(over);
            }
            return self.parent(over);
        }
        Some(repriseapp::MAIN)
    }

    /// Smallest sizes: the sheet's pages at their smallest, the file dialog's opening size.
    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match &self.add {
            _ if win == repriseapp::MAIN => Some(self.min_window()),
            Some(d) if win == ADD_WIN => Some(d.min_client()),
            _ => None,
        }
    }

    fn shortcuts_inhibited(&self) -> Option<WinId> {
        self.shortcut
            .as_ref()
            .filter(|d| d.capturing())
            .map(|_| SHORTCUT_WIN)
    }

    fn output_management(&self) -> bool {
        true
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            repriseapp::MAIN => self.sheet.open_mut(),
            SHORTCUT_WIN => &mut self.shortcut.as_mut()?.form,
            ADD_ITEM_WIN => &mut self.add_item.as_mut()?.form,
            RENAME_WIN => &mut self.rename.as_mut()?.form,
            SAVER_WIN => &mut self.saver_dlg.as_mut()?.form,
            PROMPTS_WIN => &mut self.prompts_dlg.as_mut()?.form,
            RULE_WIN => &mut self.rule_dlg.as_mut()?.0.form,
            _ => return None,
        };
        Some(DropForm { form, px: None })
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == repriseapp::MAIN && self.nav.menu.is_some() {
            return Some(Box::new(&mut self.nav.menu));
        }
        if win == LAYOUT_WIN {
            return Some(Box::new(&mut self.add_layout.as_mut()?.form));
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        if win == repriseapp::MAIN {
            return Some(repriseapp::ReaderForm::Sheet(&mut self.sheet));
        }
        self.drop_form(win).map(repriseapp::ReaderForm::Form)
    }

    /// A control a reader focuses on the page takes the keyboard from a side list too.
    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        let changed = repriseapp::reader_forms(self, win, act, ctx);
        if changed && win == repriseapp::MAIN && self.sheet.open().focus().is_some() {
            self.blur_side_lists();
        }
        changed
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        (win == ADD_WIN).then_some(FileDrop {
            dlg: self.add.as_mut()?,
            host: &mut self.add_host,
        })
    }

    /// The side lists let go too, the Add Layout dialog's form and the Color dialog.
    fn cancel_pointer(&mut self, win: WinId) {
        match win {
            repriseapp::MAIN => {
                for list in self.side_lists() {
                    list.cancel_pointer();
                }
            }
            LAYOUT_WIN => {
                if let Some(d) = self.add_layout.as_mut() {
                    d.form.cancel_pointer();
                }
            }
            COLOR_WIN => {
                if let Some((d, ..)) = self.color_dlg.as_mut() {
                    d.cancel_pointer();
                }
            }
            _ => {}
        }
        repriseapp::reader_cancel_pointer(self, win);
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        self.describe(win, tree, ctx);
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let args: Vec<String> = args
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match usage_arg(&args) {
        Some(Usage::Help) => {
            println!("{}", usage());
            return;
        }
        Some(Usage::Unknown(a)) => {
            eprintln!("{}\n{}", tr!("lib-unknown-option", option = a), usage());
            std::process::exit(2);
        }
        None => {}
    }
    if let Some(verb) = backup_arg(&args) {
        std::process::exit(run_backup(verb));
    }
    let page = match page_arg(args.into_iter()) {
        Some((Entry::Program(id), _)) => match linkhost::start(id) {
            linkhost::Start::Started => return,
            linkhost::Start::Unread => {
                log::warn!(
                    "--page: {id}'s desktop entry or folder did not answer in time; not started"
                );
                return;
            }
            linkhost::Start::Failed => {
                log::warn!("--page: {id} is not installed");
                None
            }
        },
        Some((Entry::Page(p), focus)) => Some((p, focus)),
        None => None,
    };
    let action = page.as_ref().map(|(p, focus)| {
        let params = std::iter::once(p.slug()).chain(focus.clone()).collect();
        (PAGE_ACTION.to_string(), params)
    });
    let requests = match instance::claim(BUS_NAME, action) {
        Claim::First(r) => Some(r),
        Claim::Handed => return,
        Claim::Alone => None,
    };
    repriseapp::run(Box::new(SettingsApp::new(page, requests))).unwrap_or_else(|e| e.exit());
}

/// The pages whose program this machine lacks; none under test.
fn absent_pages() -> Vec<Page> {
    if cfg!(test) {
        return Vec::new();
    }
    Page::all().filter(|p| !p.installed()).collect()
}

/// The compositor's saved layouts; in tests a file of the test process's own.
fn layouts_file() -> std::path::PathBuf {
    #[cfg(test)]
    return std::env::temp_dir().join(format!(
        "reprise-settings-displays-{}.toml",
        std::process::id()
    ));
    #[cfg(not(test))]
    repriseconf::displays::path()
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "login_tests.rs"]
mod login_tests;
