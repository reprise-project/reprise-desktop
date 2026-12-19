//! `reprise --greeter`: the compositor with the login screen and nothing of a session, run by
//! reprise-login as `reprise-greeter`. It exits 0 after a login or SIGTERM and 1 on a lost link.

use std::error::Error;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use reprisekit::glass::contrast::Contrast;
use repriselogin::greeter::Greeting;
use repriselogin::machine::{BACKGROUND_PICTURE, Background, LoginOutput};
use smithay::reexports::calloop::{EventLoop, Interest, Mode, PostAction, generic::Generic};

use crate::compositor::{Host, State};
use crate::config::Config;
use crate::greeterlink::GreeterLink;

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);

pub fn main(socket: bool) -> i32 {
    let path = Path::new(repriselogin::GREETER_SOCKET);
    let mut link = match GreeterLink::connect(path) {
        Ok(link) => link,
        Err(e) => {
            log::error!("greeter: no login manager at {}: {e}", path.display());
            return 1;
        }
    };
    let greeting = match link.hello(HELLO_TIMEOUT) {
        Ok(g) => g,
        Err(e) => {
            log::error!("greeter: no greeting from the login manager: {e}");
            return 1;
        }
    };
    match run(link, greeting, socket) {
        Ok(lost) => i32::from(lost),
        Err(e) => {
            log::error!("greeter: {e}");
            1
        }
    }
}

/// Whether the link was lost.
fn run(link: GreeterLink, greeting: Greeting, socket: bool) -> Result<bool, Box<dyn Error>> {
    let mut event_loop: EventLoop<'static, State> = EventLoop::try_new()?;
    let mut state = display(config_from(&greeting), &event_loop, socket)?;
    if let Some(w) = state.access.bus_wait.take() {
        w.start();
    }
    state.keyboard_setup();
    crate::backend::init(&mut state)?;
    crate::idle::setup(&mut state);
    hold_power_keys();
    crate::power::setup_greeter(&mut state);
    crate::greeterview::setup(&mut state, greeting);
    state.greeter_link = Some(link.tx()?);
    link.register(&event_loop.handle())?;
    event_loop.handle().insert_source(
        Generic::new(crate::spawn::sigchld_fd()?, Interest::READ, Mode::Level),
        |_, fd, state| {
            crate::spawn::drain_signalfd(fd);
            crate::spawn::reap_children();
            state.reap_greeter_reader();
            Ok(PostAction::Continue)
        },
    )?;
    event_loop.handle().insert_source(
        Generic::new(crate::spawn::term_fd()?, Interest::READ, Mode::Level),
        |_, fd, state| {
            if let Some(sig) = crate::spawn::read_signal(fd) {
                log::info!("greeter: signal {sig}: shutting down");
                state.signal.stop();
            }
            Ok(PostAction::Continue)
        },
    )?;
    match socket {
        true => log::info!(
            "greeter: running on WAYLAND_DISPLAY={}",
            state.socket().to_string_lossy()
        ),
        false => log::info!("greeter: running with no Wayland socket"),
    }
    let ran = event_loop.run(None, &mut state, State::turn_end);
    state.stop_greeter_reader();
    ran?;
    Ok(state.greeter.lost)
}

/// The login screen's state, with no config file: the greeting carries what it follows. Only
/// with `socket` does it listen, since any process of its user could connect.
fn display(
    config: Config,
    event_loop: &EventLoop<'static, State>,
    socket: bool,
) -> Result<State, Box<dyn Error>> {
    let (handle, signal) = (event_loop.handle(), event_loop.get_signal());
    match socket {
        true => State::new(config, PathBuf::new(), handle, signal, Host::Greeter),
        false => State::on_display(
            config,
            PathBuf::new(),
            handle,
            signal,
            String::new(),
            Host::Greeter,
        ),
    }
}

