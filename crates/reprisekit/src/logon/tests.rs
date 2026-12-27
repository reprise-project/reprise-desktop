use super::*;
use crate::access::accesskit::Role;
use crate::text::TextRenderer;
use crate::theme::Theme;

/// The longest IPv6 address, and two more.
pub(crate) const LONGEST_CLIENTS: [&str; 3] =
    ["fd12:3456:789a:bcde:f012:3456:789a:bcde", "192.0.2.7", "192.0.2.8"];

/// Notices a message area must hold whole: (dated, under Caps Lock, clients).
pub(crate) fn remote_notices() -> Vec<(bool, bool, &'static [&'static str])> {
    let lists: [&'static [&'static str]; 3] = [&[], &LONGEST_CLIENTS[..1], &LONGEST_CLIENTS];
    let mut all = Vec::new();
    for clients in lists {
        for (dated, caps) in [(false, false), (false, true), (true, false), (true, true)] {
            all.push((dated, caps, clients));
        }
    }
    all
}

/// `m` with the longest messages its screen shows, with and without Caps Lock and the badge: on a
/// lock why the computer stays on, else why a new password is asked, beside its question.
pub(crate) fn long_messages(m: &Logon) -> Vec<(String, Logon)> {
    let users = ["jo", "maximiliane-von-hohenzollern-sig"];
    let long = match m.unlocking() {
        true => vec![
            "Turn Off Computer: A program is preventing it.\n\nThe battery is almost empty, so the \
             computer turns off by itself once nothing prevents it, unless it goes to sleep first. \
             Plug it in to keep it on."
                .into(),
        ],
        false => Vec::from(users.map(|user| {
            format!(
                "You are required to change your password immediately (administrator enforced).\n\
                 Changing password for {user}."
            )
        })),
    };
    let mut all = Vec::new();
    for text in long {
        for (caps, badge) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut m = m.clone();
            m.caps_lock = caps;
            m.layout = badge.then(|| "EN".into());
            m.info(text.clone());
            if !m.unlocking() {
                m.ask(Prompt { text: "Current password:".into(), echo: false });
            }
            all.push((format!("{text:?} caps {caps} badge {badge}"), m));
        }
    }
    all
}

/// `field` paints the user name's field of a sign-in screen in `look`.
pub(crate) fn the_user_name_shows_its_start(look: Interface, field: impl Fn(&Logon) -> Vec<u32>) {
    let long = "a.very.long.user.name.that.overruns.the.field.".repeat(4);
    let form = |name: &str, focus: Part| {
        let mut m = Logon::new(look, Vec::new(), false, Some(name));
        m.focus = focus;
        field(&m)
    };
    let tail = format!("{long}.tail");
    assert!(
        form(&long, Part::Password) == form(&tail, Part::Password),
        "the field shows the name's start, whatever follows"
    );
    assert!(
        form(&long, Part::Name) != form(&tail, Part::Name),
        "with the focus it shows the caret at the end"
    );
}

/// The Caps Lock notice, if shown, then `m`'s whole text, on one line.
pub(crate) fn whole(m: &Logon) -> String {
    let caps = m.caps_lock.then(|| tr!("caps-lock-on"));
    let said: Vec<String> = caps.into_iter().chain(m.whole_texts()).collect();
    said.join(" ").replace('\n', " ")
}

pub(crate) fn assert_whole(m: &Logon, lines: &[String], what: &str) {
    assert_eq!(lines.join(" "), whole(m), "{what}: {lines:?}");
}

pub(crate) fn remote_since(dated: bool, clients: &[&str]) -> RemoteSince {
    RemoteSince {
        time: "18:27".into(),
        date: dated.then(|| "12/15/2026".into()),
        clients: clients.iter().map(|c| c.to_string()).collect(),
    }
}

pub(crate) type LockState = (&'static str, fn(&mut Logon));

/// The lock of `look` in the states that all looks draw, then in its `own`. The first is at rest,
/// the last has no Switch User.
pub(crate) fn locked_states(
    look: Interface,
    user: LogonUser,
    own: &[LockState],
) -> Vec<(&'static str, Logon)> {
    let shared: [LockState; 7] = [
        ("locked", |_| {}),
        ("locked remote", |m| m.remote_since = Some(remote_since(false, &[]))),
        ("locked remote on another day with caps lock", |m| {
            m.remote_since = Some(remote_since(true, &[]));
            m.caps_lock = true;
        }),
        ("locked remote from three computers with caps lock", |m| {
            m.remote_since = Some(remote_since(true, &LONGEST_CLIENTS));
            m.caps_lock = true;
        }),
        ("locked typed with caps lock and badge", |m| {
            typed(m, "hunter2");
            m.caps_lock = true;
            m.layout = Some("EN".into());
        }),
        ("locked failed", |m| {
            typed(m, "x");
            m.fail(tr!("logon-incorrect"));
        }),
        ("locked busy", |m| {
            typed(m, "hunter2");
            m.set_busy(true);
        }),
    ];
    let lock = |switch, power| Logon::locked(look, user.clone(), switch, power);
    let changed = shared.iter().chain(own).map(|(name, change)| {
        let mut m = lock(true, true);
        change(&mut m);
        (*name, m)
    });
    let powerless = ("locked without power", lock(true, false));
    changed.chain([powerless, ("locked without switch user", lock(false, true))]).collect()
}

fn users(n: usize) -> Vec<LogonUser> {
    (0..n)
        .map(|i| LogonUser {
            name: format!("user{i}"),
            real_name: format!("User {i}"),
            picture: None,
            note: None,
            stock: i,
        })
        .collect()
}

fn typed(m: &mut Logon, s: &str) {
    m.key(LogonKey::Text(s));
}

#[test]
fn classic_starts_typed_with_the_last_user_filled_in() {
    let m = Logon::new(Interface::Classic, users(3), true, Some("user1"));
    assert_eq!(m.screen, Screen::Typed);
    assert_eq!(m.name.text(), "user1");
    assert_eq!(m.focus, Part::Password);
    assert!(m.password.is_secret());
    let fresh = Logon::new(Interface::Classic, users(3), true, None);
    assert_eq!((fresh.name.text(), fresh.focus), ("", Part::Name));
}

#[test]
fn blue_starts_on_the_tiles() {
    let m = Logon::new(Interface::Blue, users(3), true, Some("user2"));
    assert_eq!(m.screen, Screen::Tiles);
    assert_eq!(m.focus, Part::Tile(2), "the last user's tile is selected");
    assert_eq!(m.user(), None, "the tiles alone log nobody on");
}

#[test]
fn glass_starts_on_the_last_users_tile() {
    let m = Logon::new(Interface::Glass, users(3), true, Some("user2"));
    assert_eq!(m.screen, Screen::Tile(2));
    assert_eq!(m.focus, Part::Password);
    assert_eq!(m.user().as_deref(), Some("user2"));
    let unknown = Logon::new(Interface::Glass, users(3), true, Some("gone"));
    assert_eq!(unknown.screen, Screen::Tile(0));
    assert_eq!(unknown.name.text(), "user0");
}

#[test]
fn show_users_off_starts_typed_everywhere() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let m = Logon::new(i, users(3), false, None);
        assert_eq!((m.screen, m.focus), (Screen::Typed, Part::Name), "{i:?}");
        let empty = Logon::new(i, Vec::new(), true, None);
        assert_eq!(empty.screen, Screen::Typed, "{i:?} with no users");
    }
}

#[test]
fn show_users_off_offers_no_switch_user_but_the_lock_still_does() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let output = Rect::new(0, 0, 1024, 768);
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut m = Logon::new(i, users(3), false, None);
        assert!(!m.offers_switch_user(), "{i:?}");
        assert!(!m.stops().contains(&Part::SwitchUser), "{i:?}: Tab skips it");
        let l = crate::interfaces::logon::logon_layout(&m, &theme, &text, output);
        assert_eq!(l.rect(Part::SwitchUser), None, "{i:?}: not drawn");
        m.click(Part::SwitchUser);
        assert_eq!(m.pick_user(None), None, "{i:?}");
        assert_eq!(m.screen, Screen::Typed, "{i:?}: the typed form stays");
        let mut lock = Logon::locked(i, users(1).remove(0), true, true);
        let l = crate::interfaces::logon::logon_layout(&lock, &theme, &text, output);
        assert!(l.rect(Part::SwitchUser).is_some(), "{i:?}: the lock shows it");
        assert_eq!(lock.click(Part::SwitchUser), Some(LogonAction::SwitchUser));
    }
}

