use reprisekit::{icontheme, raster, text, textedit, theme};

reprisekit::strings!("reprise");

mod accept;
mod access;
mod activation;
mod animclock;
mod appindex;
mod attention;
mod autohideview;
mod autorotate;
mod autostart;
mod autozone;
mod awaylock;
mod backend;
mod barkeys;
mod bell;
mod bellflash;
mod calendarview;
mod camdev;
mod capture;
mod captureborder;
mod caret;
mod clientglass;
mod clientlog;
mod clipboard;
mod cliphistory;
mod clipview;
mod coalesce;
mod colorpickview;
mod compositor;
mod configwatch;
mod consent;
mod console;
mod constraint;
mod crash;
mod cursor;
mod darkmode;
mod desktops;
mod devices;
mod displays;
mod displaysview;
mod dmaupload;
mod dnd;
mod dnddrop;
mod dndsource;
mod editmenuview;
mod eis;
mod emojiview;
mod etcwatch;
mod eventsound;
mod fdlimit;
mod flipview;
mod focus;
mod focusproto;
mod framepace;
mod gammacontrol;
mod glass;
mod globalshortcuts;
mod gpufence;
mod greeter;
mod greeterconv;
mod greeterlink;
mod greeterview;
mod handlers;
#[cfg(test)]
mod harness;
#[cfg(test)]
reprisebus::test_session!();
mod headless;
mod heldkeys;
mod highcontrast;
mod hoverfade;
mod icon;
mod iconedit;
mod iconwatch;
mod idle;
mod imefield;
mod input;
mod inputcapture;
mod inputdump;
mod inputqueue;
mod journal;
mod kblayout;
mod keyboard;
mod keyfilter;
mod keymonitor;
mod launcherentry;
mod livepreview;
mod location;
mod loginlink;
mod logonview;
mod media;
mod menuview;
mod mimelists;
mod miniview;
mod mousebind;
mod mousekeys;
mod netspeed;
mod nightlight;
mod notifycenter;
mod notifydnd;
mod notifylog;
mod notifyview;
mod offlineupdate;
mod offscreen;
mod ondemand;
mod opaquebar;
mod outputmgmt;
mod outputpower;
mod outputtrial;
mod overviewview;
mod panels;
mod peek;
mod pointers;
mod popupfade;
mod popupgrab;
mod popups;
mod previewmedia;
mod privacy;
mod projection;
mod projectorview;
mod promptnotice;
mod promptqueue;
mod protocol;
mod proxywatch;
mod quickwatch;
mod readback;
mod reblur;
mod recentdocs;
mod recentwatch;
mod regionview;
mod remotekeys;
mod render;
mod restartinto;
mod samepixels;
mod sandbox;
mod screencopy;
mod screenreader;
mod screenrecord;
mod screenshot;
mod securityview;
mod session;
mod sessionend;
mod sessionfade;
mod sessionlock;
mod sessionsnap;
mod shaders;
mod shake;
mod shakeview;
mod sharingmenu;
mod shmtex;
mod shortcutinhibit;
mod shotfile;
mod snapshot;
mod sounddevices;
mod streamwindow;
mod surfaceproto;
mod switcherview;
mod systemlayout;
mod tablet;
mod tabletpad;
mod tabs;
mod tabsproto;
mod tabview;
mod takeback;
mod taskpreview;
mod textinput;
mod tooltip;
mod toplevels;
mod toplevelsdrag;
mod touch;
mod touchhold;
mod virtualout;
mod virtualpointer;
mod vrr;
mod warp;
mod workspaces;
mod xdgforeign;
mod xdnd;