/// Takes logind's power, suspend and hibernate keys for the greeter's life: the power key opens
/// the screen's Turn Off, and no key sleeps the machine unasked.
fn hold_power_keys() {
    static HELD: OnceLock<OwnedFd> = OnceLock::new();
    let spawned = std::thread::Builder::new()
        .name("greeter-keys".into())
        .spawn(|| {
            let taken = zbus::block_on(async {
                let conn = zbus::Connection::system().await?;
                let reply = conn
                    .call_method(
                        Some("org.freedesktop.login1"),
                        "/org/freedesktop/login1",
                        Some("org.freedesktop.login1.Manager"),
                        "Inhibit",
                        &(
                            "handle-power-key:handle-suspend-key:handle-hibernate-key",
                            "reprise",
                            "the login screen asks before turning off",
                            "block",
                        ),
                    )
                    .await?;
                reply.body().deserialize::<zbus::OwnedFd>()
            });
            match taken {
                Ok(fd) => {
                    let _ = HELD.set(fd.into());
                }
                Err(e) => log::info!("greeter: logind keeps the power keys: {e}"),
            }
        });
    if let Err(e) = spawned {
        log::warn!("greeter: no thread for the power keys: {e}");
    }
}

/// The defaults, in the interface and colour scheme the greeting has the login screen wear
/// ([`worn`]), its keyboard layout and outputs, with no idle lock: the login screen is what a
/// lock would cover, over the greeting's background or its default look.
pub fn config_from(g: &Greeting) -> Config {
    let (interface, scheme) = worn(g);
    let shown = background(g);
    if let Some(b @ Background::Builtin(uri)) = &g.background
        && background_path(b).is_none()
    {
        log::warn!("greeter: no built-in wallpaper {uri}");
    }
    let mut base = repriseconf::config::Config {
        interface,
        theme: reprisekit::interfaces::theme_for(interface),
        wallpaper: crate::config::WallpaperConfig {
            image: shown.or_else(|| (!high_contrast(g)).then(|| default_wallpaper(interface))?),
            ..Default::default()
        },
        keyboard: crate::config::KeyboardConfig {
            layout: g.keyboard.layout.clone(),
            variant: g.keyboard.variant.clone(),
            options: g.keyboard.options.clone(),
            ..Default::default()
        },
        idle: crate::config::IdleConfig {
            lock_after: 0,
            lock_fade: 0,
            ..Default::default()
        },
        outputs: g.outputs.iter().map(output).collect(),
        ..Default::default()
    };
    base.effects.logon_animation = g.animation;
    if let Some(name) = scheme
        && !wear(&mut base, name)
    {
        log::warn!(
            "greeter: {} has no colour scheme {name:?}; it wears its default",
            interface.as_str()
        );
    }
    Config {
        base,
        ..Config::default()
    }
}

/// Puts `base` in scheme `name` as the session's `[appearance] color_scheme` would: any Classic
/// scheme, a Blue scheme on Blue, a High Contrast scheme on Glass. False, leaving `base` as it
/// was, when its interface has no scheme by that name.
fn wear(base: &mut repriseconf::config::Config, name: &str) -> bool {
    use reprisekit::interface::Interface as Kit;
    match base.interface {
        Kit::Classic => match reprisekit::schemes::scheme(name) {
            Some(colors) => base.theme.colors = colors,
            None => return false,
        },
        Kit::Blue => match reprisekit::blue::Variant::from_name(name) {
            Some(v) => base.blue_variant = v,
            None => return false,
        },
        Kit::Glass => match Contrast::named(name) {
            Some(c) => base.glass.contrast = Some(c),
            None => return false,
        },
    }
    if base.interface != Kit::Classic {
        base.theme = reprisekit::interfaces::theme_with(
            base.interface,
            base.blue_variant,
            false,
            &base.glass,
        );
    }
    base.color_scheme = Some(name.into());
    true
}

/// The scheme the login screen's High Contrast switch puts on.
const SWITCHED_ON: Contrast = Contrast::Black;

