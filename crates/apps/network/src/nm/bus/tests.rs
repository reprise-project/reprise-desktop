use super::act::{
    Asked, Write, act, added_uuid, claim_import, hotspot_on, hotspot_settings, import_error,
    import_of, join_wifi, once_more, own_hotspot, save_ip4, save_wifi, told, vpn_asked,
};
use super::call::{Failure, auth_failure, clean};
use super::follow::{Joining, Seen, Settle, Why, not_joined};
use super::wifi::{
    agent_held, forgets, key_flags, key_mgmt_for, keyless_mgmt, mgmt_for, new_flags, new_uuid,
    rekey_mgmt, rekey_offered, rekeyed, retyped_flags, wifi_settings, with_props,
};
use super::*;
use crate::rules::{AGENT_OWNED, NOT_REQUIRED, NOT_SAVED};
use reprisebus::secrets::Left;
use zbus::Variant;

fn props(entries: Vec<(&str, Variant<'static>)>) -> Props {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.try_to_owned().unwrap()))
        .collect()
}

const DEV: &str = "/org/freedesktop/NetworkManager/Devices/2";

fn join() -> Cmd {
    Cmd::Connect {
        device: "/org/freedesktop/NetworkManager/Devices/10".into(),
        ap: "/".into(),
        ssid: "Net".into(),
        key: None,
        hidden: false,
        unsaved: false,
    }
}

#[test]
fn common_network_manager_errors_read_as_sentences() {
    let nm = |name: &str, msg: &str| {
        let raw = format!("org.freedesktop.NetworkManager.{name}: {msg}");
        match clean(raw) {
            Failure::Text(t) => t,
            Failure::Dismissed => panic!("an error is never a dismissal"),
        }
    };
    let not_allowed = reprisekit::kit_tr!("polkit-not-allowed");
    let not_ready = "The network adapter is not ready. Make sure it is turned on and \
                     enabled, then try again.";
    assert_eq!(
        nm("PermissionDenied", "Not authorized to control networking."),
        not_allowed
    );
    assert_eq!(
        nm("Settings.PermissionDenied", "Insufficient privileges."),
        not_allowed
    );
    assert_eq!(
        nm("Failed", "Not authorized to share connections"),
        not_allowed
    );
    assert_eq!(
        nm(
            "ConnectionNotAvailable",
            "No suitable device found for this connection (device wlan0 not available \
             because device is not available)."
        ),
        not_ready
    );
    assert_eq!(
        nm("UnknownDevice", "No device found for the requested iface."),
        not_ready
    );
    assert_eq!(
        nm(
            "AgentManager.NoSecrets",
            "No agents were available for this request."
        ),
        "This connection needs a password, and none was given."
    );
    assert_eq!(
        nm(
            "ConnectionAlreadyActive",
            "This connection is already active."
        ),
        "ConnectionAlreadyActive: This connection is already active.",
        "an unmapped error keeps its text without the bus-name prefix"
    );
    assert_eq!(
        clean("org.freedesktop.zbus.Error: Not authorized to perform this operation"),
        Failure::Text(not_allowed.clone()),
        "a refused property write reaches zbus as its own error name"
    );
    assert_eq!(
        clean("org.freedesktop.DBus.Error.AccessDenied: Rejected send message"),
        Failure::Text(not_allowed)
    );
}

/// None if it is still running.
fn settled(seen: &[Seen]) -> Option<Option<Why>> {
    let mut s = Settle::default();
    seen.iter().find_map(|&x| s.feed(x))
}

#[test]
fn a_join_that_fails_on_its_key_says_the_key_was_refused() {
    // A stale key: NetworkManager asks for new secrets twice, finds no agent, and fails the device
    // before the active connection deactivates as "device disconnected".
    let stale_key = [
        Seen::Active(1, 0),
        Seen::Device(50, 0),
        Seen::Device(60, 8),
        Seen::Device(50, 0),
        Seen::Device(60, 8),
        Seen::Device(120, 7),
        Seen::Active(4, 3),
    ];
    let why = settled(&stale_key).flatten().unwrap();
    assert_eq!(why, Why::Secrets);
    let joining = |asked| Joining::Wifi {
        ssid: "Home".into(),
        asked,
    };
    assert_eq!(
        not_joined(&joining(false), "Home", why),
        "The key for Home was not accepted."
    );
    assert_eq!(
        not_joined(&joining(true), "Home", why),
        "Home was not connected: no key was given.",
        "a box cancelled, timed out or refused says nothing of the key"
    );
    assert_eq!(
        settled(&[Seen::Device(120, 53), Seen::Active(4, 3)]),
        Some(Some(Why::NotFound))
    );
    assert_eq!(
        settled(&[Seen::Device(120, 17), Seen::Active(4, 3)]),
        Some(Some(Why::NoAddress))
    );
    assert_eq!(settled(&stale_key[..6]), None, "still running");
}

#[test]
fn a_hotspot_that_does_not_start_names_dnsmasq_or_the_band() {
    let hotspot = Joining::Hotspot { ssid: "Lab".into() };
    let no_dnsmasq = settled(&[
        Seen::Device(70, 0),
        Seen::Device(120, 5),
        Seen::Active(4, 3),
    ]);
    assert_eq!(
        not_joined(&hotspot, "Lab", no_dnsmasq.flatten().unwrap()),
        "The hotspot Lab did not start: this computer could not share its connection. Hotspots \
         need dnsmasq, which may not be installed."
    );
    for why in [Why::Secrets, Why::Login, Why::NotFound, Why::Other] {
        assert_eq!(
            not_joined(&hotspot, "Lab", why),
            "The hotspot Lab did not start. This adapter may not support a hotspot on the chosen \
             band: try another band in Create Hotspot."
        );
    }
}

#[test]
fn a_join_the_user_ends_or_replaces_is_no_failure() {
    assert_eq!(
        settled(&[Seen::Active(1, 0), Seen::Active(2, 1)]),
        Some(None)
    );
    let replaced = [
        Seen::Device(110, 60),
        Seen::Device(30, 60),
        Seen::Active(4, 3),
    ];
    assert_eq!(settled(&replaced), Some(None));
    assert_eq!(
        settled(&[Seen::Active(4, 2)]),
        Some(None),
        "disconnected by the user"
    );
}

#[test]
fn a_vpn_the_server_refuses_names_the_login() {
    let why = settled(&[Seen::Active(1, 0), Seen::Active(4, 10)])
        .flatten()
        .unwrap();
    assert_eq!(
        not_joined(&Joining::Vpn { asked: false }, "Office", why),
        "The server for Office did not accept the login."
    );
    assert_eq!(settled(&[Seen::Active(4, 9)]), Some(Some(Why::Secrets)));
    assert_eq!(settled(&[Seen::Active(4, 6)]), Some(Some(Why::Other)));
}

#[test]
fn a_vpn_whose_plugin_asks_again_after_connecting_names_the_login() {
    let refused = [
        Seen::Active(1, 0),
        Seen::Vpn(2),
        Seen::Vpn(3),
        Seen::Vpn(2),
        Seen::Vpn(3),
        Seen::Vpn(2),
        Seen::Active(4, 9),
    ];
    let why = settled(&refused).flatten().unwrap();
    assert_eq!(why, Why::Login);
    assert_eq!(
        not_joined(&Joining::Vpn { asked: true }, "Office", why),
        "The server for Office did not accept the login."
    );
    let first_box_cancelled = [Seen::Active(1, 0), Seen::Vpn(2), Seen::Active(4, 9)];
    let why = settled(&first_box_cancelled).flatten().unwrap();
    assert_eq!(why, Why::Secrets, "nothing reached the server");
    assert_eq!(
        not_joined(&Joining::Vpn { asked: true }, "Office", why),
        "Office was not connected: no password or key was given."
    );
    let refused_once = [
        Seen::Active(1, 0),
        Seen::Vpn(2),
        Seen::Vpn(3),
        Seen::Vpn(2),
        Seen::Active(4, 9),
    ];
    assert_eq!(settled(&refused_once), Some(Some(Why::Login)));
    let answered_then_up = [Seen::Vpn(2), Seen::Vpn(3), Seen::Vpn(4), Seen::Active(2, 1)];
    assert_eq!(settled(&answered_then_up), Some(None));
}

#[test]
fn a_vpn_whose_plugin_fails_by_itself_says_it_could_not_connect() {
    let plugin_failed = [
        Seen::Active(1, 1),
        Seen::Vpn(2),
        Seen::Vpn(3),
        Seen::Active(4, 0),
    ];
    let mut s = Settle::default();
    s.vpn = true;
    let why = plugin_failed.iter().find_map(|&x| s.feed(x)).flatten();
    assert_eq!(why, Some(Why::Other));
    assert_eq!(
        not_joined(&Joining::Vpn { asked: false }, "Office", Why::Other),
        "Reprise could not connect to Office."
    );
    assert_eq!(
        settled(&[Seen::Active(1, 1), Seen::Active(4, 0)]),
        Some(None),
        "not a plugin VPN"
    );
}

#[test]
fn a_connect_read_after_it_reached_connect_counts_an_ask_after_it() {
    let mut s = Settle::default();
    s.vpn_read(3);
    assert_eq!(s.feed(Seen::Vpn(2)), None);
    assert_eq!(s.feed(Seen::Active(4, 9)), Some(Some(Why::Login)));
    let mut s = Settle::default();
    s.vpn_read(2);
    assert_eq!(
        s.feed(Seen::Active(4, 9)),
        Some(Some(Why::Secrets)),
        "a read before CONNECT counts nothing"
    );
}

#[test]
fn a_vpn_secret_is_the_agents_to_ask_when_it_keeps_it_or_can_box_through_the_plugin() {
    assert!(vpn_asked(Asked::Vpn, false, false), "an agent-owned secret");
    assert!(vpn_asked(Asked::WireGuard { unsaved: 1 }, false, false));
    assert!(
        vpn_asked(Asked::Nothing, true, true),
        "a saved one the agent may box"
    );
    assert!(
        !vpn_asked(Asked::Nothing, true, false),
        "a plugin without an auth dialog, or a WireGuard key the profile keeps"
    );
    assert!(
        !vpn_asked(Asked::Nothing, false, true),
        "no agent in this session"
    );
    let wireguard = Joining::Vpn {
        asked: vpn_asked(Asked::Nothing, true, false),
    };
    assert_eq!(
        not_joined(&wireguard, "i21wg", Why::Secrets),
        "i21wg asked for a password or key, and none is saved."
    );
}

#[test]
fn a_vpn_secret_box_cancelled_says_none_was_given() {
    let cancelled = [Seen::Active(1, 0), Seen::Device(120, 7), Seen::Active(4, 3)];
    let why = settled(&cancelled).flatten().unwrap();
    assert_eq!(
        not_joined(&Joining::Vpn { asked: true }, "i21wg", why),
        "i21wg was not connected: no password or key was given."
    );
    assert_eq!(
        not_joined(&Joining::Vpn { asked: false }, "i21wg", why),
        "i21wg asked for a password or key, and none is saved."
    );
}

#[test]
fn a_dismissed_prompt_has_no_message_box_and_a_refusal_has_one() {
    let denied = || {
        reprisebus::error::reply(
            "org.freedesktop.NetworkManager.PermissionDenied",
            "Not authorized to control networking.",
        )
    };
    let dismissed = auth_failure(denied(), || true);
    assert_eq!(dismissed, Failure::Dismissed);
    assert!(matches!(
        ran(&join(), Err(dismissed)),
        Wake::Ran { error: None, .. }
    ));
    let refused = auth_failure(denied(), || false);
    assert_eq!(
        refused,
        Failure::Text(reprisekit::kit_tr!("polkit-not-allowed"))
    );
    assert!(matches!(
        ran(&join(), Err(refused)),
        Wake::Ran { error: Some(_), .. }
    ));
}

#[test]
fn a_prompt_left_open_past_the_call_timeout_says_to_check_and_try_again() {
    let io = zbus::Error::from(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "timed out",
    ));
    let failure = auth_failure(io, || panic!("a timeout is no dismissal"));
    assert_eq!(
        failure,
        Failure::Text(reprisekit::kit_tr!("polkit-gave-up"))
    );
}

#[test]
fn only_a_bare_signal_update_skips_the_rebuild() {
    let ap = "/org/freedesktop/NetworkManager/AccessPoint/7";
    let scan = props(vec![
        ("Strength", Variant::from(55u8)),
        ("LastSeen", Variant::from(1234i32)),
    ]);
    assert_eq!(
        wake_for_change(ap, AP_IFACE, &scan),
        Some(Wake::Strength {
            path: ap.into(),
            strength: Some(55)
        })
    );
    let seen = props(vec![("LastSeen", Variant::from(1234i32))]);
    assert_eq!(
        wake_for_change(ap, AP_IFACE, &seen),
        Some(Wake::Strength {
            path: ap.into(),
            strength: None
        })
    );
    let flags = props(vec![
        ("Strength", Variant::from(55u8)),
        ("RsnFlags", Variant::from(0x100u32)),
    ]);
    assert_eq!(wake_for_change(ap, AP_IFACE, &flags), Some(Wake::Bus));
}

#[test]
fn a_scan_stamp_patches_the_radio_without_a_read() {
    let dev = "/org/freedesktop/NetworkManager/Devices/3";
    let stamp = props(vec![("LastScan", Variant::from(5000i64))]);
    assert_eq!(
        wake_for_change(dev, WIRELESS_IFACE, &stamp),
        Some(Wake::Link {
            path: dev.into(),
            kbit: None,
            scan: Some(5000)
        })
    );
    let mut snap = Snapshot {
        devices: vec![Device {
            path: dev.into(),
            kind: Kind::Wifi,
            speed_mbit: 6,
            wifi: Some(Wifi::default()),
            ..Device::default()
        }],
        ..Snapshot::default()
    };
    assert!(patch_link(&mut snap, dev, None, Some(5000)));
    assert_eq!(snap.devices[0].wifi.as_ref().unwrap().last_scan, 5000);
    assert_eq!(snap.devices[0].speed_mbit, 6, "the bitrate stays");
}

