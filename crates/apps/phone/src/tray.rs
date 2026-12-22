//! The phone icon in the notification area: what reprise-phone shows on its `reprisetray` item
//! and what a click means. Up while kdeconnectd runs; a left click opens KDE Connect.

use reprisebus::kdeconnect::Device;
use reprisekit::tr;
use reprisekit::trayart::TrayArt;
use reprisetray::{Config, Icon, Msg, Node, Raise, Rows, Shown};

pub const BUS_NAME: &str = "reprise.phone";

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub enum TrayMsg {
    /// The greyed row of a device's name and battery, by device id.
    Status(String),
    NoDevices,
    Ring(String),
    Send(String),
    Settings,
}

/// "Pixel: 80%, charging", or the name alone before a charge is reported.
pub fn status(d: &Device) -> String {
    match d.battery {
        Some(b) if b.charging => tr!(
            "status-charging",
            name = d.name.as_str(),
            charge = b.charge.to_string()
        ),
        Some(b) => tr!(
            "status",
            name = d.name.as_str(),
            charge = b.charge.to_string()
        ),
        None => d.name.clone(),
    }
}

/// Per device its status, then Ring phone and Send files... where its plugins allow; the
/// settings row last, which a left click also opens.
pub fn rows(devices: &[Device]) -> Rows<TrayMsg> {
    let mut rows = Rows::default();
    if devices.is_empty() {
        rows.add(TrayMsg::NoDevices, |id| {
            Node::inert(id, tr!("menu-no-devices"))
        });
    }
    for d in devices {
        rows.add(TrayMsg::Status(d.id.clone()), |id| {
            Node::inert(id, status(d))
        });
        if d.ring {
            rows.add(TrayMsg::Ring(d.id.clone()), |id| {
                Node::row(id, tr!("menu-ring")).marked()
            });
        }
        if d.share {
            rows.add(TrayMsg::Send(d.id.clone()), |id| {
                Node::row(id, tr!("menu-send")).marked()
            });
        }
        rows.separator();
    }
    if devices.is_empty() {
        rows.separator();
    }
    rows.add(TrayMsg::Settings, |id| {
        Node::row(id, tr!("menu-settings")).marked().as_default()
    });
    rows
}

/// What `msg` means while the menu shows `devices`; the greyed rows mean nothing.
pub fn translate(msg: Msg, devices: &[Device]) -> Option<TrayMsg> {
    match msg {
        Msg::Activate(..) => Some(TrayMsg::Settings),
        msg => rows(devices)
            .translate(msg)
            .filter(|m| !matches!(m, TrayMsg::Status(_) | TrayMsg::NoDevices)),
    }
}

pub fn tooltip(devices: &[Device]) -> String {
    if devices.is_empty() {
        return tr!("tooltip-none");
    }
    let lines: Vec<String> = devices.iter().map(status).collect();
    lines.join("\n")
}

/// The balloon for `urls` (file URIs) handed to KDE Connect for the device called `name`, `taken`
/// or not: its title and body. KDE Connect never says when they arrived.
pub fn send_balloon(name: &str, urls: &[String], taken: bool) -> (String, String) {
    let title = match taken {
        true => tr!("sending-title", name = name),
        false => tr!("send-failed-title", name = name),
    };
    let first = urls.first().map_or("", String::as_str);
    let file = reprisefs::dropdata::file_uri_path(first)
        .and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| first.to_string());
    let body = tr!("send-files", count = urls.len(), file = file);
    (title, body)
}

/// `devices` is None while kdeconnectd is not running, which hides the icon.
pub fn shown(devices: Option<&[Device]>) -> Shown {
    let list = devices.unwrap_or_default();
    Shown {
        icon: Icon::Art(TrayArt::Phone.id(), Box::new(Icon::Name("phone".into()))),
        tip: tooltip(list),
        active: devices.is_some(),
        nodes: rows(list).into_nodes(),
    }
}

