use std::pin::pin;

use reprise_network::rules::{AGENT_OWNED, NOT_SAVED};
use reprisebus::testbus::bus_with_no_services;

use super::*;
use crate::fakesecrets::{self, State, Stored};

const UUID_1: &str = "u-1";

fn secret(v: &str) -> Value {
    Value::Secret(Zeroizing::new(v.to_owned()))
}

fn profile(groups: Vec<(&str, Vec<(&str, Value)>)>) -> Settings {
    let mut all = HashMap::from([(
        "connection".to_owned(),
        Group::from([
            ("id".to_owned(), Value::Str("Home".into())),
            ("uuid".to_owned(), Value::Str(UUID_1.into())),
        ]),
    )]);
    for (name, keys) in groups {
        let g = keys.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        all.insert(name.to_owned(), g);
    }
    Settings(all)
}

fn wifi(flags: u32, psk: Option<&str>) -> Settings {
    let mut keys = vec![
        ("key-mgmt", Value::Str("wpa-psk".into())),
        ("psk-flags", Value::U32(flags)),
    ];
    if let Some(p) = psk {
        keys.push(("psk", secret(p)));
    }
    profile(vec![(WIRELESS_SECURITY, keys)])
}

fn psk() -> Slot {
    Slot::new(WIRELESS_SECURITY, "psk")
}

fn stored(slots: &[Slot]) -> BTreeSet<Slot> {
    slots.iter().cloned().collect()
}

#[test]
fn a_key_no_longer_agent_owned_loses_its_item() {
    let s = wifi(NOT_SAVED, None);
    assert_eq!(diff(&s, &stored(&[psk()])), [Change::Delete(psk())]);
    let s = wifi(0, Some("hunter22"));
    assert_eq!(diff(&s, &stored(&[psk()])), [Change::Delete(psk())]);
}

#[test]
fn an_agent_owned_key_with_a_value_is_written() {
    let s = wifi(AGENT_OWNED, Some("hunter22"));
    assert_eq!(diff(&s, &stored(&[])), [Change::Write(psk(), "hunter22")]);
    assert_eq!(
        diff(&s, &stored(&[psk()])),
        [Change::Write(psk(), "hunter22")]
    );
}

#[test]
fn an_agent_owned_key_without_a_value_keeps_its_item() {
    let s = wifi(AGENT_OWNED, None);
    assert_eq!(diff(&s, &stored(&[psk()])), []);
}

#[test]
fn a_key_gone_from_the_profile_loses_its_item() {
    let s = profile(vec![]);
    let eap = Slot::new(EAP, "password");
    assert_eq!(
        diff(&s, &stored(&[psk(), eap.clone()])),
        [Change::Delete(psk()), Change::Delete(eap)]
    );
}

fn eap(keys: Vec<(&str, Value)>) -> Settings {
    profile(vec![(EAP, keys)])
}

#[test]
fn an_agent_owned_cert_password_keeps_its_item_and_is_written() {
    let ca = Slot::new(EAP, "ca-cert-password");
    let s = eap(vec![("ca-cert-password-flags", Value::U32(AGENT_OWNED))]);
    assert_eq!(diff(&s, &stored(std::slice::from_ref(&ca))), []);
    let s = eap(vec![
        ("ca-cert-password-flags", Value::U32(AGENT_OWNED)),
        ("ca-cert-password", secret("1234")),
    ]);
    assert_eq!(diff(&s, &stored(&[])), [Change::Write(ca, "1234")]);
}

#[test]
fn an_item_for_a_key_the_agent_doesnt_know_stays() {
    let wimax = Slot::new("wimax", "password");
    let unknown = Slot::new(EAP, "phase3-password");
    let s = eap(vec![("password-flags", Value::U32(AGENT_OWNED))]);
    assert_eq!(diff(&s, &stored(&[wimax.clone(), unknown.clone()])), []);
    assert_eq!(diff(&profile(vec![]), &stored(&[wimax, unknown])), []);
}

#[test]
fn a_change_hides_its_secret_when_printed() {
    let printed = format!("{:?}", Change::Write(psk(), "hunter22"));
    assert!(!printed.contains("hunter22"), "{printed}");
}