/// The interface and scheme name the login screen wears for `g`. The High Contrast switch
/// outranks `color_scheme`: on, Classic and Glass wear High Contrast Black, and Blue, which has no
/// High Contrast scheme, gives way to Classic in it; off, a High Contrast `color_scheme` gives
/// way to the default.
pub fn worn(g: &Greeting) -> (reprisekit::interface::Interface, Option<&str>) {
    use reprisekit::interface::Interface as Kit;
    let i = interface(g.interface);
    match g.high_contrast {
        Some(true) if i == Kit::Blue => (Kit::Classic, Some(SWITCHED_ON.name())),
        Some(true) => (i, Some(SWITCHED_ON.name())),
        Some(false) => (
            i,
            (g.color_scheme.as_deref()).filter(|&n| !wears_high_contrast(i, Some(n))),
        ),
        None => (i, g.color_scheme.as_deref()),
    }
}

/// Whether the login screen wears a High Contrast scheme for `g`.
fn high_contrast(g: &Greeting) -> bool {
    let (interface, scheme) = worn(g);
    wears_high_contrast(interface, scheme)
}

/// Whether the login screen in `interface` wears a High Contrast scheme under `scheme`: Classic
/// and Glass have them.
pub fn wears_high_contrast(
    interface: reprisekit::interface::Interface,
    scheme: Option<&str>,
) -> bool {
    interface != reprisekit::interface::Interface::Blue
        && scheme.and_then(Contrast::named).is_some()
}

/// The greeting's background as a wallpaper path; None without one, under a High Contrast scheme
/// (whose flat backdrop the lock keeps too), or for a built-in this build does not draw.
pub fn background(g: &Greeting) -> Option<PathBuf> {
    if high_contrast(g) {
        return None;
    }
    background_path(g.background.as_ref()?)
}

/// `b` as a wallpaper path, as [`background`].
pub fn background_path(b: &Background) -> Option<PathBuf> {
    match b {
        Background::Picture => Some(BACKGROUND_PICTURE.into()),
        Background::Builtin(uri) => match reprisekit::wallpapers::Builtin::from_uri(uri) {
            Some(Ok(b)) => Some(drawn(b)),
            _ => None,
        },
    }
}

/// What the login screen lies over without a background: Glass's default wallpaper, and
/// nothing on Classic and Blue, whose backdrop is a colour.
pub fn default_wallpaper(interface: reprisekit::interface::Interface) -> Option<PathBuf> {
    (interface == reprisekit::interface::Interface::Glass)
        .then(|| reprisekit::interfaces::default_wallpaper(interface))
        .flatten()
        .map(drawn)
}

fn drawn(b: reprisekit::wallpapers::Builtin) -> PathBuf {
    let glass = reprisekit::glass::Settings::default();
    PathBuf::from(reprisekit::interfaces::resolve_wallpaper(b, &glass).uri())
}

/// The scale the login screen runs `mode` at when asked for `scale`: 1 when the asked mode is
/// `missing` or `scale` leaves the screen under `LOGIN_SCREEN_MIN`.
pub fn login_scale(mode: &crate::output::ModeInfo, missing: bool, scale: f32) -> f32 {
    let side = |v: i32| u32::try_from(v).unwrap_or(0);
    let quarters = (scale * 4.0).round().clamp(4.0, 16.0) as u8;
    if missing || !repriselogin::machine::roomy(side(mode.width), side(mode.height), quarters) {
        1.0
    } else {
        scale
    }
}

/// A greeting's output as the `[[outputs]]` table the session's own outputs take.
fn output(o: &LoginOutput) -> crate::config::OutputConfig {
    crate::config::OutputConfig {
        name: o.name.clone(),
        scale: o.scale(),
        mode: o.mode.map(|m| crate::config::OutputMode {
            width: m.width as i32,
            height: m.height as i32,
            refresh_mhz: m.refresh_mhz.map(|r| r as i32),
        }),
        adaptive_sync: None,
        transform: o.transform,
        position: o.position,
        primary: o.primary,
        icc_profile: None,
    }
}

pub fn interface(i: repriselogin::Interface) -> reprisekit::interface::Interface {
    use reprisekit::interface::Interface as Kit;
    match i {
        repriselogin::Interface::Classic => Kit::Classic,
        repriselogin::Interface::Blue => Kit::Blue,
        repriselogin::Interface::Glass => Kit::Glass,
    }
}

