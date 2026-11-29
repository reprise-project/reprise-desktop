//! Requests for PPPoE and mobile broadband secrets.

use super::*;

const PPPOE: &str = "pppoe";
const GSM: &str = "gsm";

fn text(s: &str) -> OwnedVariant {
    OwnedVariant::try_from(Variant::from(s)).unwrap()
}

/// A profile "Dial" (uuid u-1) of connection type `kind` whose `setting` holds `keys`.
fn dial(kind: &str, setting: &str, keys: Vec<(&str, OwnedVariant)>) -> Dict {
    let connection = HashMap::from([
        ("id".into(), text("Dial")),
        ("uuid".into(), text("u-1")),
        ("type".into(), text(kind)),
    ]);
    let group = keys.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    HashMap::from([("connection".into(), connection), (setting.into(), group)])
}

const SIM: &str = "8944500102198304826";

/// A GSM profile for SIM [`SIM`] whose PIN has `pin_flags` and whose password the profile keeps.
fn sim(pin_flags: u32) -> Dict {
    dial(
        GSM,
        GSM,
        vec![
            ("username", text("ann")),
            ("password", text("pw")),
            ("password-flags", OwnedVariant::from(0u32)),
            ("pin-flags", OwnedVariant::from(pin_flags)),
            ("sim-id", text(SIM)),
        ],
    )
}

/// A GSM profile whose SIM PIN the agent keeps.
fn sim_kept() -> Dict {
    sim(1)
}

fn stored_pin(value: &str, sim: Option<&str>) -> Stored {
    let mut attributes = HashMap::from([
        ("xdg:schema".to_owned(), keyring::SCHEMA.to_owned()),
        ("connection-uuid".to_owned(), "u-1".to_owned()),
        ("setting-name".to_owned(), GSM.to_owned()),
        ("setting-key".to_owned(), "pin".to_owned()),
    ]);
    if let Some(sim) = sim {
        attributes.insert("sim-id".to_owned(), sim.to_owned());
    }
    Stored {
        label: "Network secret for Dial/gsm/pin".into(),
        attributes,
        secret: value.to_owned(),
    }
}

fn kept_pin(value: &str) -> Option<World> {
    world_with(Some(State::with(&[stored_pin(value, Some(SIM))], false)))
}

/// Each key of `setting` in `reply` with its text.
fn texts(reply: Result<Dict, String>, setting: &str) -> HashMap<String, String> {
    let secrets = reply.expect("the secrets");
    (secrets[setting].iter())
        .map(|(k, v)| (k.clone(), String::try_from(v.clone()).unwrap()))
        .collect()
}

fn searches(w: &World) -> usize {
    calls(w).iter().filter(|c| *c == "SearchItems").count()
}

fn ask_pin(w: &World, profile: Dict, flags: u32) -> Receiver<Result<Dict, String>> {
    get_setting(w, &w.nm, profile, GSM, &["pin"], flags)
}

/// The box `w` opens next, answered with `value` and its own Remember row.
fn type_pin(w: &World, value: &str) -> Ask {
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    let values = vec![Zeroizing::new(value.to_owned())];
    let remember = ask.remember.checked;
    done.try_send(Answer::Secrets { values, remember }).unwrap();
    ask
}

/// Cancels the box `w` opens next.
fn cancel_pin(w: &World) -> Ask {
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    done.try_send(Answer::UserCanceled).unwrap();
    ask
}

fn pins(w: &World) -> Vec<String> {
    let state = w.keyring.as_ref().unwrap().state.lock();
    state.items.values().map(|i| i.secret.clone()).collect()
}

#[test]
fn a_pppoe_request_gets_the_password_typed_in_the_box() {
    let Some(w) = world() else {
        return;
    };
    let profile = dial(
        PPPOE,
        PPPOE,
        vec![
            ("username", text("ann")),
            ("password-flags", OwnedVariant::from(2u32)),
        ],
    );
    let rx = get_setting(&w, &w.nm, profile, PPPOE, &["password"], USER_ASKS);
    let Ok(Msg::Get { ask, done }) = w.msgs.recv_timeout(Duration::from_secs(10)) else {
        panic!("the request reaches the box");
    };
    assert_eq!(ask.asked, Asked::One(Secret::DslPassword));
    assert_eq!(ask.network, "Dial");
    assert!(ask.wired, "a PPPoE connection is wired");
    done.try_send(Answer::Secrets {
        values: vec![Zeroizing::new("hunter22".into())],
        remember: false,
    })
    .unwrap();
    let want = HashMap::from([("password".to_owned(), "hunter22".to_owned())]);
    assert_eq!(
        texts(reply(&rx), PPPOE),
        want,
        "only the password goes back"
    );
}

#[test]
fn a_kept_sim_pin_answers_from_the_keyring_with_the_profiles_password_carried_back() {
    let Some(w) = kept_pin("1111") else {
        return;
    };
    let rx = ask_pin(&w, sim_kept(), USER_ASKS);
    let want = HashMap::from([
        ("pin".to_owned(), "1111".to_owned()),
        ("password".to_owned(), "pw".to_owned()),
    ]);
    assert_eq!(
        texts(reply(&rx), GSM),
        want,
        "the PIN and the profile's password"
    );
    assert!(w.msgs.try_recv().is_err(), "no box");
}