#[test]
fn a_vpn_secret_takes_its_flags_from_the_plugins_data() {
    let map = |pairs: &[(&str, &str)]| {
        let m = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Zeroizing::new(v.to_string())))
            .collect();
        Value::Map(m)
    };
    let s = profile(vec![(
        VPN,
        vec![
            (
                "service-type",
                Value::Str("org.freedesktop.NetworkManager.openvpn".into()),
            ),
            (
                "data",
                map(&[
                    ("password-flags", "1"),
                    ("cert-pass-flags", "2"),
                    ("remote", "vpn.example"),
                ]),
            ),
            ("secrets", map(&[("password", "pw"), ("cert-pass", "cp")])),
        ],
    )]);
    let password = Slot::new(VPN, "password");
    let cert = Slot::new(VPN, "cert-pass");
    assert_eq!(
        diff(&s, &stored(std::slice::from_ref(&cert))),
        [Change::Delete(cert), Change::Write(password, "pw")]
    );
}

#[test]
fn an_unchanged_vpn_password_keeps_its_item() {
    let s = profile(vec![(
        VPN,
        vec![(
            "data",
            Value::Map(HashMap::from([(
                "password-flags".to_owned(),
                Zeroizing::new("1".to_owned()),
            )])),
        )],
    )]);
    assert_eq!(diff(&s, &stored(&[Slot::new(VPN, "password")])), []);
}

#[test]
fn a_wireguard_peers_key_is_kept_under_its_public_key() {
    let peer = Group::from([
        ("public-key".to_owned(), Value::Str("PUB=".into())),
        ("preshared-key".to_owned(), secret("PSK=")),
        ("preshared-key-flags".to_owned(), Value::U32(AGENT_OWNED)),
    ]);
    let s = profile(vec![(WIREGUARD, vec![("peers", Value::Peers(vec![peer]))])]);
    let slot = Slot::new(WIREGUARD, "peers.PUB=.preshared-key");
    assert_eq!(diff(&s, &stored(&[])), [Change::Write(slot, "PSK=")]);
}

#[test]
fn dial_up_passwords_and_a_sim_pin_are_kept_by_their_flags() {
    let s = profile(vec![
        (
            PPPOE,
            vec![
                ("password", secret("dsl")),
                ("password-flags", Value::U32(AGENT_OWNED)),
            ],
        ),
        (
            GSM,
            vec![
                ("pin", secret("1234")),
                ("pin-flags", Value::U32(AGENT_OWNED)),
                ("password-flags", Value::U32(NOT_SAVED)),
                ("sim-id", Value::Str("8944".into())),
            ],
        ),
    ]);
    let pin = |sim: Option<&str>| Slot {
        sim: sim.map(str::to_owned),
        ..Slot::new(GSM, "pin")
    };
    let stale = [
        Slot::new(GSM, "password"),
        Slot::new(CDMA, "password"),
        pin(Some("other")),
    ];
    assert_eq!(
        diff(&s, &stored(&stale)),
        [
            Change::Delete(Slot::new(CDMA, "password")),
            Change::Delete(Slot::new(GSM, "password")),
            Change::Delete(pin(Some("other"))),
            Change::Write(pin(Some("8944")), "1234"),
            Change::Write(Slot::new(PPPOE, "password"), "dsl"),
        ],
        "a CDMA item its profile no longer defines and another SIM's PIN go too"
    );
    assert_eq!(
        attributes(UUID_1, &pin(Some("8944")), &[])["sim-id"],
        "8944"
    );
    let mut no_sim = s;
    no_sim.0.get_mut(GSM).unwrap().remove("sim-id");
    assert!(
        !diff(&no_sim, &stored(&[pin(None)]))
            .iter()
            .any(|c| matches!(c, Change::Write(slot, _) if slot.is_sim_pin())),
        "a PIN of a profile naming no SIM is never written"
    );
    assert!(diff(&no_sim, &stored(&[pin(None)])).contains(&Change::Delete(pin(None))));
    for kind in ["pppoe", "adsl", "gsm", "cdma", "bluetooth"] {
        assert!(kept_type(kind), "{kind}");
    }
}

#[test]
fn an_adsl_password_is_kept_by_its_flags_and_bound_to_its_circuit() {
    let adsl = |vpi: u32| {
        profile(vec![(
            ADSL,
            vec![
                ("username", Value::Str("ann".into())),
                ("protocol", Value::Str("pppoa".into())),
                ("vpi", Value::U32(vpi)),
                ("vci", Value::U32(38)),
                ("password", secret("dsl")),
                ("password-flags", Value::U32(AGENT_OWNED)),
            ],
        )])
    };
    let slot = Slot::new(ADSL, "password");
    assert_eq!(
        diff(&adsl(0), &stored(&[])),
        [Change::Write(slot.clone(), "dsl")]
    );
    let mut dropped = adsl(0);
    dropped
        .0
        .get_mut(ADSL)
        .unwrap()
        .insert("password-flags".into(), Value::U32(NOT_SAVED));
    assert_eq!(
        diff(&dropped, &stored(std::slice::from_ref(&slot))),
        [Change::Delete(slot)]
    );
    let bound = binding(&adsl(0), false);
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].0, "adsl");
    assert_ne!(binding(&adsl(8), false), bound, "another circuit");
}