#[test]
fn a_bitrate_update_patches_the_radio_without_a_read() {
    let dev = "/org/freedesktop/NetworkManager/Devices/3";
    let rate = |extra: Vec<(&str, Variant<'static>)>| {
        let mut p = props(vec![("Bitrate", Variant::from(54000u32))]);
        p.extend(props(extra));
        wake_for_change(dev, WIRELESS_IFACE, &p)
    };
    let patched = |scan| {
        Some(Wake::Link {
            path: dev.into(),
            kbit: Some(54000),
            scan,
        })
    };
    assert_eq!(rate(vec![]), patched(None));
    assert_eq!(
        rate(vec![("LastScan", Variant::from(5000i64))]),
        patched(Some(5000))
    );
    assert_eq!(
        rate(vec![(
            "ActiveAccessPoint",
            Variant::from(zbus::ObjectPath::from_static_str_unchecked("/ap/1"))
        )]),
        Some(Wake::Bus),
        "a new access point is a real change"
    );
    let mut snap = Snapshot {
        devices: vec![Device {
            path: dev.into(),
            kind: Kind::Wifi,
            speed_mbit: 6,
            ..Device::default()
        }],
        ..Snapshot::default()
    };
    assert!(patch_link(&mut snap, dev, Some(54000), None));
    assert_eq!(snap.devices[0].speed_mbit, 54);
    assert!(
        !patch_link(
            &mut snap,
            "/org/freedesktop/NetworkManager/Devices/9",
            Some(1000),
            None
        ),
        "an unknown device wants a read"
    );
}

#[test]
fn a_strength_update_patches_the_ap_and_keeps_the_list_in_order() {
    let ap = |path: &str, ssid: &str, strength: u8, active: bool| AccessPoint {
        path: path.into(),
        ssid: ssid.into(),
        strength,
        active,
        ..AccessPoint::default()
    };
    let mut snap = Snapshot {
        devices: vec![Device {
            path: "/d/1".into(),
            wifi: Some(Wifi {
                active_ssid: Some("Home".into()),
                strength: 70,
                last_scan: 0,
                saved: Default::default(),
                aps: vec![
                    ap("/ap/1", "Home", 70, true),
                    ap("/ap/2", "Cafe", 40, false),
                ],
            }),
            ..Device::default()
        }],
        ..Snapshot::default()
    };
    assert!(patch_strength(&mut snap, "/ap/1", Some(20)));
    let wifi = snap.devices[0].wifi.as_ref().unwrap();
    assert_eq!(wifi.strength, 20, "the live network's strength follows");
    assert_eq!(
        wifi.aps
            .iter()
            .map(|a| (a.path.as_str(), a.strength))
            .collect::<Vec<_>>(),
        [("/ap/2", 40), ("/ap/1", 20)],
        "strongest first"
    );
    assert!(patch_strength(&mut snap, "/ap/2", None));
    assert!(
        !patch_strength(&mut snap, "/ap/9", Some(1)),
        "an unknown access point wants a read"
    );
}

#[test]
fn an_owned_wifi_profile_carries_a_user_permission() {
    let key = psk("hunter22");
    let owned = wifi_settings(
        "u-1",
        &"Home".into(),
        Some(&key),
        "wpa-psk",
        false,
        Some("alice"),
        AGENT_OWNED,
    );
    assert_eq!(
        owned["connection"].get("permissions"),
        Some(&Variant::from(vec!["user:alice".to_string()])),
        "permissions is [\"user:alice\"]"
    );
    let shared = wifi_settings(
        "u-1",
        &"Home".into(),
        None,
        "wpa-psk",
        false,
        None,
        AGENT_OWNED,
    );
    assert!(
        !shared["connection"].contains_key("permissions"),
        "a system-wide profile has no permissions key"
    );
}

#[test]
fn a_wpa3_only_network_gets_an_sae_profile() {
    assert_eq!(key_mgmt_for(0, 0x400), "sae", "SAE alone is sae");
    assert_eq!(key_mgmt_for(0, 0x100 | 0x400), "wpa-psk", "a mixed network");
    assert_eq!(key_mgmt_for(0x100, 0x400), "wpa-psk", "WPA1 PSK beside SAE");
    assert_eq!(key_mgmt_for(0, 0x100), "wpa-psk");
    let key = psk("hunter22");
    let sae = wifi_settings(
        "u-1",
        &"Home".into(),
        Some(&key),
        "sae",
        false,
        None,
        AGENT_OWNED,
    );
    assert_eq!(
        sae["802-11-wireless-security"].get("key-mgmt"),
        Some(&Variant::from("sae")),
        "key-mgmt is sae"
    );
}

#[test]
fn an_enhanced_open_network_joined_with_no_key_gets_an_owe_profile() {
    assert_eq!(keyless_mgmt(0, 0x800), Some("owe"));
    assert_eq!(
        keyless_mgmt(0, 0x1000),
        Some("owe"),
        "the open half of a pair"
    );
    assert_eq!(keyless_mgmt(0, 0), None, "an open network");
    let owe = wifi_settings("u-1", &"Station".into(), None, "owe", false, None, 0);
    assert_eq!(
        owe["802-11-wireless-security"].get("key-mgmt"),
        Some(&Variant::from("owe"))
    );
    let open = wifi_settings("u-1", &"Cafe".into(), None, "", false, None, 0);
    assert!(!open.contains_key("802-11-wireless-security"));
}

#[test]
fn an_8021x_login_on_a_suite_b_only_network_gets_a_suite_b_profile() {
    let login = Key::Enterprise(Box::new(Enterprise {
        eap: Eap::Tls,
        identity: "alice".into(),
        private_key: Some("/home/alice/alice.key".into()),
        ..Enterprise::default()
    }));
    let suite_b = "wpa-eap-suite-b-192";
    assert_eq!(mgmt_for(Some(&login), 0, 0x2000), suite_b);
    assert_eq!(
        mgmt_for(Some(&login), 0, 0x2200),
        "wpa-eap",
        "a mixed network"
    );
    assert_eq!(mgmt_for(Some(&login), 0, 0x200), "wpa-eap");
    assert_eq!(
        mgmt_for(Some(&login), 0x200, 0x2000),
        suite_b,
        "WPA1 802.1X beside RSN Suite-B"
    );
    assert_eq!(mgmt_for(Some(&login), 0, 0), "wpa-eap", "a hidden network");
    assert_eq!(mgmt_for(Some(&psk("hunter22")), 0, 0x2000), "wpa-psk");
    assert_eq!(mgmt_for(None, 0, 0x800), "owe");
    fn mgmt(s: &HashMap<String, HashMap<String, Variant<'_>>>) -> String {
        match &s["802-11-wireless-security"]["key-mgmt"] {
            Variant::Str(t) => t.as_str().to_string(),
            v => panic!("{v:?}"),
        }
    }
    let new = wifi_settings(
        "u-1",
        &"Vault".into(),
        Some(&login),
        suite_b,
        false,
        None,
        0,
    );
    assert_eq!(mgmt(&new), suite_b);
    assert_eq!(new["802-1x"]["identity"], Variant::from("alice"));
    let saved = |key_mgmt: &'static str| {
        HashMap::from([(
            "802-11-wireless-security".to_string(),
            props(vec![("key-mgmt", Variant::from(key_mgmt))]),
        )])
    };
    let s = rekeyed(saved("wpa-eap"), &login, suite_b, false, false);
    assert_eq!(mgmt(&s), suite_b, "rejoined on a Suite-B network");
    let mixed = Some((0, 0x2200));
    for (current, ap, offered, why) in [
        (
            suite_b,
            mixed,
            suite_b,
            "a Suite-B profile on a mixed network",
        ),
        (
            suite_b,
            None,
            suite_b,
            "a Suite-B profile on an unknown network",
        ),
        (
            suite_b,
            Some((0, 0x200)),
            "wpa-eap",
            "a network with no Suite-B",
        ),
        ("wpa-eap", Some((0, 0x2000)), suite_b, "a Suite-B network"),
        ("wpa-eap", mixed, "wpa-eap", "a mixed network"),
        ("wpa-eap", None, "wpa-eap", "an unknown network"),
    ] {
        assert_eq!(rekey_offered(&login, current, ap), offered, "{why}");
    }
    assert_eq!(rekey_offered(&psk("hunter22"), suite_b, None), "wpa-psk");
    let offered = rekey_offered(&login, suite_b, mixed);
    let s = rekeyed(saved(suite_b), &login, offered, false, false);
    assert_eq!(mgmt(&s), suite_b, "kept on a mixed network");
}

fn psk(s: &str) -> Key {
    Key::Psk(Psk::new(s))
}

fn campus(e: Enterprise) -> HashMap<String, HashMap<String, Variant<'static>>> {
    let key = Key::Enterprise(Box::new(e));
    wifi_settings(
        "u-1",
        &"campus".into(),
        Some(&key),
        "wpa-psk",
        false,
        None,
        AGENT_OWNED,
    )
    .into_iter()
    .map(|(g, entries)| {
        let entries = entries
            .into_iter()
            .map(|(k, v)| (k, v.try_to_owned().unwrap().into()))
            .collect();
        (g, entries)
    })
    .collect()
}

fn file(path: &str) -> Variant<'static> {
    Variant::from([b"file://", path.as_bytes(), b"\0"].concat())
}

#[test]
fn a_peap_profile_logs_in_with_mschapv2_inside_the_tunnel() {
    let s = campus(Enterprise {
        eap: Eap::Peap,
        anonymous_identity: "anonymous@uni.example".into(),
        ca: CaSource::File("/etc/ssl/certs/uni.pem".into()),
        inner: Inner::Mschapv2,
        identity: "alice@uni.example".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    });
    assert_eq!(
        s["802-11-wireless-security"],
        HashMap::from([("key-mgmt".to_string(), Variant::from("wpa-eap"))]),
        "key-mgmt is wpa-eap and nothing else"
    );
    assert_eq!(
        s["802-1x"],
        HashMap::from([
            ("eap".to_string(), Variant::from(vec!["peap".to_string()])),
            ("identity".to_string(), Variant::from("alice@uni.example")),
            (
                "anonymous-identity".to_string(),
                Variant::from("anonymous@uni.example")
            ),
            ("ca-cert".to_string(), file("/etc/ssl/certs/uni.pem")),
            ("phase2-auth".to_string(), Variant::from("mschapv2")),
            ("password".to_string(), Variant::from("hunter22")),
            ("password-flags".to_string(), Variant::from(AGENT_OWNED)),
        ])
    );
}

#[test]
fn a_ttls_profile_with_no_ca_logs_in_with_pap() {
    let s = campus(Enterprise {
        eap: Eap::Ttls,
        inner: Inner::Pap,
        identity: "bob".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    });
    assert_eq!(
        s["802-1x"],
        HashMap::from([
            ("eap".to_string(), Variant::from(vec!["ttls".to_string()])),
            ("identity".to_string(), Variant::from("bob")),
            ("phase2-auth".to_string(), Variant::from("pap")),
            ("password".to_string(), Variant::from("hunter22")),
            ("password-flags".to_string(), Variant::from(AGENT_OWNED)),
        ]),
        "no ca-cert and no empty anonymous-identity"
    );
    let gtc = campus(Enterprise {
        eap: Eap::Ttls,
        inner: Inner::Gtc,
        ..Enterprise::default()
    });
    assert_eq!(gtc["802-1x"]["phase2-autheap"], Variant::from("gtc"));
    assert!(
        !gtc["802-1x"].contains_key("phase2-auth"),
        "TTLS takes GTC as an inner EAP method only"
    );
}

#[test]
fn a_profile_names_the_server_domain_and_can_trust_the_system_cas() {
    let s = campus(Enterprise {
        eap: Eap::Peap,
        ca: CaSource::System,
        domain: "radius.uni.example".into(),
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    });
    let x = &s["802-1x"];
    assert_eq!(x["system-ca-certs"], Variant::from(true));
    assert_eq!(
        x["domain-suffix-match"],
        Variant::from("radius.uni.example")
    );
    assert!(!x.contains_key("ca-cert"), "the system store needs no file");
    let file_ca = campus(Enterprise {
        ca: CaSource::File("/etc/ssl/certs/uni.pem".into()),
        domain: "uni.example".into(),
        ..Enterprise::default()
    });
    assert_eq!(
        file_ca["802-1x"]["domain-suffix-match"],
        Variant::from("uni.example")
    );
    assert!(!file_ca["802-1x"].contains_key("system-ca-certs"));
}

#[test]
fn a_tls_profile_carries_its_certificate_and_key() {
    let tls = Enterprise {
        eap: Eap::Tls,
        ca: CaSource::File("/home/alice/ca.pem".into()),
        identity: "alice".into(),
        password: Psk::new("unused"),
        client_cert: Some("/home/alice/alice.crt".into()),
        private_key: Some("/home/alice/alice.key".into()),
        private_key_password: Psk::new("swordfish"),
        ..Enterprise::default()
    };
    let s = campus(tls.clone());
    assert_eq!(
        s["802-1x"],
        HashMap::from([
            ("eap".to_string(), Variant::from(vec!["tls".to_string()])),
            ("identity".to_string(), Variant::from("alice")),
            ("ca-cert".to_string(), file("/home/alice/ca.pem")),
            ("client-cert".to_string(), file("/home/alice/alice.crt")),
            ("private-key".to_string(), file("/home/alice/alice.key")),
            (
                "private-key-password".to_string(),
                Variant::from("swordfish")
            ),
            (
                "private-key-password-flags".to_string(),
                Variant::from(AGENT_OWNED)
            ),
        ]),
        "no password or phase 2 for TLS"
    );
    let bare = campus(Enterprise {
        private_key_password: Psk::default(),
        ..tls
    });
    assert_eq!(
        bare["802-1x"]["private-key-password-flags"],
        Variant::from(4u32),
        "an unencrypted key needs no password"
    );
    assert!(!bare["802-1x"].contains_key("private-key-password"));
}

#[test]
fn a_new_profiles_key_is_agent_owned_and_goes_in_for_the_agent_to_store() {
    let key = psk("hunter22");
    let s = wifi_settings(
        "u-1",
        &"Home".into(),
        Some(&key),
        "wpa-psk",
        false,
        None,
        AGENT_OWNED,
    );
    let security = &s["802-11-wireless-security"];
    assert_eq!(security["psk"], Variant::from("hunter22"));
    assert_eq!(
        security["psk-flags"],
        Variant::from(AGENT_OWNED),
        "psk-flags is 1"
    );
}

#[test]
fn a_new_profiles_flags_follow_remember_and_the_keyring() {
    assert_eq!(new_flags(false, true), AGENT_OWNED, "kept by the agent");
    assert_eq!(
        new_flags(false, false),
        0,
        "no keyring: the profile keeps it"
    );
    assert_eq!(new_flags(true, true), NOT_SAVED, "Remember off");
    assert_eq!(new_flags(true, false), NOT_SAVED);
    let key = psk("hunter22");
    let kept = wifi_settings("u-1", &"Home".into(), Some(&key), "wpa-psk", false, None, 0);
    assert_eq!(
        kept["802-11-wireless-security"]["psk"],
        Variant::from("hunter22")
    );
    assert_eq!(
        kept["802-11-wireless-security"]["psk-flags"],
        Variant::from(0u32)
    );
    let asked = wifi_settings(
        "u-1",
        &"Home".into(),
        Some(&key),
        "wpa-psk",
        false,
        None,
        NOT_SAVED,
    );
    assert!(
        !asked["802-11-wireless-security"].contains_key("psk"),
        "no psk goes in"
    );
    assert_eq!(
        asked["802-11-wireless-security"]["psk-flags"],
        Variant::from(NOT_SAVED)
    );
}

