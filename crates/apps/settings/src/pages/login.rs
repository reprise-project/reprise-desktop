//! The Login Manager page: the login screen and remote logins, held in the machine settings
//! (`repriselogin::machine`) rather than in `config.toml`.

use super::system::{print_items, show_print};
use super::{Area, GX, X, combo_of, group, spin};
use crate::appearancepage;
use crate::model::Label;
use reprisekit::blue;
use reprisekit::classic::widgets::{BUTTON_W, LINE_H};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::glass::contrast::Contrast;
use reprisekit::person::{self, Named};
use reprisekit::raster::Rect;
use reprisekit::tr;
use reprisekit::wallpapers::{Builtin, Design};
use repriselogin::Interface;
use repriselogin::machine::{Background, MachineConfig};

pub const LOGIN_INTERFACE: &str = "login_interface";
pub const LOGIN_SHOW_USERS: &str = "login_show_users";
pub const LOGIN_ANIMATION: &str = "login_animation";
pub const LOGIN_SCHEME: &str = "login_scheme";
pub const LOGIN_AUTOLOGIN: &str = "login_autologin";
pub const LOGIN_REMOTE: &str = "login_remote";
pub const LOGIN_PORT: &str = "login_port";
pub const LOGIN_GROUP_NOTE: &str = "login_group_note";
pub const LOGIN_SESSIONS: &str = "login_sessions";
pub const LOGIN_END_AFTER: &str = "login_end_after";
pub const LOGIN_FINGERPRINT: &str = "login_fingerprint";
/// Which print of the front's certificate [`LOGIN_FINGERPRINT`] shows.
pub const LOGIN_PRINT: &str = "login_print";
pub const LOGIN_BACKGROUND: &str = "login_background";
pub const LOGIN_BROWSE: &str = "login_browse";
pub const LOGIN_SCREENS: &str = "login_screens";
pub const LOGIN_USE_DISPLAYS: &str = "login_use_displays";
pub const LOGIN_RESET_DISPLAYS: &str = "login_reset_displays";
pub const LOGIN_OTHER_MANAGER: &str = "login_other_manager";

/// What the fingerprint field shows while the Remote Desktop front has none to give.
pub fn not_running() -> String {
    tr!("pages-login-not-running")
}

/// A certificate's SHA-256 fingerprint and SHA-1 thumbprint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prints {
    pub fingerprint: String,
    pub thumbprint: String,
}

impl Prints {
    /// The front's file: the fingerprint's line, then the thumbprint's, which a front that
    /// writes only the fingerprint leaves empty. None for a file without a fingerprint.
    pub fn parse(text: &str) -> Option<Prints> {
        let mut lines = text.lines().map(str::trim);
        let fingerprint = lines.next().filter(|l| !l.is_empty())?.to_string();
        let thumbprint = lines.next().unwrap_or_default().to_string();
        Some(Prints {
            fingerprint,
            thumbprint,
        })
    }

    /// What the fields show while the front has no certificate to give.
    pub fn not_running() -> Prints {
        Prints {
            fingerprint: not_running(),
            thumbprint: String::new(),
        }
    }
}

/// The interface combo's rows; `None` shows the login screen in the last one used.
const INTERFACES: [(Option<Interface>, Label); 4] = [
    (Some(Interface::Classic), || {
        tr!("choices-interfaces-classic")
    }),
    (Some(Interface::Blue), || tr!("choices-interfaces-blue")),
    (Some(Interface::Glass), || tr!("choices-interfaces-glass")),
    (None, || tr!("pages-login-the-last-one-used")),
];

/// The first row of the automatic logon combo; the listed users follow it.
fn nobody() -> String {
    tr!("pages-login-nobody")
}
/// The first row of the background and colour scheme combos: the interface's own.
fn default_row() -> String {
    tr!("pages-login-default")
}
/// The background row of a picture already copied for the login screen.
fn picture_row() -> String {
    tr!("pages-login-picture")
}
const DROP_ROWS: usize = 8;

/// The end disconnected sessions combo's rows, in minutes; `None` never ends them.
const END_AFTER: [(Option<u32>, Label); 5] = [
    (None, || tr!("pages-login-never")),
    (Some(15), || tr!("pages-login-15-minutes")),
    (Some(60), || tr!("pages-login-1-hour")),
    (Some(240), || tr!("pages-login-4-hours")),
    (Some(1440), || tr!("pages-login-1-day")),
];