#[test]
fn a_macsec_key_is_kept_by_its_flags() {
    let s = profile(vec![(
        MACSEC,
        vec![
            ("mka-cak", secret("00112233445566778899aabbccddeeff")),
            ("mka-cak-flags", Value::U32(AGENT_OWNED)),
            ("mka-ckn", Value::Str("ab".into())),
        ],
    )]);
    assert_eq!(
        diff(&s, &stored(&[])),
        [Change::Write(
            Slot::new(MACSEC, "mka-cak"),
            "00112233445566778899aabbccddeeff"
        )]
    );
    assert!(kept_type("macsec"));
}

#[test]
fn a_macsec_item_is_bound_to_every_setting_but_its_key() {
    let macsec = |more: Vec<(&str, Value)>| {
        let mut keys = vec![
            ("parent", Value::Str("eth0".into())),
            ("mka-ckn", Value::Str("ab".into())),
            ("mka-cak-flags", Value::U32(1)),
        ];
        keys.extend(more);
        binding(&profile(vec![(MACSEC, keys)]), false)
    };
    let base = macsec(vec![]);
    assert_eq!(base.len(), 1);
    assert_eq!(base[0].0, "macsec");
    assert_ne!(macsec(vec![("parent", Value::Str("eth1".into()))]), base);
    assert_ne!(macsec(vec![("mka-ckn", Value::Str("cd".into()))]), base);
    assert_eq!(macsec(vec![("mka-cak", secret("00"))]), base);
    assert_eq!(macsec(vec![("mka-cak-flags", Value::U32(0))]), base);
}

#[test]
fn labels_name_the_profile_setting_and_key() {
    assert_eq!(
        label("Home", "", &psk()),
        "Network secret for Home/802-11-wireless-security/psk"
    );
    let vpn = Slot::new(VPN, "password");
    assert_eq!(
        label("Work", "org.freedesktop.NetworkManager.openvpn", &vpn),
        "VPN password secret for Work/org.freedesktop.NetworkManager.openvpn/vpn"
    );
}

fn ready<F: Future>(f: std::pin::Pin<&mut F>) -> bool {
    zbus::block_on(futures_lite::future::poll_once(f)).is_some()
}

#[test]
fn a_turn_waits_for_every_earlier_turn_of_its_uuid() {
    let turns = Turns::default();
    let first = turns.take(UUID_1);
    let mut second = turns.take(UUID_1);
    let mut other = turns.take("u-2");
    assert!(
        ready(pin!(other.wait())),
        "another uuid's turn goes at once"
    );
    let mut waiting = pin!(second.wait());
    assert!(!ready(waiting.as_mut()), "the second waits for the first");
    drop(first);
    assert!(ready(waiting.as_mut()), "and goes once it is done");
}

#[test]
fn a_turn_dropped_before_its_wait_lets_no_later_turn_overtake_the_earlier_ones() {
    let turns = Turns::default();
    let first = turns.take(UUID_1);
    let second = turns.take(UUID_1);
    let mut third = turns.take(UUID_1);
    drop(second);
    let mut waiting = pin!(third.wait());
    assert!(
        !ready(waiting.as_mut()),
        "the third still waits for the first"
    );
    drop(first);
    assert!(ready(waiting.as_mut()), "and goes once it is done");
}

#[test]
fn the_last_turn_of_a_uuid_leaves_no_line_behind() {
    let turns = Turns::default();
    drop(turns.take(UUID_1));
    assert!(turns.0.lock().unwrap().is_empty());
}

/// A bus with a fake Secret Service in `state`, and a connection to it.
fn keyring(
    state: State,
) -> Option<(
    reprisebus::testbus::Bus,
    fakesecrets::Fake,
    zbus::Connection,
)> {
    let bus = bus_with_no_services()?;
    let fake = fakesecrets::start(&bus.1, state);
    let conn = zbus::block_on(reprisebus::testbus::connect(&bus.1));
    Some((bus, fake, conn))
}

/// A lookup deadline no test reaches.
fn far() -> Instant {
    Instant::now() + std::time::Duration::from_secs(60)
}

fn item(key: &str, value: &str) -> Stored {
    Stored {
        label: String::new(),
        attributes: HashMap::from([
            ("xdg:schema".to_owned(), SCHEMA.to_owned()),
            ("connection-uuid".to_owned(), UUID_1.to_owned()),
            ("setting-name".to_owned(), WIRELESS_SECURITY.to_owned()),
            ("setting-key".to_owned(), key.to_owned()),
        ]),
        secret: value.to_owned(),
    }
}