#[test]
fn a_login_whose_remember_is_off_saves_no_password_and_leaves_it_to_the_agent() {
    let key = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        ..Enterprise::default()
    }));
    let peap = wifi_settings(
        "u-1",
        &"campus".into(),
        Some(&key),
        "wpa-psk",
        false,
        None,
        NOT_SAVED,
    );
    assert_eq!(peap["802-1x"]["password-flags"], Variant::from(NOT_SAVED));
    assert!(
        !peap["802-1x"].contains_key("password"),
        "no password goes in"
    );
}

#[test]
fn an_empty_key_password_is_not_required_unless_an_agent_holds_one() {
    let tls = |key_password: &str| {
        Key::Enterprise(Box::new(Enterprise {
            eap: Eap::Tls,
            identity: "alice".into(),
            client_cert: Some("/home/alice/alice.crt".into()),
            private_key: Some("/home/alice/alice.key".into()),
            private_key_password: Psk::new(key_password),
            ..Enterprise::default()
        }))
    };
    let flags = |s: &HashMap<String, HashMap<String, Variant<'_>>>| match &s["802-1x"]["private-key-password-flags"]
    {
        Variant::U32(n) => *n,
        v => panic!("{v:?}"),
    };
    let bare = tls("");
    for kept in [AGENT_OWNED, 0, NOT_SAVED] {
        let s = wifi_settings(
            "u-1",
            &"campus".into(),
            Some(&bare),
            "wpa-psk",
            false,
            None,
            kept,
        );
        assert_eq!(flags(&s), NOT_REQUIRED, "flags {kept}");
        assert!(!s["802-1x"].contains_key("private-key-password"));
    }
    let typed = tls("swordfish");
    let s = wifi_settings(
        "u-1",
        &"campus".into(),
        Some(&typed),
        "wpa-psk",
        false,
        None,
        NOT_SAVED,
    );
    assert_eq!(flags(&s), NOT_SAVED, "typed with Remember off: asked");
    assert!(!s["802-1x"].contains_key("private-key-password"));
    let saved = |held: u32| {
        HashMap::from([
            (
                "802-11-wireless-security".to_string(),
                props(vec![("key-mgmt", Variant::from("wpa-eap"))]),
            ),
            (
                "802-1x".to_string(),
                props(vec![
                    ("eap", Variant::from(vec!["tls"])),
                    ("private-key-password-flags", Variant::from(held)),
                ]),
            ),
        ])
    };
    let s = rekeyed(saved(0), &bare, "wpa-psk", true, false);
    assert_eq!(
        flags(&s),
        NOT_REQUIRED,
        "a rekey of a profile that keeps none"
    );
    let s = rekeyed(saved(1), &bare, "wpa-psk", false, false);
    assert_eq!(
        flags(&s),
        AGENT_OWNED,
        "the agent keeps the held key password"
    );
    assert!(!s["802-1x"].contains_key("private-key-password"));
    let s = rekeyed(saved(1), &bare, "wpa-psk", true, false);
    assert_eq!(flags(&s), NOT_SAVED, "Remember off: asked at each connect");
    assert!(!s["802-1x"].contains_key("private-key-password"));
}

#[test]
fn a_retyped_key_the_profile_kept_goes_to_the_agent_when_asked_to() {
    let current = |group: &str, flags: &str, f: u32| {
        HashMap::from([(
            group.to_string(),
            props(vec![
                ("key-mgmt", Variant::from("wpa-psk")),
                (flags, Variant::from(f)),
            ]),
        )])
    };
    let key = psk("hunter22");
    let wifi = "802-11-wireless-security";
    let s = rekeyed(current(wifi, "psk-flags", 0), &key, "wpa-psk", false, true);
    assert_eq!(s[wifi]["psk-flags"], Variant::from(AGENT_OWNED));
    assert_eq!(
        s[wifi]["psk"],
        Variant::from("hunter22"),
        "for the agent's save"
    );
    let s = rekeyed(current(wifi, "psk-flags", 0), &key, "wpa-psk", false, false);
    assert_eq!(
        s[wifi]["psk-flags"],
        Variant::from(0u32),
        "kept in the profile"
    );
    let s = rekeyed(current(wifi, "psk-flags", 0), &key, "wpa-psk", true, true);
    assert_eq!(
        s[wifi]["psk-flags"],
        Variant::from(NOT_SAVED),
        "Remember off wins"
    );
    let peap = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    }));
    let s = rekeyed(
        current("802-1x", "password-flags", 0),
        &peap,
        "wpa-psk",
        false,
        true,
    );
    assert_eq!(s["802-1x"]["password-flags"], Variant::from(AGENT_OWNED));
    assert_eq!(s["802-1x"]["password"], Variant::from("hunter22"));
}

#[test]
fn a_retyped_wep_key_takes_the_profiles_slot_and_type_and_an_agents_key_stays_the_agents() {
    let wep = |kind: u32, flags: u32| {
        HashMap::from([(
            "802-11-wireless-security".to_string(),
            props(vec![
                ("key-mgmt", Variant::from("none")),
                ("wep-key-type", Variant::from(kind)),
                ("wep-tx-keyidx", Variant::from(1u32)),
                ("wep-key0", Variant::from("kept0")),
                ("wep-key-flags", Variant::from(flags)),
            ]),
        )])
    };
    let wifi = "802-11-wireless-security";
    let key = Key::Wep(Psk::new("abcde"));
    let s = rekeyed(wep(2, 0), &key, mgmt_for(Some(&key), 0, 0), false, false);
    assert_eq!(s[wifi]["key-mgmt"], Variant::from("none"));
    assert_eq!(
        s[wifi]["wep-key1"],
        Variant::from("abcde"),
        "the slot it sends with"
    );
    assert_eq!(
        s[wifi]["wep-key0"],
        Variant::from("kept0"),
        "the other key stays"
    );
    assert_eq!(
        s[wifi]["wep-key-type"],
        Variant::from(2u32),
        "still a passphrase"
    );
    assert_eq!(s[wifi]["wep-tx-keyidx"], Variant::from(1u32));
    assert_eq!(s[wifi]["wep-key-flags"], Variant::from(0u32));
    assert!(!s[wifi].contains_key("psk"));
    for (typed, kind) in [("abcde", 1u32), ("a passphrase", 2)] {
        let key = Key::Wep(Psk::new(typed));
        let s = rekeyed(wep(0, 0), &key, "none", false, false);
        assert_eq!(
            s[wifi]["wep-key-type"],
            Variant::from(kind),
            "{typed} with no type"
        );
    }
    let s = rekeyed(wep(2, 0), &key, "none", true, false);
    assert!(!s[wifi].contains_key("wep-key1"), "Remember off");
    assert_eq!(s[wifi]["wep-key-flags"], Variant::from(NOT_SAVED));
    assert_eq!(s[wifi]["wep-key-type"], Variant::from(2u32));
    assert!(agent_held(&wep(1, AGENT_OWNED), &key));
    assert_eq!(key_flags(&wep(1, AGENT_OWNED)), AGENT_OWNED);
    let s = rekeyed(wep(1, AGENT_OWNED), &key, "none", false, false);
    assert!(!s[wifi].contains_key("wep-key1"));
    assert_eq!(s[wifi]["wep-key-flags"], Variant::from(AGENT_OWNED));
    let s = with_props(wep(2, 0), true, true, Some(&key), "none", 0);
    assert_eq!(s[wifi]["wep-key1"], Variant::from("abcde"), "Properties");
    assert_eq!(s[wifi]["wep-key-type"], Variant::from(2u32));
    let s = with_props(wep(2, 0), true, false, None, "wpa-psk", 0);
    assert_eq!(
        s[wifi]["wep-key-flags"],
        Variant::from(NOT_SAVED),
        "Remember off"
    );
    assert_eq!(s[wifi]["wep-key-type"], Variant::from(2u32));
    assert!(!s[wifi].contains_key("wep-key0"));
    assert!(!s[wifi].contains_key("psk-flags"));
}

#[test]
fn a_key_retyped_in_properties_moves_to_the_keyring_only_on_the_users_own_profile() {
    assert_eq!(
        retyped_flags(0, true),
        AGENT_OWNED,
        "kept in the profile, mine"
    );
    assert_eq!(retyped_flags(0, false), 0, "kept in a shared profile");
    assert_eq!(retyped_flags(NOT_SAVED, true), AGENT_OWNED);
    assert_eq!(retyped_flags(NOT_SAVED, false), 0);
    assert_eq!(retyped_flags(AGENT_OWNED, false), AGENT_OWNED);
}

#[test]
fn a_rekey_with_remember_off_saves_the_secret_nowhere() {
    let saved = |group: &str, key: &str| {
        HashMap::from([
            (
                "802-11-wireless-security".to_string(),
                props(vec![("key-mgmt", Variant::from("wpa-psk"))]),
            ),
            (group.to_string(), props(vec![(key, Variant::from(0u32))])),
        ])
    };
    let key = psk("hunter22");
    let s = rekeyed(
        saved("802-11-wireless-security", "psk-flags"),
        &key,
        "wpa-psk",
        true,
        false,
    );
    assert!(
        !s["802-11-wireless-security"].contains_key("psk"),
        "the saved psk goes"
    );
    assert_eq!(
        s["802-11-wireless-security"]["psk-flags"],
        Variant::from(NOT_SAVED)
    );
    let peap = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        ..Enterprise::default()
    }));
    let s = rekeyed(
        saved("802-1x", "password-flags"),
        &peap,
        "wpa-psk",
        true,
        false,
    );
    assert!(
        !s["802-1x"].contains_key("password"),
        "no empty password overwrites it"
    );
    assert_eq!(s["802-1x"]["password-flags"], Variant::from(NOT_SAVED));
}

#[test]
fn a_new_profile_leaves_the_agent_only_a_secret_it_never_saves() {
    let login = Key::Enterprise(Box::default());
    for key in [psk("hunter22"), login.clone()] {
        assert_eq!(
            Asked::of_new(Some(&key), AGENT_OWNED),
            Asked::Nothing,
            "the keyring answers"
        );
        assert_eq!(
            Asked::of_new(Some(&key), 0),
            Asked::Nothing,
            "the profile has it"
        );
    }
    assert_eq!(Asked::of_new(None, NOT_SAVED), Asked::Nothing);
    assert_eq!(Asked::of_new(Some(&psk("hunter22")), NOT_SAVED), Asked::Key);
    assert_eq!(Asked::of_new(Some(&login), NOT_SAVED), Asked::Password);
    let bare_tls = Key::Enterprise(Box::new(Enterprise {
        eap: Eap::Tls,
        ..Enterprise::default()
    }));
    assert_eq!(
        Asked::of_new(Some(&bare_tls), NOT_SAVED),
        Asked::Nothing,
        "a key without a password asks nothing"
    );
}

#[test]
fn an_enterprise_login_rewrites_a_saved_profile_as_wpa_eap() {
    let current = HashMap::from([
        (
            "connection".to_string(),
            props(vec![("uuid", Variant::from("u-1"))]),
        ),
        (
            "802-11-wireless-security".to_string(),
            props(vec![
                ("key-mgmt", Variant::from("wpa-psk")),
                ("psk-flags", Variant::from(1u32)),
            ]),
        ),
    ]);
    let key = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    }));
    let s = rekeyed(current.clone(), &key, "wpa-psk", false, false);
    assert_eq!(
        s["802-11-wireless-security"],
        HashMap::from([("key-mgmt".to_string(), Variant::from("wpa-eap"))])
    );
    assert_eq!(s["802-1x"]["identity"], Variant::from("alice"));
    assert_eq!(s["connection"]["uuid"], Variant::from("u-1"));
    let current = HashMap::from([(
        "802-11-wireless-security".to_string(),
        props(vec![
            ("key-mgmt", Variant::from("wpa-psk")),
            ("psk-flags", Variant::from(0u32)),
        ]),
    )]);
    let key = psk("hunter22");
    let s = rekeyed(current, &key, "sae", false, false);
    assert_eq!(
        s["802-11-wireless-security"],
        HashMap::from([
            ("key-mgmt".to_string(), Variant::from("wpa-psk")),
            ("psk".to_string(), Variant::from("hunter22")),
            ("psk-flags".to_string(), Variant::from(0u32)),
        ]),
        "a passphrase keeps the profile's own key-mgmt"
    );
}

/// The uuid goes into the new profile, so the agent is told of it before NetworkManager has it.
#[test]
fn a_new_profile_carries_a_fresh_random_uuid() {
    let (a, b) = (new_uuid().unwrap(), new_uuid().unwrap());
    assert_ne!(a, b);
    let dashes: Vec<usize> = a.match_indices('-').map(|(i, _)| i).collect();
    assert_eq!((a.len(), dashes), (36, vec![8, 13, 18, 23]));
    assert_eq!(&a[14..15], "4", "version 4");
    assert!("89ab".contains(&a[19..20]), "the RFC 4122 variant");
    let s = wifi_settings(
        &a,
        &"Home".into(),
        None,
        "wpa-psk",
        false,
        None,
        AGENT_OWNED,
    );
    assert_eq!(s["connection"]["uuid"], Variant::from(a.as_str()));
}

#[test]
fn a_rekey_never_writes_a_key_the_profile_leaves_to_an_agent() {
    for flags in [1u32, 2, 3] {
        let current = HashMap::from([(
            "802-11-wireless-security".to_string(),
            props(vec![
                ("key-mgmt", Variant::from("wpa-psk")),
                ("psk-flags", Variant::from(flags)),
            ]),
        )]);
        let key = psk("hunter22");
        assert!(agent_held(&current, &key), "flags {flags}");
        let s = rekeyed(current, &key, "wpa-psk", false, false);
        assert_eq!(
            s["802-11-wireless-security"],
            HashMap::from([
                ("key-mgmt".to_string(), Variant::from("wpa-psk")),
                ("psk-flags".to_string(), Variant::from(flags)),
            ]),
            "flags {flags}: no psk, the flags as they were"
        );
    }
}