/// What greys with remote logins off, [`LOGIN_GROUP_NOTE`] too.
const REMOTE_CONTROLS: [&str; 8] = [
    "login_port_label",
    LOGIN_PORT,
    "login_sessions_label",
    LOGIN_SESSIONS,
    "login_end_after_label",
    LOGIN_END_AFTER,
    LOGIN_PRINT,
    LOGIN_FINGERPRINT,
];

/// How far the Remote Logins group sits below where it would without the colour scheme,
/// background and screen rows.
const REMOTE_DY: i32 = 138;

/// The row over the Login Screen group the note naming another display manager takes: the page
/// is built with it, and the note gives it back while it draws nothing.
const NOTE_H: i32 = LINE_H;

const LABEL_W: i32 = 130;
const COMBO_X: i32 = GX + LABEL_W + 4;
const COMBO_W: i32 = 150;

/// The page before the machine settings are read; [`show_login`] fills it in.
pub fn login_manager(a: Area) -> Form {
    let mut items = vec![
        group(
            a,
            "login_screen_group",
            44,
            98 + REMOTE_DY,
            &tr!("pages-login-login-screen"),
        ),
        Item::label_at(
            "login_interface_label",
            GX,
            70,
            LABEL_W,
            &tr!("pages-login-interface"),
        ),
        combo_of(LOGIN_INTERFACE, COMBO_X, 66, a.combo(COMBO_W), &INTERFACES),
        Item::label_at(
            "login_scheme_label",
            GX,
            96,
            LABEL_W,
            &tr!("pages-login-color-scheme"),
        ),
        Item::combo(
            LOGIN_SCHEME,
            COMBO_X,
            92,
            a.combo(COMBO_W),
            &[&default_row()],
            1,
        ),
        Item::check(LOGIN_SHOW_USERS, GX, 118, &tr!("pages-login-show-users")),
        Item::check(
            LOGIN_ANIMATION,
            COMBO_X,
            118,
            &tr!("pages-login-animate-the-screen"),
        ),
        Item::label_at(
            "login_autologin_label",
            GX,
            142,
            LABEL_W,
            &tr!("pages-login-log-on-automatically-as"),
        ),
        Item::combo(
            LOGIN_AUTOLOGIN,
            COMBO_X,
            138,
            a.combo(COMBO_W),
            &[&nobody()],
            1,
        ),
        Item::label_at(
            "login_background_label",
            GX,
            172,
            LABEL_W,
            &tr!("pages-login-background"),
        ),
        Item::combo(
            LOGIN_BACKGROUND,
            COMBO_X,
            168,
            a.combo(COMBO_W),
            &[&default_row()],
            1,
        ),
        Item::button_at(
            LOGIN_BROWSE,
            a.gright() - BUTTON_W,
            194,
            BUTTON_W,
            &tr!("pages-login-browse"),
            true,
        ),
        Item::label_at(LOGIN_SCREENS, GX, 228, a.gw() - 18, ""),
        Item::button_at(
            LOGIN_USE_DISPLAYS,
            GX,
            246,
            170,
            &tr!("pages-login-use-my-display-settings"),
            true,
        ),
        Item::button_at(
            LOGIN_RESET_DISPLAYS,
            GX + 176,
            246,
            BUTTON_W,
            &tr!("pages-login-reset"),
            false,
        ),
        group(
            a,
            "login_remote_group",
            152 + REMOTE_DY,
            182,
            &tr!("pages-login-remote-logins"),
        ),
        Item::check(
            LOGIN_REMOTE,
            GX,
            174 + REMOTE_DY,
            &tr!("pages-login-allow-remote-logins-to-this-computer"),
        ),
    ];
    items.extend(spin(
        "login_port_label",
        LOGIN_PORT,
        a.gright() - 86,
        174 + REMOTE_DY,
        32,
        &tr!("pages-login-port"),
        (1, 65535),
    ));
    items.push(
        Item::new(
            LOGIN_GROUP_NOTE,
            Rect::new(GX, 194 + REMOTE_DY, a.gw() - 18, 2 * LINE_H),
            Control::Lines(Vec::new()),
        )
        .under_check(),
    );
    items.extend(spin(
        "login_sessions_label",
        LOGIN_SESSIONS,
        GX,
        230 + REMOTE_DY,
        LABEL_W,
        &tr!("pages-login-sessions-at-most"),
        (1, 50),
    ));
    items.extend([
        Item::label_at(
            "login_end_after_label",
            GX,
            256 + REMOTE_DY,
            LABEL_W + 60,
            &tr!("pages-login-end-disconnected-sessions-after"),
        ),
        combo_of(
            LOGIN_END_AFTER,
            COMBO_X + 60,
            252 + REMOTE_DY,
            a.combo(COMBO_W - 60),
            &END_AFTER,
        ),
    ]);
    items.extend(print_items(
        LOGIN_PRINT,
        LOGIN_FINGERPRINT,
        (GX, 278 + REMOTE_DY),
        a.gright(),
    ));
    for it in &mut items {
        it.rect.y += NOTE_H;
    }
    items.insert(
        0,
        Item::new(
            LOGIN_OTHER_MANAGER,
            Rect::new(X, 38, a.w, NOTE_H),
            Control::Lines(Vec::new()),
        )
        .shrinks(),
    );
    let mut page = Form::new(items);
    show_login(
        &mut page,
        &MachineConfig::default(),
        &[],
        None,
        Picture::default(),
    );
    page
}