#[test]
fn left_and_right_step_through_the_tiles_as_up_and_down_do() {
    let left = LogonKey::Edit(EditKey::Left { select: false, word: false });
    let right = LogonKey::Edit(EditKey::Right { select: false, word: false });
    let mut g = Logon::new(Interface::Glass, users(2), true, None);
    g.key(LogonKey::Escape);
    let mut seen = vec![g.focus];
    for key in [&right, &right, &right, &left, &left, &left] {
        g.key(key.clone());
        seen.push(g.focus);
    }
    use Part::{OtherUser, Tile};
    let row = [Tile(0), Tile(1), OtherUser, OtherUser, Tile(1), Tile(0), Tile(0)];
    assert_eq!(seen, row, "Glass's row ends at Other user");
    g.key(LogonKey::Down);
    g.key(LogonKey::Down);
    assert_eq!(g.focus, OtherUser, "Down reaches Other user too");

    let mut b = Logon::new(Interface::Blue, users(3), true, None);
    b.key(right.clone());
    assert_eq!(b.focus, Tile(1), "Blue's column");
    b.key(left.clone());
    assert_eq!(b.focus, Tile(0));

    let mut blue_tile = Logon::new(Interface::Blue, users(3), true, None);
    blue_tile.click(Tile(1));
    let glass_tile = Logon::new(Interface::Glass, users(3), true, Some("user1"));
    for mut m in [blue_tile, glass_tile] {
        let i = m.interface;
        typed(&mut m, "ab");
        let at = (m.screen, m.focus);
        m.key(left.clone());
        assert_eq!(m.password.caret(), 1, "{i:?}: Left moves the caret");
        m.key(right.clone());
        assert_eq!(m.password.caret(), 2, "{i:?}: Right moves it back");
        assert_eq!((m.screen, m.focus), at, "{i:?}: the tile stays");
    }
}

#[test]
fn enter_with_a_password_submits_the_shown_user() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    typed(&mut m, "alice");
    assert_eq!(m.key(LogonKey::Enter), None, "Enter on the name moves on");
    assert_eq!(m.focus, Part::Password);
    typed(&mut m, "hunter2");
    assert_eq!(m.password.text(), "hunter2");
    let submit = Some(LogonAction::Submit { user: "alice".into() });
    assert_eq!(m.key(LogonKey::Enter), submit);
    assert_eq!(m.click(Part::Submit), submit);

    let mut g = Logon::new(Interface::Glass, users(2), true, Some("user1"));
    typed(&mut g, "pw");
    assert_eq!(
        g.key(LogonKey::Enter),
        Some(LogonAction::Submit { user: "user1".into() }),
        "a tile submits its own user"
    );

    let mut b = Logon::new(Interface::Blue, users(2), true, None);
    assert_eq!(b.key(LogonKey::Down), None);
    assert_eq!(b.key(LogonKey::Enter), None, "Enter on a tile opens it");
    assert_eq!((b.screen, b.focus), (Screen::Tile(1), Part::Password));
    assert_eq!(b.user().as_deref(), Some("user1"));
}

#[test]
fn an_empty_name_never_submits() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.focus = Part::Password;
    typed(&mut m, "secret");
    assert_eq!(m.key(LogonKey::Enter), None);
    assert_eq!(m.focus, Part::Name, "the empty name takes the focus");
    typed(&mut m, "   ");
    assert_eq!(m.click(Part::Submit), None, "blanks are no name");
}

#[test]
fn escape_on_a_glass_tile_goes_to_the_tiles() {
    let mut g = Logon::new(Interface::Glass, users(3), true, Some("user1"));
    typed(&mut g, "half");
    assert_eq!(g.key(LogonKey::Escape), None);
    assert_eq!((g.screen, g.focus), (Screen::Tiles, Part::Tile(1)));
    assert!(g.password.text().is_empty(), "the password is wiped");
    assert_eq!(g.click(Part::OtherUser), None);
    assert_eq!((g.screen, g.focus), (Screen::Typed, Part::Name));
    assert_eq!(g.key(LogonKey::Escape), None, "typed goes back to the tiles");
    assert_eq!(g.screen, Screen::Tiles);

    let mut b = Logon::new(Interface::Blue, users(3), true, None);
    b.click(Part::Tile(2));
    b.ask(Prompt { text: "Code:".into(), echo: true });
    assert_eq!(
        b.key(LogonKey::Escape),
        Some(LogonAction::Cancel),
        "leaving a waiting prompt cancels it"
    );
    assert_eq!((b.screen, b.prompt.clone()), (Screen::Tiles, None));

    let mut c = Logon::new(Interface::Classic, users(3), true, Some("user0"));
    typed(&mut c, "pw");
    assert_eq!(c.key(LogonKey::Escape), Some(LogonAction::Cancel));
    assert!(c.name.text().is_empty() && c.password.text().is_empty());
    assert_eq!(c.focus, Part::Name);
}

#[test]
fn a_new_user_list_keeps_the_screen_on_its_user() {
    let fresh: Vec<LogonUser> = users(4).into_iter().skip(1).collect();
    let mut b = Logon::new(Interface::Blue, users(3), true, Some("user2"));
    assert_eq!(b.set_users(fresh.clone()), None);
    assert_eq!(b.users, fresh);
    assert_eq!((b.screen, b.focus), (Screen::Tiles, Part::Tile(1)));
    let mut first = Logon::new(Interface::Blue, Vec::new(), true, None);
    assert_eq!(first.set_users(fresh.clone()), None);
    assert_eq!((first.screen, first.focus), (Screen::Tiles, Part::Tile(0)));

    let mut g = Logon::new(Interface::Glass, users(3), true, Some("user1"));
    typed(&mut g, "half");
    assert_eq!(g.set_users(fresh.clone()), None);
    assert_eq!((g.screen, g.focus), (Screen::Tile(0), Part::Password));
    assert_eq!((g.name.text(), g.password.text()), ("user1", "half"));

    let mut c = Logon::new(Interface::Classic, users(3), true, None);
    typed(&mut c, "user0");
    assert_eq!(c.set_users(fresh), None);
    assert_eq!((c.screen, c.name.text()), (Screen::Typed, "user0"));
}

#[test]
fn a_shown_user_who_is_gone_goes_back_to_the_tiles() {
    let fewer: Vec<LogonUser> = users(3).into_iter().skip(1).collect();
    let mut g = Logon::new(Interface::Glass, users(3), true, Some("user0"));
    g.ask(Prompt { text: "Code:".into(), echo: true });
    assert_eq!(g.set_users(fewer.clone()), Some(LogonAction::Cancel));
    assert_eq!((g.screen, g.focus), (Screen::Tiles, Part::Tile(0)));

    let mut busy = Logon::new(Interface::Glass, users(3), true, Some("user0"));
    busy.set_busy(true);
    assert!(!busy.takes_users(&["user1", "user2"]));
    assert!(busy.takes_users(&["user0", "user2"]), "the shown user stays");
    assert_eq!(busy.set_users(fewer), None);
    assert_eq!(
        (busy.users.len(), busy.screen),
        (3, Screen::Tile(0)),
        "the list waits for the check"
    );

    let mut b = Logon::new(Interface::Blue, users(3), true, Some("user2"));
    b.set_users(users(2));
    assert_eq!(b.focus, Part::Tile(1), "the focus stays on the last tile");
    b.set_users(Vec::new());
    assert_eq!((b.screen, b.focus), (Screen::Typed, Part::Name));
}

#[test]
fn down_past_the_column_scrolls_the_first_tile() {
    let mut b = Logon::new(Interface::Blue, users(8), true, None);
    for _ in 0..COLUMN {
        b.key(LogonKey::Down);
    }
    assert_eq!(b.focus, Part::Tile(COLUMN));
    assert_eq!(b.first_tile, 1);
    for _ in 0..10 {
        b.key(LogonKey::Down);
    }
    assert_eq!((b.focus, b.first_tile), (Part::Tile(7), 8 - COLUMN));
    for _ in 0..7 {
        b.key(LogonKey::Up);
    }
    assert_eq!((b.focus, b.first_tile), (Part::Tile(0), 0));
    let last = Logon::new(Interface::Blue, users(8), true, Some("user7"));
    assert_eq!(last.first_tile, 8 - COLUMN, "the start keeps the last user in view");
}