#[test]
fn an_enterprise_rekey_never_writes_a_password_an_agent_keeps() {
    let eap_of = |flags_key: &str| match flags_key {
        "private-key-password-flags" => "tls",
        _ => "peap",
    };
    let current = |flags_key: &str, flags: u32| {
        HashMap::from([
            (
                "802-11-wireless-security".to_string(),
                props(vec![("key-mgmt", Variant::from("wpa-eap"))]),
            ),
            (
                "802-1x".to_string(),
                props(vec![
                    (flags_key, Variant::from(flags)),
                    ("eap", Variant::from(vec![eap_of(flags_key)])),
                ]),
            ),
        ])
    };
    let peap = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    }));
    let saved = current("password-flags", 2);
    assert!(agent_held(&saved, &peap));
    let s = rekeyed(saved, &peap, "wpa-psk", false, false);
    assert!(!s["802-1x"].contains_key("password"));
    assert_eq!(s["802-1x"]["password-flags"], Variant::from(2u32));
    assert_eq!(s["802-1x"]["identity"], Variant::from("alice"));

    let tls = Key::Enterprise(Box::new(Enterprise {
        eap: Eap::Tls,
        identity: "alice".into(),
        private_key: Some("/home/alice/alice.key".into()),
        private_key_password: Psk::new("swordfish"),
        ..Enterprise::default()
    }));
    let saved = current("private-key-password-flags", 1);
    assert!(agent_held(&saved, &tls));
    let s = rekeyed(saved, &tls, "wpa-psk", false, false);
    assert!(!s["802-1x"].contains_key("private-key-password"));
    assert_eq!(
        s["802-1x"]["private-key-password-flags"],
        Variant::from(1u32)
    );
    assert!(
        !agent_held(&current("password-flags", 0), &peap),
        "flags 0: NetworkManager keeps it"
    );
}

#[test]
fn a_rekey_that_leaves_a_secret_out_keeps_its_flags() {
    let profile = |groups: Vec<(&str, Vec<(&str, Variant<'static>)>)>| {
        (groups.into_iter())
            .map(|(g, e)| (g.to_string(), props(e)))
            .collect::<HashMap<String, Props>>()
    };
    let unencrypted_tls = Key::Enterprise(Box::new(Enterprise {
        eap: Eap::Tls,
        identity: "alice".into(),
        private_key: Some("/home/alice/alice.key".into()),
        ..Enterprise::default()
    }));
    let psk_profile = |flags: u32| {
        profile(vec![(
            "802-11-wireless-security",
            vec![
                ("key-mgmt", Variant::from("wpa-psk")),
                ("psk-flags", Variant::from(flags)),
            ],
        )])
    };
    let s = rekeyed(
        psk_profile(AGENT_OWNED),
        &unencrypted_tls,
        "wpa-psk",
        false,
        false,
    );
    let sec = &s["802-11-wireless-security"];
    assert_eq!(sec["key-mgmt"], Variant::from("wpa-eap"));
    assert_eq!(sec["psk-flags"], Variant::from(AGENT_OWNED));
    assert!(!sec.contains_key("psk"));
    let s = rekeyed(psk_profile(0), &unencrypted_tls, "wpa-psk", false, false);
    assert!(
        !s["802-11-wireless-security"].contains_key("psk-flags"),
        "a key the profile keeps itself stays where it is"
    );

    let peap_profile = profile(vec![
        (
            "802-11-wireless-security",
            vec![("key-mgmt", Variant::from("wpa-eap"))],
        ),
        (
            "802-1x",
            vec![
                ("eap", Variant::from(vec!["peap"])),
                ("password-flags", Variant::from(AGENT_OWNED)),
            ],
        ),
    ]);
    let s = rekeyed(peap_profile, &unencrypted_tls, "wpa-psk", false, false);
    assert_eq!(s["802-1x"]["password-flags"], Variant::from(AGENT_OWNED));
    assert_eq!(
        s["802-1x"]["private-key-password-flags"],
        Variant::from(NOT_REQUIRED)
    );
    assert!(!s["802-1x"].contains_key("password"));

    let tls_profile = profile(vec![
        (
            "802-11-wireless-security",
            vec![("key-mgmt", Variant::from("wpa-eap"))],
        ),
        (
            "802-1x",
            vec![
                ("eap", Variant::from(vec!["tls"])),
                ("private-key-password-flags", Variant::from(AGENT_OWNED)),
            ],
        ),
    ]);
    let peap = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    }));
    let s = rekeyed(tls_profile.clone(), &peap, "wpa-psk", true, false);
    assert_eq!(s["802-1x"]["password-flags"], Variant::from(NOT_SAVED));
    assert_eq!(
        s["802-1x"]["private-key-password-flags"],
        Variant::from(AGENT_OWNED),
        "Remember off: the write carries no secret"
    );
    let s = rekeyed(tls_profile, &peap, "wpa-psk", false, false);
    assert_eq!(s["802-1x"]["password"], Variant::from("hunter22"));
    assert_eq!(s["802-1x"]["password-flags"], Variant::from(0u32));
    assert!(
        !s["802-1x"].contains_key("private-key-password-flags"),
        "a write carrying a secret keeps no left-out flags"
    );
}

/// As `GetSettings` would read them back.
fn read_back(settings: HashMap<String, HashMap<String, Variant<'_>>>) -> HashMap<String, Props> {
    (settings.into_iter())
        .map(|(g, e)| {
            let e = (e.into_iter()).map(|(k, v)| (k, v.try_to_owned().unwrap()));
            (g, e.collect())
        })
        .collect()
}

#[test]
fn a_flag_kept_for_a_secret_the_profile_no_longer_uses_is_not_held_by_the_agent() {
    let unencrypted_tls = Key::Enterprise(Box::new(Enterprise {
        eap: Eap::Tls,
        identity: "alice".into(),
        private_key: Some("/home/alice/alice.key".into()),
        ..Enterprise::default()
    }));
    let psk_profile = HashMap::from([(
        "802-11-wireless-security".to_string(),
        props(vec![
            ("key-mgmt", Variant::from("wpa-psk")),
            ("psk-flags", Variant::from(AGENT_OWNED)),
        ]),
    )]);
    let passphrase = psk("hunter22");
    assert!(agent_held(&psk_profile, &passphrase));
    let tls = read_back(rekeyed(
        psk_profile,
        &unencrypted_tls,
        "wpa-psk",
        false,
        false,
    ));
    assert!(!agent_held(&tls, &passphrase), "the profile is 802.1X now");
    let back = rekeyed(tls.clone(), &passphrase, "wpa-psk", false, false);
    let sec = &back["802-11-wireless-security"];
    assert_eq!(sec["key-mgmt"], Variant::from("wpa-psk"));
    assert_eq!(sec["psk"], Variant::from("hunter22"));

    let peap = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    }));
    let mut tls = tls;
    (tls.get_mut("802-1x").unwrap()).insert("password-flags".into(), AGENT_OWNED.into());
    assert!(!agent_held(&tls, &peap), "a TLS login uses no password");
    let s = rekeyed(tls, &peap, "wpa-psk", false, false);
    assert_eq!(s["802-1x"]["password"], Variant::from("hunter22"));
}

#[test]
fn a_hidden_network_is_probed_for_by_name() {
    let key = psk("hunter22");
    let s = wifi_settings(
        "u-1",
        &"Attic".into(),
        Some(&key),
        "wpa-psk",
        true,
        None,
        AGENT_OWNED,
    );
    assert_eq!(s["802-11-wireless"]["hidden"], Variant::from(true));
    assert_eq!(
        s["802-11-wireless"]["ssid"],
        Variant::from(b"Attic".to_vec())
    );
    let sae = Key::Sae(Psk::new("hunter22"));
    let s = wifi_settings(
        "u-1",
        &"Attic".into(),
        Some(&sae),
        "wpa-psk",
        true,
        None,
        AGENT_OWNED,
    );
    assert_eq!(
        s["802-11-wireless-security"]["key-mgmt"],
        Variant::from("sae"),
        "a WPA3 key joins as sae though the hidden network has no access point to ask"
    );
    let open = wifi_settings(
        "u-1",
        &"Attic".into(),
        None,
        "wpa-psk",
        true,
        None,
        AGENT_OWNED,
    );
    assert_eq!(open["802-11-wireless"]["hidden"], Variant::from(true));
    assert!(
        !open.contains_key("802-11-wireless-security"),
        "no key, no security"
    );
    let seen = wifi_settings(
        "u-1",
        &"Attic".into(),
        None,
        "wpa-psk",
        false,
        None,
        AGENT_OWNED,
    );
    assert!(
        !seen["802-11-wireless"].contains_key("hidden"),
        "a network in the scan list is not marked hidden"
    );
}

#[test]
fn a_new_profile_carries_the_ssids_own_bytes() {
    let latin1 = Ssid(b"Caf\xe9".to_vec());
    let s = wifi_settings("u-1", &latin1, None, "wpa-psk", false, None, AGENT_OWNED);
    assert_eq!(
        s["802-11-wireless"].get("ssid"),
        Some(&Variant::from(b"Caf\xe9".to_vec())),
        "ssid is the bytes 43 61 66 e9"
    );
}

#[test]
fn a_hotspot_profile_is_an_access_point_sharing_its_address() {
    let s = hotspot_settings(
        "Desk",
        "hunter222",
        false,
        Band::A,
        Some("alice"),
        AGENT_OWNED,
    );
    assert_eq!(s["802-11-wireless"]["mode"], Variant::from("ap"));
    assert_eq!(s["802-11-wireless"]["band"], Variant::from("a"));
    assert_eq!(
        s["802-11-wireless"]["ssid"],
        Variant::from(b"Desk".to_vec())
    );
    assert_eq!(
        s["802-11-wireless-security"]["key-mgmt"],
        Variant::from("wpa-psk")
    );
    assert_eq!(s["ipv4"]["method"], Variant::from("shared"));
    assert_eq!(
        s["connection"]["permissions"],
        Variant::from(vec!["user:alice".to_string()])
    );
    let security = &s["802-11-wireless-security"];
    assert_eq!(security["psk-flags"], Variant::from(AGENT_OWNED));
    assert_eq!(
        security["psk"],
        Variant::from("hunter222"),
        "for the agent to keep"
    );
    let wpa3 = hotspot_settings("Desk", "hunter222", true, Band::Auto, None, 0);
    assert_eq!(
        wpa3["802-11-wireless-security"]["key-mgmt"],
        Variant::from("sae")
    );
    assert!(
        !wpa3["802-11-wireless"].contains_key("band"),
        "Automatic leaves the band to the driver"
    );
}

#[test]
fn stop_hotspot_picks_the_hotspot_running_on_its_radio() {
    let active = |conn: &str, device: &str| {
        let path = |p: &str| zbus::OwnedObjectPath::try_from(p.to_string()).unwrap();
        props(vec![
            ("Connection", Variant::from(path(conn))),
            ("Devices", Variant::from(vec![path(device)])),
        ])
    };
    let (wlan0, wlan1) = (
        "/org/freedesktop/NetworkManager/Devices/3",
        "/org/freedesktop/NetworkManager/Devices/4",
    );
    let hotspots = HashMap::from([(
        "/org/freedesktop/NetworkManager/Settings/9".to_string(),
        "Desk".to_string(),
    )]);
    let actives = vec![
        (
            "/a/1".to_string(),
            active("/org/freedesktop/NetworkManager/Settings/2", wlan0),
        ),
        (
            "/a/2".to_string(),
            active("/org/freedesktop/NetworkManager/Settings/9", wlan1),
        ),
    ];
    assert_eq!(hotspot_on(&actives, wlan1, &hotspots), Some("/a/2"));
    assert_eq!(
        hotspot_on(&actives, wlan0, &hotspots),
        None,
        "the client connection on the other radio stays"
    );
}

#[test]
fn a_rewritten_hotspot_keeps_its_uuid_and_drops_the_old_band() {
    let current = HashMap::from([
        (
            "connection".to_string(),
            props(vec![
                ("id", Variant::from("Hotspot")),
                ("uuid", Variant::from("u-1")),
            ]),
        ),
        (
            "802-11-wireless".to_string(),
            props(vec![("band", Variant::from("a"))]),
        ),
    ]);
    let m = merge_groups(
        current,
        hotspot_settings("Desk", "hunter222", false, Band::Auto, None, 0),
    );
    assert_eq!(m["connection"]["uuid"], Variant::from("u-1"));
    assert!(!m["802-11-wireless"].contains_key("band"));
}

#[test]
fn an_import_owns_the_profile_nmcli_names() {
    let uuid = "0b6c4d2e-9a41-4f3b-8c55-1d2e3f405162";
    assert_eq!(
        added_uuid(&format!("Connection 'work' ({uuid}) successfully added.\n")).as_deref(),
        Some(uuid)
    );
    assert_eq!(
        added_uuid(&format!(
            "Connection 'x (aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee)' ({uuid}) successfully added.\n"
        ))
        .as_deref(),
        Some(uuid),
        "a name holding a uuid comes first"
    );
    assert_eq!(
        added_uuid(&format!(
            "Verbindung »work« ({uuid}) erfolgreich hinzugefügt.\n"
        ))
        .as_deref(),
        Some(uuid),
        "a translated line"
    );
    assert_eq!(added_uuid("Connection 'work' successfully added.\n"), None);
    assert_eq!(added_uuid(""), None);
}

#[test]
fn only_a_shared_vpn_of_the_imported_plugin_is_the_imports() {
    let profile = |kind: &str, service: &str, permissions: &[&str]| {
        let permissions: Vec<String> = permissions.iter().map(|p| p.to_string()).collect();
        HashMap::from([
            (
                "connection".to_string(),
                props(vec![
                    ("type", Variant::from(kind.to_string())),
                    ("permissions", Variant::from(permissions)),
                ]),
            ),
            (
                "vpn".to_string(),
                props(vec![("service-type", Variant::from(service.to_string()))]),
            ),
        ])
    };
    let openvpn = "org.freedesktop.NetworkManager.openvpn";
    assert!(import_of(&profile("vpn", openvpn, &[]), "openvpn"));
    assert!(
        !import_of(&profile("vpn", openvpn, &["user:bob"]), "openvpn"),
        "another user's profile"
    );
    assert!(
        !import_of(
            &profile("vpn", "org.freedesktop.NetworkManager.vpnc", &[]),
            "openvpn"
        ),
        "another plugin's profile"
    );
    assert!(
        !import_of(&profile("802-3-ethernet", openvpn, &[]), "openvpn"),
        "a wired profile"
    );
}

