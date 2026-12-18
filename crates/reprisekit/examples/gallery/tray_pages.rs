use super::{blurred_stripes, cued};
use reprisekit::blue::Variant;
use reprisekit::glass::{Mode, Settings};
use reprisekit::interface::Interface;
use reprisekit::interfaces;
use reprisekit::look;
use reprisekit::raster::Canvas;
use reprisekit::schemes;
use reprisekit::taskbar::{TaskbarCounts, TaskbarLayout, TaskbarState};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, FontConfig, Theme};
use reprisekit::trayart::{MouseButton, NetIcon, Source, TrayArt, Updates, Volume};
use reprisekit::trayflyout::{self, FlyoutLayout};

/// Every Glass notification-area picture in its states on Sky glass light and dark, then on
/// green and graphite glass, at scale `n`.
pub fn render_glass_tray(n: i32) -> Canvas {
    let looks = [
        (Color::rgb(116, 184, 252), Mode::Light),
        (Color::rgb(116, 184, 252), Mode::Dark),
        (Color::rgb(76, 160, 64), Mode::Light),
        (Color::rgb(60, 64, 72), Mode::Light),
    ];
    let themes = looks.map(|(color, mode)| {
        let glass = Settings {
            color,
            mode,
            ..Settings::default()
        };
        interfaces::theme_with(Interface::Glass, Variant::Blue, mode == Mode::Dark, &glass)
    });
    render(Interface::Glass, &themes, n)
}

/// Every Blue notification-area picture in its states on four schemes and two dark twins, at
/// scale `n`.
pub fn render_blue_tray(n: i32) -> Canvas {
    let looks = [
        (Variant::Blue, false),
        (Variant::Olive, false),
        (Variant::Silver, false),
        (Variant::Carbon, false),
        (Variant::Blue, true),
        (Variant::Silver, true),
    ];
    let themes = looks
        .map(|(v, dark)| interfaces::theme_with(Interface::Blue, v, dark, &Settings::default()));
    render(Interface::Blue, &themes, n)
}

/// Every Classic notification-area picture in its states on the Reprise Classic, Dracula and
/// High Contrast Black schemes, at scale `n`.
pub fn render_classic_tray(n: i32) -> Canvas {
    let themes = ["Reprise Classic", "Dracula", "High Contrast Black"].map(|name| Theme {
        colors: schemes::scheme(name).expect("a Classic scheme"),
        ..interfaces::theme_for(Interface::Classic)
    });
    render(Interface::Classic, &themes, n)
}

/// Interface `i`'s pictures in every state, a row of bars each, with the hidden icons' flyout
/// beside them, in each of `themes`, at scale `n`.
fn render(i: Interface, themes: &[Theme], n: i32) -> Canvas {
    let rows = rows();
    let text = TextRenderer::load(&FontConfig::default());
    let (w, gap, row_h, flyout_w) = (720, 10, 50, 170);
    let height = gap + (themes.len() * rows.len()) as i32 * row_h;
    let mut c = blurred_stripes((w + flyout_w + 3 * gap) * n, height * n);
    let mut y = gap;
    for t in themes {
        let one = cued(t.clone());
        let theme = one.scaled(n);
        let shape = theme.taskbar_shape();
        let flyout: Vec<_> = (rows.iter().map(|r| r[r.len() / 2]))
            .chain([TrayArt::Microphone, TrayArt::Camera, TrayArt::Location])
            .map(|a| Some(interfaces::tray_art(i, a, 16 * n).into()))
            .collect();
        let fl = FlyoutLayout::compute(&one, flyout.len());
        c.blit_over(
            (w + 2 * gap) * n,
            y * n,
            &trayflyout::draw(&theme, &text, &fl.scaled(n), &flyout, false, None),
        );
        for arts in &rows {
            let counts = TaskbarCounts {
                tray: arts.len(),
                ..TaskbarCounts::default()
            };
            let clock_w = text.measure("3:45 PM", false, one.fonts.size_px);
            let l =
                TaskbarLayout::compute(&one.metrics, &shape, w, true, counts, clock_w).scaled(n);
            let px = theme.icon_size();
            let state = TaskbarState {
                tray_icons: (arts.iter())
                    .map(|&a| Some(interfaces::tray_art(i, a, px).into()))
                    .collect(),
                clock: "3:45 PM".into(),
                ..bare_state()
            };
            let mut bar = Canvas::new(l.width as u32, l.height as u32);
            look::draw_taskbar(&mut bar, &theme, &text, &text, &l, &state);
            c.blit_over(gap * n, y * n, &bar);
            y += row_h;
        }
    }
    c
}