#[test]
fn the_arrows_beside_the_tiles_lead_to_every_user() {
    use crate::interfaces::logon::{logon_column, logon_layout};
    let output = Rect::new(0, 0, 960, 540);
    let shown = |m: &mut Logon| -> Vec<Part> {
        let theme = crate::interfaces::theme_for(m.interface);
        m.column = logon_column(m, &theme, output);
        let l = logon_layout(m, &theme, &TextRenderer::load(&theme.fonts), output);
        l.parts.iter().map(|(p, _)| *p).collect()
    };
    for i in [Interface::Blue, Interface::Glass] {
        let mut few = Logon::new(i, users(3), true, None);
        few.key(LogonKey::Escape);
        let parts = shown(&mut few);
        assert!(!parts.contains(&Part::Earlier) && !parts.contains(&Part::Later), "{i:?}");

        let mut m = Logon::new(i, users(12), true, None);
        m.key(LogonKey::Escape);
        let mut unseen: Vec<Part> = (0..12).map(Part::Tile).collect();
        for page in 0..12 {
            let parts = shown(&mut m);
            unseen.retain(|p| !parts.contains(p));
            assert_eq!(parts.contains(&Part::Earlier), page > 0, "{i:?} page {page}");
            assert!(parts.contains(&m.focus), "{i:?} page {page}: Enter picks a tile in view");
            if !parts.contains(&Part::Later) {
                break;
            }
            assert_eq!(m.click(Part::Later), None);
        }
        assert_eq!(unseen, [], "{i:?}");
        m.click(Part::Tile(11));
        m.click(Part::Earlier);
        let parts = shown(&mut m);
        assert_eq!(m.screen, Screen::Tiles, "{i:?}: the open tile closes");
        assert!(parts.contains(&Part::Later) && !parts.contains(&Part::Tile(11)), "{i:?}");
    }
}

#[test]
fn fail_clears_the_password_and_keeps_the_name() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    typed(&mut m, "wrong");
    m.sent();
    m.fail(tr!("logon-incorrect"));
    assert!(m.password.text().is_empty());
    assert!(m.password.is_secret());
    assert_eq!(m.name.text(), "alice");
    assert_eq!(m.message.as_deref(), Some(tr!("logon-incorrect").as_str()));
    assert_eq!((m.screen, m.focus, m.busy), (Screen::Typed, Part::Password, false));

    let mut g = Logon::new(Interface::Glass, users(2), true, Some("user1"));
    g.ask(Prompt { text: "Code:".into(), echo: true });
    typed(&mut g, "123");
    g.fail(tr!("logon-incorrect"));
    assert!(g.password.is_secret(), "an echoed answer goes back to a secret field");
    assert_eq!((g.screen, g.focus), (Screen::Message, Part::MessageOk));
    assert_eq!(g.key(LogonKey::Enter), None);
    assert_eq!((g.screen, g.focus), (Screen::Tile(1), Part::Password));
    assert_eq!(g.name.text(), "user1");
}

#[test]
fn glass_ok_puts_the_failure_text_away() {
    let mut g = Logon::new(Interface::Glass, users(2), true, Some("user0"));
    typed(&mut g, "wrong");
    g.fail(tr!("logon-incorrect"));
    g.click(Part::MessageOk);
    assert_eq!(g.screen, Screen::Tile(0));
    assert_eq!(g.message, None, "the tile shows no failure text after OK");
}

#[test]
fn fail_and_its_ok_focus_the_screens_home_when_it_has_no_password_field() {
    let mut blue = Logon::new(Interface::Blue, users(3), true, Some("user1"));
    blue.fail(tr!("logon-power-failed"));
    assert_eq!((blue.screen, blue.focus), (Screen::Tiles, Part::Tile(1)));

    let mut glass = Logon::new(Interface::Glass, users(3), true, None);
    glass.key(LogonKey::Escape);
    glass.fail(tr!("logon-power-failed"));
    assert_eq!((glass.screen, glass.focus), (Screen::Message, Part::MessageOk));
    glass.key(LogonKey::Enter);
    assert_eq!((glass.screen, glass.focus), (Screen::Tiles, Part::Tile(0)));
}

#[test]
fn alt_u_and_alt_p_move_to_the_labelled_fields_and_type_nothing() {
    for i in [Interface::Classic, Interface::Blue] {
        let mut m = Logon::new(i, Vec::new(), true, None);
        m.focus = Part::Password;
        assert_eq!(m.key(LogonKey::Access('u')), None);
        assert_eq!(m.focus, Part::Name, "{i:?}: Alt+U");
        m.key(LogonKey::Access('p'));
        assert_eq!(m.focus, Part::Password, "{i:?}: Alt+P");
        m.key(LogonKey::Access('s'));
        assert_eq!(m.focus, Part::Password, "{i:?}: Alt+S does nothing");
        assert_eq!((m.name.text(), m.password.text()), ("", ""), "{i:?}");
    }
    let mut lock = Logon::locked(Interface::Classic, users(1).remove(0), true, true);
    lock.focus = Part::Submit;
    lock.key(LogonKey::Access('u'));
    assert_eq!(lock.focus, Part::Submit, "the lock's user name is fixed");
    lock.key(LogonKey::Access('p'));
    assert_eq!(lock.focus, Part::Password);
    assert_eq!(lock.password.text(), "");
    let mut glass = Logon::new(Interface::Glass, Vec::new(), true, None);
    glass.focus = Part::Password;
    glass.key(LogonKey::Access('u'));
    assert_eq!(glass.focus, Part::Password, "Glass's fields carry cues, not labels");
}

#[test]
fn alt_brings_out_the_underlines_for_the_screens_life() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), true, None);
    assert!(!m.underlined);
    let was = m.drawn();
    assert_eq!(m.key(LogonKey::Alt), None);
    assert!(m.underlined, "Alt alone");
    assert_eq!(m.focus, Part::Name, "Alt moves nothing");
    assert!(m.touched_since(&was).is_none(), "the labels redraw");
    m.key(LogonKey::Text("x"));
    assert!(m.underlined, "the underlines stay out");
    let mut chord = Logon::new(Interface::Blue, Vec::new(), true, None);
    chord.key(LogonKey::Access('s'));
    assert!(chord.underlined, "Alt held with a key");
    let mut busy = Logon::new(Interface::Classic, Vec::new(), true, None);
    busy.set_busy(true);
    busy.key(LogonKey::Alt);
    assert!(busy.underlined, "while busy");
}

#[test]
fn a_logon_keys_debug_hides_the_typed_text() {
    let text = format!("{:?}", LogonKey::Text("hunter2"));
    let insert = format!("{:?}", LogonKey::Edit(EditKey::Insert("hunter2".into())));
    assert_eq!(text, "Text(<redacted>)");
    assert_eq!(insert, "Edit(Insert(<redacted>))");
    let backspace = LogonKey::Edit(EditKey::Backspace { word: true });
    assert_eq!(format!("{backspace:?}"), "Edit(Backspace { word: true })");
    assert_eq!(format!("{:?}", LogonKey::Tab { back: true }), "Tab { back: true }");
}

#[test]
fn busy_ignores_everything_but_tab_power_and_the_password() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    typed(&mut m, "pw");
    m.sent();
    for key in [LogonKey::Enter, LogonKey::Up, LogonKey::Down] {
        assert_eq!(m.key(key.clone()), None, "{key:?}");
    }
    assert_eq!((m.password.text(), m.focus), ("", Part::Password));
    for part in [Part::Submit, Part::Cancel, Part::Name, Part::Layout] {
        assert_eq!(m.click(part), None, "{part:?}");
    }
    assert_eq!(m.click(Part::Power), Some(LogonAction::Power));

    assert_eq!(m.key(LogonKey::Tab { back: false }), None);
    assert_eq!(m.focus, Part::Submit, "Tab moves on while busy");
    assert_eq!(m.key(LogonKey::Enter), None, "the greyed OK takes no Enter");
    m.key(LogonKey::Tab { back: true });
    assert_eq!(m.focus, Part::Password, "Shift+Tab moves back");
    m.key(LogonKey::Tab { back: true });
    m.key(LogonKey::Tab { back: true });
    assert_eq!(m.focus, Part::Power, "Shut Down... is reachable");
    assert_eq!(m.key(LogonKey::Enter), Some(LogonAction::Power));
    for key in [LogonKey::Text("x"), LogonKey::Edit(EditKey::Backspace { word: false })] {
        m.key(LogonKey::Tab { back: false });
        m.key(key);
    }
    assert_eq!((m.name.text(), m.password.text()), ("alice", ""), "typed on the name and a button");
}