#[test]
fn an_import_error_is_nmclis_own_sentence() {
    assert_eq!(
        import_error("Error: failed to find VPN plugin for openvpn.\n"),
        "failed to find VPN plugin for openvpn."
    );
    assert_eq!(import_error(""), "The file could not be imported.");
}

#[test]
fn a_rekey_keeps_the_profiles_key_mgmt() {
    assert_eq!(rekey_mgmt("sae", "wpa-psk"), "sae");
    assert_eq!(rekey_mgmt("wpa-psk", "sae"), "wpa-psk");
    assert_eq!(rekey_mgmt("", "sae"), "sae", "no security group yet");
    assert_eq!(rekey_mgmt("none", "wpa-psk"), "wpa-psk", "a WEP profile");
}

#[test]
fn quit_returns_at_once_with_no_thread() {
    let (cmds, rx) = async_channel::unbounded::<Cmd>();
    drop(rx);
    cmds.close();
    let (_done_tx, done) = channel();
    let handle = NmHandle { cmds, done };
    let start = std::time::Instant::now();
    handle.quit();
    assert!(start.elapsed() < QUIT_WAIT, "quit waited for the timeout");
}

#[derive(Clone, Default)]
struct Calls(
    std::sync::Arc<std::sync::Mutex<Vec<(&'static str, bool)>>>,
    std::sync::Arc<std::sync::Mutex<Vec<Written>>>,
);

impl Calls {
    fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Vec<(&'static str, bool)>>> {
        self.0.lock()
    }

    fn written(&self) -> Vec<Written> {
        self.1.lock().unwrap().clone()
    }
}

/// The path, the `version-id` an `Update2` gave, and the settings.
#[derive(Clone, Debug)]
struct Written {
    path: &'static str,
    version: Option<u64>,
    settings: HashMap<String, Props>,
}

fn interactive(hdr: &zbus::message::Header<'_>) -> bool {
    hdr.primary()
        .flags()
        .contains(zbus::message::Flags::ALLOW_INTERACTIVE_AUTH)
}

/// One saved Wi-Fi profile, "Home"; records which calls may prompt.
struct FakeNm(Calls);

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl FakeNm {
    fn activate_connection(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        _connection: zbus::OwnedObjectPath,
        _device: zbus::OwnedObjectPath,
        _ap: zbus::OwnedObjectPath,
    ) -> zbus::OwnedObjectPath {
        self.0
            .lock()
            .unwrap()
            .push(("ActivateConnection", interactive(&hdr)));
        zbus::OwnedObjectPath::try_from("/a/1").unwrap()
    }

    fn add_and_activate_connection(
        &self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        _settings: HashMap<String, Props>,
        _device: zbus::OwnedObjectPath,
        _ap: zbus::OwnedObjectPath,
    ) -> (zbus::OwnedObjectPath, zbus::OwnedObjectPath) {
        self.0
            .lock()
            .unwrap()
            .push(("AddAndActivateConnection", interactive(&hdr)));
        let path = |p: &str| zbus::OwnedObjectPath::try_from(p).unwrap();
        (path(NEW), path("/a/2"))
    }
}

/// logind's `user/self`, named alice.
struct FakeUser;

#[zbus::interface(name = "org.freedesktop.login1.User")]
impl FakeUser {
    #[zbus(property)]
    fn name(&self) -> String {
        "alice".into()
    }
}

struct FakeSettings;

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl FakeSettings {
    fn list_connections(&self) -> Vec<zbus::OwnedObjectPath> {
        vec![zbus::OwnedObjectPath::try_from(HOME).unwrap()]
    }

    fn get_connection_by_uuid(&self, uuid: &str) -> zbus::fdo::Result<zbus::OwnedObjectPath> {
        match uuid {
            HOME_UUID => Ok(zbus::OwnedObjectPath::try_from(HOME).unwrap()),
            _ => Err(zbus::fdo::Error::Failed("No such connection.".into())),
        }
    }
}

/// At `VersionId` 7 plus each write. The first `stale` writes are refused as changed meanwhile, and
/// the profile then reads back renamed ([`EDITED`]). An `Update` leaves it with the settings
/// `later` makes, when set.
struct FakeProfile {
    calls: Calls,
    path: &'static str,
    settings: fn() -> HashMap<String, Props>,
    later: Option<fn() -> HashMap<String, Props>>,
    version: u64,
    stale: u32,
    /// `stale` from the first write that goes through.
    then_stale: u32,
    edited: bool,
    /// `GetSecrets` is answered with NoSecrets.
    no_secrets: bool,
}

/// The name a [`FakeProfile`] changed under a write takes.
const EDITED: &str = "Home (edited)";

impl FakeProfile {
    fn new(
        calls: Calls,
        path: &'static str,
        settings: fn() -> HashMap<String, Props>,
    ) -> FakeProfile {
        FakeProfile {
            calls,
            path,
            settings,
            later: None,
            version: 7,
            stale: 0,
            then_stale: 0,
            edited: false,
            no_secrets: false,
        }
    }

    fn went_through(&mut self) {
        self.version += 1;
        if let Some(later) = self.later.take() {
            self.settings = later;
        }
        self.stale = std::mem::take(&mut self.then_stale);
    }

    fn record(&self, version: Option<u64>, settings: HashMap<String, Props>) {
        let path = self.path;
        let w = Written {
            path,
            version,
            settings,
        };
        self.calls.1.lock().unwrap().push(w);
    }
}

#[derive(zbus::DBusError, Debug)]
#[zbus(prefix = "org.freedesktop.NetworkManager.Settings")]
enum Refused {
    VersionIdMismatch(String),
    NoSecrets(String),
}

fn home() -> HashMap<String, Props> {
    HashMap::from([(
        "802-11-wireless".to_string(),
        props(vec![("ssid", Variant::from(b"Home".to_vec()))]),
    )])
}

fn home_eap_agent_held() -> HashMap<String, Props> {
    let mut s = home();
    s.insert(
        "802-11-wireless-security".into(),
        props(vec![("key-mgmt", Variant::from("wpa-eap"))]),
    );
    s.insert(
        "802-1x".into(),
        props(vec![
            ("eap", Variant::from(vec!["peap".to_string()])),
            ("password-flags", Variant::from(2u32)),
        ]),
    );
    s
}

#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl FakeProfile {
    fn get_settings(&self) -> HashMap<String, Props> {
        let mut s = (self.settings)();
        if let Some(security) = s.get_mut("802-11-wireless-security") {
            security.retain(|k, _| !crate::nm::WEP_KEYS.contains(&k.as_str()));
        }
        if self.edited {
            let id = Variant::from(EDITED).try_to_owned().unwrap();
            s.entry("connection".into())
                .or_default()
                .insert("id".into(), id);
        }
        s
    }

    #[zbus(property)]
    fn version_id(&self) -> u64 {
        self.version
    }

    /// Moves the `VersionId`, as NetworkManager does.
    fn get_secrets(&mut self, setting: &str) -> Result<HashMap<String, Props>, Refused> {
        self.version += 1;
        if self.no_secrets {
            return Err(Refused::NoSecrets("No agents were available.".into()));
        }
        let mut s = (self.settings)();
        let mut kept = s.remove(setting).unwrap_or_default();
        kept.retain(|k, _| crate::nm::WEP_KEYS.contains(&k.as_str()));
        Ok(HashMap::from([(setting.to_string(), kept)]))
    }

    fn update(
        &mut self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        settings: HashMap<String, Props>,
    ) {
        self.calls
            .lock()
            .unwrap()
            .push(("Update", interactive(&hdr)));
        self.record(None, settings);
        self.went_through();
    }

    fn update2(
        &mut self,
        #[zbus(header)] hdr: zbus::message::Header<'_>,
        settings: HashMap<String, Props>,
        _flags: u32,
        args: HashMap<String, zbus::OwnedVariant>,
    ) -> Result<HashMap<String, zbus::OwnedVariant>, Refused> {
        self.calls
            .lock()
            .unwrap()
            .push(("Update2", interactive(&hdr)));
        let at = (args.get("version-id")).and_then(|v| u64::try_from(v.try_clone().ok()?).ok());
        self.record(at, settings);
        if self.stale > 0 || at.is_some_and(|v| v != self.version) {
            self.stale = self.stale.saturating_sub(1);
            self.version += 1;
            self.edited = true;
            return Err(Refused::VersionIdMismatch("changed".into()));
        }
        self.went_through();
        Ok(HashMap::new())
    }
}

const HOME: &str = "/org/freedesktop/NetworkManager/Settings/1";
const HOME_UUID: &str = "0b6c4d2e-9a41-4f3b-8c55-1d2e3f405162";
/// Added by `AddAndActivateConnection`.
const NEW: &str = "/org/freedesktop/NetworkManager/Settings/2";

type Joined = Result<(String, bool, Option<Failure>), Failure>;