mod arrange;
mod autohide;
mod bardrag;
mod barplace;
mod compose;
mod config;
mod configwrite;
mod debugview;
mod desktop;
mod desktopfiles;
mod desktopview;
mod deskwidgets;
mod dialog;
mod dialogdrop;
mod dialogview;
mod dim;
mod dimfold;
mod dirwatch;
mod dragview;
mod editkeys;
mod filedlggeom;
mod filejobs;
mod filemenu;
mod fsjobs;
mod gestures;
mod hang;
mod hotcorner;
mod identifyview;
mod inputproto;
mod jumppins;
mod keptframes;
mod keyroute;
mod keys;
mod keysheetview;
mod launcherview;
mod launches;
mod layer;
mod locatepointer;
mod lock;
mod lockback;
mod lockfinger;
mod lockmedia;
mod lockpower;
mod lockview;
mod magnifier;
mod mapfocus;
mod mirror;
mod osdview;
mod output;
mod outputlayouts;
mod outputset;
mod placement;
mod power;
mod quicklaunch;
mod retitle;
mod saverview;
mod search;
mod snap;
mod snapbarview;
mod snappickerview;
mod snapview;
mod spawn;
mod spifocus;
mod stall;
mod standby;
mod startfail;
mod startmenu;
mod startpanelview;
mod startread;
mod state;
mod switchanim;
mod taskbar;
mod taskbarview;
mod taskslide;
mod timers;
mod toolkits;
mod tray;
mod trayflyout;
mod trayreveal;
mod tzcity;
mod wake;
mod wallpaper;
mod wallpaperview;
mod waterview;
mod window;
mod windowanim;
mod windowproto;
mod windowrules;
mod windowstill;
mod winmenu;
mod xwayland;
mod zerocopy;

use clap::Parser;
use compositor::State;
use smithay::reexports::calloop::{EventLoop, Interest, Mode, PostAction, generic::Generic};
use std::path::PathBuf;

/// The commit a package is built from, which its PKGBUILD exports.
const BUILD: Option<&str> = option_env!("REPRISE_BUILD");

fn version() -> &'static str {
    static LINE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    LINE.get_or_init(|| reprisebus::journal::version_line(BUILD))
}

/// The binary this compositor started from; empty when the kernel does not say.
fn exe() -> &'static str {
    static EXE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    EXE.get_or_init(|| {
        std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    })
}

/// Reprise: a Wayland desktop with a classic retro look
#[derive(Parser)]
#[command(name = "reprise", version = version())]
struct Cli {
    /// Config file (default: $XDG_CONFIG_HOME/reprise/config.toml)
    #[arg(long)]
    config: Option<PathBuf>,
    /// Command to run once the compositor is up
    #[arg(long)]
    startup: Option<String>,
    /// Run the lock screen's fingerprint conversation for USER and exit
    /// (the lock starts it; see `lockfinger`)
    #[arg(long, hide = true, value_name = "USER")]
    fingerprint_conversation: Option<String>,
    /// Check the password on stdin for USER and exit (the lock starts it; see `lockfinger`)
    #[arg(long, hide = true, value_name = "USER")]
    password_conversation: Option<String>,
    /// Check the password on stdin for USER with PAM's `reprise-rdp` service and exit (reprise-rdp
    /// starts it)
    #[arg(long, hide = true, value_name = "USER")]
    rdp_password_conversation: Option<String>,
    /// Tell the user why the Remote Desktop server is off and exit (its unit's `OnFailure=`
    /// handler, data/systemd/user/reprise-rdp-failed.service, starts it)
    #[arg(long, hide = true)]
    remote_desktop_failed: bool,
    /// Tell the user that a paste from the Remote Desktop client got no answer in time and exit
    /// (reprise-rdp starts it)
    #[arg(long, hide = true)]
    remote_desktop_paste_late: bool,
    /// Start a new session after the last one crashed, the crashes of this login so far (the
    /// restart passes it; see `crash`)
    #[arg(long, hide = true, value_name = "CRASHES")]
    after_crash: Option<u32>,
    /// With `--after-crash`: the crashed session was locked (the restart passes it; see `crash`)
    #[arg(long, hide = true)]
    locked: bool,
    /// Show the login screen for reprise-login and nothing else (reprise-login starts it)
    #[arg(long, hide = true)]
    greeter: bool,
    /// With `--greeter`: listen on a Wayland socket, which any process of the login screen's
    /// user can reach (reprise-login passes it for `[login] greeter_socket`)
    #[arg(long, hide = true, requires = "greeter")]
    greeter_socket: bool,
    /// Run with no seat, GPU or monitor, on one virtual screen (a package's smoke run; see
    /// `headless`)
    #[arg(long, hide = true, conflicts_with = "greeter")]
    headless: bool,
}