/// Bring the tray item up, passive until kdeconnectd is found.
pub fn start(waker: repriseapp::Waker) -> reprisetray::Started {
    let config = Config {
        bus_name: BUS_NAME,
        id: "reprise-phone",
        title: tr!("title"),
        notify_icon: "phone",
        raise: Raise::Activate,
    };
    reprisetray::start(
        config,
        shown(None),
        std::sync::Arc::new(move || waker.wake()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisebus::kdeconnect::Battery;

    fn phone(id: &str, name: &str, battery: Option<(u8, bool)>) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            kind: "smartphone".into(),
            battery: battery.map(|(charge, charging)| Battery { charge, charging }),
            ring: true,
            share: true,
        }
    }

    fn labels(devices: &[Device]) -> Vec<(String, bool)> {
        (rows(devices).into_nodes().into_iter())
            .map(|n| (n.label, n.enabled))
            .collect()
    }

    #[test]
    fn no_devices_says_so_above_the_settings_row() {
        assert_eq!(
            labels(&[]),
            [
                ("No devices".into(), false),
                (String::new(), true),
                ("Open KDE Connect settings".into(), true),
            ]
        );
        assert_eq!(tooltip(&[]), "KDE Connect: no devices connected");
    }

    #[test]
    fn each_device_gets_its_battery_and_the_rows_its_plugins_allow() {
        let mut tab = phone("t1", "Tab", None);
        tab.ring = false;
        let devices = [phone("p1", "Pixel", Some((80, true))), tab];
        assert_eq!(
            labels(&devices),
            [
                ("Pixel: 80%, charging".into(), false),
                ("Ring phone".into(), true),
                ("Send files...".into(), true),
                (String::new(), true),
                ("Tab".into(), false),
                ("Send files...".into(), true),
                (String::new(), true),
                ("Open KDE Connect settings".into(), true),
            ]
        );
        assert_eq!(tooltip(&devices), "Pixel: 80%, charging\nTab");
        assert_eq!(
            status(&phone("p", "Pixel", Some((15, false)))),
            "Pixel: 15%"
        );
    }

    #[test]
    fn clicks_map_to_their_device_and_status_rows_do_nothing() {
        let devices = [
            phone("p1", "Pixel", Some((80, false))),
            phone("p2", "Moto", None),
        ];
        let click = |row: TrayMsg| translate(Rows::clicked(&row), &devices);
        assert_eq!(
            click(TrayMsg::Ring("p2".into())),
            Some(TrayMsg::Ring("p2".into()))
        );
        assert_eq!(
            click(TrayMsg::Send("p1".into())),
            Some(TrayMsg::Send("p1".into()))
        );
        assert_eq!(click(TrayMsg::Settings), Some(TrayMsg::Settings));
        assert_eq!(click(TrayMsg::Status("p1".into())), None);
        assert_eq!(
            translate(Msg::Activate(0, 0), &devices),
            Some(TrayMsg::Settings)
        );
        assert_eq!(translate(Msg::Scroll(1), &devices), None);
        let settings = rows(&devices).into_nodes().into_iter().last().unwrap();
        assert!(settings.default, "a left click opens the settings");
    }

    #[test]
    fn the_balloon_names_a_lone_file_and_counts_several() {
        let one = ["file:///home/u/My%20cat.jpg".to_string()];
        let said = |urls: &[String], taken| {
            let (title, body) = send_balloon("Pixel", urls, taken);
            format!("{title}|{body}")
        };
        assert_eq!(said(&one, true), "Sending to Pixel|My cat.jpg");
        assert_eq!(said(&one, false), "Could not send to Pixel|My cat.jpg");
        let three = [one[0].clone(), one[0].clone(), one[0].clone()];
        assert_eq!(said(&three, true), "Sending to Pixel|3 files");
    }

    #[test]
    fn the_icon_shows_while_kdeconnectd_runs() {
        assert!(!shown(None).active);
        let up = shown(Some(&[]));
        assert!(up.active);
        assert_eq!(up.nodes[0].label, "No devices");
        let Icon::Art(art, icon) = up.icon else {
            panic!("an icon with art");
        };
        assert_eq!(art, "phone");
        assert_eq!(
            *icon,
            Icon::Name("phone".into()),
            "a theme icon for other hosts"
        );
    }
}