/// logind names the user alice. Gives each join's result and the calls made.
fn joins(
    profile: fn() -> HashMap<String, Props>,
    each: Vec<(&'static str, Option<Key>)>,
) -> (Vec<Joined>, Calls) {
    joins_as(Bus::default(), profile, each)
}

struct Bus {
    /// logind names the user.
    named: bool,
    /// Remember is off.
    unsaved: bool,
    /// The added profile can be read and written.
    new_served: bool,
    /// How many writes to "Home" find it changed meanwhile.
    stale: u32,
    /// The same after the first one that goes through.
    then_stale: u32,
}

impl Default for Bus {
    fn default() -> Bus {
        Bus {
            named: true,
            unsaved: false,
            new_served: true,
            stale: 0,
            then_stale: 0,
        }
    }
}

fn joins_as(
    bus: Bus,
    profile: fn() -> HashMap<String, Props>,
    each: Vec<(&'static str, Option<Key>)>,
) -> (Vec<Joined>, Calls) {
    let calls = Calls::default();
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    let recorded = calls.clone();
    let results = zbus::block_on(async move {
        let mut server = zbus::connection::Builder::unix_stream(a)
            .server(zbus::Guid::generate())
            .p2p()
            .serve_at(MANAGER_PATH, FakeNm(recorded.clone()))
            .serve_at(SETTINGS_PATH, FakeSettings)
            .serve_at(
                HOME,
                FakeProfile {
                    stale: bus.stale,
                    then_stale: bus.then_stale,
                    ..FakeProfile::new(recorded.clone(), HOME, profile)
                },
            );
        if bus.new_served {
            server = server.serve_at(NEW, FakeProfile::new(recorded, NEW, home_of_alice));
        }
        if bus.named {
            server = server.serve_at("/org/freedesktop/login1/user/self", FakeUser);
        }
        let (server, client) = futures_util::future::join(
            server.build(),
            zbus::connection::Builder::unix_stream(b).p2p().build(),
        )
        .await;
        let (_server, client) = (server.unwrap(), client.unwrap());
        let mut results = Vec::new();
        for (ssid, key) in each {
            let cmd = Cmd::Connect {
                device: DEV.into(),
                ap: "/".into(),
                ssid: ssid.into(),
                key,
                hidden: false,
                unsaved: bus.unsaved,
            };
            results.push(join_wifi(&client, &cmd).await);
        }
        results
    });
    (results, calls)
}

#[test]
fn a_new_network_is_not_saved_for_a_user_logind_does_not_name() {
    let key = Some(Key::Psk(Psk::new("new key")));
    let (results, calls) = joins_as(
        Bus {
            named: false,
            ..Bus::default()
        },
        home,
        vec![("Cafe", key)],
    );
    assert_eq!(
        results[0],
        Err(Failure::Text(
            "The network was not saved: the login service names no user for this session, and \
             a network joined here belongs to the user who joins it."
                .into()
        ))
    );
    assert!(
        calls.lock().unwrap().is_empty(),
        "no AddAndActivateConnection"
    );
}

#[test]
fn a_first_join_puts_the_key_into_the_profile_when_the_keyring_did_not_keep_it() {
    let add = ("AddAndActivateConnection", true);
    for (kept, asked, calls) in [
        (true, true, vec![add]),
        (false, false, vec![add, ("Update2", true)]),
    ] {
        super::act::KEYRING.set(Some((true, kept)));
        let (results, made) = joins(home, vec![("Cafe", Some(psk("hunter22")))]);
        super::act::KEYRING.set(None);
        assert!(
            matches!(&results[0], Ok((_, a, None)) if *a == asked),
            "kept in the keyring: {kept}: {results:?}"
        );
        assert_eq!(*made.lock().unwrap(), calls, "kept in the keyring: {kept}");
        let written = made.written();
        if kept {
            assert!(written.is_empty(), "{written:?}");
            continue;
        }
        let [w] = &written[..] else {
            panic!("one write: {written:?}");
        };
        let security = &w.settings["802-11-wireless-security"];
        assert_eq!((w.path, w.version), (NEW, Some(7)));
        assert_eq!(text(security, "psk"), "hunter22");
        assert_eq!(
            uint(security, "psk-flags"),
            0,
            "kept in the root-only keyfile"
        );
        assert_eq!(
            w.settings["802-11-wireless"]["ssid"],
            home()["802-11-wireless"]["ssid"],
            "the rest of the profile as read"
        );
    }
}

/// Rejoined with a passwordless TLS key, which keeps the agent-kept passphrase's flags.
fn home_after_unencrypted_tls() -> HashMap<String, Props> {
    let tls = Key::Enterprise(Box::new(Enterprise {
        eap: Eap::Tls,
        identity: "alice".into(),
        private_key: Some("/home/alice/alice.key".into()),
        ..Enterprise::default()
    }));
    read_back(rekeyed(
        home_psk(AGENT_OWNED),
        &tls,
        "wpa-psk",
        false,
        false,
    ))
}

#[test]
fn a_passphrase_typed_after_a_secret_less_8021x_rekey_rewrites_the_profile_as_wpa_psk() {
    let (results, calls) = joins(
        home_after_unencrypted_tls,
        vec![("Home", Some(psk("hunter22")))],
    );
    assert!(results[0].is_ok(), "{results:?}");
    let written = calls.written();
    let [w] = &written[..] else {
        panic!("one write: {written:?}");
    };
    let security = &w.settings["802-11-wireless-security"];
    assert_eq!(text(security, "key-mgmt"), "wpa-psk");
    assert_eq!(text(security, "psk"), "hunter22");
    assert_eq!(
        *calls.lock().unwrap(),
        vec![("Update2", true), ("ActivateConnection", true)]
    );
}

/// Sends with its third key, a passphrase, which its keyfile keeps beside a first key.
fn home_wep() -> HashMap<String, Props> {
    let mut s = home();
    s.insert(
        "802-11-wireless-security".into(),
        props(vec![
            ("key-mgmt", Variant::from("none")),
            ("wep-key-type", Variant::from(2u32)),
            ("wep-tx-keyidx", Variant::from(2u32)),
            ("wep-key0", Variant::from("abcde")),
            ("wep-key2", Variant::from("old passphrase")),
        ]),
    );
    s
}

#[test]
fn a_retyped_wep_passphrase_keeps_its_slot_its_type_and_the_other_keys() {
    let typed = || Some(Key::Wep(Psk::new("new passphrase")));
    let (results, calls) = joins(home_wep, vec![("Home", typed())]);
    assert!(results[0].is_ok(), "{results:?}");
    let written = calls.written();
    let w = &written[0].settings["802-11-wireless-security"];
    assert_eq!(text(w, "wep-key2"), "new passphrase");
    assert_eq!(uint(w, "wep-key-type"), 2);
    assert_eq!(uint(w, "wep-tx-keyidx"), 2);
    assert_eq!(text(w, "wep-key0"), "abcde", "read back with GetSecrets");
}

/// Its keyfile keeps the key it sends with, and with `others` a first key too.
fn wep_of_alice(others: bool) -> HashMap<String, Props> {
    let mut s = home_wep();
    s.extend(
        home_of_alice()
            .remove("connection")
            .map(|c| ("connection".to_string(), c)),
    );
    if !others {
        s.get_mut("802-11-wireless-security")
            .unwrap()
            .remove("wep-key0");
    }
    s
}

#[test]
fn a_wep_key_the_keyring_did_not_keep_goes_back_to_its_slot_at_wep_key_flags() {
    super::act::KEYRING.set(Some((true, false)));
    let (results, calls) = joins(
        || wep_of_alice(false),
        vec![("Home", Some(Key::Wep(Psk::new("new passphrase"))))],
    );
    super::act::KEYRING.set(None);
    assert!(results[0].is_ok(), "{results:?}");
    let written = calls.written();
    let [to_agent, back] = &written[..] else {
        panic!("a write for the agent and one back into the profile: {written:?}");
    };
    let w = &to_agent.settings["802-11-wireless-security"];
    assert_eq!(uint(w, "wep-key-flags"), AGENT_OWNED);
    let w = &back.settings["802-11-wireless-security"];
    assert_eq!(
        text(w, "wep-key2"),
        "new passphrase",
        "the slot it sends with"
    );
    assert_eq!(uint(w, "wep-key-flags"), 0);
    assert!(!w.contains_key("wep-key2-flags"));
    assert_eq!(uint(w, "wep-tx-keyidx"), 2);
}

#[test]
fn a_wep_profile_keeping_other_keys_stays_in_its_keyfile() {
    super::act::KEYRING.set(Some((true, true)));
    let (results, calls) = joins(
        || wep_of_alice(true),
        vec![("Home", Some(Key::Wep(Psk::new("new passphrase"))))],
    );
    super::act::KEYRING.set(None);
    assert!(results[0].is_ok(), "{results:?}");
    let written = calls.written();
    let [w] = &written[..] else {
        panic!("one write: {written:?}");
    };
    let w = &w.settings["802-11-wireless-security"];
    assert_eq!(uint(w, "wep-key-flags"), 0, "not moved to the keyring");
    assert_eq!(text(w, "wep-key2"), "new passphrase");
    assert_eq!(text(w, "wep-key0"), "abcde");
}

fn home_leap() -> HashMap<String, Props> {
    let mut s = home();
    s.insert(
        "802-11-wireless-security".into(),
        props(vec![
            ("key-mgmt", Variant::from("ieee8021x")),
            ("auth-alg", Variant::from("leap")),
            ("leap-username", Variant::from("alice")),
        ]),
    );
    s
}

/// An 802.1X login.
fn home_dynamic_wep() -> HashMap<String, Props> {
    let mut s = home();
    s.insert(
        "802-11-wireless-security".into(),
        props(vec![("key-mgmt", Variant::from("ieee8021x"))]),
    );
    s.insert(
        "802-1x".into(),
        props(vec![("eap", Variant::from(vec!["peap".to_string()]))]),
    );
    s
}

#[test]
fn a_wep_key_never_rewrites_a_leap_or_dynamic_wep_profile() {
    for (profile, why) in [
        (home_leap as fn() -> HashMap<String, Props>, "LEAP"),
        (home_dynamic_wep, "dynamic WEP"),
    ] {
        let key = Some(Key::Wep(Psk::new("abcdefghijklm")));
        let (results, calls) = joins(profile, vec![("Home", key)]);
        assert_eq!(
            results[0],
            Err(Failure::Text(
                "The network's settings changed meanwhile. Try again.".into()
            )),
            "{why}"
        );
        assert!(calls.written().is_empty(), "{why} is not written");
    }
}

#[test]
fn a_rekey_writes_at_the_profiles_version_and_reads_a_changed_one_once_more() {
    let retyped = || vec![("Home", Some(psk("hunter22")))];
    let rekey = |stale: u32| {
        joins_as(
            Bus {
                stale,
                ..Bus::default()
            },
            home,
            retyped(),
        )
    };
    for (stale, versions) in [(0, vec![Some(7)]), (1, vec![Some(7), Some(8)])] {
        let (results, calls) = rekey(stale);
        assert!(results[0].is_ok(), "{results:?}");
        let written = calls.written();
        let at: Vec<_> = written.iter().map(|w| w.version).collect();
        assert_eq!(at, versions, "changed {stale} times");
        let last = &written.last().unwrap().settings;
        assert_eq!(text(&last["802-11-wireless-security"], "psk"), "hunter22");
        let id = last.get("connection").map(|c| text(c, "id"));
        let edited = (stale > 0).then(|| EDITED.to_string());
        assert_eq!(id, edited, "built from the profile as read last");
    }
    let (results, calls) = rekey(2);
    assert_eq!(
        results[0],
        Err(Failure::Text(
            "The network's settings changed meanwhile. Try again.".into()
        ))
    );
    assert_eq!(calls.written().len(), 2, "not tried a third time");
    assert!(
        !calls
            .lock()
            .unwrap()
            .contains(&("ActivateConnection", true)),
        "not joined"
    );
}

/// logind names the user alice. `f` takes the client and the calls so far.
fn on_bus<T>(
    profile: fn() -> HashMap<String, Props>,
    f: impl AsyncFnOnce(&zbus::Connection, &Calls) -> T,
) -> (T, Calls) {
    let calls = Calls::default();
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    let recorded = calls.clone();
    let out = zbus::block_on(async move {
        let server = zbus::connection::Builder::unix_stream(a)
            .server(zbus::Guid::generate())
            .p2p()
            .serve_at(SETTINGS_PATH, FakeSettings)
            .serve_at(MANAGER_PATH, FakeNm(recorded.clone()))
            .serve_at("/ap/wpa2", FakeAp(0x100))
            .serve_at("/ap/both", FakeAp(0x500))
            .serve_at("/a/1", FakeActive(recorded.clone()))
            .serve_at("/a/2", FakeActive(recorded.clone()))
            .serve_at(HOME, FakeProfile::new(recorded.clone(), HOME, profile))
            .serve_at("/org/freedesktop/login1/user/self", FakeUser);
        let (server, client) = futures_util::future::join(
            server.build(),
            zbus::connection::Builder::unix_stream(b).p2p().build(),
        )
        .await;
        let (_server, client) = (server.unwrap(), client.unwrap());
        f(&client, &recorded).await
    });
    (out, calls)
}

/// Shared with every user.
fn home_psk(psk_flags: u32) -> HashMap<String, Props> {
    let mut s = home();
    s.insert(
        "802-11-wireless-security".into(),
        props(vec![
            ("key-mgmt", Variant::from("wpa-psk")),
            ("psk-flags", Variant::from(psk_flags)),
        ]),
    );
    s
}

#[test]
fn tcp_ip_properties_write_the_typed_address_at_the_profiles_version() {
    let wired = || {
        HashMap::from([(
            "ipv4".to_string(),
            props(vec![
                ("method", Variant::from("auto")),
                ("route-metric", Variant::from(100i64)),
            ]),
        )])
    };
    let ip4 = crate::nm::ProfileIp4 {
        manual: true,
        addr: "10.0.0.5".into(),
        prefix: 24,
        gateway: "10.0.0.1".into(),
        dns: vec!["1.1.1.1".into()],
        own_dns: true,
    };
    let (saved, calls) = on_bus(wired, async |c, _| save_ip4(c, DEV, HOME, &ip4).await);
    assert_eq!(saved, Ok(()), "a device that does not reapply still saves");
    let written = calls.written();
    assert_eq!(written.len(), 1);
    assert!(written[0].version.is_some(), "written at the version read");
    assert_eq!(crate::nm::ProfileIp4::read(&written[0].settings), Some(ip4));
    assert_eq!(
        written[0].settings["ipv4"].get("route-metric"),
        wired()["ipv4"].get("route-metric"),
        "the rest of the setting stays"
    );
}

#[test]
fn tcp_ip_properties_on_a_wifi_profile_write_no_key_so_the_stored_one_stays() {
    let wifi = || {
        let mut s = home_psk(0);
        s.insert(
            "ipv4".into(),
            props(vec![("method", Variant::from("auto"))]),
        );
        s
    };
    let ip4 = crate::nm::ProfileIp4 {
        dns: vec!["9.9.9.9".into()],
        own_dns: true,
        ..Default::default()
    };
    let (saved, calls) = on_bus(wifi, async |c, _| save_ip4(c, DEV, HOME, &ip4).await);
    assert_eq!(saved, Ok(()));
    let written = calls.written();
    assert_eq!(written.len(), 1);
    assert_eq!(crate::nm::ProfileIp4::read(&written[0].settings), Some(ip4));
    let security = &written[0].settings["802-11-wireless-security"];
    assert_eq!(
        security.get("key-mgmt"),
        home_psk(0)["802-11-wireless-security"].get("key-mgmt")
    );
    assert!(
        !security.contains_key("psk"),
        "a write holding no secret keeps the stored key"
    );
}

#[test]
fn properties_keep_remember_on_a_profile_shared_with_other_users() {
    let save = Cmd::SaveWifi {
        device: DEV.into(),
        conn_path: HOME.into(),
        autoconnect: true,
        remember: false,
        key: None,
    };
    let (saved, calls) = on_bus(|| home_psk(0), async |c, _| save_wifi(c, &save).await);
    assert_eq!(
        saved,
        Err(Failure::Text(reprisekit::tr!("nm-remember-shared-kept")))
    );
    assert!(calls.lock().unwrap().is_empty(), "no Update");
}

#[test]
fn remember_off_on_a_shared_key_asked_each_time_changes_nothing() {
    let each_time = || home_psk(NOT_SAVED);
    let (results, calls) = joins_as(unsaved(), each_time, vec![("Home", Some(psk("")))]);
    assert!(matches!(results[0], Ok((_, true, None))), "{results:?}");
    assert_eq!(*calls.lock().unwrap(), vec![("ActivateConnection", true)]);
}

#[test]
fn a_login_with_no_password_never_overwrites_one_the_profile_keeps() {
    let kept = || {
        let mut s = home_eap_agent_held();
        s.insert(
            "802-1x".into(),
            props(vec![
                ("eap", Variant::from(vec!["peap".to_string()])),
                ("password-flags", Variant::from(0u32)),
            ]),
        );
        s
    };
    let login = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        ..Enterprise::default()
    }));
    let (results, calls) = joins(kept, vec![("Home", Some(login))]);
    assert_eq!(
        results[0],
        Err(Failure::Text(reprisekit::tr!("nm-settings-changed")))
    );
    assert!(calls.lock().unwrap().is_empty(), "no Update");
}

#[test]
fn an_import_limits_only_a_new_vpn_profile_nmcli_names() {
    let vpn = || {
        HashMap::from([
            (
                "connection".to_string(),
                props(vec![
                    ("id", Variant::from("Work")),
                    ("type", Variant::from("vpn")),
                ]),
            ),
            (
                "vpn".to_string(),
                props(vec![(
                    "service-type",
                    Variant::from("org.freedesktop.NetworkManager.openvpn"),
                )]),
            ),
        ])
    };
    let none = std::collections::HashSet::new();
    let listed = std::collections::HashSet::from([HOME.to_string()]);
    let unknown = || Err(Failure::Text(reprisekit::tr!("nm-import-unknown")));
    let no_uuid = Err(Failure::Text(reprisekit::tr!("nm-import-no-uuid")));
    let other = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    for (before, uuid, want, updated) in [
        (&none, Some(HOME_UUID), Ok(()), true),
        (&listed, Some(HOME_UUID), unknown(), false),
        (&none, Some(other), unknown(), false),
        (&none, None, no_uuid, false),
    ] {
        let (got, calls) = on_bus(vpn, async |c, _| {
            claim_import(c, before, uuid, "openvpn", "alice").await
        });
        assert_eq!(got, want, "{uuid:?}, listed before: {}", before.len());
        let made = calls.lock().unwrap().contains(&("Update", true));
        assert_eq!(made, updated, "{uuid:?}, listed before: {}", before.len());
    }
}

#[test]
fn create_hotspot_rewrites_only_the_users_own_hotspot_profile() {
    let profile = |mode: &str, permissions: &[&str], iface: &str| {
        let permissions: Vec<String> = permissions.iter().map(|p| p.to_string()).collect();
        HashMap::from([
            (
                "connection".to_string(),
                props(vec![
                    ("permissions", Variant::from(permissions)),
                    ("interface-name", Variant::from(iface.to_string())),
                ]),
            ),
            (
                "802-11-wireless".to_string(),
                props(vec![
                    ("mode", Variant::from(mode.to_string())),
                    ("ssid", Variant::from(b"Lab".to_vec())),
                ]),
            ),
        ])
    };
    let saved = vec![
        ("/s/1".to_string(), profile("ap", &[], "")),
        (
            "/s/2".to_string(),
            profile("infrastructure", &["user:alice"], ""),
        ),
        ("/s/3".to_string(), profile("ap", &["user:alice"], "wlan0")),
        ("/s/4".to_string(), profile("ap", &["user:bob"], "")),
    ];
    let own = |saved: &[_], me, iface: &str| {
        let radio = Radio {
            iface: iface.into(),
            mac: None,
        };
        own_hotspot(saved, me, &radio)
    };
    let own_on = |me, iface| own(&saved, me, iface);
    assert_eq!(own_on(Some("alice"), "wlan0").as_deref(), Some("/s/3"));
    assert_eq!(own_on(Some("alice"), "wlan1"), None, "bound to wlan0");
    assert_eq!(own_on(Some("bob"), "wlan1").as_deref(), Some("/s/4"));
    assert_eq!(
        own(&saved[..2], Some("alice"), "wlan0"),
        None,
        "a shared one is left as it is"
    );
    assert_eq!(own_on(None, "wlan0"), None);
}