/// The `OnFailure=` handler of Remote Desktop's unit. The process's exit status.
fn tell_remote_desktop_failed() -> i32 {
    use reprisebus::remote::Stopped;
    use reprisekit::tr;
    let why = match reprisebus::remote::failed_to_tell() {
        None => return 0,
        Some(why) => why,
    };
    let (why, status) = match why {
        Stopped::Library => ("library", 0),
        Stopped::Status(status) => ("status", status),
        Stopped::Crashing => ("crashing", 0),
    };
    remote_desktop_notice(
        &tr!("remote-desktop-failed"),
        &tr!("remote-desktop-failed-why", why = why, status = status.to_string()),
    )
}

/// The process's exit status.
fn remote_desktop_notice(summary: &str, body: &str) -> i32 {
    let app = reprisekit::tr!("remote-desktop");
    match reprisebus::notify::notify(&app, "reprise", summary, body) {
        Ok(()) => 0,
        Err(e) => {
            log::warn!("no notice of Remote Desktop: {e}");
            1
        }
    }
}

fn main() {
    // Before an upgrade can replace the binary, which leaves /proc/self/exe naming a deleted file.
    exe();
    // Before the journal takes stdout, so --version and --help print where they were asked.
    let cli = Cli::parse();
    reprisefs::malloc::pin_mmap_threshold();
    // Before the first thread, which inherits the mask.
    spawn::block_signals();
    let locale = spawn::take_user_locale();
    // zbus logs every served call at info and Smithay its GL devices; both pass their spans to
    // `log` under `tracing::span`. RUST_LOG turns them back on.
    let filter = "info,zbus=warn,smithay=warn,tracing::span=warn";
    reprisebus::journal::builder(filter, journal::init()).init();
    reprisebus::journal::log_panics();
    reprisekit::icontheme::set_svg_decoder(reprise_decode_protocol::svgclient::icon_decoder());
    if !locale.is_empty() {
        log::info!("locale from locale.conf: {locale:?}");
    }
    if let Some(user) = cli.fingerprint_conversation.as_deref() {
        std::process::exit(lockfinger::child_main(user));
    }
    if let Some(user) = cli.password_conversation.as_deref() {
        std::process::exit(lockfinger::password_main(user, lockfinger::PasswordFor::Unlock));
    }
    if let Some(user) = cli.rdp_password_conversation.as_deref() {
        std::process::exit(lockfinger::password_main(user, lockfinger::PasswordFor::RemoteDesktop));
    }
    if cli.remote_desktop_failed {
        std::process::exit(tell_remote_desktop_failed());
    }
    if cli.remote_desktop_paste_late {
        let (summary, body) = (
            reprisekit::tr!("remote-desktop-paste-late"),
            reprisekit::tr!("remote-desktop-paste-late-why"),
        );
        std::process::exit(remote_desktop_notice(&summary, &body));
    }
    reprisebus::journal::started("reprise", BUILD);
    // Before the crash restart: a greeter that dies is reprise-login's to count.
    if cli.greeter {
        std::process::exit(greeter::main(cli.greeter_socket));
    }
    // A crash restart skips it: the crashed process's bus names may not be released yet.
    if cli.headless
        && cli.after_crash.is_none()
        && let Some(why) = headless::refused_here()
    {
        log::error!("--headless refused: {why}");
        std::process::exit(1);
    }
    // The session alone: the greeter and the conversation helpers keep the PATH they got.
    if let Some(path) = spawn::take_user_bin() {
        log::info!("PATH with the user's bin folder: {path:?}");
    }
    if let Some(dirs) = spawn::take_flatpak_exports() {
        log::info!("XDG_DATA_DIRS with Flatpak's folders: {dirs:?}");
    }
    if let Some(names) = spawn::take_desktop_name() {
        log::info!("XDG_CURRENT_DESKTOP with our name: {names:?}");
    }
    startread::read_shader_index_ahead();
    crash::install(cli.after_crash);
    if let Err(e) = fdlimit::raise() {
        log::warn!("open-file limit not raised: {e}");
    }
    if let Some(n) = cli.after_crash {
        log::warn!("starting after crash {n} of this login");
    }
    let config_path = cli.config.clone().unwrap_or_else(repriseconf::config_path);
    // Absolute, since children get it as REPRISE_CONFIG and may start in another directory.
    let config_path = std::path::absolute(&config_path).unwrap_or(config_path);
    reprisefs::configfile::set_path(Some(config_path.clone()));
    let first_login = cli.after_crash.is_none() && startread::first_login(&config_path);
    let (config_stamp, (config, config_notice, config_file)) = startread::config(&config_path);
    config.warn_retired();
    if let Some(notice) = &config_notice {
        log::warn!("{}", notice.body);
    }
    if let Err(e) =
        run(config, config_file, config_path, config_stamp, config_notice, first_login, &cli)
    {
        log::error!("{e}");
        std::process::exit(1);
    }
}