#[test]
fn a_written_item_carries_the_schema_and_the_three_attributes() {
    let Some((_bus, fake, conn)) = keyring(State::default()) else {
        return;
    };
    let s = wifi(AGENT_OWNED, Some("hunter22"));
    zbus::block_on(save(&conn, &s, (true, None), None)).unwrap();
    let state = fake.state.lock();
    let only: Vec<&Stored> = state.items.values().collect();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].attributes, item("psk", "").attributes);
    assert_eq!(
        only[0].label,
        "Network secret for Home/802-11-wireless-security/psk"
    );
    assert_eq!(only[0].secret, "hunter22");
}

/// The lookup of one slot.
async fn lookup(
    conn: &zbus::Connection,
    uuid: &str,
    slot: &Slot,
    unlock: Option<Until<'_>>,
    due: Instant,
) -> Option<Zeroizing<String>> {
    let mut found = super::lookup(conn, (uuid, &[]), std::slice::from_ref(slot), unlock, due)
        .await
        .values;
    found.pop().flatten()
}

#[test]
fn a_lookup_of_several_slots_reads_each_in_order_from_one_search() {
    let wg = |key: &str, value: &str| {
        let mut i = item(key, value);
        i.attributes.insert("setting-name".into(), WIREGUARD.into());
        i
    };
    let peer = "peers.xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=.preshared-key";
    let stored = [wg("private-key", "private"), wg(peer, "preshared")];
    let Some((_bus, fake, conn)) = keyring(State::with(&stored, false)) else {
        return;
    };
    let slots = [
        Slot::new(WIREGUARD, peer),
        Slot::new(WIREGUARD, "peers.other.preshared-key"),
        Slot::new(WIREGUARD, "private-key"),
    ];
    let found = zbus::block_on(super::lookup(&conn, (UUID_1, &[]), &slots, None, far()));
    let found: Vec<Option<&str>> = (found.values.iter())
        .map(|v| v.as_deref().map(String::as_str))
        .collect();
    assert_eq!(found, [Some("preshared"), None, Some("private")]);
    assert_eq!(fake.state.lock().searches.len(), 1);
}

#[test]
fn a_lookup_searches_by_uuid_and_setting_alone() {
    let Some((_bus, fake, conn)) = keyring(State::with(&[item("psk", "hunter22")], false)) else {
        return;
    };
    let found = zbus::block_on(lookup(&conn, UUID_1, &psk(), None, far()));
    assert_eq!(found.as_deref().map(String::as_str), Some("hunter22"));
    let state = fake.state.lock();
    let query = HashMap::from([
        ("connection-uuid".to_owned(), UUID_1.to_owned()),
        ("setting-name".to_owned(), WIRELESS_SECURITY.to_owned()),
    ]);
    assert_eq!(state.searches, [query], "no xdg:schema in the search");
    assert_eq!(state.calls.last().map(String::as_str), Some("Close"));
}

#[test]
fn a_lookup_in_a_locked_keyring_without_unlock_shows_no_prompt() {
    let Some((_bus, fake, conn)) = keyring(State::with(&[item("psk", "hunter22")], true)) else {
        return;
    };
    assert!(zbus::block_on(lookup(&conn, UUID_1, &psk(), None, far())).is_none());
    let state = fake.state.lock();
    assert!(
        !state.calls.iter().any(|c| c == "Unlock" || c == "Prompt"),
        "{:?}",
        state.calls
    );
}

#[test]
fn a_lookup_with_unlock_reads_a_locked_item_once_unlocked() {
    let Some((_bus, fake, conn)) = keyring(State::with(&[item("psk", "hunter22")], true)) else {
        return;
    };
    let until: Until<'_> = pin!(std::future::pending());
    let found = zbus::block_on(lookup(&conn, UUID_1, &psk(), Some(until), far()));
    assert_eq!(found.as_deref().map(String::as_str), Some("hunter22"));
    assert!(fake.state.lock().calls.iter().any(|c| c == "Prompt"));
}