#[test]
fn a_refused_kept_pin_is_deleted_and_a_typed_one_is_kept_once_its_activation_is_up() {
    let Some(w) = kept_pin("1111") else {
        return;
    };
    let nm = saved(&w, sim_kept(), Fake::default());
    let rx = ask_pin(&w, sim_kept(), USER_ASKS | rules::REQUEST_NEW);
    let ask = type_pin(&w, "2222");
    assert_eq!(ask.asked, Asked::One(Secret::SimPin));
    assert!(ask.again, "the box says the PIN was not accepted");
    assert!(ask.remember.checked);
    assert_eq!(texts(reply(&rx), GSM)["pin"], "2222");
    reprisebus::testbus::until("the refused PIN is deleted", || items(&w) == 0);
    nm.no_update();
    assert_eq!(items(&w), 0, "nothing kept while the modem may refuse it");
    nm.set(ACTIVATED);
    reprisebus::testbus::until("the PIN is kept once up", || items(&w) == 1);
    assert_eq!(pins(&w), ["2222"]);
}

#[test]
fn a_typed_pin_whose_activation_fails_is_never_kept() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let nm = saved(&w, sim_kept(), Fake::default());
    let rx = ask_pin(&w, sim_kept(), USER_ASKS);
    assert!(type_pin(&w, "9999").remember.checked);
    assert_eq!(texts(reply(&rx), GSM)["pin"], "9999");
    nm.set(DEACTIVATED);
    nm.no_update();
    assert_eq!(items(&w), 0);
}

#[test]
fn a_kept_pin_refused_then_cancelled_three_times_is_never_read_again() {
    let Some(w) = kept_pin("1111") else {
        return;
    };
    assert_eq!(
        texts(reply(&ask_pin(&w, sim_kept(), USER_ASKS)), GSM)["pin"],
        "1111"
    );
    for round in 0..3 {
        let rx = ask_pin(&w, sim_kept(), USER_ASKS);
        assert!(cancel_pin(&w).again, "round {round}: not accepted");
        assert_eq!(reply(&rx), error("UserCanceled"));
    }
    reprisebus::testbus::until("the refused PIN is deleted", || items(&w) == 0);
}

#[test]
fn a_kept_pin_whose_activation_fails_is_deleted_for_every_later_connect() {
    let Some(w) = kept_pin("1111") else {
        return;
    };
    let nm = saved(&w, sim_kept(), Fake::default());
    assert_eq!(
        texts(reply(&ask_pin(&w, sim_kept(), USER_ASKS)), GSM)["pin"],
        "1111"
    );
    nm.set(DEACTIVATED);
    reprisebus::testbus::until("the PIN is deleted", || items(&w) == 0);
    // The deleted item, not the repeat window, keeps a connect days later from replaying it.
    assert_eq!(items(&w), 0);
}

#[test]
fn a_kept_pin_that_activated_is_answered_again_after_the_modem_relocks() {
    let Some(w) = kept_pin("1111") else {
        return;
    };
    let nm = saved(&w, sim_kept(), Fake::default());
    assert_eq!(
        texts(reply(&ask_pin(&w, sim_kept(), USER_ASKS)), GSM)["pin"],
        "1111"
    );
    nm.set(ACTIVATED);
    // The follow reads the activation every 250 ms; an ask before it saw ACTIVATED would count.
    std::thread::sleep(Duration::from_secs(1));
    let rx = ask_pin(&w, sim_kept(), USER_ASKS);
    assert_eq!(
        texts(reply(&rx), GSM)["pin"],
        "1111",
        "from the keyring, no box"
    );
    assert_eq!(items(&w), 1);
}

#[test]
fn an_autoconnect_after_a_kept_pins_answer_is_refused_and_the_pin_deleted() {
    let Some(w) = kept_pin("1111") else {
        return;
    };
    let auto = rules::ALLOW_INTERACTION;
    assert_eq!(
        texts(reply(&ask_pin(&w, sim_kept(), auto)), GSM)["pin"],
        "1111"
    );
    assert_eq!(reply(&ask_pin(&w, sim_kept(), auto)), error("NoSecrets"));
    reprisebus::testbus::until("the refused PIN is deleted", || items(&w) == 0);
}

#[test]
fn an_autoconnect_that_needs_the_pin_offers_a_balloon_saying_so() {
    let Some(w) = world_with(None) else {
        return;
    };
    let rx = ask_pin(&w, sim(rules::NOT_SAVED), rules::ALLOW_INTERACTION);
    assert_eq!(reply(&rx), error("NoSecrets"));
    let offer = w.offers.try_recv().expect("a balloon is offered");
    assert_eq!((offer.network.as_str(), offer.secret), ("Dial", "pin"));
}

#[test]
fn a_pin_kept_for_another_sim_or_a_profile_naming_none_is_never_read() {
    let stored = [stored_pin("1111", Some("other")), stored_pin("2222", None)];
    let Some(w) = world_with(Some(State::with(&stored, false))) else {
        return;
    };
    let rx = ask_pin(&w, sim_kept(), USER_ASKS);
    let ask = cancel_pin(&w);
    assert!(!ask.again, "another SIM's PIN is not this one's");
    assert_eq!(reply(&rx), error("UserCanceled"));
    let mut no_sim = sim_kept();
    no_sim.get_mut(GSM).unwrap().remove("sim-id");
    let before = searches(&w);
    let rx = ask_pin(&w, no_sim, USER_ASKS);
    let ask = cancel_pin(&w);
    assert_eq!(searches(&w), before, "no keyring read");
    let greyed = Row {
        checked: false,
        greyed: Some(crate::remember::Greyed::NoSim),
    };
    assert_eq!(ask.remember, greyed);
    assert_eq!(reply(&rx), error("UserCanceled"));
}

#[test]
fn a_pin_the_profile_keeps_starts_unchecked_as_networkmanager_saves_none() {
    let Some(w) = world_with(Some(State::default())) else {
        return;
    };
    let rx = ask_pin(&w, anns(sim(0)), USER_ASKS);
    assert_eq!(cancel_pin(&w).remember, UNCHECKED);
    assert_eq!(reply(&rx), error("UserCanceled"));
}