fn bare_state() -> TaskbarState {
    TaskbarState {
        start_pressed: false,
        start_focus: false,
        focus: None,
        start_hot: false,
        start_icon: None,
        orb_glow: 100,
        quick_icons: vec![],
        quick_hot: None,
        quick_pressed: None,
        quick_drop: None,
        tray_drag: None,
        quick_more: Default::default(),
        pager: vec![],
        pager_hot: None,
        pager_drop: None,
        pager_mark: Default::default(),
        task_hot: None,
        task_pressed: None,
        task_hot_x: None,
        task_spot_fade: None,
        task_shift: Vec::new(),
        task_fade: Vec::new(),
        task_ghosts: Vec::new(),
        task_float: None,
        task_progress: Vec::new(),
        task_badge: Vec::new(),
        show_desktop_hot: false,
        more: Default::default(),
        chevron: Default::default(),
        tasks: vec![],
        tray_icons: vec![],
        meter: None,
        clock: String::new(),
    }
}

/// The pictures, a bar's worth each: network, then sound, devices and power, then updates
/// and the compositor's own cells.
fn rows() -> Vec<Vec<TrayArt>> {
    let net = |icon, vpn, limited| TrayArt::Net { icon, vpn, limited };
    let battery = |percent, charging, low, critical| {
        TrayArt::Power(Source::Battery {
            percent,
            charging,
            low,
            critical,
        })
    };
    let mut network: Vec<TrayArt> = (0..=4)
        .map(|n| net(NetIcon::Wireless(n), false, false))
        .collect();
    network.extend([
        net(NetIcon::WirelessOff, false, false),
        net(NetIcon::Wireless(3), true, false),
        net(NetIcon::Wireless(2), false, true),
        net(NetIcon::Wired, false, false),
        net(NetIcon::WiredUnplugged, false, false),
        net(NetIcon::Connecting, false, false),
        net(NetIcon::Wired, true, false),
        net(NetIcon::Wired, false, true),
        net(NetIcon::Wired, true, true),
    ]);
    let devices = vec![
        TrayArt::Volume(Volume::Muted),
        TrayArt::Volume(Volume::Low),
        TrayArt::Volume(Volume::Medium),
        TrayArt::Volume(Volume::High),
        TrayArt::Volume(Volume::NoDevice),
        TrayArt::Bluetooth { on: true },
        TrayArt::Bluetooth { on: false },
        TrayArt::Phone,
        TrayArt::Printer { error: false },
        TrayArt::Printer { error: true },
        TrayArt::Eject,
        TrayArt::Power(Source::Ac),
        battery(0, false, false, false),
        battery(20, false, false, false),
        battery(45, false, false, false),
        battery(70, true, false, false),
        battery(100, false, false, false),
        battery(9, false, true, false),
        battery(3, false, false, true),
    ];
    let mut own = vec![
        TrayArt::Updates(Updates::Available),
        TrayArt::Updates(Updates::Urgent),
        TrayArt::Updates(Updates::Restart),
        TrayArt::Updates(Updates::LogOff),
        TrayArt::StickyKeys {
            held: 0,
            locked: false,
        },
        TrayArt::StickyKeys {
            held: 1 | 64,
            locked: false,
        },
        TrayArt::StickyKeys {
            held: 1 | 4,
            locked: true,
        },
    ];
    for pick in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
        own.push(TrayArt::MouseKeys {
            pick,
            held: false,
            paused: false,
        });
    }
    for (held, paused) in [(true, false), (false, true)] {
        own.push(TrayArt::MouseKeys {
            pick: MouseButton::Left,
            held,
            paused,
        });
    }
    own.extend([
        TrayArt::KeyDelay,
        TrayArt::Displays { warm: false },
        TrayArt::Displays { warm: true },
        TrayArt::Bell {
            unseen: 0,
            dnd: false,
        },
        TrayArt::Bell {
            unseen: 3,
            dnd: false,
        },
        TrayArt::Bell {
            unseen: 14,
            dnd: true,
        },
        TrayArt::Bell {
            unseen: 0,
            dnd: true,
        },
        TrayArt::Recording,
        TrayArt::Sharing,
        TrayArt::Microphone,
        TrayArt::Camera,
        TrayArt::Location,
    ]);
    vec![network, devices, own]
}