#[test]
fn what_is_typed_during_a_check_is_the_next_try_once_it_is_refused() {
    type End = (&'static str, fn(&mut Logon));
    let ends: [End; 5] = [
        ("accepted", |m| m.set_busy(false)),
        ("the session starts", |m| m.starting()),
        ("going down", |m| m.going_down(PowerAction::PowerOff)),
        ("nobody answered", |m| m.reset()),
        ("a further prompt", |m| {
            m.ask(Prompt { text: "Code:".into(), echo: true });
        }),
    ];
    let no = || tr!("logon-incorrect");
    for i in ALL {
        for lock in [false, true] {
            let checking = || {
                let mut m = match lock {
                    true => locked(i, true),
                    false => Logon::new(i, users(2), true, Some("user1")),
                };
                m.focus = m.home();
                if let Part::Tile(_) = m.focus {
                    m.key(LogonKey::Enter);
                }
                typed(&mut m, "wrong");
                m.sent();
                typed(&mut m, "pww");
                m.key(LogonKey::Edit(EditKey::Backspace { word: false }));
                m
            };
            let at = format!("{i:?}, lock: {lock}");
            let mut m = checking();
            assert_eq!(m.fail(no()), None, "{at}: no Enter yet");
            typed(&mut m, "d");
            assert_eq!((m.password.text(), m.message), ("pwd", Some(no())), "{at}");

            let mut m = checking();
            m.key(LogonKey::Enter);
            typed(&mut m, "x");
            assert!(matches!(m.fail(no()), Some(LogonAction::Submit { .. })), "{at}");
            assert_eq!(m.password.text(), "pw", "{at}: until Enter");

            for (end, f) in ends {
                let mut m = checking();
                m.key(LogonKey::Enter);
                f(&mut m);
                assert_eq!(m.password.text(), "", "{at}: {end}");
                if m.busy {
                    typed(&mut m, "x");
                    assert_eq!(m.password.text(), "", "{at}: {end}, typed after it");
                }
                assert_eq!(m.fail(no()), None, "{at}: {end}");
            }
        }
    }
}

#[test]
fn space_presses_the_focused_button_and_types_into_a_field() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.key(LogonKey::Tab { back: true });
    assert_eq!(m.focus, Part::Power);
    assert_eq!(m.key(LogonKey::Text(" ")), Some(LogonAction::Power));
    m.key(LogonKey::Tab { back: false });
    typed(&mut m, "a b");
    assert_eq!(m.name.text(), "a b", "a field takes the space");

    let mut lock = Logon::locked(Interface::Classic, users(1).remove(0), true, true);
    typed(&mut lock, "abc");
    lock.key(LogonKey::Tab { back: false });
    lock.key(LogonKey::Tab { back: false });
    assert_eq!(lock.focus, Part::Submit);
    assert_eq!(lock.key(LogonKey::Text(" ")), Some(LogonAction::Submit { user: "user0".into() }));
    assert_eq!(lock.password.text(), "abc", "the space went to OK, not the password");
    lock.key(LogonKey::Tab { back: true });
    assert_eq!(lock.focus, Part::SwitchUser);
    assert_eq!(lock.key(LogonKey::Text(" ")), Some(LogonAction::SwitchUser));

    let mut busy = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    busy.set_busy(true);
    busy.key(LogonKey::Tab { back: false });
    assert_eq!(busy.focus, Part::Submit);
    assert_eq!(busy.key(LogonKey::Text(" ")), None, "the greyed OK takes no Space");
    for _ in 0..3 {
        busy.key(LogonKey::Tab { back: true });
    }
    assert_eq!(busy.focus, Part::Power);
    assert_eq!(busy.key(LogonKey::Text(" ")), Some(LogonAction::Power));
}

#[test]
fn tab_cycles_the_classic_dialog_in_reading_order() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    let mut seen = vec![m.focus];
    for _ in 0..5 {
        m.key(LogonKey::Tab { back: false });
        seen.push(m.focus);
    }
    use Part::*;
    assert_eq!(seen, [Name, Password, Submit, Cancel, Power, Name]);
    m.key(LogonKey::Tab { back: true });
    assert_eq!(m.focus, Power);
    assert_eq!(m.key(LogonKey::Enter), Some(LogonAction::Power));
}

fn classic_layout(m: &Logon) -> LogonLayout {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    crate::classic::logon::layout(m, &theme, &text, Rect::new(0, 0, 1024, 768))
}

#[test]
fn hit_finds_each_part_of_the_classic_dialog() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.layout = Some("EN".into());
    let l = classic_layout(&m);
    let parts: Vec<Part> = l.parts.iter().map(|(p, _)| *p).collect();
    use Part::*;
    assert_eq!(parts, [Name, Password, Submit, Cancel, Power, Layout]);
    for &(part, r) in &l.parts {
        assert_eq!(hit(&l, r.x + r.width / 2, r.y + r.height / 2), Some(part));
        assert_eq!(hit(&l, r.x, r.y), Some(part), "{part:?}'s corner");
    }
    let d = l.dialog.expect("Classic draws a dialog");
    assert_eq!(hit(&l, d.x + 2, d.y + 2), None, "the frame is no part");
    assert_eq!(hit(&l, 5, 5), None, "nor is the desktop");
    assert_eq!(m.click(Layout), Some(LogonAction::NextLayout));
    let none = classic_layout(&Logon::new(Interface::Classic, Vec::new(), false, None));
    assert_eq!(none.rect(Layout), None, "no badge without a layout");
}

#[test]
fn access_names_every_field_and_button() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    typed(&mut m, "pw");
    m.fail(tr!("logon-incorrect"));
    let l = classic_layout(&m);
    let mut tree = Tree::new(ax::node(Role::Window, l.output));
    access(&m, &l, &mut tree);
    let find = |role: Role| {
        tree.nodes()
            .filter(|(_, n)| n.role() == role)
            .map(|(id, n)| (id, n.label().map(str::to_owned), n.value().map(str::to_owned)))
            .collect::<Vec<_>>()
    };
    let dialog = find(Role::Dialog);
    assert_eq!(dialog[0].1.as_deref(), Some("Log On to Reprise"));
    let name = &find(Role::TextInput)[0];
    assert_eq!((name.1.as_deref(), name.2.as_deref()), (Some("User name:"), Some("alice")));
    let pw = &find(Role::PasswordInput)[0];
    assert_eq!(pw.1.as_deref(), Some("Password:"));
    assert_eq!(tree.focus(), pw.0, "the password has the focus");
    let ok = &find(Role::DefaultButton)[0];
    assert_eq!(ok.1.as_deref(), Some("OK"));
    let buttons: Vec<_> = find(Role::Button).into_iter().filter_map(|b| b.1).collect();
    assert_eq!(buttons, ["Cancel", "Shut Down..."]);
    let msg = &find(Role::Label)[0];
    assert_eq!(msg.2.as_deref(), Some("The user name or password is incorrect."));
    assert_eq!(
        tree.get(msg.0).and_then(|n| n.live()),
        Some(crate::access::accesskit::Live::Polite),
        "a new message is spoken"
    );

    m.password.key(EditKey::Insert("abc".into()));
    let mut again = Tree::new(ax::node(Role::Window, l.output));
    access(&m, &l, &mut again);
    let value = again
        .nodes()
        .find(|(_, n)| n.role() == Role::PasswordInput)
        .and_then(|(_, n)| n.value().map(str::to_owned));
    assert_eq!(value.as_deref(), Some("\u{25cf}\u{25cf}\u{25cf}"), "bullets, never the value");
}

