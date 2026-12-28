//! Glass's login screens in each state, then under High Contrast Black and White.

use reprisekit::art::userpic;
use reprisekit::glass::contrast::Contrast;
use reprisekit::interface::Interface;
use reprisekit::logon::{Logon, LogonKey, LogonUser, Part, UserNote};
use reprisekit::pointer::Interaction;
use std::sync::Arc;

fn users() -> Vec<LogonUser> {
    [("alice", "Alice Liddell"), ("bob", ""), ("carol", "Carol Shaw")]
        .into_iter()
        .enumerate()
        .map(|(i, (name, real))| LogonUser {
            name: name.into(),
            real_name: real.into(),
            picture: (i != 1).then(|| Arc::new(userpic::draw(userpic::ALL[i * 3], 256))),
            note: [Some(UserNote::Remote), Some(UserNote::LoggedOn), None][i],
            stock: i,
        })
        .collect()
}

pub fn screens() -> Vec<Logon> {
    let rest = Logon::new(Interface::Glass, users(), true, Some("carol"));
    let mut frame_hot = rest.clone();
    frame_hot.lit = Some((Part::Tile(2), Interaction::Hot));
    let mut typed = rest.clone();
    typed.key(LogonKey::Text("hunter2"));
    typed.lit = Some((Part::Submit, Interaction::Hot));
    let mut other = rest.clone();
    other.click(Part::SwitchUser);
    other.click(Part::OtherUser);
    other.key(LogonKey::Text("dave"));
    let mut tiles = rest.clone();
    tiles.click(Part::SwitchUser);
    tiles.lit = Some((Part::Tile(0), Interaction::Hot));
    let mut message = typed.clone();
    message.lit = None;
    message.fail(reprisekit::kit_tr!("logon-incorrect"));
    let mut after_ok = message.clone();
    after_ok.click(Part::MessageOk);
    let mut busy = typed.clone();
    busy.lit = None;
    busy.set_busy(true);
    let mut power = rest.clone();
    power.caps_lock = true;
    power.layout = Some("EN".into());
    power.lit = Some((Part::Power, Interaction::Hot));
    let mut paged =
        Logon::new(Interface::Glass, users().into_iter().cycle().take(18).collect(), true, None);
    paged.click(Part::SwitchUser);
    paged.click(Part::Later);
    vec![rest, frame_hot, typed, other, tiles, message, after_ok, busy, power, paged]
}

pub fn contrast_screens() -> Vec<(Logon, Contrast)> {
    let s = screens();
    let (rest, typed, tiles, message) = (&s[0], &s[2], &s[4], &s[5]);
    let mut lock = Logon::locked(Interface::Glass, users().remove(0), true, true);
    lock.key(LogonKey::Text("hunter2"));
    lock.caps_lock = true;
    lock.layout = Some("EN".into());
    [typed, tiles, message, &lock]
        .map(|m| (m.clone(), Contrast::Black))
        .into_iter()
        .chain([rest, &lock].map(|m| (m.clone(), Contrast::White)))
        .collect()
}