#[test]
fn a_save_follows_the_flags_against_the_service() {
    let mut other = item("psk", "theirs");
    other
        .attributes
        .insert("connection-uuid".into(), "u-2".into());
    let Some((_bus, fake, conn)) = keyring(State::with(&[item("psk", "old"), other], false)) else {
        return;
    };
    zbus::block_on(save(&conn, &wifi(AGENT_OWNED, None), (true, None), None)).unwrap();
    assert_eq!(
        fake.state.lock().keys(),
        [
            ("psk".into(), "old".into()),
            ("psk".into(), "theirs".into())
        ]
    );
    zbus::block_on(save(
        &conn,
        &wifi(AGENT_OWNED, Some("new")),
        (true, None),
        None,
    ))
    .unwrap();
    assert_eq!(
        fake.state.lock().keys(),
        [
            ("psk".into(), "new".into()),
            ("psk".into(), "theirs".into())
        ]
    );
    zbus::block_on(save(&conn, &wifi(NOT_SAVED, None), (true, None), None)).unwrap();
    assert_eq!(
        fake.state.lock().keys(),
        [("psk".into(), "theirs".into())],
        "only u-1's item goes"
    );
}

#[test]
fn a_save_into_a_locked_keyring_fails_without_a_prompt() {
    let Some((_bus, fake, conn)) = keyring(State::with(&[], true)) else {
        return;
    };
    let out = zbus::block_on(save(
        &conn,
        &wifi(AGENT_OWNED, Some("hunter22")),
        (true, None),
        None,
    ));
    assert!(out.is_err());
    let state = fake.state.lock();
    assert!(state.items.is_empty());
    assert!(
        !state.calls.iter().any(|c| c == "Prompt"),
        "{:?}",
        state.calls
    );
}

#[test]
fn a_save_without_a_service_fails_only_when_it_has_a_secret_to_keep() {
    let Some(bus) = bus_with_no_services() else {
        return;
    };
    let conn = zbus::block_on(reprisebus::testbus::connect(&bus.1));
    assert!(zbus::block_on(save(&conn, &wifi(NOT_SAVED, None), (true, None), None)).is_ok());
    assert!(
        zbus::block_on(save(
            &conn,
            &wifi(AGENT_OWNED, Some("hunter22")),
            (true, None),
            None
        ))
        .is_err()
    );
    assert!(zbus::block_on(forget(&conn, UUID_1)).is_ok());
}

#[test]
fn forget_deletes_every_item_of_the_uuid() {
    let mut eap = item("password", "pw");
    eap.attributes.insert("setting-name".into(), EAP.into());
    let Some((_bus, fake, conn)) = keyring(State::with(&[item("psk", "k"), eap], false)) else {
        return;
    };
    zbus::block_on(forget(&conn, UUID_1)).unwrap();
    let state = fake.state.lock();
    assert!(state.items.is_empty());
    let query = HashMap::from([("connection-uuid".to_owned(), UUID_1.to_owned())]);
    assert_eq!(state.searches, [query]);
}

#[test]
fn a_store_after_a_box_unlocks_through_the_prompt() {
    let Some((_bus, fake, conn)) = keyring(State::with(&[], true)) else {
        return;
    };
    let until: Until<'_> = pin!(std::future::pending());
    zbus::block_on(store(
        &conn,
        (UUID_1, "Home", ""),
        (&psk(), &[]),
        "hunter22",
        Some(until),
    ))
    .unwrap();
    assert_eq!(
        fake.state.lock().keys(),
        [("psk".into(), "hunter22".into())]
    );
}

#[test]
fn a_store_whose_prompt_ends_early_dismisses_it() {
    let state = State::with(&[], true).hanging();
    let Some((_bus, fake, conn)) = keyring(state) else {
        return;
    };
    let until: Until<'_> = pin!(async {
        async_io::Timer::after(std::time::Duration::from_millis(200)).await;
    });
    let out = zbus::block_on(store(
        &conn,
        (UUID_1, "Home", ""),
        (&psk(), &[]),
        "hunter22",
        Some(until),
    ));
    assert!(out.is_err());
    let state = fake.state.lock();
    assert!(state.items.is_empty());
    assert!(
        state.calls.iter().any(|c| c == "Dismiss"),
        "{:?}",
        state.calls
    );
}

#[test]
fn a_store_deletes_the_keys_older_items_so_a_lookup_reads_the_new_one() {
    let mut unschemed = item("psk", "old");
    unschemed.attributes.remove("xdg:schema");
    let mut other_key = item("wep-key0", "wep");
    other_key.attributes.remove("xdg:schema");
    let Some((_bus, fake, conn)) = keyring(State::with(&[unschemed, other_key], false)) else {
        return;
    };
    zbus::block_on(store(
        &conn,
        (UUID_1, "Home", ""),
        (&psk(), &[]),
        "new",
        None,
    ))
    .unwrap();
    assert_eq!(
        fake.state.lock().keys(),
        [
            ("psk".into(), "new".into()),
            ("wep-key0".into(), "wep".into())
        ],
        "only the psk's older item goes"
    );
    let found = zbus::block_on(lookup(&conn, UUID_1, &psk(), None, far()));
    assert_eq!(found.as_deref().map(String::as_str), Some("new"));
}

