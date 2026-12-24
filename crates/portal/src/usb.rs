//! `org.freedesktop.impl.portal.Usb`: a program asks to open USB devices, and the permit prompt
//! lists them with Allow and Deny, unless the permission store remembers the program's Allow of
//! each of them. xdg-desktop-portal opens the devices the reply names without checking them
//! against the call, so the reply names only devices the call asked for, writable only where asked.

use crate::permit::Consent;
use reprisekit::tr;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use zbus::{DeserializeDict, ObjectPath, OwnedVariant, Type};

/// Remembered Allows: the app id maps to `yes` and the devices allowed (see [`grant`]). Reprise's
/// own entry: xdg-desktop-portal's `usb` table takes a single word per app.
const STORE: crate::permit::Store = crate::permit::Store {
    table: "usb-devices",
    id: "usb-devices",
};

/// The most devices one call may ask for.
const MAX_DEVICES: usize = 64;

/// The longest device name a listed line shows.
const NAME_CHARS: usize = 64;
/// The longest serial a remembered Allow keeps.
const SERIAL_CHARS: usize = 256;

/// The store word that adds write access to a device's key.
const WRITE: &str = "rw ";

pub struct Usb {
    pub frontend: crate::Frontend,
    /// Exports an `x11:` parent window (`dialog::Parent`).
    pub link: Option<crate::inputlink::Link>,
    pub ask: Ask,
    pub stored: crate::permit::Lookup,
}

/// The prompt, [`permit`] outside tests: true when allowed. Blocking.
pub type Ask = fn(Asked, &AtomicBool) -> bool;

/// One AcquireDevices call the store does not remember, as the prompt needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub app_id: String,
    pub sandboxed: bool,
    pub parent: Option<String>,
    pub devices: Vec<Device>,
    pub offer_remember: bool,
}

/// A device the call asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// The frontend's id for it, echoed in the reply.
    pub id: String,
    /// The line the prompt lists it on.
    pub line: String,
    /// What a remembered Allow keeps it by: `usb:VID/PID/SERIAL`, as xdg-desktop-portal names it.
    /// None without both numbers or with a serial over `SERIAL_CHARS`.
    pub key: Option<String>,
    pub writable: bool,
}

/// The device information the frontend sends; only its udev properties are read.
#[derive(DeserializeDict, Type, Debug, Default)]
#[zvariant(signature = "a{sv}")]
pub struct Info {
    properties: Option<HashMap<String, OwnedVariant>>,
}