fn unsaved() -> Bus {
    Bus {
        unsaved: true,
        ..Bus::default()
    }
}

fn home_of_alice() -> HashMap<String, Props> {
    let mut s = home();
    s.insert(
        "connection".into(),
        props(vec![(
            "permissions",
            Variant::from(vec!["user:alice".to_string()]),
        )]),
    );
    s
}

/// Alice's own.
fn hotspot_of_alice() -> HashMap<String, Props> {
    let mut s = home_of_alice();
    let ap = Variant::from("ap").try_to_owned().unwrap();
    (s.get_mut("802-11-wireless").unwrap()).insert("mode".into(), ap);
    s
}

fn hotspot_of_alice_elsewhere() -> HashMap<String, Props> {
    let mut s = hotspot_of_alice();
    let iface = Variant::from("wlan9").try_to_owned().unwrap();
    (s.get_mut("connection").unwrap()).insert("interface-name".into(), iface);
    s
}

/// An active connection already gone down; reading it is what following it starts with.
struct FakeActive(Calls);

#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl FakeActive {
    #[zbus(property)]
    fn state(&self) -> u32 {
        self.0.lock().unwrap().push(("followed", false));
        4
    }
}

/// An access point's `RsnFlags`; its `WpaFlags` are 0.
struct FakeAp(u32);

#[zbus::interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl FakeAp {
    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }

    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        self.0
    }
}

#[test]
fn a_network_saved_as_wpa3_is_not_joined_once_it_offers_only_wpa2() {
    let sae = || {
        let mut s = home_psk(0);
        let mgmt = Variant::from("sae").try_to_owned().unwrap();
        (s.get_mut("802-11-wireless-security").unwrap()).insert("key-mgmt".into(), mgmt);
        s
    };
    let gone = "The security of Home changed from WPA3 to WPA2 since it was saved. If you expected \
                that, forget the network and connect again.";
    let wpa2 = || home_psk(0);
    let (psk_only, both) = ("/ap/wpa2", "/ap/both");
    for (profile, ap, key, refused) in [
        (sae as fn() -> _, psk_only, None, true),
        (sae, psk_only, Some(psk("hunter22")), true),
        (sae, both, None, false),
        (wpa2, psk_only, None, false),
    ] {
        let cmd = Cmd::Connect {
            device: DEV.into(),
            ap: ap.into(),
            ssid: "Home".into(),
            key,
            hidden: false,
            unsaved: false,
        };
        let (joined, calls) = on_bus(profile, async |c, _| join_wifi(c, &cmd).await);
        let calls = calls.lock().unwrap();
        if refused {
            assert_eq!(joined, Err(Failure::Text(gone.into())), "{cmd:?}");
            assert!(calls.is_empty(), "nothing written or activated: {calls:?}");
        } else {
            assert!(joined.is_ok(), "{joined:?}");
            assert_eq!(*calls, [("ActivateConnection", true)]);
        }
    }
}

#[test]
fn a_started_hotspot_is_followed_also_when_its_key_is_kept_nowhere() {
    let cmd = Cmd::Hotspot {
        device: DEV.into(),
        ssid: "Lab".into(),
        psk: Psk::new("hunter22"),
        wpa3: false,
        band: Band::Auto,
    };
    let add = ("AddAndActivateConnection", true);
    let up = ("ActivateConnection", true);
    // The added profile is not served, so its key can't go back into it.
    for (profile, active, started, ok) in [
        (home as fn() -> _, "/a/2", add, false),
        (hotspot_of_alice, "/a/1", up, true),
        (hotspot_of_alice_elsewhere, "/a/2", add, false),
    ] {
        super::act::KEYRING.set(Some((true, false)));
        let (result, calls) = on_bus(profile, async |c, calls| {
            let (wakes, _woken) = async_channel::unbounded();
            let result = command(c, &cmd, &wakes).await;
            let start = std::time::Instant::now();
            while !calls.lock().unwrap().contains(&("followed", false))
                && start.elapsed() < std::time::Duration::from_secs(10)
            {
                // A call lets the other tasks of this thread run.
                super::snapshot::get_all(c, MANAGER_PATH, NAME).await;
            }
            result
        });
        super::act::KEYRING.set(None);
        assert_eq!(result.is_ok(), ok, "{active}: {result:?}");
        let calls = calls.lock().unwrap();
        assert!(calls.contains(&started), "{active}: {calls:?}");
        assert!(calls.contains(&("followed", false)), "{active}: {calls:?}");
    }
}

#[test]
fn a_join_whose_key_is_kept_nowhere_says_so_and_goes_on_connecting() {
    let new = Bus {
        new_served: false,
        ..Bus::default()
    };
    let retyped = Bus {
        then_stale: u32::MAX,
        ..Bus::default()
    };
    for (bus, ssid, connecting, call) in [
        (new, "Cafe", "/a/2", "AddAndActivateConnection"),
        (retyped, "Home", "/a/1", "ActivateConnection"),
    ] {
        super::act::KEYRING.set(Some((true, false)));
        let (results, made) = joins_as(bus, home_of_alice, vec![(ssid, Some(psk("hunter22")))]);
        super::act::KEYRING.set(None);
        let why = Failure::Text(reprisekit::tr!("nm-key-unkept", old = "gone"));
        assert!(
            matches!(&results[0], Ok((active, true, Some(w))) if active == connecting && *w == why),
            "{ssid}: {results:?}"
        );
        assert_eq!(made.lock().unwrap().last(), Some(&(call, true)), "{ssid}");
    }
}

#[test]
fn remember_off_on_a_retyped_key_changes_only_the_users_own_profile() {
    let retyped = || vec![("Home", Some(psk("hunter22")))];
    let (results, calls) = joins_as(unsaved(), home, retyped());
    assert_eq!(
        results[0],
        Err(Failure::Text(reprisekit::tr!("nm-remember-shared")))
    );
    assert!(
        calls.lock().unwrap().is_empty(),
        "a shared profile is neither updated nor joined"
    );
    let (results, calls) = joins_as(unsaved(), home_of_alice, retyped());
    assert!(matches!(results[0], Ok((_, true, None))), "{results:?}");
    assert_eq!(
        *calls.lock().unwrap(),
        vec![("Update2", true), ("ActivateConnection", true)]
    );
}

#[test]
fn remember_off_forgets_a_secret_only_on_the_users_own_profile() {
    assert_eq!(forgets(true, true, true), Some(true));
    assert_eq!(forgets(true, true, false), None, "shared: refused");
    assert_eq!(forgets(false, true, false), Some(false), "Remember on");
    assert_eq!(
        forgets(true, false, false),
        Some(false),
        "nothing to forget"
    );
}

/// polkit refuses a call that needs a password unless it may ask for one.
#[test]
fn every_call_of_a_wifi_join_may_raise_the_password_prompt() {
    let key = || Some(Key::Psk(Psk::new("new key")));
    let (results, calls) = joins(home, vec![("Home", key()), ("Cafe", key())]);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            ("Update2", true),
            ("ActivateConnection", true),
            ("AddAndActivateConnection", true),
        ],
        "a rekeyed profile, then a new one"
    );
}

#[test]
fn an_8021x_join_whose_password_an_agent_keeps_leaves_it_to_the_agent() {
    let login = Key::Enterprise(Box::new(Enterprise {
        identity: "alice".into(),
        password: Psk::new("hunter22"),
        ..Enterprise::default()
    }));
    let (results, calls) = joins(
        home_eap_agent_held,
        vec![("Home", None), ("Home", Some(login))],
    );
    assert!(
        results.iter().all(|r| matches!(r, Ok((_, true, None)))),
        "activate, then a typed login, each asked by the agent: {results:?}"
    );
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            ("ActivateConnection", true),
            ("Update2", true),
            ("ActivateConnection", true),
        ],
        "the typed login's identity is saved, its password left to the agent"
    );
}

#[test]
fn a_join_whose_key_the_agent_asks_waits_for_a_box_this_session_can_open() {
    let unasked = |secret: &str| {
        Err(Failure::Text(format!(
            "This network asks for its {secret} each time it connects, and Reprise can't ask \
             for it in this session."
        )))
    };
    assert_eq!(told(Ok(false), Asked::Key), unasked("key"));
    assert_eq!(told(Ok(false), Asked::Password), unasked("password"));
    assert_eq!(
        told(Ok(false), Asked::WireGuard { unsaved: 1 }),
        Err(Failure::Text(
            "This connection asks for its keys when it connects, and Reprise can't ask for them \
             in this session."
                .into()
        ))
    );
    assert_eq!(
        told(Ok(false), Asked::Vpn),
        Err(Failure::Text(
            "This connection asks for its password or key, and Reprise can't ask for it in this \
             session."
                .into()
        ))
    );
    assert_eq!(told(Ok(true), Asked::Key), Ok(()));
    assert_eq!(told(Ok(true), Asked::WireGuard { unsaved: 6 }), Ok(()));
    assert_eq!(
        told(Ok(true), Asked::WireGuard { unsaved: 7 }),
        Err(Failure::Text(
            "This connection asks for 7 keys each time it connects, and Reprise can ask for at \
             most 6 at once."
                .into()
        ))
    );
    assert_eq!(
        told(Err("no agent".into()), Asked::WireGuard { unsaved: 7 }),
        Ok(()),
        "another agent may ask them all"
    );
    assert_eq!(
        told(Ok(false), Asked::Nothing),
        Ok(()),
        "the profile has its key"
    );
    assert_eq!(
        told(Err("no agent".into()), Asked::Key),
        Ok(()),
        "another agent may ask"
    );
}

#[test]
fn a_rename_rewrites_the_profile_with_the_password_prompt_allowed() {
    let calls = Calls::default();
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    let recorded = calls.clone();
    zbus::block_on(async move {
        let (server, client) = futures_util::future::join(
            zbus::connection::Builder::unix_stream(a)
                .server(zbus::Guid::generate())
                .p2p()
                .serve_at(HOME, FakeProfile::new(recorded, HOME, home))
                .build(),
            zbus::connection::Builder::unix_stream(b).p2p().build(),
        )
        .await;
        let (_server, client) = (server.unwrap(), client.unwrap());
        let rename = Cmd::RenameProfile {
            device: DEV.into(),
            conn_path: HOME.into(),
            name: "Office".into(),
        };
        act(&client, &rename).await.unwrap();
    });
    assert_eq!(*calls.lock().unwrap(), vec![("Update", true)]);
}

type Answer = Result<Option<NmMsg>, Failure>;

/// logind names the user alice, and the keyring answers `keyring` ([`super::act::KEYRING`]).
fn saves_vpn(
    profile: fn() -> HashMap<String, Props>,
    cmd: &Cmd,
    keyring: (bool, bool),
) -> (Answer, Calls) {
    saves_to(
        FakeProfile::new(Calls::default(), HOME, profile),
        cmd,
        keyring,
    )
}

/// `served` records into its own calls.
fn saves_to(served: FakeProfile, cmd: &Cmd, keyring: (bool, bool)) -> (Answer, Calls) {
    let calls = served.calls.clone();
    let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
    super::act::KEYRING.set(Some(keyring));
    let result = zbus::block_on(async move {
        let (server, client) = futures_util::future::join(
            zbus::connection::Builder::unix_stream(a)
                .server(zbus::Guid::generate())
                .p2p()
                .serve_at(HOME, served)
                .serve_at("/org/freedesktop/login1/user/self", FakeUser)
                .build(),
            zbus::connection::Builder::unix_stream(b).p2p().build(),
        )
        .await;
        let (_server, client) = (server.unwrap(), client.unwrap());
        let (wakes, _woken) = async_channel::unbounded();
        command(&client, cmd, &wakes).await
    });
    super::act::KEYRING.set(None);
    (result, calls)
}

/// The private key is typed for the keyring.
fn wireguard_typed() -> Cmd {
    Cmd::SaveWireGuard {
        sheet: 1,
        conn_path: Some(HOME.into()),
        cfg: Box::new(crate::wg::Config {
            name: "Away".into(),
            private_key: Psk::new("typed key"),
            key_flags: AGENT_OWNED,
            ..Default::default()
        }),
    }
}

/// The password is typed for the keyring.
fn plugin_typed() -> Cmd {
    Cmd::SavePluginVpn {
        sheet: 1,
        conn_path: HOME.into(),
        name: "Office".into(),
        data: vec![("password-flags".into(), AGENT_OWNED.to_string())],
        secrets: vec![("password".into(), Psk::new("typed password"))],
    }
}

/// The key is retyped for the keyring.
fn wifi_typed() -> Cmd {
    Cmd::SaveWifi {
        device: DEV.into(),
        conn_path: HOME.into(),
        autoconnect: true,
        remember: true,
        key: Some(psk("hunter22")),
    }
}