#[test]
fn the_message_label_spans_the_rows_it_draws_in() {
    use crate::interfaces::logon::logon_layout;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let text = TextRenderer::load(&theme.fonts);
        let mut lock = Logon::locked(i, users(1).remove(0), true, true);
        typed(&mut lock, "pw");
        lock.fail(tr!("logon-incorrect"));
        let mut caps = Logon::new(i, Vec::new(), false, Some("alice"));
        caps.caps_lock = true;
        let mut told = locked(i, false);
        told.sent();
        told.info("Touch your security key.".into());
        for (what, m) in [("wrong password", lock), ("caps lock", caps), ("told", told)] {
            let output = Rect::new(0, 0, 1920, 1080);
            let l = logon_layout(&m, &theme, &text, output);
            let said = l.said.expect("the screen has rows for its notes");
            assert!(
                output.intersect(&said) == said
                    && !said.is_empty()
                    && said.width < output.width / 2,
                "{i:?} {what}: the notes' rows lie inside the screen, {said:?}"
            );
            let mut tree = Tree::new(ax::node(Role::Window, output));
            access(&m, &l, &mut tree);
            let (_, n) = (tree.nodes())
                .find(|(_, n)| n.role() == Role::Label)
                .expect("the message is a label");
            assert_eq!(
                n.bounds(),
                Some(ax::bounds(said)),
                "{i:?} {what}: the label spans the notes' rows"
            );
        }
    }
}

#[test]
fn a_failure_repeating_the_last_message_is_a_new_live_node() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    let message = |m: &Logon| {
        let l = classic_layout(m);
        let mut tree = Tree::new(ax::node(Role::Window, l.output));
        access(m, &l, &mut tree);
        let (id, n) = tree.nodes().find(|(_, n)| n.role() == Role::Label).unwrap();
        (id, n.value().map(str::to_owned))
    };
    typed(&mut m, "pw");
    m.fail(tr!("logon-incorrect"));
    let first = message(&m);
    typed(&mut m, "pw2");
    assert_eq!(message(&m), first, "typing leaves the message node as it was");
    m.set_busy(true);
    m.fail(tr!("logon-incorrect"));
    let second = message(&m);
    assert_eq!(second.1, first.1);
    assert_ne!(second.0, first.0, "the repeated failure is announced as a new node");
}

#[test]
fn the_power_menu_arrow_is_named_for_its_options() {
    let m = Logon::new(Interface::Glass, users(1), true, None);
    let l = LogonLayout {
        output: Rect::new(0, 0, 1024, 768),
        parts: vec![(Part::PowerMenu, Rect::new(990, 730, 20, 24))],
        dialog: None,
        said: None,
        media: None,
    };
    let mut tree = Tree::new(ax::node(Role::Window, l.output));
    access(&m, &l, &mut tree);
    let label = tree
        .nodes()
        .find(|(_, n)| n.role() == Role::Button)
        .and_then(|(_, n)| n.label().map(str::to_owned));
    assert_eq!(label.as_deref(), Some("Shut down options"));
}

#[test]
fn the_admin_heading_differs_from_the_login_heading() {
    use crate::interfaces::logon::{draw_logon, logon_layout};
    let output = Rect::new(0, 0, 1024, 768);
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let text = TextRenderer::load(&theme.fonts);
        let drawn = |m: &Logon| {
            let l = logon_layout(m, &theme, &text, output);
            let mut c = Canvas::new(output.width as u32, output.height as u32);
            draw_logon(&mut c, m, &l, &theme, text.for_output(1), 1);
            (l, c.pixels)
        };
        let login = Logon::new(i, Vec::new(), false, None);
        let mut off = login.clone();
        off.admin(PowerAction::PowerOff);
        let mut reboot = login.clone();
        reboot.admin(PowerAction::Reboot);
        let ((l0, c0), (l1, c1), (l2, c2)) = (drawn(&login), drawn(&off), drawn(&reboot));
        assert_eq!(l0, l1, "{i:?}: the form keeps the login form's parts");
        assert_eq!(l1, l2, "{i:?}: either action, the same parts");
        assert_ne!(c0, c1, "{i:?}: the administrator's heading is drawn");
        assert_ne!(c1, c2, "{i:?}: shutting down and restarting read differently");
    }
}

#[test]
fn the_admin_form_starts_empty_and_escape_leaves_it() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut m = Logon::new(i, users(2), true, Some("user1"));
        m.fail(tr!("logon-incorrect"));
        m.admin(PowerAction::PowerOff);
        assert_eq!(m.purpose, Purpose::Admin(PowerAction::PowerOff), "{i:?}");
        assert_eq!(
            (m.screen, m.name.text(), m.focus, m.message.as_deref()),
            (Screen::Typed, "", Part::Name, None),
            "{i:?}: the typed form, empty, with no old message"
        );
        assert_eq!(m.heading(), Some(tr!("logon-admin-shut-down")), "{i:?}");
        let mut wrong = m.clone();
        wrong.fail("No.".into());
        let both = format!("No.\n{}", tr!("logon-admin-shut-down"));
        let said = if i == Interface::Glass { "No." } else { &both };
        assert_eq!(wrong.said().as_deref(), Some(said), "{i:?}");
        typed(&mut m, "anna");
        assert_eq!(m.key(LogonKey::Escape), Some(LogonAction::Cancel), "{i:?}");
        assert_eq!((m.purpose, m.heading()), (Purpose::Login, None), "{i:?}");
        let start = match i {
            Interface::Classic => Screen::Typed,
            _ => Screen::Tiles,
        };
        assert_eq!(m.screen, start, "{i:?}");
        assert_eq!(m.name.text(), "", "{i:?}: the administrator's name is gone");
    }
    let mut g = Logon::new(Interface::Glass, users(2), true, None);
    g.admin(PowerAction::Reboot);
    assert_eq!(g.click(Part::SwitchUser), Some(LogonAction::Cancel));
    assert_eq!((g.purpose, g.screen), (Purpose::Login, Screen::Tiles));
    let mut c = Logon::new(Interface::Classic, Vec::new(), false, None);
    c.admin(PowerAction::Reboot);
    assert_eq!(c.click(Part::Cancel), Some(LogonAction::Cancel));
    assert_eq!(c.purpose, Purpose::Login);
}

#[test]
fn leaving_the_admin_form_gives_the_focus_back_to_what_had_it() {
    let mut b = Logon::new(Interface::Blue, users(3), true, None);
    b.key(LogonKey::Down);
    b.admin(PowerAction::PowerOff);
    b.key(LogonKey::Escape);
    assert_eq!((b.screen, b.focus), (Screen::Tiles, Part::Tile(1)));

    let mut g = Logon::new(Interface::Glass, users(3), true, Some("user2"));
    g.admin(PowerAction::Reboot);
    g.key(LogonKey::Escape);
    assert_eq!((g.screen, g.focus), (Screen::Tiles, Part::Tile(2)), "an open tile's user");

    let mut other = Logon::new(Interface::Glass, users(3), true, None);
    other.click(Part::OtherUser);
    other.admin(PowerAction::PowerOff);
    other.key(LogonKey::Escape);
    assert_eq!(other.focus, Part::OtherUser, "Other user's form");

    let mut power = Logon::new(Interface::Blue, users(3), true, Some("user1"));
    power.focus = Part::Power;
    power.admin(PowerAction::PowerOff);
    power.admin(PowerAction::Reboot);
    power.key(LogonKey::Escape);
    assert_eq!(power.focus, Part::Power, "the button that asked for it");
}

#[test]
fn going_down_keeps_the_form_busy_and_says_so() {
    for i in ALL {
        let mut m = Logon::new(i, users(2), true, None);
        assert_eq!(m.busy_text(), tr!("logon-verifying"));
        m.going_down(PowerAction::Reboot);
        assert!(m.busy, "{i:?}");
        assert_eq!(m.said(), Some(tr!("logon-restarting")), "{i:?}");
        assert_eq!(m.key(LogonKey::Escape), None, "{i:?}: nothing leaves it");
        m.admin(PowerAction::PowerOff);
        m.going_down(PowerAction::PowerOff);
        assert_eq!(m.said(), Some(tr!("logon-shutting-down")), "{i:?}");
    }
}

#[test]
fn a_failure_after_going_down_gives_the_form_back() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut m = Logon::new(i, users(2), true, None);
        m.admin(PowerAction::PowerOff);
        typed(&mut m, "anna");
        m.going_down(PowerAction::PowerOff);
        m.fail(tr!("logon-power-failed"));
        assert!(!m.busy, "{i:?}");
        assert_eq!(m.message, Some(tr!("logon-power-failed")), "{i:?}");
        m.set_busy(true);
        assert_eq!(m.busy_text(), tr!("logon-verifying"), "{i:?}: the next try verifies");
    }
}