/// The background combo's rows: the interface's own, each built-in by name, then a built-in
/// `c` names that they lack, and the picture `picked` names, else the one `c` or the file shows.
fn background_rows(c: &MachineConfig, picture: Picture<'_>) -> Vec<(Option<Background>, String)> {
    let mut rows = vec![(None, default_row().to_string())];
    rows.extend(Design::ALL.iter().flat_map(|&d| {
        (d.variants().iter()).filter_map(move |v| {
            let b = Builtin::named(d, v)?;
            Some((
                Some(Background::Builtin(b.uri())),
                crate::backgroundpage::builtin_label(b),
            ))
        })
    }));
    if let Some(b @ Background::Builtin(uri)) = &c.login.background
        && !rows.iter().any(|r| r.0.as_ref() == Some(b))
    {
        rows.push((Some(b.clone()), uri.clone()));
    }
    let shows = picture.saved || c.login.background == Some(Background::Picture);
    match picture.picked {
        Some(name) => rows.push((Some(Background::Picture), name.to_string())),
        None if shows => rows.push((Some(Background::Picture), picture_row())),
        None => {}
    }
    rows
}

/// The pictures the background combo offers beside the built-ins.
#[derive(Clone, Copy, Default)]
pub struct Picture<'a> {
    /// A picture browsed and not saved yet, by name.
    pub picked: Option<&'a str>,
    /// The file shows the picture already copied for the login screen.
    pub saved: bool,
}

/// The colour scheme combo's rows: the default, then the schemes of `c`'s interface (the High
/// Contrast ones, which Classic and Glass share, while the last one used is picked), then a name
/// `c` holds that they lack. The page shows them again after every pick, as the rows follow `c`.
fn scheme_rows(c: &MachineConfig) -> Vec<(Option<String>, String)> {
    let mut rows = offered_schemes(c);
    if let Some(name) = &c.login.color_scheme
        && !rows.iter().any(|r| r.0.as_ref() == Some(name))
    {
        rows.push((Some(name.clone()), name.clone()));
    }
    rows
}

/// The default and the schemes `c`'s login interface has.
fn offered_schemes(c: &MachineConfig) -> Vec<(Option<String>, String)> {
    let same = |n: &str| (Some(n.to_string()), n.to_string());
    let mut rows = vec![(None, default_row())];
    match c.login.interface {
        Some(Interface::Classic) => rows.extend(appearancepage::classic_rows().map(same)),
        Some(Interface::Blue) => rows.extend(
            (blue::Variant::ALL.iter())
                .map(|&v| (Some(v.name().to_string()), appearancepage::blue_scheme(v))),
        ),
        Some(Interface::Glass) | None => rows.extend(Contrast::ALL.map(|h| same(h.name()))),
    }
    rows
}

/// What the Screens line says of `c`'s outputs: the first the login screen runs at 100% instead
/// of its scale and how many more do, else how many there are.
fn screens_note(c: &MachineConfig) -> String {
    let mut floored = c.outputs.iter().filter(|o| o.floored());
    if let Some(first) = floored.next() {
        let more = floored.count();
        return tr!(
            "pages-login-screens-at-100",
            output = first.name.as_str(),
            more = more
        );
    }
    match c.outputs.len() {
        0 => tr!("pages-login-screens-automatic"),
        1 => tr!("pages-login-screens-1-from-your-display-settings"),
        n => tr!("pages-login-screens-n", n = n.to_string()),
    }
}

/// An account the automatic logon combo offers, by its full and user names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoUser {
    pub login: String,
    shown: Named,
}

impl AutoUser {
    pub fn new(login: String, full_name: &str) -> AutoUser {
        let shown = person::named(full_name, &login);
        AutoUser { login, shown }
    }
}

