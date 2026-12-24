//! The devices and drivers cupsd offers the add wizard.

use super::*;
use reprisebus::avahi::{IPP_TYPES, Origin, service_of, unpercent};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    pub uri: String,
    pub info: String,
    pub make_model: String,
    pub class: String,
    pub device_id: String,
    /// Where avahi-daemon saw it announced; `None` for a device only cupsd reports.
    pub origin: Option<Origin>,
    /// Its serial number, when another local device in the list has its name.
    pub serial: Option<String>,
}

impl Device {
    pub(crate) fn from_attrs(get: impl Fn(&str) -> String) -> Device {
        Device {
            uri: get("device-uri"),
            info: get("device-info"),
            make_model: get("device-make-and-model"),
            class: get("device-class"),
            device_id: get("device-id"),
            ..Default::default()
        }
    }

    /// Whether it is connected to this computer.
    fn direct(&self) -> bool {
        self.class == "direct"
    }

    /// The maker the device ID names, else the first word of the make
    /// and model: what the driver search starts on.
    pub fn maker(&self) -> String {
        let from_id = self.device_id.split(';').find_map(|f| {
            let (k, v) = f.split_once(':')?;
            matches!(k.trim(), "MFG" | "MANUFACTURER").then(|| v.trim().to_string())
        });
        from_id
            .filter(|m| !m.is_empty())
            .or_else(|| {
                self.make_model
                    .split_whitespace()
                    .next()
                    .map(str::to_string)
            })
            .unwrap_or_default()
    }

    /// The printer speaks IPP itself, so cupsd needs no driver.
    pub fn driverless(&self) -> bool {
        driverless_uri(&self.uri)
    }

    /// Whether cupsd reaches it over IPPS.
    pub fn encrypted(&self) -> bool {
        self.uri.starts_with("ipps://")
            || self.uri.starts_with("dnssd://") && service_of(&self.uri, &["_ipps._tcp"]).is_some()
    }

    fn name(&self) -> &str {
        let name = if self.info.is_empty() {
            &self.make_model
        } else {
            &self.info
        };
        // The driverless backend names its finds "... (driverless)"
        // already.
        name.trim_end_matches(" (driverless)")
    }

    pub fn label(&self) -> String {
        let name = self.name();
        let how = if self.driverless() {
            tr!("device-network-driverless")
        } else if self.class == "network" {
            tr!("device-network")
        } else if let Some(serial) = &self.serial {
            tr!("device-local-serial", serial = serial.as_str())
        } else {
            tr!("device-local")
        };
        tr!("device-label", name = name, how = how)
    }
}

/// An address cupsd can reach the printer at over IPP: ipp, ipps, or a
/// DNS-SD name of an IPP service.
pub fn driverless_uri(uri: &str) -> bool {
    uri.starts_with("ipp://")
        || uri.starts_with("ipps://")
        || uri.starts_with("dnssd://") && service_of(uri, &IPP_TYPES).is_some()
}

/// `typed` as an address cupsd takes: a host or IP stands for a driverless IPP printer, at its
/// usual path when none is typed. `None` for nothing or a text with a space in it.
pub fn address_uri(typed: &str) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    if t.contains(":/") {
        return Some(t.to_string());
    }
    let (host, path) = t.split_once('/').unwrap_or((t, "ipp/print"));
    Some(match host.parse::<std::net::Ipv6Addr>() {
        Ok(ip) => format!("ipp://[{ip}]/{path}"),
        Err(_) => format!("ipp://{host}/{path}"),
    })
}

const EXCLUDED_SCHEMES: [&str; 3] = ["cups-brf", "beh", "fax"];

/// What cupsd's backends find within `secs` seconds, without the bare protocols ("socket", "ipp",
/// "lpd") they list with no printer behind them. CUPS-Get-Devices is an admin operation: when cupsd
/// says no, a password is asked only with `prompt`, else it is [`Error::Denied`]. With no way to
/// ask it is [`Error::NeedsHelper`].
pub fn devices(c: &Client, secs: i32, prompt: bool) -> Result<Vec<Device>> {
    let req = Request::new(CUPS_GET_DEVICES)
        .op_attr("timeout", Value::Int(secs))
        .add(
            OPERATION,
            "exclude-schemes",
            EXCLUDED_SCHEMES.iter().map(|s| Value::name(s)).collect(),
        );
    let peer = c.call("/admin/", req).map(|r| {
        r.groups(PRINTER)
            .map(|g| Device::from_attrs(|k| g.string(k)))
            .collect()
    });
    devices_after(c, peer, secs, prompt)
}

pub(super) fn devices_after(
    c: &Client,
    peer: Result<Vec<Device>>,
    secs: i32,
    prompt: bool,
) -> Result<Vec<Device>> {
    let found = match peer {
        Ok(found) => found,
        Err(Error::Denied) if !c.helper.installed() && !c.pkexec => {
            log_needs_helper();
            return Err(Error::NeedsHelper);
        }
        Err(Error::Denied) if !prompt => return Err(Error::Denied),
        Err(Error::Denied) if !c.helper.installed() => {
            crate::pkexec::devices(secs, &EXCLUDED_SCHEMES)?
        }
        Err(Error::Denied) => {
            let found = c.helper.devices(secs, &EXCLUDED_SCHEMES)?;
            pkhelper::devices_from(&found)
                .iter()
                .map(|d| Device::from_attrs(|k| d.get(k).cloned().unwrap_or_default()))
                .collect()
        }
        Err(e) => return Err(e),
    };
    Ok(tidy(found))
}