#[test]
fn a_remote_note_reads_connected_remotely() {
    assert_eq!(UserNote::Remote.text(), "Connected remotely");
    assert_eq!(UserNote::LoggedOn.text(), "Logged on");
    let mut us = users(2);
    us[0].note = Some(UserNote::LoggedOn);
    us[1].note = Some(UserNote::Remote);
    let m = Logon::new(Interface::Glass, us, true, None);
    let l = LogonLayout {
        output: Rect::new(0, 0, 1024, 768),
        parts: vec![
            (Part::Tile(0), Rect::new(100, 100, 100, 100)),
            (Part::Tile(1), Rect::new(300, 100, 100, 100)),
        ],
        dialog: None,
        said: None,
        media: None,
    };
    let mut tree = Tree::new(ax::node(Role::Window, l.output));
    access(&m, &l, &mut tree);
    let notes: Vec<Option<String>> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::ListItem)
        .map(|(_, n)| n.description().map(str::to_owned))
        .collect();
    assert_eq!(notes, [Some("Logged on".into()), Some("Connected remotely".into())]);
}

#[test]
fn the_admin_heading_is_read_out_with_the_form() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.admin(PowerAction::PowerOff);
    let l = classic_layout(&m);
    let mut tree = Tree::new(ax::node(Role::Window, l.output));
    access(&m, &l, &mut tree);
    let said = tree
        .nodes()
        .find(|(_, n)| n.role() == Role::Label)
        .and_then(|(_, n)| n.value().map(str::to_owned));
    assert_eq!(said, Some(tr!("logon-admin-shut-down")));
}

const ALL: [Interface; 3] = [Interface::Classic, Interface::Blue, Interface::Glass];

fn locked(i: Interface, switch_user: bool) -> Logon {
    Logon::locked(i, users(1).remove(0), switch_user, true)
}

#[test]
fn the_lock_shows_both_names_and_unlocks_the_user_name() {
    let mia = LogonUser {
        name: "mia".into(),
        real_name: "Mia Long".into(),
        picture: None,
        note: None,
        stock: 0,
    };
    for i in ALL {
        let mut m = Logon::locked(i, mia.clone(), true, true);
        assert_eq!(m.name.text(), "Mia Long (mia)", "{i:?}");
        assert_eq!(m.user().as_deref(), Some("mia"), "{i:?}");
        assert!(!m.rename("Mia Long"), "{i:?}");
        assert!(m.rename("Mia Short"), "{i:?}");
        assert_eq!(m.users[0].shown(), "Mia Short", "{i:?}");
        assert_eq!(m.name.text(), "Mia Short (mia)", "{i:?}");
        assert!(m.name.is_read_only(), "{i:?}");
        assert_eq!(m.user().as_deref(), Some("mia"), "{i:?}");
        assert!(m.rename(""), "{i:?}");
        assert_eq!(m.name.text(), "mia", "{i:?}: no full name");
    }
    let mut login = Logon::new(Interface::Classic, vec![mia], true, None);
    assert!(!login.rename("Mia Short"), "a login screen reads its users again");
}

#[test]
fn the_lock_opens_on_its_users_password_with_the_name_fixed() {
    for i in ALL {
        let m = locked(i, true);
        let screen = match i {
            Interface::Classic => Screen::Typed,
            _ => Screen::Tile(0),
        };
        assert_eq!((m.screen, m.focus), (screen, Part::Password), "{i:?}");
        assert_eq!(m.user().as_deref(), Some("user0"), "{i:?}");
        assert!(m.name.is_read_only(), "{i:?}: the name is fixed");
        assert_eq!(m.users.len(), 1, "{i:?}: the lock lists only its user");
        assert_eq!(m.users[0].note, Some(UserNote::Locked), "{i:?}");
    }
    assert_eq!(UserNote::Locked.text(), "Locked");
}

#[test]
fn escape_and_cancel_on_the_lock_only_clear_the_password() {
    for i in ALL {
        let mut m = locked(i, true);
        let (screen, name) = (m.screen, m.name.text().to_string());
        typed(&mut m, "half");
        assert_eq!(m.key(LogonKey::Escape), Some(LogonAction::Cancel), "{i:?}");
        assert!(m.password.text().is_empty(), "{i:?}: the password is wiped");
        assert_eq!((m.screen, m.focus), (screen, Part::Password), "{i:?}");
        assert_eq!(m.name.text(), name, "{i:?}: the name stays");
        assert!(m.name.is_read_only(), "{i:?}: and stays fixed");
        typed(&mut m, "again");
        m.click(Part::Cancel);
        assert!(m.password.text().is_empty(), "{i:?}: Cancel wipes it too");
        assert_eq!((m.screen, m.name.text()), (screen, name.as_str()));
        m.click(Part::Name);
        typed(&mut m, "x");
        m.key(LogonKey::Edit(EditKey::Backspace { word: true }));
        assert_eq!(m.name.text(), name, "{i:?}: nothing edits the name");
    }
}

#[test]
fn the_lock_offers_switch_user_only_when_the_host_says_so() {
    for i in ALL {
        let mut on = locked(i, true);
        assert!(on.stops().contains(&Part::SwitchUser), "{i:?}");
        assert_eq!(on.click(Part::SwitchUser), Some(LogonAction::SwitchUser));
        assert_eq!(on.users.len(), 1, "{i:?}: the lock still lists one user");
        assert_ne!(on.screen, Screen::Tiles, "{i:?}: the tiles are the greeter's");
        let mut off = locked(i, false);
        assert!(!off.stops().contains(&Part::SwitchUser), "{i:?}");
        for p in off.stops() {
            assert!(!matches!(p, Part::OtherUser | Part::Tile(_)), "{i:?}: {p:?}");
        }
        assert!(off.stops().contains(&Part::Power), "{i:?}: the power button stays");
        assert_eq!(off.click(Part::SwitchUser), None, "{i:?}");
        off.focus = Part::SwitchUser;
        assert_eq!(off.key(LogonKey::Enter), None, "{i:?}: nor a left focus");
    }
}

#[test]
fn a_failed_unlock_keeps_the_user_fixed() {
    for i in ALL {
        let mut m = locked(i, true);
        typed(&mut m, "wrong");
        let sent = m.key(LogonKey::Enter);
        assert_eq!(sent, Some(LogonAction::Submit { user: "user0".into() }), "{i:?}");
        m.sent();
        m.fail(tr!("logon-incorrect"));
        assert!(m.password.text().is_empty(), "{i:?}");
        assert!(m.name.is_read_only(), "{i:?}");
        if i == Interface::Glass {
            assert_eq!(m.screen, Screen::Message);
            m.click(Part::MessageOk);
            assert_eq!((m.screen, m.focus), (Screen::Tile(0), Part::Password));
        }
        assert_eq!(m.user().as_deref(), Some("user0"), "{i:?}");
    }
}

#[test]
fn the_classic_lock_says_it_is_locked_and_names_its_dialog() {
    let m = locked(Interface::Classic, false);
    assert_eq!(m.said(), Some(tr!("logon-locked-heading")));
    assert_ne!(m.title(), tr!("logon-title"));
    let l = classic_layout(&m);
    let mut tree = Tree::new(ax::node(Role::Window, l.output));
    access(&m, &l, &mut tree);
    let dialog = tree.nodes().find(|(_, n)| n.role() == Role::Dialog);
    assert_eq!(
        dialog.and_then(|(_, n)| n.label().map(str::to_owned)),
        Some(tr!("logon-unlock-title"))
    );
    for i in [Interface::Blue, Interface::Glass] {
        assert_eq!(locked(i, false).said(), None, "{i:?}: the tile says Locked");
    }
}