/// The automatic logon combo's rows: `users`, then the one `c` names when they lack it, by its
/// user name.
fn autologin_rows(c: &MachineConfig, users: &[AutoUser]) -> Vec<String> {
    let mut rows = vec![nobody()];
    rows.extend(users.iter().map(|u| u.shown.text.clone()));
    if let Some(u) = &c.login.autologin_user
        && !users.iter().any(|a| a.login == *u)
    {
        rows.push(u.clone());
    }
    rows
}

/// The end disconnected sessions rows, with a row for a time `c` holds that they lack.
fn end_rows(c: &MachineConfig) -> Vec<(Option<u32>, String)> {
    let mut rows: Vec<(Option<u32>, String)> = END_AFTER.iter().map(|&(m, l)| (m, l())).collect();
    let min = c.remote.end_disconnected_after_min;
    if !rows.iter().any(|r| r.0 == min)
        && let Some(n) = min
    {
        rows.push((min, tr!("pages-login-minutes-n", n = n.to_string())));
    }
    rows
}

fn set_updown(page: &mut Form, id: &str, v: u32) {
    if let Some(Control::UpDown(u)) = page.item_mut(id).map(|i| &mut i.control) {
        u.set(v as i32);
    }
}

/// Put `c` on the page, offering `users` for automatic logon and `picture` as a background;
/// `prints` are the Remote Desktop front's certificate's, `None` while it is not running.
pub fn show_login(
    page: &mut Form,
    c: &MachineConfig,
    users: &[AutoUser],
    prints: Option<&Prints>,
    picture: Picture<'_>,
) {
    let interface = INTERFACES
        .iter()
        .position(|i| i.0 == c.login.interface)
        .unwrap_or(INTERFACES.len() - 1);
    page.set_combo(LOGIN_INTERFACE, interface);
    page.set_check(LOGIN_ANIMATION, c.login.animation);
    let schemes = scheme_rows(c);
    let scheme = (schemes.iter())
        .position(|r| r.0 == c.login.color_scheme)
        .unwrap_or(0);
    let labels: Vec<String> = schemes.into_iter().map(|r| r.1).collect();
    page.set_combo_rows(LOGIN_SCHEME, &labels, scheme, DROP_ROWS);
    let rows = autologin_rows(c, users);
    let picked_user = match &c.login.autologin_user {
        Some(u) => (users.iter().position(|a| a.login == *u)).map_or(rows.len() - 1, |i| i + 1),
        None => 0,
    };
    page.set_combo_rows(LOGIN_AUTOLOGIN, &rows, picked_user, DROP_ROWS);
    if let Some(Control::Combo(c)) = page.item_mut(LOGIN_AUTOLOGIN).map(|i| &mut i.control) {
        for (row, user) in c.items.iter_mut().skip(1).zip(users) {
            row.keep = user.shown.keep;
        }
    }
    let backgrounds = background_rows(c, picture);
    let shown = (backgrounds.iter())
        .position(|r| r.0 == c.login.background)
        .unwrap_or(0);
    let labels: Vec<String> = backgrounds.into_iter().map(|r| r.1).collect();
    page.set_combo_rows(LOGIN_BACKGROUND, &labels, shown, DROP_ROWS);
    page.set_text(LOGIN_SCREENS, &screens_note(c));
    page.set_enabled(LOGIN_RESET_DISPLAYS, !c.outputs.is_empty());
    let r = &c.remote;
    page.set_check(LOGIN_REMOTE, r.enabled);
    set_updown(page, LOGIN_PORT, r.port.into());
    // The only group User Accounts puts an account in.
    let note = match r.group == MachineConfig::default().remote.group {
        true => tr!("pages-login-group-accounts"),
        false => tr!("pages-login-group-note", group = r.group.to_string()),
    };
    page.set_lines(LOGIN_GROUP_NOTE, &[note]);
    set_updown(page, LOGIN_SESSIONS, r.max_sessions);
    let ends = end_rows(c);
    let end = ends
        .iter()
        .position(|e| e.0 == r.end_disconnected_after_min)
        .unwrap_or(0);
    let labels: Vec<String> = ends.into_iter().map(|e| e.1).collect();
    page.set_combo_rows(LOGIN_END_AFTER, &labels, end, DROP_ROWS);
    let prints = prints.cloned().unwrap_or_else(Prints::not_running);
    show_print(page, LOGIN_PRINT, LOGIN_FINGERPRINT, &prints);
    follow_login(page, c.login.show_users);
}