/// Each save that types a secret for the keyring of [`psk_of_alice`], its first write and its
/// answer when that secret is kept nowhere and the keyring is `left` so.
fn saves_unkept(left: Left) -> [(Cmd, &'static str, Answer); 3] {
    let old = match left {
        Left::Nothing => Some("gone"),
        Left::Same => None,
        Left::Other => Some("stays"),
    };
    let vpn = old.map(|old| reprisekit::tr!("nm-vpn-secret-unkept", old = old));
    let private = Failure::Text(reprisekit::tr!("nm-private-key-unkept"));
    let wifi = NmMsg::WifiSaved {
        conn_path: HOME.into(),
        why: None,
        note: old.map(|old| reprisekit::tr!("nm-wifi-key-unkept", old = old)),
    };
    [
        (wireguard_typed(), "Update", Err(private)),
        (plugin_typed(), "Update", Ok(vpn_saved("Office", vpn))),
        (wifi_typed(), "Update2", Ok(Some(wifi))),
    ]
}

fn psk_of_alice() -> HashMap<String, Props> {
    let mut s = home_psk(AGENT_OWNED);
    s.extend(home_of_alice());
    s
}

fn vpn_saved(name: &str, note: Option<String>) -> Option<NmMsg> {
    Some(NmMsg::VpnSaved {
        sheet: 1,
        name: name.into(),
        why: None,
        note,
    })
}

/// The secret and its flags.
fn typed_secret(w: &Written) -> (String, String) {
    match w.settings.get("vpn") {
        Some(vpn) => {
            let dict = |key| HashMap::<String, String>::try_from(vpn[key].clone()).unwrap();
            let (data, secrets) = (dict("data"), dict("secrets"));
            (secrets["password"].clone(), data["password-flags"].clone())
        }
        None => {
            let wg = &w.settings["wireguard"];
            (
                text(wg, "private-key"),
                uint(wg, "private-key-flags").to_string(),
            )
        }
    }
}

#[test]
fn a_key_retyped_in_properties_that_did_not_replace_the_keyrings_is_reported() {
    let save = wifi_typed();
    let shared = || home_psk(AGENT_OWNED);
    let saved = |profile, kept| {
        super::act::KEYRING.set(Some((true, kept)));
        let out = on_bus(profile, async |c, _| save_wifi(c, &save).await);
        super::act::KEYRING.set(None);
        out
    };
    let key = |w: &Written| {
        let security = &w.settings["802-11-wireless-security"];
        (text(security, "psk"), uint(security, "psk-flags"))
    };
    for profile in [psk_of_alice as fn() -> _, shared] {
        let (note, calls) = saved(profile, true);
        assert_eq!(note, Ok(None));
        assert_eq!(calls.written().len(), 1);
    }

    let (note, calls) = saved(psk_of_alice, false);
    assert_eq!(note, Ok(Some(reprisekit::tr!("nm-key-in-keyfile"))));
    let written: Vec<_> = calls.written().iter().map(key).collect();
    assert_eq!(
        written,
        [
            ("hunter22".to_string(), AGENT_OWNED),
            ("hunter22".to_string(), 0)
        ]
    );

    let (note, calls) = saved(shared, false);
    let unkept = reprisekit::tr!("nm-wifi-key-unkept", old = "gone");
    assert_eq!(note, Ok(Some(unkept)));
    let written: Vec<_> = calls.written().iter().map(key).collect();
    assert_eq!(
        written,
        [("hunter22".to_string(), AGENT_OWNED)],
        "nothing goes into a profile others can read"
    );
}

#[test]
fn a_vpn_secret_typed_for_the_keyring_of_a_shared_profile_is_refused_while_no_agent_can_keep_it() {
    for (cmd, name) in [(wireguard_typed(), "Away"), (plugin_typed(), "Office")] {
        let (result, calls) = saves_vpn(home, &cmd, (false, false));
        assert_eq!(
            result,
            Err(Failure::Text(
                "The connection was not saved: the keyring is locked or no secret agent is \
                 running, and only the keyring may keep the password or key typed for it."
                    .into()
            )),
            "{cmd:?}"
        );
        assert!(calls.lock().unwrap().is_empty(), "no Update: {cmd:?}");
        let (result, calls) = saves_vpn(home, &cmd, (true, true));
        assert_eq!(result, Ok(vpn_saved(name, None)), "{cmd:?}");
        assert_eq!(*calls.lock().unwrap(), vec![("Update", true)], "{cmd:?}");
    }
}

#[test]
fn a_vpn_secret_typed_for_the_keyring_goes_to_the_users_own_profile_while_no_agent_can_keep_it() {
    for (cmd, name, typed) in [
        (wireguard_typed(), "Away", "typed key"),
        (plugin_typed(), "Office", "typed password"),
    ] {
        let (result, calls) = saves_vpn(home_of_alice, &cmd, (false, false));
        assert_eq!(
            result,
            Ok(vpn_saved(name, Some(reprisekit::tr!("nm-key-in-keyfile")))),
            "{cmd:?}"
        );
        assert_eq!(*calls.lock().unwrap(), vec![("Update", true)], "{cmd:?}");
        let written = calls.written();
        assert_eq!(typed_secret(&written[0]), (typed.into(), "0".into()));
    }
}

#[test]
fn a_vpn_secret_the_keyring_did_not_keep_goes_back_to_the_users_own_profile() {
    for (cmd, name, typed) in [
        (wireguard_typed(), "Away", "typed key"),
        (plugin_typed(), "Office", "typed password"),
    ] {
        let (result, calls) = saves_vpn(home_of_alice, &cmd, (true, false));
        assert_eq!(
            result,
            Ok(vpn_saved(name, Some(reprisekit::tr!("nm-key-in-keyfile")))),
            "{cmd:?}"
        );
        assert_eq!(
            *calls.lock().unwrap(),
            vec![("Update", true), ("Update2", true)],
            "{cmd:?}"
        );
        let written = calls.written();
        let [to_agent, back] = &written[..] else {
            panic!("a write for the agent and one back into the profile: {written:?}");
        };
        let agent_owned = AGENT_OWNED.to_string();
        assert_eq!(typed_secret(to_agent), (typed.into(), agent_owned));
        assert_eq!(typed_secret(back), (typed.into(), "0".into()));
        assert!(
            back.version.is_some(),
            "written at the version read after the save"
        );
        let (result, calls) = saves_vpn(home_of_alice, &cmd, (true, true));
        assert_eq!(result, Ok(vpn_saved(name, None)), "kept: {cmd:?}");
        assert_eq!(*calls.lock().unwrap(), vec![("Update", true)], "{cmd:?}");
    }
}

#[test]
fn a_vpn_secret_the_keyring_did_not_keep_stays_out_of_a_shared_profile() {
    for (cmd, _, answer) in saves_unkept(Left::Nothing).into_iter().take(2) {
        let (result, calls) = saves_vpn(home, &cmd, (true, false));
        assert_eq!(result, answer, "{cmd:?}");
        assert_eq!(*calls.lock().unwrap(), vec![("Update", true)], "{cmd:?}");
    }
}

#[test]
fn a_secret_that_goes_neither_to_the_keyring_nor_the_profile_is_told_with_what_is_used_next() {
    // The second and later cases write back twice, each read again once.
    for (shared_since, left, writes) in [
        (true, Left::Nothing, 1),
        (false, Left::Nothing, 5),
        (false, Left::Other, 5),
        (false, Left::Same, 5),
    ] {
        for (cmd, write, answer) in saves_unkept(left) {
            let served = FakeProfile {
                later: shared_since.then_some(|| home_psk(AGENT_OWNED)),
                then_stale: if shared_since { 0 } else { u32::MAX },
                ..FakeProfile::new(Calls::default(), HOME, psk_of_alice)
            };
            super::act::LEFT.set(left);
            let (result, calls) = saves_to(served, &cmd, (true, false));
            super::act::LEFT.set(Left::Nothing);
            assert_eq!(result, answer, "{cmd:?}, {left:?}");
            let calls = calls.lock().unwrap();
            assert_eq!(calls[0], (write, true), "{cmd:?}");
            assert_eq!(calls.len(), writes, "shared since {shared_since}: {cmd:?}");
        }
    }
}

#[test]
fn a_preshared_key_the_keyring_did_not_keep_goes_back_to_its_own_peer() {
    let peer = |public_key: &str, psk: &str| crate::wg::Peer {
        public_key: public_key.into(),
        saved_key: public_key.into(),
        preshared_key: Psk::new(psk),
        psk_flags: AGENT_OWNED,
        held_psk: Psk::new("held"),
        ..Default::default()
    };
    let cmd = Cmd::SaveWireGuard {
        sheet: 1,
        conn_path: Some(HOME.into()),
        cfg: Box::new(crate::wg::Config {
            name: "Away".into(),
            stored_key: true,
            peers: vec![peer("peer a", "held"), peer("peer b", "typed psk")],
            ..Default::default()
        }),
    };
    let (result, calls) = saves_vpn(home_of_alice, &cmd, (true, false));
    assert_eq!(
        result,
        Ok(vpn_saved(
            "Away",
            Some(reprisekit::tr!("nm-key-in-keyfile"))
        ))
    );
    let written = calls.written();
    let [_, back] = &written[..] else {
        panic!("a write for the agent and one back into the profile: {written:?}");
    };
    let peers = Vec::<Props>::try_from(back.settings["wireguard"]["peers"].clone()).unwrap();
    let psk = |p: &Props| (text(p, "preshared-key"), uint(p, "preshared-key-flags"));
    assert_eq!(psk(&peers[0]), (String::new(), AGENT_OWNED), "the agent's");
    assert_eq!(psk(&peers[1]), ("typed psk".into(), 0));
}

#[test]
fn a_vpn_password_is_not_saved_while_the_others_the_profile_keeps_are_unread() {
    let served = FakeProfile {
        no_secrets: true,
        ..FakeProfile::new(Calls::default(), HOME, home_of_alice)
    };
    let (result, calls) = saves_to(served, &plugin_typed(), (true, true));
    let why = Failure::Text(reprisekit::tr!("nm-vpn-secrets-unread"));
    assert_eq!(result, Err(why));
    assert!(calls.lock().unwrap().is_empty(), "no Update");
}

#[test]
fn a_vpn_secret_typed_for_the_profile_is_saved_with_no_agent() {
    let wireguard = Cmd::SaveWireGuard {
        sheet: 1,
        conn_path: Some(HOME.into()),
        cfg: Box::new(crate::wg::Config {
            name: "Office".into(),
            private_key: Psk::new("typed key"),
            ..Default::default()
        }),
    };
    let plugin = Cmd::SavePluginVpn {
        sheet: 1,
        conn_path: HOME.into(),
        name: "Office".into(),
        data: vec![("password-flags".into(), "0".into())],
        secrets: vec![("password".into(), Psk::new("typed password"))],
    };
    for cmd in [wireguard, plugin] {
        let (result, calls) = saves_vpn(home, &cmd, (false, false));
        assert_eq!(result, Ok(vpn_saved("Office", None)), "{cmd:?}");
        assert_eq!(*calls.lock().unwrap(), vec![("Update", true)], "{cmd:?}");
    }
}

#[test]
fn every_save_is_answered_and_its_log_line_names_no_field() {
    let wifi = Cmd::SaveWifi {
        device: DEV.into(),
        conn_path: HOME.into(),
        autoconnect: true,
        remember: true,
        key: None,
    };
    let ip4 = Cmd::SaveIp4 {
        device: DEV.into(),
        conn_path: HOME.into(),
        ip4: ProfileIp4::default(),
    };
    for (cmd, name) in [
        (wifi, format!("SaveWifi on {DEV}")),
        (ip4, format!("SaveIp4 on {DEV}")),
        (wireguard_typed(), "SaveWireGuard".into()),
        (plugin_typed(), "SavePluginVpn".into()),
    ] {
        assert_eq!(logged(&cmd), name);
        for (result, want) in [
            (Ok(None), None),
            (Err(Failure::Dismissed), Some("")),
            (Err(Failure::Text("No.".into())), Some("No.")),
        ] {
            let Wake::Ran { error, reply, .. } = ran(&cmd, result) else {
                panic!("a command's wake");
            };
            assert_eq!(error, None, "no balloon");
            match reply.as_deref() {
                Some(
                    NmMsg::WifiSaved { why, .. }
                    | NmMsg::Ip4Saved { why, .. }
                    | NmMsg::VpnSaved { why, .. },
                ) => assert_eq!(why.as_deref(), want, "{name}"),
                other => panic!("{name}: {other:?}"),
            }
        }
    }
}

#[test]
fn a_refused_rename_comes_back_for_a_box_and_another_refusal_for_the_balloon() {
    let rename = Cmd::RenameProfile {
        device: DEV.into(),
        conn_path: HOME.into(),
        name: "Office".into(),
    };
    let Wake::Ran { error, reply, .. } = ran(&rename, Err(Failure::Text("No.".into()))) else {
        panic!("a command's wake");
    };
    assert_eq!(error, None, "no balloon");
    assert_eq!(
        reply.as_deref(),
        Some(&NmMsg::RenameRefused {
            device: DEV.into(),
            why: "No.".into(),
        })
    );
    let Wake::Ran { error, reply, .. } =
        ran(&Cmd::Repair(DEV.into()), Err(Failure::Text("No.".into())))
    else {
        panic!("a command's wake");
    };
    assert_eq!((error.as_deref(), reply), (Some("No."), None));
}

#[test]
fn properties_set_autoconnect_and_write_a_typed_key_at_the_flags_given() {
    let current = |flags: u32| {
        HashMap::from([
            (
                "connection".to_string(),
                props(vec![
                    ("id", Variant::from("Home")),
                    ("autoconnect", Variant::from(true)),
                ]),
            ),
            (
                "802-11-wireless-security".to_string(),
                props(vec![
                    ("key-mgmt", Variant::from("wpa-psk")),
                    ("psk-flags", Variant::from(flags)),
                ]),
            ),
        ])
    };
    let s = with_props(current(0), false, true, None, "", 0);
    assert_eq!(s["connection"]["autoconnect"], Variant::from(false));
    assert_eq!(s["connection"]["id"], Variant::from("Home"));
    assert!(
        !s["802-11-wireless-security"].contains_key("psk"),
        "the saved key stays"
    );
    let key = psk("hunter22");
    for flags in [0, AGENT_OWNED] {
        let s = with_props(current(flags), true, true, Some(&key), "wpa-psk", flags);
        assert_eq!(s["connection"]["autoconnect"], Variant::from(true));
        let security = &s["802-11-wireless-security"];
        assert_eq!(security["psk"], Variant::from("hunter22"), "flags {flags}");
        assert_eq!(security["psk-flags"], Variant::from(flags));
    }
}

#[test]
fn properties_with_remember_off_drop_the_key_and_mark_it_not_saved() {
    let current = HashMap::from([(
        "802-11-wireless-security".to_string(),
        props(vec![
            ("key-mgmt", Variant::from("wpa-psk")),
            ("psk", Variant::from("hunter22")),
            ("psk-flags", Variant::from(0u32)),
        ]),
    )]);
    assert_eq!(key_flags(&current), 0);
    let s = with_props(current, true, false, None, "", 0);
    let security = &s["802-11-wireless-security"];
    assert!(!security.contains_key("psk"));
    assert_eq!(security["psk-flags"], Variant::from(NOT_SAVED));
}

#[test]
fn a_profile_changed_during_the_update_is_read_again_once() {
    let run = |changes: u32, fails: bool| {
        let tries = std::cell::Cell::new(0);
        let out = zbus::block_on(once_more(|| {
            tries.set(tries.get() + 1);
            let n = tries.get();
            async move {
                match n {
                    n if n <= changes => Err(Write::Changed),
                    _ if fails => Err(Write::Failed(Failure::Text("No.".into()))),
                    n => Ok(n),
                }
            }
        }));
        (out, tries.get())
    };
    assert_eq!(run(0, false), (Ok(1), 1));
    assert_eq!(run(1, false), (Ok(2), 2), "read and written again");
    assert_eq!(
        run(2, false),
        (
            Err(Failure::Text(
                "The network's settings changed meanwhile. Try again.".into()
            )),
            2
        ),
        "changed again: said, not tried a third time"
    );
    assert_eq!(run(0, true), (Err(Failure::Text("No.".into())), 1));
}