#[test]
fn a_save_into_a_keyring_without_a_default_collection_asks_for_none() {
    let Some((_bus, fake, conn)) = keyring(State::with(&[], false).without_default()) else {
        return;
    };
    let out = zbus::block_on(save(
        &conn,
        &wifi(AGENT_OWNED, Some("hunter22")),
        (true, None),
        None,
    ));
    assert!(out.is_err());
    let state = fake.state.lock();
    assert!(
        !state.calls.iter().any(|c| c == "CreateCollection"),
        "{:?}",
        state.calls
    );
}

#[test]
fn a_lookup_past_its_deadline_still_closes_its_session() {
    let state = State::with(&[item("psk", "hunter22")], true).hanging();
    let Some((_bus, fake, conn)) = keyring(state) else {
        return;
    };
    let until: Until<'_> = pin!(std::future::pending());
    let due = Instant::now() + std::time::Duration::from_millis(300);
    assert!(zbus::block_on(lookup(&conn, UUID_1, &psk(), Some(until), due)).is_none());
    reprisebus::testbus::until("the session is closed", || {
        fake.state.lock().calls.iter().any(|c| c == "Close")
    });
}

fn bytes(b: &[u8]) -> Value {
    Value::Bytes(Zeroizing::new(b.to_vec()))
}

/// [`wifi`] of the network with `ssid`, flags 1 with `psk`.
fn wifi_on(ssid: &[u8], psk: &str) -> Settings {
    let mut s = wifi(AGENT_OWNED, Some(psk));
    s.0.insert(
        "802-11-wireless".into(),
        Group::from([("ssid".into(), bytes(ssid))]),
    );
    s
}

#[test]
fn a_profile_only_this_user_may_change_binds_nothing() {
    assert!(binding(&wifi_on(b"Home", "k"), true).is_empty());
    let bound = binding(&wifi_on(b"Home", "k"), false);
    assert_eq!(
        bound,
        [
            ("ssid", "486f6d65".to_owned()),
            ("key-mgmt", "wpa-psk".to_owned())
        ]
    );
}

#[test]
fn a_wifi_item_is_bound_to_its_key_management() {
    let mut sae = wifi_on(b"Home", "k");
    let security = sae.0.get_mut(WIRELESS_SECURITY).unwrap();
    security.insert("key-mgmt".into(), Value::Str("sae".into()));
    assert_ne!(binding(&sae, false), binding(&wifi_on(b"Home", "k"), false));
}

/// A PEAP profile trusting `ca` with `more` 802.1X keys.
fn peap(more: Vec<(&str, Value)>) -> Settings {
    let mut keys = vec![
        ("eap", Value::List(vec!["peap".into()])),
        ("ca-cert", bytes(b"file:///etc/ca.pem\0")),
        ("domain-suffix-match", Value::Str("radius.example".into())),
        ("password-flags", Value::U32(1)),
    ];
    keys.extend(more);
    profile(vec![("802-1x", keys)])
}

#[test]
fn an_8021x_item_is_bound_to_every_setting_but_its_secrets() {
    let base = binding(&peap(vec![]), false);
    assert_eq!(base.len(), 1);
    assert_eq!(base[0].0, "802-1x");
    let moved = |more: Vec<(&str, Value)>| binding(&peap(more), false);
    assert_ne!(moved(vec![("system-ca-certs", Value::U32(1))]), base);
    assert_ne!(moved(vec![("ca-cert", bytes(b""))]), base, "a dropped CA");
    assert_ne!(
        moved(vec![("domain-suffix-match", Value::Str(String::new()))]),
        base,
        "a dropped server name"
    );
    assert_eq!(moved(vec![("password-flags", Value::U32(0))]), base);
    assert_eq!(moved(vec![("password", secret("p"))]), base);
}

#[test]
fn a_smart_card_pin_is_bound_to_the_pkcs11_objects() {
    let tls = |key: &[u8], cert: &[u8]| {
        let keys = vec![
            ("eap", Value::List(vec!["tls".into()])),
            ("private-key", bytes(key)),
            ("client-cert", bytes(cert)),
            ("private-key-password-flags", Value::U32(1)),
        ];
        binding(&profile(vec![("802-1x", keys)]), false)
    };
    let base = tls(
        b"pkcs11:token=A;object=ann\0",
        b"pkcs11:token=A;object=ann\0",
    );
    assert_ne!(
        tls(
            b"pkcs11:token=B;object=ann\0",
            b"pkcs11:token=A;object=ann\0"
        ),
        base,
        "another card's key"
    );
    assert_ne!(
        tls(
            b"pkcs11:token=A;object=ann\0",
            b"pkcs11:token=A;object=bob\0"
        ),
        base,
        "another certificate"
    );
}