#[test]
fn a_lock_a_remote_client_holds_says_unlocking_disconnects_it() {
    for i in ALL {
        let mut m = locked(i, false);
        m.remote_since =
            Some(RemoteSince { time: "18:27".into(), date: None, clients: Vec::new() });
        assert_eq!(
            m.said().as_deref(),
            Some(
                "In use from Remote Desktop since 18:27. \
                 Unlocking here ends the remote connection."
            ),
            "{i:?}"
        );
        assert!(m.shows_whole_text(), "{i:?}");
        m.remote_since = Some(RemoteSince {
            time: "18:27".into(),
            date: Some("12/15/2026".into()),
            clients: Vec::new(),
        });
        assert_eq!(
            m.said().as_deref(),
            Some(
                "In use from Remote Desktop since 12/15/2026 18:27. \
                 Unlocking here ends the remote connection."
            ),
            "{i:?}: another day's lock mode gives its date"
        );
        let from = |clients: &[&str]| RemoteSince {
            time: "18:27".into(),
            date: None,
            clients: clients.iter().map(|c| c.to_string()).collect(),
        };
        m.remote_since = Some(from(&["192.0.2.7"]));
        assert_eq!(
            m.said().as_deref(),
            Some(
                "In use from Remote Desktop at 192.0.2.7 since 18:27. \
                 Unlocking here ends the remote connection."
            ),
            "{i:?}: the client's address"
        );
        m.remote_since = Some(from(&["192.0.2.7", "192.0.2.8"]));
        assert_eq!(
            m.said().as_deref(),
            Some(
                "In use from Remote Desktop at 192.0.2.7 and one other computer since 18:27. \
                 Unlocking here ends the remote connections."
            ),
            "{i:?}: joined clients"
        );
        m.remote_since = Some(from(&LONGEST_CLIENTS));
        assert_eq!(
            m.said().as_deref(),
            Some(
                "In use from Remote Desktop at fd12:3456:789a:bcde:f012:3456:789a:bcde \
                 and 2 other computers since 18:27. Unlocking here ends the remote connections."
            ),
            "{i:?}"
        );
        m.fail("The password is incorrect.".into());
        assert_eq!(m.said().as_deref(), Some("The password is incorrect."));
    }
}

#[test]
fn a_hint_shows_while_no_message_does_and_outlasts_escape() {
    for i in ALL {
        let mut m = locked(i, false);
        let heading = m.said();
        m.hint = Some("Place your finger".into());
        assert_eq!(m.said().as_deref(), Some("Place your finger"), "{i:?}");
        m.info("Failed to match fingerprint".into());
        assert_eq!(m.said().as_deref(), Some("Failed to match fingerprint"));
        m.key(LogonKey::Escape);
        assert_eq!(m.said().as_deref(), Some("Place your finger"), "{i:?}");
        m.hint = None;
        assert_eq!(m.said(), heading, "{i:?}");
    }
}

#[test]
fn a_message_that_comes_in_during_the_check_shows_until_the_next_step() {
    for i in ALL {
        let mut m = locked(i, false);
        m.info(tr!("logon-incorrect"));
        m.sent();
        assert_eq!(m.said(), Some(tr!("logon-verifying")), "{i:?}: an older message waits");
        m.info("Touch your security key.".into());
        assert_eq!(m.said().as_deref(), Some("Touch your security key."), "{i:?}");
        m.sent();
        assert_eq!(m.said(), Some(tr!("logon-verifying")), "{i:?}");
        m.info("Your password expires in 3 days.".into());
        m.starting();
        assert_eq!(m.said(), Some(tr!("logon-welcome")), "{i:?}");
    }
}

#[test]
fn a_lock_without_power_shows_and_answers_no_power_button() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let output = Rect::new(0, 0, 1024, 768);
    let power = |p: &Part| matches!(p, Part::Power | Part::PowerMenu);
    for i in ALL {
        let mut m = Logon::locked(i, users(1).remove(0), true, false);
        assert!(!m.offers_power(), "{i:?}");
        assert!(!m.stops().iter().any(power), "{i:?}: Tab never reaches it");
        let l = crate::interfaces::logon::logon_layout(&m, &theme, &text, output);
        assert!(!l.parts.iter().any(|(p, _)| power(p)), "{i:?}: not drawn");
        assert_eq!(m.click(Part::Power), None, "{i:?}");
        assert_eq!(m.click(Part::PowerMenu), None, "{i:?}");
        m.focus = Part::Power;
        m.set_busy(true);
        assert_eq!(m.key(LogonKey::Enter), None, "{i:?}: nor while busy");
        let with = Logon::locked(i, users(1).remove(0), true, true);
        let l = crate::interfaces::logon::logon_layout(&with, &theme, &text, output);
        assert!(l.rect(Part::Power).is_some(), "{i:?}: offered, it shows");
    }
}

#[test]
fn switch_users_tiles_start_on_the_account_that_switched_away() {
    for i in [Interface::Blue, Interface::Glass] {
        let mut m = Logon::new(i, users(3), true, None);
        m.pick_user(Some("user2"));
        assert_eq!((m.screen, m.focus), (Screen::Tiles, Part::Tile(2)), "{i:?}");
        m.pick_user(Some("gone"));
        assert_eq!(m.focus, Part::Tile(0), "{i:?}: an unlisted account picks no tile");
    }
}

#[test]
fn switch_users_screen_opens_on_the_tiles_or_with_an_empty_name_where_none_are_listed() {
    for i in [Interface::Blue, Interface::Glass] {
        let mut m = Logon::new(i, users(3), true, Some("user1"));
        m.click(Part::Tile(1));
        typed(&mut m, "half");
        assert_eq!(m.pick_user(None), None, "{i:?}: nothing was waiting");
        assert_eq!(m.screen, Screen::Tiles, "{i:?}");
        assert!(m.password.text().is_empty(), "{i:?}: the password is wiped");
        m.click(Part::Tile(2));
        m.ask(Prompt { text: "Code:".into(), echo: true });
        assert_eq!(m.pick_user(None), Some(LogonAction::Cancel), "{i:?}");
        assert_eq!((m.screen, m.prompt.clone()), (Screen::Tiles, None), "{i:?}");
    }
    for (i, listed) in [(Interface::Classic, true), (Interface::Blue, false)] {
        let mut m = Logon::new(i, users(3), listed, Some("user1"));
        typed(&mut m, "half");
        assert_eq!(m.pick_user(None), None, "{i:?}: nothing was waiting");
        assert_eq!(m.screen, Screen::Typed, "{i:?}: no tiles to show");
        assert_eq!(
            (m.name.text(), m.password.text(), m.focus),
            ("", "", Part::Name),
            "{i:?}: the name is emptied for whoever logs on next"
        );
    }
    let mut busy = Logon::new(Interface::Glass, users(3), true, Some("user1"));
    busy.set_busy(true);
    busy.pick_user(None);
    assert_eq!(busy.screen, Screen::Tile(1), "a check in progress stays");
    let mut lock = Logon::locked(Interface::Glass, users(1).remove(0), true, true);
    lock.pick_user(None);
    assert_eq!(lock.screen, Screen::Tile(0), "the lock lists no one to pick");
}

#[test]
fn a_locks_field_holds_512_bytes_under_a_prompt_and_after_a_failure_too() {
    let long = "p".repeat(600);
    for i in ALL {
        let mut m = locked(i, false);
        typed(&mut m, &long);
        assert_eq!(m.password.text().len(), UNLOCK_MAX, "{i:?}");
        m.set_busy(true);
        m.fail(tr!("logon-incorrect"));
        m.click(Part::MessageOk);
        typed(&mut m, &long);
        assert_eq!(m.password.text().len(), UNLOCK_MAX, "{i:?}: after a failure");
        for echo in [false, true] {
            m.ask(Prompt { text: "Code:".into(), echo });
            typed(&mut m, &long);
            assert_eq!(m.password.text().len(), UNLOCK_MAX, "{i:?}: echo {echo}");
        }
    }
    let mut login = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    typed(&mut login, &long);
    assert_eq!(login.password.text().len(), 600, "the login screen's is not capped");
}

#[test]
fn the_blue_lock_tabs_through_the_bottom_band_left_to_right() {
    let mut m = locked(Interface::Blue, true);
    let mut seen = vec![m.focus];
    for _ in 0..4 {
        m.key(LogonKey::Tab { back: false });
        seen.push(m.focus);
    }
    use Part::*;
    assert_eq!(seen, [Password, Submit, Power, SwitchUser, Password]);
}