pub fn wire_interface(i: reprisekit::interface::Interface) -> repriselogin::Interface {
    use reprisekit::interface::Interface as Kit;
    match i {
        Kit::Classic => repriselogin::Interface::Classic,
        Kit::Blue => repriselogin::Interface::Blue,
        Kit::Glass => repriselogin::Interface::Glass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use repriselogin::greeter::Keyboard;

    fn greeting() -> Greeting {
        Greeting {
            interface: repriselogin::Interface::Glass,
            show_users: true,
            users: Vec::new(),
            last_user: None,
            recent_user: None,
            keyboard: Keyboard {
                layout: "de".into(),
                variant: "nodeadkeys".into(),
                options: "caps:escape".into(),
            },
            notice: None,
            outputs: Vec::new(),
            background: None,
            animation: true,
            color_scheme: None,
            high_contrast: None,
        }
    }

    #[test]
    fn the_login_screen_listens_on_no_socket_by_default() {
        let event_loop: EventLoop<'static, State> = EventLoop::try_new().unwrap();
        let state = display(config_from(&greeting()), &event_loop, false).unwrap();
        assert!(state.socket().is_empty(), "{:?}", state.socket());
    }

    #[test]
    fn greeter_socket_is_a_greeter_flag() {
        use clap::Parser as _;
        let cli = crate::Cli::try_parse_from(["reprise", "--greeter"]).unwrap();
        assert!(cli.greeter && !cli.greeter_socket);
        let cli = crate::Cli::try_parse_from(["reprise", "--greeter", "--greeter-socket"]).unwrap();
        assert!(cli.greeter_socket);
        assert!(crate::Cli::try_parse_from(["reprise", "--greeter-socket"]).is_err());
    }

    #[test]
    fn the_greeting_sets_interface_and_keyboard() {
        let config = config_from(&greeting());
        assert_eq!(config.interface, reprisekit::interface::Interface::Glass);
        assert_eq!(
            config.theme,
            reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass)
        );
        assert_eq!(config.keyboard.layout, "de");
        assert_eq!(config.keyboard.variant, "nodeadkeys");
        assert_eq!(config.keyboard.options, "caps:escape");
    }

    #[test]
    fn glass_lies_over_its_default_wallpaper_and_the_others_over_none() {
        use reprisekit::interface::Interface as Kit;
        let glass = config_from(&greeting());
        let want = reprisekit::interfaces::default_wallpaper(Kit::Glass)
            .map(|b| reprisekit::interfaces::resolve_wallpaper(b, &Default::default()).uri());
        assert_eq!(
            glass.wallpaper.image.as_deref().and_then(|p| p.to_str()),
            want.as_deref()
        );
        for i in [
            repriselogin::Interface::Classic,
            repriselogin::Interface::Blue,
        ] {
            let g = Greeting {
                interface: i,
                ..greeting()
            };
            assert_eq!(config_from(&g).wallpaper.image, None, "{i:?}");
        }
    }

    #[test]
    fn the_greetings_outputs_become_the_login_screens_outputs() {
        use repriselogin::machine::{LoginMode, Transform};
        let g = Greeting {
            outputs: vec![
                LoginOutput {
                    name: "DP-1".into(),
                    mode: Some(LoginMode {
                        width: 2560,
                        height: 1440,
                        refresh_mhz: Some(59_951),
                    }),
                    quarters: 5,
                    transform: Transform::Rotate90,
                    position: Some((-1440, 0)),
                    primary: true,
                },
                LoginOutput::named("eDP-1"),
            ],
            ..greeting()
        };
        let config = config_from(&g);
        assert_eq!(
            config.outputs,
            [
                crate::config::OutputConfig {
                    name: "DP-1".into(),
                    scale: 1.25,
                    mode: Some(crate::config::OutputMode::parse("2560x1440@59.951").unwrap()),
                    adaptive_sync: None,
                    transform: crate::config::Transform::Rotate90,
                    position: Some((-1440, 0)),
                    primary: true,
                    icc_profile: None,
                },
                crate::config::OutputConfig {
                    name: "eDP-1".into(),
                    scale: 1.0,
                    mode: None,
                    adaptive_sync: None,
                    transform: crate::config::Transform::Normal,
                    position: None,
                    primary: false,
                    icc_profile: None,
                },
            ]
        );
        assert!(config_from(&greeting()).outputs.is_empty());
    }

    #[test]
    fn every_greeting_transform_is_the_sessions_of_that_name() {
        for t in repriselogin::machine::Transform::ALL {
            let g = Greeting {
                outputs: vec![LoginOutput {
                    transform: t,
                    ..LoginOutput::named("DP-1")
                }],
                ..greeting()
            };
            assert_eq!(config_from(&g).outputs[0].transform.name(), t.name());
        }
    }

    #[test]
    fn an_output_comes_up_at_the_greetings_scale_and_transform() {
        let g = Greeting {
            outputs: vec![LoginOutput {
                quarters: 6,
                transform: repriselogin::machine::Transform::Rotate180,
                ..LoginOutput::named("DP-1")
            }],
            ..greeting()
        };
        let mut h = Harness::with_host(config_from(&g), Host::Greeter);
        let dp = h.head("DP-1", 1920, 1080);
        let other = h.head("HDMI-A-1", 1280, 1024);
        for o in [&dp, &other] {
            h.state.set_in_layout(o, false);
            h.state.set_in_layout(o, true);
        }
        h.dispatch();
        assert_eq!(dp.current_scale().fractional_scale(), 1.5);
        assert_eq!(dp.current_transform(), smithay::utils::Transform::_180);
        assert_eq!(
            other.current_scale().fractional_scale(),
            1.0,
            "unlisted: scale 1"
        );
        assert_eq!(other.current_transform(), smithay::utils::Transform::Normal);
    }

    #[test]
    fn the_login_screen_drops_to_scale_1_on_a_missing_mode_or_under_800x600() {
        use repriselogin::machine::LoginMode;
        let g = Greeting {
            outputs: vec![
                LoginOutput {
                    mode: Some(LoginMode {
                        width: 3840,
                        height: 2160,
                        refresh_mhz: None,
                    }),
                    quarters: 8,
                    ..LoginOutput::named("DP-1")
                },
                LoginOutput {
                    quarters: 16,
                    ..LoginOutput::named("HDMI-A-1")
                },
                LoginOutput {
                    quarters: 6,
                    ..LoginOutput::named("eDP-1")
                },
            ],
            ..greeting()
        };
        let mut h = Harness::with_host(config_from(&g), Host::Greeter);
        let dp = h.head("DP-1", 1366, 768);
        let hdmi = h.head("HDMI-A-1", 640, 480);
        let edp = h.head("eDP-1", 2880, 1800);
        for o in [&dp, &hdmi, &edp] {
            h.state.set_in_layout(o, false);
            h.state.set_in_layout(o, true);
        }
        h.dispatch();
        let scale = |o: &smithay::output::Output| o.current_scale().fractional_scale();
        assert_eq!(
            scale(&dp),
            1.0,
            "3840x2160 is missing: the preferred mode at 1"
        );
        assert_eq!(scale(&hdmi), 1.0, "640x480 at 4 is 160x120");
        assert_eq!(scale(&edp), 1.5, "1920x1200 is room enough");
    }

    #[test]
    fn the_background_lies_under_every_interface() {
        for i in [
            repriselogin::Interface::Classic,
            repriselogin::Interface::Blue,
            repriselogin::Interface::Glass,
        ] {
            let image = |background| {
                let g = Greeting {
                    interface: i,
                    background: Some(background),
                    ..greeting()
                };
                config_from(&g).wallpaper.image.clone()
            };
            assert_eq!(
                image(Background::Picture),
                Some(PathBuf::from(BACKGROUND_PICTURE)),
                "{i:?}"
            );
            assert_eq!(
                image(Background::Builtin("reprise:tarn/dusk".into())),
                Some(PathBuf::from("reprise:tarn/dusk")),
                "{i:?}"
            );
        }
        let g = Greeting {
            interface: repriselogin::Interface::Blue,
            background: Some(Background::Builtin("reprise:nothing/here".into())),
            ..greeting()
        };
        assert_eq!(config_from(&g).wallpaper.image, None, "an unknown built-in");
    }

    #[test]
    fn a_background_leaves_classic_and_blue_clear_around_their_parts() {
        for (i, background, over) in [
            (
                repriselogin::Interface::Classic,
                Some(Background::Picture),
                true,
            ),
            (
                repriselogin::Interface::Blue,
                Some(Background::Picture),
                true,
            ),
            (repriselogin::Interface::Classic, None, false),
            (repriselogin::Interface::Blue, None, false),
        ] {
            let g = Greeting {
                interface: i,
                background,
                ..greeting()
            };
            let mut h = Harness::with_host(config_from(&g), Host::Greeter);
            h.output("TEST-1", 1024, 768);
            crate::greeterview::setup(&mut h.state, g);
            let login = h.state.greeter.login.as_ref().expect("the login screen");
            assert_eq!(login.view.model.over_picture, over, "{i:?}");
        }
    }

    #[test]
    fn a_users_stock_picture_stays_as_accounts_come_and_go() {
        let entry = |name: &str| repriselogin::greeter::UserEntry {
            name: name.into(),
            real_name: String::new(),
            picture: None,
            note: None,
        };
        let stock_of_user = |names: &[&str]| {
            let g = Greeting {
                interface: repriselogin::Interface::Blue,
                users: names.iter().map(|n| entry(n)).collect(),
                ..greeting()
            };
            let mut h = Harness::with_host(config_from(&g), Host::Greeter);
            h.output("TEST-1", 1024, 768);
            crate::greeterview::setup(&mut h.state, g);
            let login = h.state.greeter.login.as_ref().expect("the login screen");
            let users = &login.view.model.users;
            users.iter().find(|u| u.name == "user").unwrap().stock
        };
        let alone = stock_of_user(&["user"]);
        assert_eq!(
            stock_of_user(&["anna", "user"]),
            alone,
            "an account added before it"
        );
        assert_eq!(stock_of_user(&["anna", "bob", "user"]), alone);
    }

    #[test]
    fn the_login_screen_animates_as_login_toml_says() {
        assert!(config_from(&greeting()).effects.logon_animation);
        let g = Greeting {
            animation: false,
            ..greeting()
        };
        assert!(!config_from(&g).effects.logon_animation);
    }

    fn in_scheme(i: repriselogin::Interface, name: &str) -> Greeting {
        Greeting {
            interface: i,
            color_scheme: Some(name.into()),
            ..greeting()
        }
    }

    #[test]
    fn the_login_screen_wears_the_greetings_scheme_on_each_interface() {
        use repriselogin::Interface as I;
        let classic = config_from(&in_scheme(I::Classic, "High Contrast Black"));
        assert_eq!(
            classic.theme.colors,
            reprisekit::schemes::scheme("High Contrast Black").unwrap()
        );
        assert!(classic.classic_high_contrast());

        let glass = config_from(&in_scheme(I::Glass, "High Contrast White"));
        assert_eq!(glass.glass.contrast, Some(Contrast::White));
        assert!(reprisekit::schemes::is_high_contrast(&glass.theme.colors));

        let blue = config_from(&in_scheme(I::Blue, "Olive Green"));
        assert_eq!(blue.blue_variant, reprisekit::blue::Variant::Olive);
        assert_eq!(
            blue.theme,
            reprisekit::interfaces::blue_theme(reprisekit::blue::Variant::Olive)
        );
        assert_eq!(blue.color_scheme.as_deref(), Some("Olive Green"));
    }

    #[test]
    fn a_scheme_the_interface_lacks_leaves_its_default() {
        use repriselogin::Interface as I;
        for (i, name) in [
            (I::Glass, "Brick"),
            (I::Blue, "High Contrast Black"),
            (I::Classic, "Olive Green"),
            (I::Classic, "high contrast black"),
        ] {
            let config = config_from(&in_scheme(i, name));
            assert_eq!(
                config.theme,
                reprisekit::interfaces::theme_for(interface(i)),
                "{i:?} {name}"
            );
            assert_eq!(config.color_scheme, None, "{i:?} {name}");
            assert_eq!(config.glass.contrast, None, "{i:?} {name}");
        }
    }

    #[test]
    fn a_high_contrast_scheme_leaves_out_the_background_picture() {
        use repriselogin::Interface as I;
        for i in [I::Classic, I::Glass] {
            let g = Greeting {
                background: Some(Background::Picture),
                ..in_scheme(i, "High Contrast #1")
            };
            assert_eq!(background(&g), None, "{i:?}");
            assert_eq!(config_from(&g).wallpaper.image, None, "{i:?}");
            let mut h = Harness::with_host(config_from(&g), Host::Greeter);
            h.output("TEST-1", 1024, 768);
            crate::greeterview::setup(&mut h.state, g);
            let login = h.state.greeter.login.as_ref().expect("the login screen");
            assert!(!login.view.model.over_picture, "{i:?}");
            assert!(!crate::logonview::over_wallpaper(&h.state), "{i:?}");
        }
        let g = Greeting {
            background: Some(Background::Picture),
            ..in_scheme(I::Classic, "Brick")
        };
        assert_eq!(background(&g), Some(PathBuf::from(BACKGROUND_PICTURE)));
    }

    fn switched(i: repriselogin::Interface, scheme: Option<&str>, on: bool) -> Greeting {
        Greeting {
            interface: i,
            color_scheme: scheme.map(Into::into),
            high_contrast: Some(on),
            ..greeting()
        }
    }

    #[test]
    fn the_high_contrast_switch_on_outranks_the_greetings_scheme() {
        use reprisekit::interface::Interface as Kit;
        use repriselogin::Interface as I;
        let black = reprisekit::schemes::scheme("High Contrast Black").unwrap();
        let classic = config_from(&switched(I::Classic, Some("Brick"), true));
        assert_eq!(classic.color_scheme.as_deref(), Some("High Contrast Black"));
        assert_eq!(classic.theme.colors, black);
        let blue = config_from(&switched(I::Blue, Some("Olive Green"), true));
        assert_eq!(blue.interface, Kit::Classic, "Blue gives way to Classic");
        assert_eq!(blue.theme.colors, black);
        let glass = config_from(&switched(I::Glass, Some("High Contrast White"), true));
        assert_eq!(glass.glass.contrast, Some(Contrast::Black));
        assert_eq!(glass.wallpaper.image, None);
        let g = Greeting {
            background: Some(Background::Picture),
            ..switched(I::Blue, None, true)
        };
        assert_eq!(background(&g), None, "the picture is left out");
    }

    #[test]
    fn the_high_contrast_switch_off_drops_only_a_high_contrast_scheme() {
        use repriselogin::Interface as I;
        let off = config_from(&switched(I::Classic, Some("High Contrast #1"), false));
        assert_eq!(off.color_scheme, None);
        assert_eq!(
            off.theme,
            reprisekit::interfaces::theme_for(interface(I::Classic))
        );
        let kept = config_from(&switched(I::Classic, Some("Brick"), false));
        assert_eq!(kept.color_scheme.as_deref(), Some("Brick"));
        let glass = config_from(&switched(I::Glass, Some("High Contrast White"), false));
        assert_eq!(glass.glass.contrast, None);
        assert!(glass.wallpaper.image.is_some(), "Glass's wallpaper is back");
    }

    #[test]
    fn the_greeter_never_locks_itself() {
        let idle = config_from(&greeting()).idle_for(false);
        assert_eq!((idle.lock_after, idle.lock_fade), (0, 0), "no idle lock");
        assert_eq!(idle.screen_off_after, 900, "the screen still powers off");

        let mut h = Harness::with_host(Default::default(), Host::Greeter);
        assert_eq!(h.state.config.idle.lock_after, 600);
        h.output("TEST-1", 1024, 768);
        let queued = crate::state::QUEUED.with(|n| n.get());
        crate::idle::idle_for(&mut h.state, Duration::from_secs(601));
        crate::lockview::lock(&mut h.state);
        crate::lockview::engage(&mut h.state);
        assert!(
            !h.state.console_locked(),
            "no lock cover, so no locker or fingerprint conversation"
        );
        assert_eq!(
            crate::state::QUEUED.with(|n| n.get()),
            queued,
            "no saved-state write"
        );
    }
}