#[test]
fn a_vpn_item_is_bound_to_the_plugin_its_user_and_data_but_flags() {
    let vpn = |service: &str, user: &str, remote: &str, flags: &str| {
        let data = HashMap::from([
            ("gateway".to_owned(), Zeroizing::new(remote.to_owned())),
            (
                "password-flags".to_owned(),
                Zeroizing::new(flags.to_owned()),
            ),
        ]);
        let s = profile(vec![(
            "vpn",
            vec![
                ("service-type", Value::Str(service.into())),
                ("user-name", Value::Str(user.into())),
                ("data", Value::Map(data)),
            ],
        )]);
        binding(&s, false)
    };
    let base = vpn(
        "org.freedesktop.NetworkManager.openconnect",
        "ann",
        "a.example",
        "1",
    );
    assert_eq!(
        base,
        vpn(
            "org.freedesktop.NetworkManager.openconnect",
            "ann",
            "a.example",
            "2"
        )
    );
    assert_ne!(
        base,
        vpn(
            "org.freedesktop.NetworkManager.pptp",
            "ann",
            "a.example",
            "1"
        )
    );
    assert_ne!(
        base,
        vpn(
            "org.freedesktop.NetworkManager.openconnect",
            "bob",
            "a.example",
            "1"
        )
    );
    assert_ne!(
        base,
        vpn(
            "org.freedesktop.NetworkManager.openconnect",
            "ann",
            "b.example",
            "1"
        )
    );
}

#[test]
fn a_shared_profile_repointed_to_another_network_reads_no_kept_key() {
    let Some((_bus, fake, conn)) = keyring(State::default()) else {
        return;
    };
    zbus::block_on(save(
        &conn,
        &wifi_on(b"Home", "hunter22"),
        shared_typed(),
        None,
    ))
    .unwrap();
    let attrs = fake
        .state
        .lock()
        .items
        .values()
        .next()
        .unwrap()
        .attributes
        .clone();
    assert_eq!(attrs["ssid"], "486f6d65");
    let read = |ssid: &[u8]| {
        let bound = binding(&wifi_on(ssid, ""), false);
        let slots = [psk()];
        let found = zbus::block_on(super::lookup(&conn, (UUID_1, &bound), &slots, None, far()));
        found
            .values
            .into_iter()
            .next()
            .flatten()
            .map(|v| v.to_string())
    };
    assert_eq!(read(b"Home").as_deref(), Some("hunter22"));
    assert_eq!(
        read(b"Evil"),
        None,
        "another SSID gets no answer from the keyring"
    );
}

/// The PSKs the keyring holds for `ssid`.
fn kept_for(fake: &fakesecrets::Fake, ssid: &[u8]) -> Vec<String> {
    let hex = binding(&wifi_on(ssid, ""), false)[0].1.clone();
    let state = fake.state.lock();
    (state.items.values())
        .filter(|i| i.attributes.get("ssid") == Some(&hex))
        .map(|i| i.secret.clone())
        .collect()
}

/// A save of a profile others may change whose PSK `hunter22` was typed in Network Connections.
fn shared_typed() -> (bool, Option<&'static [String]>) {
    static PSK: std::sync::LazyLock<[String; 1]> = std::sync::LazyLock::new(|| {
        [reprisebus::netagent::typed_digest(
            UUID_1,
            WIRELESS_SECURITY,
            "psk",
            "hunter22",
        )]
    });
    (false, Some(&*PSK))
}

#[test]
fn a_shared_profiles_save_keeps_only_a_key_typed_for_it() {
    let Some((_bus, fake, conn)) = keyring(State::default()) else {
        return;
    };
    let save = |s: &Settings, how| zbus::block_on(save(&conn, s, how, None)).unwrap();
    save(&wifi_on(b"Home", "hunter22"), shared_typed());
    save(&wifi_on(b"Evil", "hunter22"), (false, Some(&[])));
    assert_eq!(
        kept_for(&fake, b"Evil"),
        Vec::<String>::new(),
        "NetworkManager's copy of Home's key isn't kept for Evil"
    );
    assert_eq!(kept_for(&fake, b"Home"), ["hunter22"], "Home's item stays");
    save(&wifi_on(b"Evil", "hunter2"), shared_typed());
    assert_eq!(
        kept_for(&fake, b"Evil"),
        Vec::<String>::new(),
        "a value other than the one typed isn't kept"
    );
    save(&wifi_on(b"Evil", "hunter22"), shared_typed());
    assert_eq!(
        kept_for(&fake, b"Evil"),
        ["hunter22"],
        "a key typed for Evil is kept"
    );
    fake.state.lock().items.clear();
    save(&wifi_on(b"Evil", "hunter22"), (false, Some(&[])));
    assert_eq!(
        kept_for(&fake, b"Evil"),
        Vec::<String>::new(),
        "a removed key stays removed"
    );
}