/// Grey the remote login controls unless the box is ticked, and Show users, unticked, while the
/// Classic login screen (always a typed name) is picked; else it shows the saved `show_users`.
pub fn follow_login(page: &mut Form, show_users: bool) {
    let classic = page
        .combo_selected(LOGIN_INTERFACE)
        .and_then(|row| INTERFACES.get(row))
        .is_some_and(|i| i.0 == Some(Interface::Classic));
    page.set_enabled(LOGIN_SHOW_USERS, !classic);
    page.set_check(LOGIN_SHOW_USERS, show_users && !classic);
    let on = page.checked(LOGIN_REMOTE) == Some(true);
    for id in REMOTE_CONTROLS {
        page.set_enabled(id, on);
    }
    if let Some(it) = page.item_mut(LOGIN_GROUP_NOTE) {
        let blank = Item::new(LOGIN_GROUP_NOTE, it.rect, Control::Blank);
        *it = std::mem::replace(it, blank).enabled(on);
    }
}

/// The note over the page while `manager`, another display manager than Reprise's login, shows
/// the login screen; none while Reprise's does.
pub fn show_other_manager(page: &mut Form, manager: Option<&str>) {
    match manager {
        Some(m) => page.set_note(
            LOGIN_OTHER_MANAGER,
            tr!("pages-login-other-manager", manager = m),
            Some(tr!("pages-login-other-manager-short", manager = m)),
        ),
        None => page.set_lines(LOGIN_OTHER_MANAGER, &[]),
    }
}

/// Read the background combo back into `c`, which the page shows with `picture`.
pub fn read_login_background(page: &Form, c: &mut MachineConfig, picture: Picture<'_>) {
    let rows = background_rows(c, picture);
    if let Some(row) = page.combo_selected(LOGIN_BACKGROUND)
        && let Some((b, _)) = rows.into_iter().nth(row)
    {
        c.login.background = b;
    }
}

/// Read control `id` back into `c`, which the page shows; false when `id` is none of the page's
/// settings. `users` are those it offers for automatic logon. Only the control that moved is read, so a value no row stands for is kept, except a
/// colour scheme the newly picked interface lacks, which goes back to the default.
pub fn read_login(page: &Form, id: &str, c: &mut MachineConfig, users: &[AutoUser]) -> bool {
    let combo = |id| match page.item(id).map(|i| &i.control) {
        Some(Control::Combo(c)) => Some((c.selected, c.items.get(c.selected)?.text.clone())),
        _ => None,
    };
    let updown = |id| match page.item(id).map(|i| &i.control) {
        Some(Control::UpDown(u)) => Some(u.value()),
        _ => None,
    };
    match id {
        LOGIN_INTERFACE => {
            if let Some((row, _)) = combo(id)
                && let Some(i) = INTERFACES.get(row)
            {
                c.login.interface = i.0;
                let offered = offered_schemes(c);
                if !offered.iter().any(|r| r.0 == c.login.color_scheme) {
                    c.login.color_scheme = None;
                }
            }
        }
        LOGIN_SHOW_USERS => c.login.show_users = page.checked(id) == Some(true),
        LOGIN_ANIMATION => c.login.animation = page.checked(id) == Some(true),
        LOGIN_SCHEME => {
            if let Some((row, _)) = combo(id)
                && let Some((name, _)) = scheme_rows(c).into_iter().nth(row)
            {
                c.login.color_scheme = name;
            }
        }
        LOGIN_AUTOLOGIN => {
            if let Some((row, text)) = combo(id) {
                // The row of an account that is not among `users` is its user name.
                let login = (users.iter().find(|a| a.shown.text == text)).map(|a| a.login.clone());
                c.login.autologin_user = (row > 0).then(|| login.unwrap_or(text));
            }
        }
        LOGIN_REMOTE => c.remote.enabled = page.checked(id) == Some(true),
        LOGIN_PORT => {
            if let Some(port) = updown(id).and_then(|v| u16::try_from(v).ok()) {
                c.remote.port = port;
            }
        }
        LOGIN_SESSIONS => {
            if let Some(n) = updown(id).and_then(|v| u32::try_from(v).ok()) {
                c.remote.max_sessions = n;
            }
        }
        LOGIN_END_AFTER => {
            if let Some((row, text)) = combo(id) {
                let minutes = match END_AFTER.get(row) {
                    Some(e) => Ok(e.0),
                    None => text
                        .trim_end_matches(&tr!("pages-login-minutes"))
                        .parse()
                        .map(Some),
                };
                if let Ok(m) = minutes {
                    c.remote.end_disconnected_after_min = m;
                }
            }
        }
        _ => return false,
    }
    true
}