fn tidy(found: Vec<Device>) -> Vec<Device> {
    let mut out: Vec<Device> = found
        .into_iter()
        .filter(|d| d.uri.contains(':') && d.uri.contains('/'))
        .collect();
    // A printer both announced over DNS-SD and found another way shows
    // once, as its driverless address when it has one.
    out.sort_by_cached_key(|d| (!d.driverless(), d.info.to_lowercase()));
    let mut kept: Vec<Known> = Vec::new();
    for d in out.iter().map(Known::of) {
        if !kept.iter().any(|k| k.same(&d)) {
            kept.push(d);
        }
    }
    let mut out: Vec<Device> = kept.into_iter().map(|k| k.device.clone()).collect();
    number_twins(&mut out);
    out
}

/// Gives local devices of one name their serial numbers.
fn number_twins(devices: &mut [Device]) {
    let mut names: HashMap<String, usize> = HashMap::new();
    for d in devices.iter().filter(|d| d.direct()) {
        *names.entry(d.name().to_string()).or_default() += 1;
    }
    for d in devices.iter_mut().filter(|d| d.direct()) {
        if names[d.name()] > 1 {
            d.serial = serial(&d.uri);
        }
    }
}

/// The serial number in the address CUPS's usb backend gives a printer
/// (`usb://HP/LaserJet?serial=1`).
fn serial(uri: &str) -> Option<String> {
    let query = uri.split_once('?')?.1;
    let serial = query.split('&').find_map(|p| p.strip_prefix("serial="))?;
    let shown: String = (unpercent(serial).chars())
        .filter(|c| !c.is_control())
        .collect();
    (!shown.is_empty()).then_some(shown)
}

/// A device with what [`same`] compares, read once for a list.
struct Known<'a> {
    device: &'a Device,
    /// Its DNS-SD service name and type.
    service: Option<(String, String)>,
    info: String,
}

impl<'a> Known<'a> {
    fn of(device: &'a Device) -> Known<'a> {
        Known {
            device,
            service: avahi::service_of(&device.uri),
            info: (device.info.trim_end_matches(" (driverless)")).to_lowercase(),
        }
    }

    fn same(&self, other: &Known) -> bool {
        let (a, b) = (self.device, other.device);
        if a.uri == b.uri {
            return true;
        }
        if a.direct() || b.direct() {
            return false;
        }
        match (&self.service, &other.service) {
            (Some((x, _)), Some((y, _))) => {
                let origins = a.origin.as_ref().zip(b.origin.as_ref());
                x == y && origins.is_none_or(|(a, b)| a.same_printer(b))
            }
            _ => !self.info.is_empty() && self.info == other.info,
        }
    }

    /// Whether this is the encrypted address of the printer `plain` names by another DNS-SD
    /// type, seen on the same host.
    fn secures(&self, plain: &Known) -> bool {
        self.device.encrypted()
            && !plain.device.encrypted()
            && plain.service.is_some()
            && plain.device.origin.is_some()
            && self.same(plain)
    }
}

/// Whether two devices are one printer. cupsd's backends name a printer by its service, its
/// make and model or both. Two service names decide it alone, with the hosts that announce them
/// where both are known; a local device is the same only at its own address.
pub fn same(a: &Device, b: &Device) -> bool {
    Known::of(a).same(&Known::of(b))
}

/// What cupsd found and what avahi-daemon sees. A printer both list shows once: as cupsd's,
/// unless cupsd names an unencrypted service of it and avahi-daemon sees its encrypted one.
pub fn merge(cups: &[Device], network: &[Device]) -> Vec<Device> {
    let seen: Vec<Known> = network.iter().map(Known::of).collect();
    let mut cups = cups.to_vec();
    for c in &mut cups {
        let service = avahi::service_of(&c.uri);
        let seen = seen
            .iter()
            .find(|n| service.is_some() && n.service == service);
        if let Some(n) = seen {
            c.origin = n.device.origin.clone();
        }
    }
    let cups: Vec<Known> = (cups.iter().map(Known::of))
        .filter(|c| !seen.iter().any(|n| n.secures(c)))
        .collect();
    let network = seen.iter().filter(|n| !cups.iter().any(|c| c.same(n)));
    let all = cups.iter().chain(network).map(|k| k.device.clone());
    tidy(all.collect())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ppd {
    pub name: String,
    pub make: String,
    pub make_model: String,
}

pub fn ppds(c: &Client) -> Result<Vec<Ppd>> {
    let req =
        Request::new(CUPS_GET_PPDS).requested(&["ppd-name", "ppd-make", "ppd-make-and-model"]);
    let Some(r) = c.find("/", req)? else {
        return Ok(Vec::new());
    };
    let mut out: Vec<Ppd> = r
        .groups(PRINTER)
        .map(|g| Ppd {
            name: g.string("ppd-name"),
            make: g.string("ppd-make"),
            make_model: g.string("ppd-make-and-model"),
        })
        .filter(|p| !p.name.is_empty())
        .collect();
    out.sort_by_key(|p| p.make_model.to_lowercase());
    out.dedup_by(|b, a| a.make_model == b.make_model);
    Ok(out)
}