/// A device's access options.
#[derive(DeserializeDict, Type, Debug, Default)]
#[zvariant(signature = "a{sv}")]
pub struct Access {
    writable: Option<bool>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Usb")]
impl Usb {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    #[allow(clippy::too_many_arguments)]
    async fn acquire_devices(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        handle: ObjectPath<'_>,
        parent_window: String,
        app_id: String,
        devices: Vec<(String, Info, Access)>,
        _options: HashMap<String, OwnedVariant>,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> zbus::fdo::Result<(u32, crate::Results)> {
        let asker = self.frontend.check(&hdr).await?;
        let request = crate::Served::new(server, &handle, &asker, &app_id).await?;
        let granted = self
            .acquire(&request, &handle, parent_window, app_id, devices)
            .await;
        request.end().await;
        let code = match &granted {
            Ok(_) => crate::RESPONSE_OK,
            Err(code) => *code,
        };
        Ok((code, results(granted.unwrap_or_default())))
    }
}

impl Usb {
    /// The devices allowed, or the response code of a call that gets none.
    async fn acquire(
        &self,
        request: &crate::Served<'_>,
        handle: &ObjectPath<'_>,
        parent_window: String,
        app_id: String,
        devices: Vec<(String, Info, Access)>,
    ) -> Result<Vec<Device>, u32> {
        if devices.is_empty() || devices.len() > MAX_DEVICES {
            log::info!(
                "AcquireDevices for {app_id:?}: refused {} devices",
                devices.len()
            );
            return Err(crate::RESPONSE_OTHER);
        }
        let devices: Vec<Device> = devices.into_iter().map(device).collect();
        let sandboxed = request.sandboxed();
        let consent = match grant(&devices) {
            Some(words) => {
                let (lookup, id) = (self.stored, app_id.clone());
                blocking::unblock(move || {
                    let words: Vec<&str> = words.iter().map(String::as_str).collect();
                    crate::permit::remembered(lookup, STORE, &id, sandboxed, &words)
                })
                .await
            }
            None => Consent::Ask {
                offer_remember: false,
            },
        };
        let allowed = match consent {
            Consent::Remembered => Some(true),
            Consent::Ask { offer_remember } => {
                let parent = crate::dialog::Parent::resolve(
                    &self.frontend,
                    &self.link,
                    handle,
                    &parent_window,
                )
                .await;
                let asked = Asked {
                    sandboxed,
                    parent: parent.handle.clone(),
                    app_id: app_id.clone(),
                    devices: devices.clone(),
                    offer_remember,
                };
                let ask = self.ask;
                request.ask(None, move |cancel| ask(asked, &cancel)).await
            }
        };
        match allowed.filter(|_| !request.closed()) {
            Some(true) => {
                log::info!("AcquireDevices for {app_id:?}: allowed {}", devices.len());
                Ok(devices)
            }
            _ => {
                log::info!("AcquireDevices for {app_id:?} denied or closed");
                Err(crate::RESPONSE_CANCELLED)
            }
        }
    }
}

/// The reply's `devices`: each allowed device's id with the access it was allowed. Always
/// present, as the frontend reads it before the response code.
fn results(allowed: Vec<Device>) -> crate::Results {
    let devices: Vec<(String, HashMap<String, OwnedVariant>)> = (allowed.into_iter())
        .map(|d| {
            let writable = OwnedVariant::from(d.writable);
            (d.id, HashMap::from([("writable".to_string(), writable)]))
        })
        .collect();
    let devices = zbus::Variant::from(devices);
    let devices = OwnedVariant::try_from(devices).expect("no file descriptors");
    HashMap::from([("devices".to_string(), devices)])
}

/// The prompt for `asked`, offering Remember when `asked.offer_remember`, which needs every
/// device to have a key. Blocking.
pub fn permit(asked: Asked, cancel: &AtomicBool) -> bool {
    use crate::permit::{Input, Kind};
    let words = grant(&asked.devices).filter(|_| asked.offer_remember);
    let input = Input {
        parent: asked.parent,
        app: crate::remotedesktop::display_name(&asked.app_id),
        asker: asked.app_id.clone(),
        items: asked.devices.iter().map(|d| d.line.clone()).collect(),
        offer_remember: words.is_some(),
        ..Default::default()
    };
    match words {
        Some(words) => {
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            let (id, sandboxed) = (&asked.app_id, asked.sandboxed);
            crate::permit::ask_keeping(Kind::Usb, STORE, id, sandboxed, &words, input, cancel)
        }
        None => crate::permit::ask_with(Kind::Usb, input, cancel).allowed(),
    }
}

/// The store words a remembered Allow of `devices` holds: each device's key, and for a writable
/// one its key after [`WRITE`]. None when a device has no key, as an Allow of it cannot be kept.
fn grant(devices: &[Device]) -> Option<Vec<String>> {
    let mut words = Vec::new();
    for d in devices {
        let key = d.key.clone()?;
        if d.writable {
            words.push(format!("{WRITE}{key}"));
        }
        words.push(key);
    }
    words.sort();
    words.dedup();
    Some(words)
}

/// What the prompt and the store make of one requested device.
fn device((id, info, access): (String, Info, Access)) -> Device {
    let props = info.properties.unwrap_or_default();
    let prop = |name: &str| {
        (props.get(name))
            .and_then(|v| String::try_from(v.clone()).ok())
            .map(|s| crate::dialog::one_line(&s).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let decoded = |enc: &str| prop(enc).map(|s| unescape(&s)).filter(|s| !s.is_empty());
    let named = |db: &str, enc: &str| prop(db).or_else(|| decoded(enc));
    let hex4 = |name: &str| {
        prop(name).filter(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let vendor = named("ID_VENDOR_FROM_DATABASE", "ID_VENDOR_ENC");
    let model = named("ID_MODEL_FROM_DATABASE", "ID_MODEL_ENC");
    let name = match [vendor, model].into_iter().flatten().collect::<Vec<_>>() {
        parts if parts.is_empty() => tr!("permit-usb-unnamed"),
        parts => cut(&parts.join(" "), NAME_CHARS),
    };
    let ids = hex4("ID_VENDOR_ID").zip(hex4("ID_MODEL_ID"));
    let line = match &ids {
        Some((v, p)) => tr!("permit-usb-device", name = name, ids = format!("{v}:{p}")),
        None => name,
    };
    let writable = access.writable.unwrap_or(false);
    let line = match writable {
        true => line,
        false => tr!("permit-usb-device-read", device = line),
    };
    let serial = prop("ID_SERIAL").unwrap_or_default();
    let key = ids
        .filter(|_| serial.chars().count() <= SERIAL_CHARS)
        .map(|(v, p)| format!("usb:{v}/{p}/{serial}"));
    Device {
        id,
        line,
        key,
        writable,
    }
}

/// `s` cut to `chars` characters, ending in "..." when cut.
fn cut(s: &str, chars: usize) -> String {
    use reprisekit::text::first_graphemes;
    match first_graphemes(s, chars).len() < s.len() {
        true => format!("{}...", first_graphemes(s, chars - 3).trim_end()),
        false => s.to_string(),
    }
}

/// A udev `_ENC` value with its `\xHH` escapes decoded; control characters become spaces.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 2..i + 4)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (
            b[i],
            b.get(i + 1),
            hex.and_then(|h| u8::from_str_radix(h, 16).ok()),
        ) {
            (b'\\', Some(b'x'), Some(byte)) => {
                out.push(byte);
                i += 4;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    let text = crate::dialog::one_line(&String::from_utf8_lossy(&out));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permit::{Consent, consent, held_for};

    fn props(pairs: &[(&str, &str)]) -> Info {
        let map = (pairs.iter())
            .map(|(k, v)| (k.to_string(), OwnedVariant::from(zbus::Str::from(*v))))
            .collect();
        Info {
            properties: Some(map),
        }
    }

    fn asked(pairs: &[(&str, &str)], writable: bool) -> Device {
        let access = Access {
            writable: Some(writable),
        };
        device(("dev1".into(), props(pairs), access))
    }

    const STICK: [(&str, &str); 5] = [
        ("ID_VENDOR_ID", "0781"),
        ("ID_MODEL_ID", "5567"),
        ("ID_VENDOR_FROM_DATABASE", "SanDisk Corp."),
        ("ID_MODEL_FROM_DATABASE", "Cruzer Blade"),
        ("ID_SERIAL", "SanDisk_Cruzer_Blade_4C53"),
    ];

    #[test]
    fn a_device_is_listed_by_its_database_name_and_numbers() {
        let d = asked(&STICK, true);
        assert_eq!(d.line, "SanDisk Corp. Cruzer Blade (0781:5567)");
        assert_eq!(
            d.key.as_deref(),
            Some("usb:0781/5567/SanDisk_Cruzer_Blade_4C53")
        );
    }

    #[test]
    fn a_device_missing_from_the_database_is_listed_by_its_own_decoded_strings() {
        let d = asked(
            &[
                ("ID_VENDOR_ID", "1d50"),
                ("ID_MODEL_ID", "6089"),
                ("ID_VENDOR_ENC", "Great\\x20Scott\\x20Gadgets"),
                ("ID_MODEL_ENC", "HackRF\\x0aOne\\x20\\x20\\x20"),
            ],
            true,
        );
        assert_eq!(d.line, "Great Scott Gadgets HackRF One (1d50:6089)");
        assert_eq!(d.key.as_deref(), Some("usb:1d50/6089/"));
    }

    #[test]
    fn a_device_without_a_name_or_numbers_is_listed_as_unnamed_and_cannot_be_remembered() {
        let d = asked(&[("ID_VENDOR_ID", "07 1"), ("ID_MODEL_ID", "5567")], true);
        assert_eq!(d.line, "Unnamed USB device");
        assert_eq!(d.key, None);
        assert_eq!(grant(&[d]), None);
    }

    #[test]
    fn a_device_asked_for_reading_only_says_so() {
        assert_eq!(
            asked(&STICK, false).line,
            "Reading only: SanDisk Corp. Cruzer Blade (0781:5567)"
        );
        assert_eq!(asked(&[], false).line, "Reading only: Unnamed USB device");
    }

    #[test]
    fn a_long_device_name_is_cut() {
        let long = "W".repeat(200);
        let d = asked(&[("ID_MODEL_FROM_DATABASE", &long)], true);
        assert_eq!(d.line.chars().count(), NAME_CHARS);
        assert!(d.line.ends_with("..."));
    }

    #[test]
    fn a_remembered_allow_covers_the_same_devices_and_less_access_only() {
        let app = "org.example.Flasher";
        let read = grant(&[asked(&STICK, false)]).unwrap();
        let write = grant(&[asked(&STICK, true)]).unwrap();
        assert_eq!(
            write,
            [
                "rw usb:0781/5567/SanDisk_Cruzer_Blade_4C53",
                "usb:0781/5567/SanDisk_Cruzer_Blade_4C53"
            ]
        );
        let stored = |words: &[String]| {
            let held = held_for(&words.iter().map(String::as_str).collect::<Vec<_>>(), true);
            let mut v = vec!["yes".to_string()];
            v.extend(held.iter().map(|s| s.to_string()));
            move || Ok(Some(v))
        };
        let need = |words: &[String]| -> Vec<String> {
            let w: Vec<&str> = words.iter().map(String::as_str).collect();
            held_for(&w, true).iter().map(|s| s.to_string()).collect()
        };
        let check = |asked: &[String], kept: &[String]| {
            let need = need(asked);
            let need: Vec<&str> = need.iter().map(String::as_str).collect();
            consent(app, &need, stored(kept))
        };
        let ask = Consent::Ask {
            offer_remember: true,
        };
        assert_eq!(check(&read, &write), Consent::Remembered);
        assert_eq!(check(&write, &write), Consent::Remembered);
        assert_eq!(check(&write, &read), ask, "a read Allow grants no write");
        let mut other = STICK;
        other[4] = ("ID_SERIAL", "SanDisk_Cruzer_Blade_9999");
        let other = grant(&[asked(&other, false)]).unwrap();
        assert_eq!(check(&other, &read), ask, "another stick of the same model");
    }

    /// Answers every prompt with Allow, and records what it was asked.
    fn allow(asked: Asked, _: &AtomicBool) -> bool {
        *ASKED.lock().unwrap() = Some(asked);
        true
    }

    fn deny(_: Asked, _: &AtomicBool) -> bool {
        false
    }

    static ASKED: std::sync::Mutex<Option<Asked>> = std::sync::Mutex::new(None);

    type Wire = (
        String,
        HashMap<String, OwnedVariant>,
        HashMap<String, OwnedVariant>,
    );

    fn wire(id: &str, writable: Option<bool>) -> Wire {
        let access = writable
            .map(|w| HashMap::from([("writable".to_string(), OwnedVariant::from(w))]))
            .unwrap_or_default();
        (id.to_string(), wire_info(&STICK), access)
    }

    fn wire_info(pairs: &[(&str, &str)]) -> HashMap<String, OwnedVariant> {
        let props: HashMap<String, OwnedVariant> = (pairs.iter())
            .map(|(k, v)| (k.to_string(), OwnedVariant::from(zbus::Str::from(*v))))
            .collect();
        HashMap::from([(
            "properties".to_string(),
            OwnedVariant::try_from(zbus::Variant::from(props)).unwrap(),
        )])
    }

    fn nothing_stored(_: crate::permit::Store, _: &str) -> zbus::Result<Option<Vec<String>>> {
        Ok(None)
    }

    /// A store holding the Flasher's Allow to read the stick.
    fn the_stick_stored(_: crate::permit::Store, app: &str) -> zbus::Result<Option<Vec<String>>> {
        let words = ["yes", "usb:0781/5567/SanDisk_Cruzer_Blade_4C53"];
        Ok((app == "org.example.Flasher").then(|| words.map(String::from).to_vec()))
    }

    /// AcquireDevices with `devices` to a portal whose prompt is `ask`: the response code and the
    /// devices replied, each with whether it is writable.
    fn acquire(ask: Ask, devices: Vec<Wire>) -> Option<(u32, Vec<(String, bool)>)> {
        acquire_with(ask, nothing_stored, None, "", devices)
    }

    /// [`acquire`] from a window `parent_window` exported through `link`, with `stored` as the
    /// permission store.
    fn acquire_with(
        ask: Ask,
        stored: crate::permit::Lookup,
        link: Option<crate::inputlink::Link>,
        parent_window: &str,
        devices: Vec<Wire>,
    ) -> Option<(u32, Vec<(String, bool)>)> {
        let Some(bus) = crate::lockmode::tests::bus() else {
            eprintln!("no dbus-daemon; skipped");
            return None;
        };
        zbus::block_on(async {
            let (client, portal) = crate::tests::portal_with(&bus, |frontend| Usb {
                frontend,
                link,
                ask,
                stored,
            })
            .await;
            let sender = client.unique_name().unwrap().trim_start_matches(':');
            let handle = format!("{}{}/usb0", crate::REQUEST_PREFIX, sender.replace('.', "_"));
            let handle = handle.as_str();
            let path = ObjectPath::try_from(handle).unwrap();
            let options: HashMap<String, OwnedVariant> = HashMap::new();
            let body = (path, parent_window, "org.example.Flasher", devices, options);
            let reply =
                crate::tests::call_portal(&client, &portal, "Usb", "AcquireDevices", &body).await;
            let reply = reply.expect("AcquireDevices answers");
            let (code, results) = reply.body().deserialize::<(u32, crate::Results)>().unwrap();
            assert!(
                !crate::tests::request_served(&portal, handle).await,
                "no Request object stays behind"
            );
            type Replied = Vec<(String, HashMap<String, OwnedVariant>)>;
            let devices = results.get("devices").expect("devices is always replied");
            let devices = Replied::try_from(devices.try_clone().unwrap()).unwrap();
            let devices = (devices.into_iter())
                .map(|(id, o)| (id, bool::try_from(&*o["writable"]).unwrap()))
                .collect();
            Some((code, devices))
        })
    }

    #[test]
    fn allow_replies_each_device_asked_for_with_the_access_asked_for() {
        let devices = vec![wire("dev1", Some(true)), wire("dev2", None)];
        let Some((code, replied)) = acquire(allow, devices) else {
            return;
        };
        assert_eq!(code, crate::RESPONSE_OK);
        assert_eq!(replied, [("dev1".into(), true), ("dev2".into(), false)]);
        let asked = ASKED.lock().unwrap().take().expect("the prompt was asked");
        assert_eq!(asked.app_id, "org.example.Flasher");
        let lines: Vec<&str> = asked.devices.iter().map(|d| d.line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "SanDisk Corp. Cruzer Blade (0781:5567)",
                "Reading only: SanDisk Corp. Cruzer Blade (0781:5567)"
            ]
        );
    }

    #[test]
    fn deny_replies_no_device() {
        let Some((code, replied)) = acquire(deny, vec![wire("dev1", Some(true))]) else {
            return;
        };
        assert_eq!(code, crate::RESPONSE_CANCELLED);
        assert!(replied.is_empty());
    }

    #[test]
    fn a_call_for_no_device_or_too_many_is_refused_without_a_prompt() {
        let too_many = (0..=MAX_DEVICES)
            .map(|i| wire(&format!("d{i}"), None))
            .collect();
        for devices in [Vec::new(), too_many] {
            let Some((code, replied)) = acquire(|_, _| panic!("prompted"), devices) else {
                return;
            };
            assert_eq!(code, crate::RESPONSE_OTHER);
            assert!(replied.is_empty());
        }
    }

    #[test]
    fn a_remembered_allow_answers_without_exporting_the_x11_parent() {
        use crate::inputlink::tests::{fake_x11_exports_until, link_on};
        const LAST: u32 = 1;
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let compositor = fake_x11_exports_until(theirs, LAST);
        let link = link_on(ours);
        let devices = vec![wire("dev1", Some(false))];
        let prompted = |_: Asked, _: &AtomicBool| panic!("prompted");
        let Some(replied) = acquire_with(
            prompted,
            the_stick_stored,
            Some(link.clone()),
            "x11:3a00007",
            devices,
        ) else {
            return;
        };
        assert_eq!(replied, (crate::RESPONSE_OK, vec![("dev1".into(), false)]));
        let _last = link.export_x11(LAST, std::process::id());
        assert_eq!(
            compositor.join().unwrap(),
            [LAST],
            "no window is exported before the test's own"
        );
    }

    /// Answers every prompt with Allow, and records what it was asked.
    fn allow_noted(asked: Asked, _: &AtomicBool) -> bool {
        *NOTED.lock().unwrap() = Some(asked);
        true
    }

    static NOTED: std::sync::Mutex<Option<Asked>> = std::sync::Mutex::new(None);

    #[test]
    fn a_device_the_store_lacks_is_asked_under_the_exported_parent_offering_remember() {
        use crate::inputlink::tests::{fake_x11_export, link_on};
        let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let compositor = fake_x11_export(theirs, "abc");
        let mut other = STICK;
        other[4] = ("ID_SERIAL", "SanDisk_Cruzer_Blade_9999");
        let mut devices = vec![wire("dev1", Some(false))];
        devices[0].1 = wire_info(&other);
        let link = Some(link_on(ours));
        let Some((code, _)) =
            acquire_with(allow_noted, the_stick_stored, link, "x11:3a00007", devices)
        else {
            return;
        };
        assert_eq!(code, crate::RESPONSE_OK);
        let asked = NOTED.lock().unwrap().take().expect("the prompt was asked");
        assert_eq!(asked.parent.as_deref(), Some("abc"));
        assert!(asked.offer_remember);
        assert_eq!(compositor.join().unwrap().0, 0x3a0_0007);
    }
}