#[test]
fn the_blue_and_glass_locks_read_out_the_locked_tile_and_their_buttons() {
    let theme = Theme::default();
    let fonts = TextRenderer::load(&theme.fonts);
    let output = Rect::new(0, 0, 1024, 768);
    for i in [Interface::Blue, Interface::Glass] {
        for power in [true, false] {
            let mut user = users(1).remove(0);
            user.real_name = "User Zero".into();
            let m = Logon::locked(i, user, true, power);
            let l = crate::interfaces::logon::logon_layout(&m, &theme, &fonts, output);
            let mut tree = Tree::new(ax::node(Role::Window, l.output));
            access(&m, &l, &mut tree);
            let tile = tree.nodes().find(|(_, n)| n.role() == Role::ListItem);
            let tile = tile.map(|(_, n)| (n.label().map(str::to_owned), n.description()));
            let tile = tile.map(|(l, d)| (l, d.map(str::to_owned)));
            assert_eq!(tile, Some((Some("User Zero".into()), Some("Locked".into()))), "{i:?}");
            let buttons: Vec<String> = (tree.nodes())
                .filter(|(_, n)| n.role() == Role::Button)
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect();
            assert!(buttons.iter().any(|b| b == "Switch User"), "{i:?}: {buttons:?}");
            let powers =
                [tr!("logon-turn-off"), tr!("logon-power-off"), tr!("logon-power-options")];
            let named = buttons.iter().any(|b| powers.contains(b));
            assert_eq!(named, power, "{i:?} power {power}: {buttons:?}");
        }
    }
}

#[test]
fn the_caps_lock_notice_is_read_out_only_on_screens_with_a_password_field() {
    use crate::interfaces::logon::logon_layout;
    let output = Rect::new(0, 0, 1024, 768);
    let read_out = |m: &Logon| {
        let theme = crate::interfaces::theme_for(m.interface);
        let fonts = TextRenderer::load(&theme.fonts);
        let l = logon_layout(m, &theme, &fonts, output);
        let mut tree = Tree::new(ax::node(Role::Window, l.output));
        access(m, &l, &mut tree);
        (tree.nodes())
            .filter(|(_, n)| n.role() == Role::Label)
            .any(|(_, n)| n.value().is_some_and(|s| s.contains(&tr!("caps-lock-on"))))
    };
    for i in [Interface::Blue, Interface::Glass] {
        let mut tiles = Logon::new(i, users(2), true, None);
        tiles.pick_user(None);
        tiles.caps_lock = true;
        assert_eq!(tiles.screen, Screen::Tiles, "{i:?}");
        assert!(!read_out(&tiles), "{i:?}: the tiles draw no notice");
        let mut tile = tiles.clone();
        tile.click(Part::Tile(1));
        assert!(read_out(&tile), "{i:?}: an open tile draws it under its field");
    }
}

#[test]
fn glass_tabs_through_the_badge_and_both_power_halves_on_every_screen() {
    use Part::*;
    let mut tiles = Logon::new(Interface::Glass, users(2), true, None);
    tiles.pick_user(None);
    tiles.layout = Some("EN".into());
    assert_eq!(tiles.stops(), [Tile(0), Tile(1), OtherUser, Layout, Power, PowerMenu]);
    let mut tile = tiles.clone();
    tile.click(Tile(1));
    assert_eq!(tile.stops(), [Password, Submit, SwitchUser, Layout, Power, PowerMenu]);
    tile.focus = Layout;
    assert_eq!(tile.key(LogonKey::Text(" ")), Some(LogonAction::NextLayout));
    let mut bare = tiles.clone();
    bare.layout = None;
    assert_eq!(bare.stops(), [Tile(0), Tile(1), OtherUser, Power, PowerMenu]);
}

#[test]
fn classic_and_blue_tab_to_the_badge_beside_the_password_field() {
    use Part::*;
    let mut classic = Logon::new(Interface::Classic, Vec::new(), false, None);
    classic.layout = Some("EN".into());
    assert_eq!(classic.stops(), [Name, Password, Layout, Submit, Cancel, Power]);
    let mut blue = Logon::new(Interface::Blue, users(2), true, None);
    blue.layout = Some("EN".into());
    assert_eq!(blue.stops(), [Tile(0), Tile(1), Power], "no badge on the tiles");
    blue.click(Tile(1));
    assert_eq!(blue.stops(), [Password, Submit, Layout, Power]);
    let mut typed = Logon::new(Interface::Blue, Vec::new(), true, None);
    typed.layout = Some("EN".into());
    assert_eq!(typed.stops(), [Name, Password, Submit, Layout, Power]);
    let mut lock = locked(Interface::Classic, true);
    lock.layout = Some("EN".into());
    assert_eq!(lock.stops(), [Password, Layout, SwitchUser, Submit, Cancel, Power]);
    let mut lock = locked(Interface::Blue, true);
    lock.layout = Some("EN".into());
    assert_eq!(lock.stops(), [Password, Submit, Layout, Power, SwitchUser]);
    for mut m in [classic, blue] {
        m.focus = Layout;
        assert_eq!(m.key(LogonKey::Text(" ")), Some(LogonAction::NextLayout));
    }
}

#[test]
fn enter_on_the_classic_badge_presses_ok_and_space_switches_the_layout() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.layout = Some("EN".into());
    typed(&mut m, "alice");
    m.key(LogonKey::Enter);
    typed(&mut m, "pw");
    assert_eq!(m.key(LogonKey::Tab { back: false }), None);
    assert_eq!(m.focus, Part::Layout);
    assert_eq!(m.key(LogonKey::Text(" ")), Some(LogonAction::NextLayout));
    assert_eq!(m.key(LogonKey::Enter), Some(LogonAction::Submit { user: "alice".into() }));
}

#[test]
fn ease_of_access_is_a_stop_and_asks_only_where_the_host_offers_it() {
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut m = Logon::new(interface, users(2), true, None);
        assert!(!m.stops().contains(&Part::EaseOfAccess), "{interface:?}");
        assert_eq!(m.click(Part::EaseOfAccess), None, "{interface:?}");
        m.ease_of_access = true;
        assert!(m.stops().contains(&Part::EaseOfAccess), "{interface:?}");
        assert_eq!(m.click(Part::EaseOfAccess), Some(LogonAction::EaseOfAccess), "{interface:?}");
        m.focus = Part::EaseOfAccess;
        assert_eq!(m.key(LogonKey::Enter), Some(LogonAction::EaseOfAccess), "{interface:?}");
        let mut lock = Logon::locked(interface, users(1).remove(0), true, true);
        lock.ease_of_access = true;
        assert!(!lock.offers_ease_of_access(), "{interface:?}");
        assert!(!lock.stops().contains(&Part::EaseOfAccess), "{interface:?}");
    }
}

#[test]
fn ease_of_access_sits_in_reading_order() {
    use Part::*;
    let offered = |interface, n| {
        let mut m = Logon::new(interface, users(n), true, None);
        m.ease_of_access = true;
        m.stops()
    };
    assert_eq!(
        offered(Interface::Classic, 0),
        [Name, Password, EaseOfAccess, Submit, Cancel, Power]
    );
    assert_eq!(offered(Interface::Blue, 0), [Name, Password, Submit, Power, EaseOfAccess]);
    assert_eq!(
        offered(Interface::Glass, 0),
        [Name, Password, Submit, EaseOfAccess, Power, PowerMenu]
    );
}

#[test]
fn the_ease_of_access_mark_fills_its_right_half_with_soft_edges_at_2() {
    let white = crate::shape::premul(crate::theme::Color::rgb(255, 255, 255), 255);
    for s in [1, 2] {
        let mut c = Canvas::new((36 * s) as u32, (26 * s) as u32);
        draw_ease_mark(&mut c, (0, 0), (36, 26), 7.0, white, s);
        let (cx, cy) = (18 * s, 13 * s);
        let a = |x: i32, y: i32| c.get(x, y) >> 24;
        assert_eq!(a(cx + 3 * s, cy), 255, "@{s}: the right half is filled");
        assert_eq!(a(cx - 3 * s, cy), 0, "@{s}: the left half is open");
        assert!(a(cx - 6 * s, cy) > 200, "@{s}: the ring closes it");
        if s == 2 {
            let soft = (c.pixels.iter()).filter(|&&p| (1..255).contains(&(p >> 24))).count();
            assert!(soft >= 8, "the ring is anti-aliased at 2 ({soft})");
        }
    }
}

#[test]
fn a_label_is_cut_on_its_words_without_the_access_key_marker() {
    crate::pins::fonts();
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let width = text.measure("Password:", false, px);
    assert!(text.cuts("&Password:", width, false, px));
    assert_eq!(fitted_label(&text, "&Password:", width, px), "&Password:");
    let cut = fitted_label(&text, "&Password:", width - 1, px);
    assert!(cut.starts_with("&P") && cut.ends_with("..."), "a cut label keeps its key: {cut:?}");
    assert_eq!(fitted_label(&text, "A&&&B", 1000, px), "A&&&B");
}