#[test]
fn an_owned_profiles_save_keeps_the_key_whatever_another_binding_holds() {
    let Some((_bus, fake, conn)) = keyring(State::default()) else {
        return;
    };
    zbus::block_on(save(
        &conn,
        &wifi_on(b"Home", "hunter22"),
        shared_typed(),
        None,
    ))
    .unwrap();
    zbus::block_on(save(
        &conn,
        &wifi_on(b"Home", "hunter22"),
        (true, None),
        None,
    ))
    .unwrap();
    assert_eq!(
        fake.state.lock().keys(),
        [("psk".into(), "hunter22".into())],
        "the owned profile's unbound item replaced the bound one"
    );
    let state = fake.state.lock();
    let only = state.items.values().next().unwrap();
    assert!(
        !only.attributes.contains_key("ssid"),
        "{:?}",
        only.attributes
    );
}

/// A PPPoE profile on `parent` for `service`, its password kept by the agent.
fn pppoe(parent: &str, service: &str) -> Settings {
    profile(vec![(
        PPPOE,
        vec![
            ("parent", Value::Str(parent.into())),
            ("service", Value::Str(service.into())),
            ("username", Value::Str("ann".into())),
            ("password", secret("pw")),
            ("password-flags", Value::U32(AGENT_OWNED)),
        ],
    )])
}

#[test]
fn a_pppoe_item_is_bound_to_its_interface_service_and_ppp_authentication() {
    let bound = |s: &Settings| binding(s, false);
    let home = bound(&pppoe("eth0", "isp"));
    assert_eq!(home.len(), 1);
    assert_eq!(home[0].0, "pppoe");
    let mut retyped = pppoe("eth0", "isp");
    let g = retyped.0.get_mut(PPPOE).unwrap();
    g.insert("password".into(), secret("other"));
    g.insert("password-flags".into(), Value::U32(NOT_SAVED));
    assert_eq!(
        bound(&retyped),
        home,
        "the password and its flags aren't bound"
    );
    assert_ne!(bound(&pppoe("eth1", "isp")), home, "another parent");
    assert_ne!(bound(&pppoe("eth0", "evil")), home, "another service");
    let mut named = pppoe("eth0", "isp");
    named.0.insert(
        "connection".into(),
        Group::from([("interface-name".into(), Value::Str("eth1".into()))]),
    );
    assert_ne!(bound(&named), home, "another interface");
    let mut pap = pppoe("eth0", "isp");
    pap.0.insert(
        "ppp".into(),
        Group::from([("refuse-pap".into(), Value::U32(0))]),
    );
    assert_ne!(bound(&pap), home, "another PPP authentication choice");
    assert!(binding(&pppoe("eth0", "isp"), true).is_empty());
}

#[test]
fn a_pppoe_item_is_bound_to_the_card_and_match_rules_that_pick_its_device() {
    let bound = |s: &Settings| binding(s, false);
    let on = |group: &str, key: &str, v: Value| {
        let mut s = pppoe("", "isp");
        s.0.insert(group.into(), Group::from([(key.into(), v)]));
        bound(&s)
    };
    let mac = |b: &[u8]| Value::Bytes(Zeroizing::new(b.to_vec()));
    let home = on("802-3-ethernet", "mac-address", mac(&[2, 0, 0, 0, 0, 1]));
    assert_ne!(home, bound(&pppoe("", "isp")), "a pinned card");
    let other = on("802-3-ethernet", "mac-address", mac(&[2, 0, 0, 0, 0, 2]));
    assert_ne!(other, home, "another card");
    let list = |v: &[&str]| Value::List(v.iter().map(|s| (*s).to_owned()).collect());
    let eth0 = on("match", "interface-name", list(&["eth0"]));
    assert_ne!(eth0, bound(&pppoe("", "isp")), "a match rule");
    assert_ne!(on("match", "interface-name", list(&["eth1"])), eth0);
    assert_ne!(on("match", "path", list(&["pci-0000:01:00.0"])), eth0);
    assert_ne!(on("match", "driver", list(&["r8169"])), eth0);
    let mut unpinned = pppoe("", "isp");
    unpinned.0.insert("802-3-ethernet".into(), Group::new());
    assert_eq!(
        bound(&unpinned),
        bound(&pppoe("", "isp")),
        "a card setting with no address pins nothing"
    );
}