/// Start the display and the backend, then run the event loop until it stops.
/// A `config_notice` goes up as a balloon once the outputs are up. The command line says
/// whether this start follows a crash of the same login (`crash`) and whether it was locked.
/// A `first_login` start under reprise-login may take the login screen's display layout.
fn run(
    config: config::Config,
    config_file: toml::Table,
    config_path: PathBuf,
    config_stamp: configwatch::Stamp,
    config_notice: Option<config::Notice>,
    first_login: bool,
    cli: &Cli,
) -> Result<(), Box<dyn std::error::Error>> {
    let after_crash = cli.after_crash.is_some();
    let locked = cli.locked;
    let startup = cli.startup.as_deref();
    if after_crash {
        spawn::adopt_orphans();
    }
    let config = darkmode::apply(&mut Default::default(), config, &config_file);
    tray::settings::warm_sandbox_fonts(&config.theme.fonts.family);
    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    stall::start(&event_loop.handle());
    let mut state = State::new(
        config,
        config_path,
        event_loop.handle(),
        event_loop.get_signal(),
        compositor::Host::Session,
    )?;
    state.env.look = repriseconf::look::text(&config_file, state.config.dark);
    state.config_file = config_file;
    state.saved_layouts.may_seed =
        first_login && std::env::var_os(repriselogin::SOCKET_ENV).is_some();
    sandbox::set_trusted(&state.config.clipboard.trusted_apps);
    // Before any lock: a lock raised while nsswitch hangs would leave the desktop on screen.
    lock::current_user();
    lock::real_name();
    let others = spawn::Others {
        on_bus: spawn::another_session_on_bus(),
        elsewhere: spawn::another_session_runs_reprise(),
    };
    // A display manager's session takes the user manager over; a text login defers to the
    // Reprise session already running.
    state.env.defers_user_units = state.env.is_text_login() && others.elsewhere;
    if state.env.defers_user_units {
        log::info!("another Reprise session of this user runs; its user manager setup stays");
    }
    fsjobs::setup(&mut state);
    configwrite::setup(&state);
    desktopview::setup(&mut state);
    desktopview::relist_on_loop(&mut state);
    cursor::wake_on_loop(&mut state);
    configwatch::wake_on_landing(&mut state);
    dialogview::setup(&mut state);
    state.refresh_recent();
    state.keyboard_setup();
    if cli.headless {
        headless::init(&mut state);
    } else {
        backend::init(&mut state)?;
    }
    // After the seat is ours (headless: after `headless::refused_here`): a start that fails
    // leaves a running session's theme files and bus names alone.
    toolkits::write_at_start(&mut state);
    tray::setup(&mut state);
    keymonitor::setup(&mut state);
    startread::read_late(&mut state);
    loginlink::setup(&mut state);
    lockback::read(&mut state);
    // After the seat is ours (headless: after `headless::refused_here`): a start that cannot
    // take it never stops the scopes.
    spawn::stop_stale_scopes(&state.env, state.config.session.end_processes, others, after_crash);
    if spawn::drops_undo_history(after_crash, state.env.defers_user_units, others) {
        reprisefs::undo::SharedUndo::session().forget();
    }
    let active = backend::session_active(&state);
    crash::on_start(&mut state, after_crash, locked, active);
    configwatch::setup(&mut state, config_stamp);
    appindex::setup(&mut state);
    calendarview::setup(&mut state);
    iconwatch::setup(&mut state);
    quickwatch::setup(&mut state);
    proxywatch::setup(&mut state);
    etcwatch::setup(&mut state);
    recentwatch::setup(&mut state);
    restartinto::refresh(&mut state);
    xwayland::start(&mut state);
    event_loop.handle().insert_source(
        Generic::new(spawn::sigchld_fd()?, Interest::READ, Mode::Level),
        |_, fd, state| {
            spawn::drain_signalfd(fd);
            state.children_ended();
            Ok(PostAction::Continue)
        },
    )?;
    event_loop.handle().insert_source(
        Generic::new(spawn::term_fd()?, Interest::READ, Mode::Level),
        {
            let mut quitting = false;
            move |_, fd, state| {
                if let Some(sig) = spawn::read_signal(fd) {
                    log::info!("signal {sig}: shutting down");
                    match std::mem::replace(&mut quitting, true) {
                        false => sessionend::quit(state),
                        // A repeat SIGINT stops without the rest of the fade.
                        true if sig == libc::SIGINT as u32 => sessionfade::cut_out(state),
                        true => {}
                    }
                }
                Ok(PostAction::Continue)
            }
        },
    )?;
    power::setup(&mut state);
    awaylock::setup(&mut state);
    nightlight::setup(&mut state);
    notifyview::config_changed(&mut state);
    idle::notify_activity(&mut state);
    debugview::config_changed(&mut state);
    netspeed::sync(&mut state);
    state.apply_wallpaper_config();
    // A test's `--config` names other pictures than the session's.
    let whole = cli.config.is_none()
        && config::Config::read_whole(config_notice.as_ref(), &state.config_file);
    state.keep_wallpaper_files(whole);

    log::info!("running on WAYLAND_DISPLAY={}", state.socket().to_string_lossy());
    let begun = takeback::setup(&mut state);
    let bus_wait = (state.access.bus_wait.take()).map(|w| w.start_by(access::BUS_WAIT_AT_MOST));
    let session_begun = spawn::begin_session(&mut state, after_crash, move || {
        begun.done();
        if let Some(start) = bus_wait {
            start();
        }
    });
    spawn::theme_portal_gtk(&state.env, tray::settings::Appearance::live(&state).gtk_theme());
    if let Some(cmd) = startup {
        let bare = spawn::Launch::at_login();
        spawn::spawn(cmd, &state.env, Some(&bare));
    }
    darkmode::config_changed(&mut state);
    reprisefs::binage::start();
    if let Some(notice) = config_notice {
        event_loop.handle().insert_idle(move |state| configwatch::announce(state, Some(notice)));
    }
    if !after_crash {
        state.event_sound(repriseaudio::sounds::Event::Login);
    }
    eventsound::watch_usb(&mut state);
    autostart::start(&mut state, session_begun, after_crash);

    event_loop.handle().insert_idle(|_| log::info!("session up"));
    let ran = event_loop.run(None, &mut state, State::turn_end);
    crash::ending();
    tray::shutdown(&mut state);
    // Open windows end with the session: their places and apps are what the next
    // one restores. A Log Off or a signal kept them already.
    session::end(&mut state);
    shutdown(state, event_loop);
    ran.map_err(Into::into)
}

/// After the loop stopped. `[session] end_processes = false` leaves the login session and the app
/// scopes alone.
fn shutdown(state: State, event_loop: EventLoop<'static, State>) {
    let env = state.env.clone();
    let end_processes = state.config.session.end_processes;
    drop(state);
    drop(event_loop);
    takeback::finish();
    let leftovers = spawn::end_session_env(&env, end_processes);
    state::flush();
    configwrite::flush_within(std::time::Duration::from_secs(3));
    toolkits::finish();
    if let Some(leftovers) = leftovers {
        leftovers.finish();
    }
    log::info!("shut down");
}

#[cfg(test)]
mod cli_tests {
    use clap::Parser as _;

    #[test]
    fn version_flags_print_the_package_version_and_build() {
        for flag in ["--version", "-V"] {
            let shown = super::Cli::try_parse_from(["reprise", flag]).err().unwrap();
            assert_eq!(shown.kind(), clap::error::ErrorKind::DisplayVersion, "{flag}");
            assert_eq!(shown.to_string(), format!("reprise {}\n", super::version()));
        }
    }

    #[test]
    fn only_the_hidden_flag_starts_headless() {
        let parse = |args: &[&str]| super::Cli::try_parse_from(args).map(|c| c.headless);
        assert!(!parse(&["reprise"]).unwrap(), "a plain start drives the seat");
        assert!(parse(&["reprise", "--headless"]).unwrap());
        assert!(parse(&["reprise", "--greeter", "--headless"]).is_err());
        let help = <super::Cli as clap::CommandFactory>::command().render_long_help().to_string();
        assert!(!help.contains("headless"), "--help leaves it out: {help}");
    }
}
