//! The login screen's model, hit and access; each interface's `logon` module lays it out and paints
//! it.

use crate::access::accesskit::{Live, NodeId, Role};
use crate::access::{self as ax, ROOT, Tree};
use crate::interface::Interface;
use crate::media::{NowPlaying, Transport};
use crate::person::{self, Named};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::selection::scroll_into_view;
use crate::text::{TextRenderer, access_key, split_mnemonic};
use crate::textedit::{EditKey, Limit, TextEdit};
use std::sync::Arc;

pub mod media;
mod motion;
pub use motion::{Change, Motion, Moves, Plan, Slice, Window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogonUser {
    pub name: String,
    pub real_name: String,
    /// The host copies and compares the model on every key.
    pub picture: Option<Arc<Canvas>>,
    pub note: Option<UserNote>,
    /// An index into `art::userpic::ALL`: what Blue shows without `picture`.
    pub stock: usize,
}

impl LogonUser {
    pub fn shown(&self) -> &str {
        if self.real_name.is_empty() { &self.name } else { &self.real_name }
    }

    /// For this user's lock: another account may have the same full name.
    pub fn named(&self) -> Named {
        person::named(&self.real_name, &self.name)
    }
}

/// A lock's name field, which takes no typing.
pub fn fixed_name(name: String) -> TextEdit {
    let mut edit = TextEdit::new(name, false);
    edit.set_read_only(true);
    edit
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserNote {
    LoggedOn,
    /// Logged on from another computer.
    Remote,
    Locked,
}

impl UserNote {
    pub fn text(self) -> String {
        match self {
            UserNote::LoggedOn => tr!("logon-logged-on"),
            UserNote::Remote => tr!("logon-remote"),
            UserNote::Locked => tr!("logon-locked"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    PowerOff,
    Reboot,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    #[default]
    Login,
    /// An administrator's name and password, to shut down or restart while others are logged on.
    Admin(PowerAction),
    /// The one user's password, to unlock their session.
    Unlock { switch_user: bool, power: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Typed,
    Tiles,
    /// One user's tile with its password field.
    Tile(usize),
    /// Glass's error screen with its OK; Classic and Blue show the text in place.
    Message,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Name,
    Password,
    Submit,
    Cancel,
    Tile(usize),
    /// A page of tiles back; laid out only while there is one, as [`Part::Later`].
    Earlier,
    Later,
    OtherUser,
    SwitchUser,
    Power,
    PowerMenu,
    Layout,
    MessageOk,
    EaseOfAccess,
    Media(Transport),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogonAction {
    /// Log `user` on with the password field's text, or answer the waiting prompt.
    Submit {
        user: String,
    },
    /// Drop the conversation in progress, if any.
    Cancel,
    Power,
    PowerMenu,
    NextLayout,
    /// Leave the lock for the login screen; the session stays locked.
    SwitchUser,
    /// The host presses the player's button.
    Media(Transport),
    /// The host asks whether to switch High Contrast.
    EaseOfAccess,
}

/// Asked after the password; `echo` shows the answer as typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub echo: bool,
}

/// `Debug` redacts typed text, which may be a password.
#[derive(Clone, PartialEq, Eq)]
pub enum LogonKey<'a> {
    Edit(EditKey),
    Text(&'a str),
    /// Alt with a lowercase letter: moves to the field with that access key, never types.
    Access(char),
    Alt,
    Enter,
    Escape,
    Tab {
        back: bool,
    },
    Up,
    Down,
}

impl std::fmt::Debug for LogonKey<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogonKey::Edit(EditKey::Insert(_)) => f.write_str("Edit(Insert(<redacted>))"),
            LogonKey::Edit(k) => f.debug_tuple("Edit").field(k).finish(),
            LogonKey::Text(_) => f.write_str("Text(<redacted>)"),
            LogonKey::Access(k) => f.debug_tuple("Access").field(k).finish(),
            LogonKey::Alt => f.write_str("Alt"),
            LogonKey::Enter => f.write_str("Enter"),
            LogonKey::Escape => f.write_str("Escape"),
            LogonKey::Tab { back } => f.debug_struct("Tab").field("back", back).finish(),
            LogonKey::Up => f.write_str("Up"),
            LogonKey::Down => f.write_str("Down"),
        }
    }
}

/// Tiles in view unless the host says otherwise.
pub const COLUMN: usize = 5;

/// Bytes: the lock's PAM conversation reads no longer line.
pub const UNLOCK_MAX: usize = 512;

/// Worded by the host in its locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSince {
    pub time: String,
    /// None when it was today.
    pub date: Option<String>,
    /// IP addresses, when the host knows them.
    pub clients: Vec<String>,
}

impl RemoteSince {
    pub fn notice(&self) -> String {
        let today = if self.date.is_none() { "yes" } else { "no" };
        let date = self.date.as_deref().unwrap_or_default();
        let time = self.time.as_str();
        let Some(address) = self.clients.first() else {
            return tr!("logon-remote-in-use", today = today, date = date, time = time);
        };
        tr!(
            "logon-remote-in-use-from",
            address = address.as_str(),
            others = self.clients.len() - 1,
            today = today,
            date = date,
            time = time
        )
    }
}

/// `name` holds the user the screen is about, typed or the tile's; on a lock, what the user is
/// called, not the login name. The host reads `password.text` on [`LogonAction::Submit`] and sets
/// `caps_lock`, `layout` (the badge's short name) and `lit`.
#[derive(Clone, Debug, PartialEq)]
pub struct Logon {
    pub interface: Interface,
    pub users: Vec<LogonUser>,
    pub purpose: Purpose,
    pub screen: Screen,
    pub name: TextEdit,
    pub password: TextEdit,
    pub prompt: Option<Prompt>,
    pub message: Option<String>,
    /// Set by the host: what the message area shows while there is no message (a fingerprint
    /// reader's prompt).
    pub hint: Option<String>,
    /// When a remote client took the session; the lock then says that unlocking disconnects it.
    pub remote_since: Option<RemoteSince>,
    pub busy: bool,
    /// `message` came in during the check, so it shows beside or in place of the busy text.
    told: bool,
    pub caps_lock: bool,
    pub layout: Option<String>,
    pub focus: Part,
    pub lit: Option<(Part, Interaction)>,
    pub first_tile: usize,
    /// How many tiles are in view at once, for keeping the selection in view.
    pub column: usize,
    /// Over a picture Classic leaves the space around its dialog clear and Blue dims its field.
    pub over_picture: bool,
    /// The host offers the button; a lock never shows it.
    pub ease_of_access: bool,
    /// Whether labels underline their access keys; the first Alt turns it on for the screen's life.
    pub underlined: bool,
    /// The busy ring's step, advanced by the host.
    pub spin: u32,
    /// Set through [`Logon::set_media`].
    pub media: Option<NowPlaying>,
    pub moves: Moves,
    /// Until the host takes it.
    pub motion: Option<Motion>,
    starting: bool,
    /// Enter was pressed on what the field took during the check.
    again: bool,
    /// Escape was pressed during the check, with nothing typed for the next try.
    leaves: bool,
    /// Where [`Screen::Message`]'s OK goes back to.
    back: Screen,
    going_down: Option<PowerAction>,
    /// The tile to focus when the administrator's form is left.
    admin_from: Part,
    /// Gives each failure's message node a new id.
    failures: u32,
}

impl Logon {
    /// With `show_users` off the screen lists no one, whatever `users` holds.
    pub fn new(
        interface: Interface,
        users: Vec<LogonUser>,
        show_users: bool,
        last_user: Option<&str>,
    ) -> Logon {
        let users = if show_users { users } else { Vec::new() };
        let listed = !users.is_empty();
        let last = last_user.and_then(|n| users.iter().position(|u| u.name == n));
        let screen = match interface {
            Interface::Blue if listed => Screen::Tiles,
            Interface::Glass if listed => Screen::Tile(last.unwrap_or(0)),
            _ => Screen::Typed,
        };
        let name = match screen {
            Screen::Tile(i) => users[i].name.clone(),
            _ => last_user.unwrap_or_default().to_owned(),
        };
        let mut m = Logon {
            interface,
            users,
            purpose: Purpose::Login,
            screen,
            name: TextEdit::new(name, false),
            password: TextEdit::secret(),
            prompt: None,
            message: None,
            hint: None,
            remote_since: None,
            busy: false,
            told: false,
            caps_lock: false,
            layout: None,
            focus: Part::Name,
            lit: None,
            first_tile: 0,
            column: COLUMN,
            over_picture: false,
            ease_of_access: false,
            underlined: false,
            spin: 0,
            media: None,
            moves: Moves::Off,
            motion: None,
            starting: false,
            again: false,
            leaves: false,
            back: Screen::Typed,
            going_down: None,
            admin_from: Part::Tile(0),
            failures: 0,
        };
        m.focus = m.home();
        if let Part::Tile(i) = m.focus {
            m.scroll_to(i);
        }
        m
    }

    pub fn locked(
        interface: Interface,
        mut user: LogonUser,
        switch_user: bool,
        power: bool,
    ) -> Logon {
        user.note = Some(UserNote::Locked);
        let mut m = Logon::new(interface, vec![user], true, None);
        m.purpose = Purpose::Unlock { switch_user, power };
        m.screen = match interface {
            Interface::Classic => Screen::Typed,
            _ => Screen::Tile(0),
        };
        m.name = fixed_name(m.users[0].named().text);
        m.password = m.fresh_password(false);
        m.focus = Part::Password;
        m
    }

    /// For a lock whose user's real name changed; true when that changes the screen.
    pub fn rename(&mut self, real_name: &str) -> bool {
        if !self.unlocking() || self.users[0].real_name == real_name {
            return false;
        }
        self.users[0].real_name = real_name.into();
        self.name = fixed_name(self.users[0].named().text);
        true
    }

    /// `self` as it draws, without the password's text: a secret one masked, an echoed answer
    /// empty. For [`Logon::touched_since`].
    pub fn drawn(&self) -> Logon {
        Logon {
            users: self.users.clone(),
            name: self.name.clone(),
            password: match self.password.is_secret() {
                true => self.password.masked(),
                false => TextEdit::default(),
            },
            prompt: self.prompt.clone(),
            message: self.message.clone(),
            hint: self.hint.clone(),
            remote_since: self.remote_since.clone(),
            layout: self.layout.clone(),
            media: self.media.clone(),
            motion: self.motion.clone(),
            ..*self
        }
    }

    /// `was` is a [`Logon::drawn`]; None when more than the fields, notes and badge changed. An
    /// echoed answer always counts as touched, as `was` holds none.
    pub fn touched_since(&self, was: &Logon) -> Option<Touched> {
        let mut now = self.drawn();
        let touched = Touched {
            fields: now.name != was.name
                || now.password != was.password
                || !self.password.is_secret(),
            said: (now.caps_lock, &now.message, &now.hint)
                != (was.caps_lock, &was.message, &was.hint),
            badge: now.layout != was.layout,
        };
        now.name = was.name.clone();
        now.password = was.password.clone();
        now.caps_lock = was.caps_lock;
        now.message = was.message.clone();
        now.hint = was.hint.clone();
        now.layout = was.layout.clone();
        now.failures = was.failures;
        (now == *was).then_some(touched)
    }

    pub fn unlocking(&self) -> bool {
        matches!(self.purpose, Purpose::Unlock { .. })
    }

    /// A login screen never shows a player. The focus leaves a button that goes or greys for the
    /// password.
    pub fn set_media(&mut self, media: Option<NowPlaying>) {
        self.media = media.filter(|_| self.unlocking()).map(|np| NowPlaying {
            title: media::clean(&np.title),
            artist: media::clean(&np.artist),
            ..np
        });
        if !self.media_live(self.focus) {
            self.focus = self.home();
        }
        if self.lit.is_some_and(|(p, _)| !self.media_live(p)) {
            self.lit = None;
        }
    }

    fn media_live(&self, part: Part) -> bool {
        match (part, &self.media) {
            (Part::Media(t), Some(np)) => np.can(t),
            (Part::Media(_), None) => false,
            _ => true,
        }
    }

    pub fn offers_switch_user(&self) -> bool {
        match self.purpose {
            Purpose::Unlock { switch_user, .. } => switch_user,
            _ => !self.users.is_empty(),
        }
    }

    pub fn offers_ease_of_access(&self) -> bool {
        self.ease_of_access && !self.unlocking()
    }

    pub fn offers_power(&self) -> bool {
        !matches!(self.purpose, Purpose::Unlock { power: false, .. })
    }

    pub fn title(&self) -> String {
        match self.purpose {
            Purpose::Unlock { .. } => tr!("logon-unlock-title"),
            _ => tr!("logon-title"),
        }
    }

    /// None when the name is empty or the screen only lists the users.
    pub fn user(&self) -> Option<String> {
        let name = match self.unlocking() {
            true => self.users[0].name.as_str(),
            false => self.name.text().trim(),
        };
        (self.screen != Screen::Tiles && !name.is_empty()).then(|| name.to_owned())
    }

    fn selected(&self) -> Option<usize> {
        if self.unlocking() {
            return Some(0);
        }
        self.users.iter().position(|u| u.name == self.name.text())
    }

    /// Where the focus starts.
    fn home(&self) -> Part {
        match self.screen {
            Screen::Typed if self.name.text().is_empty() => Part::Name,
            Screen::Typed | Screen::Tile(_) => Part::Password,
            Screen::Tiles => Part::Tile(self.selected().unwrap_or(0)),
            Screen::Message => Part::MessageOk,
        }
    }

    /// What Tab visits, in reading order.
    pub fn stops(&self) -> Vec<Part> {
        use Part::*;
        let tiles = (0..self.users.len()).map(Tile);
        let switch = self.offers_switch_user().then_some(SwitchUser);
        let badge = (self.layout.is_some()).then_some(Layout);
        let ease = self.offers_ease_of_access().then_some(EaseOfAccess);
        let unlocking = self.unlocking();
        let mut stops = match (self.interface, self.screen) {
            (_, Screen::Message) => vec![MessageOk],
            (Interface::Classic, _) if unlocking => [Password]
                .into_iter()
                .chain(badge)
                .chain(switch)
                .chain([Submit, Cancel, Power])
                .collect(),
            (Interface::Blue, _) if unlocking => {
                [Password, Submit].into_iter().chain(badge).chain([Power]).chain(switch).collect()
            }
            (Interface::Classic, _) => [Name, Password]
                .into_iter()
                .chain(badge)
                .chain(ease)
                .chain([Submit, Cancel, Power])
                .collect(),
            (Interface::Blue, Screen::Tiles) => tiles.chain([Power]).chain(ease).collect(),
            (Interface::Blue, Screen::Tile(_)) => {
                [Password, Submit].into_iter().chain(badge).chain([Power]).chain(ease).collect()
            }
            (Interface::Blue, Screen::Typed) => [Name, Password, Submit]
                .into_iter()
                .chain(badge)
                .chain([Power])
                .chain(ease)
                .collect(),
            (Interface::Glass, Screen::Tiles) => tiles
                .chain([OtherUser])
                .chain(ease)
                .chain(badge)
                .chain([Power, PowerMenu])
                .collect(),
            (Interface::Glass, Screen::Tile(_)) => [Password, Submit]
                .into_iter()
                .chain(switch)
                .chain(ease)
                .chain(badge)
                .chain([Power, PowerMenu])
                .collect(),
            (Interface::Glass, Screen::Typed) => [Name, Password, Submit]
                .into_iter()
                .chain(switch)
                .chain(ease)
                .chain(badge)
                .chain([Power, PowerMenu])
                .collect(),
        };
        if !self.offers_power() {
            stops.retain(|p| !matches!(p, Power | PowerMenu));
        }
        if let Some(np) = &self.media {
            stops.extend((Transport::ALL.into_iter()).filter(|&t| np.can(t)).map(Media));
        }
        stops
    }

    /// While busy Tab works, Enter and Space on Power and the media buttons, and typing for the next
    /// try. Space presses a focused button; on the lock, other typing goes into the password wherever
    /// the focus is.
    pub fn key(&mut self, key: LogonKey) -> Option<LogonAction> {
        if matches!(key, LogonKey::Alt | LogonKey::Access(_)) {
            self.underlined = true;
        }
        let space = matches!(key, LogonKey::Text(" ")) && self.focused_edit().is_none();
        if self.busy {
            return match key {
                LogonKey::Tab { back } => self.tab(back),
                LogonKey::Enter if matches!(self.focus, Part::Power | Part::Media(_)) => {
                    self.press(self.focus)
                }
                _ if space && matches!(self.focus, Part::Power | Part::Media(_)) => {
                    self.press(self.focus)
                }
                key => {
                    if self.typing_ahead() {
                        self.type_ahead(key);
                    }
                    None
                }
            };
        }
        if space {
            return self.press(self.focus);
        }
        match key {
            LogonKey::Edit(k) => match (self.focused_edit(), k) {
                (Some(edit), k) => {
                    edit.key(k);
                    None
                }
                (None, EditKey::Left { .. }) => self.step(false),
                (None, EditKey::Right { .. }) => self.step(true),
                (None, _) => None,
            },
            LogonKey::Text(s) => {
                if self.unlocking() && self.home() == Part::Password {
                    self.focus = Part::Password;
                }
                if let Some(edit) = self.focused_edit() {
                    edit.key(EditKey::Insert(s.to_owned()));
                }
                None
            }
            LogonKey::Access(k) => {
                if let Some(part) = self.labelled(k) {
                    self.focus = part;
                }
                None
            }
            LogonKey::Alt => None,
            LogonKey::Enter => match self.focus {
                Part::Name => {
                    self.focus = Part::Password;
                    None
                }
                // Classic keeps OK's default ring while the badge has focus.
                Part::Layout if self.interface == Interface::Classic => self.press(Part::Submit),
                part => self.press(part),
            },
            LogonKey::Escape => self.escape(),
            LogonKey::Tab { back } => self.tab(back),
            LogonKey::Up => self.step(false),
            LogonKey::Down => self.step(true),
        }
    }

    /// Whether typing during the check that runs is for the try after it.
    pub fn typing_ahead(&self) -> bool {
        self.busy
            && !(self.starting || self.going_down.is_some() || self.again)
            && (self.unlocking() || self.focus == Part::Password)
    }

    /// Into the field that [`Logon::sent`] emptied: a refusal leaves it there, any other end wipes it.
    fn type_ahead(&mut self, key: LogonKey) {
        if matches!(key, LogonKey::Text(_)) {
            self.focus = Part::Password;
        }
        match key {
            _ if self.focus != Part::Password => {}
            LogonKey::Text(s) => {
                self.password.key(EditKey::Insert(s.to_owned()));
            }
            LogonKey::Edit(k) => {
                self.password.key(k);
            }
            LogonKey::Escape => {
                self.leaves = self.password.text().is_empty();
                self.password.wipe();
            }
            LogonKey::Enter => self.again = !self.password.text().is_empty(),
            _ => {}
        }
    }

    /// Only Classic's and Blue's typed screen label the fields; a prompt stands in for Password's.
    fn labelled(&self, key: char) -> Option<Part> {
        if self.screen != Screen::Typed || self.interface == Interface::Glass {
            return None;
        }
        let stops = self.stops();
        let password = self.prompt.is_none().then(|| (Part::Password, tr!("logon-password")));
        [(Part::Name, tr!("logon-user-name"))]
            .into_iter()
            .chain(password)
            .find(|(p, label)| stops.contains(p) && access_key(label) == Some(key))
            .map(|(p, _)| p)
    }

    fn tab(&mut self, back: bool) -> Option<LogonAction> {
        let stops = self.stops();
        let n = stops.len();
        self.focus = match stops.iter().position(|&p| p == self.focus) {
            Some(at) if back => stops[(at + n - 1) % n],
            Some(at) => stops[(at + 1) % n],
            None => stops[0],
        };
        None
    }

    /// While busy only Power and the media buttons answer.
    pub fn click(&mut self, part: Part) -> Option<LogonAction> {
        if self.busy && !matches!(part, Part::Power | Part::Media(_)) {
            return None;
        }
        match part {
            Part::Name if self.unlocking() => None,
            Part::Name | Part::Password => {
                self.focus = part;
                None
            }
            _ => self.press(part),
        }
    }

    fn press(&mut self, part: Part) -> Option<LogonAction> {
        match part {
            Part::Power | Part::PowerMenu if !self.offers_power() => None,
            Part::Name => None,
            Part::Password | Part::Submit => self.submit(),
            Part::Cancel => self.leave_admin().or_else(|| self.clear()),
            Part::Tile(i) if self.screen == Screen::Tile(i) => None,
            Part::Tile(i) => self.open(Screen::Tile(i)),
            Part::Earlier | Part::Later => self.page(part == Part::Later),
            Part::OtherUser => self.open(Screen::Typed),
            Part::SwitchUser if !self.offers_switch_user() => None,
            Part::SwitchUser if self.unlocking() => Some(LogonAction::SwitchUser),
            Part::SwitchUser => self.leave_admin().or_else(|| self.open(Screen::Tiles)),
            Part::Power => Some(LogonAction::Power),
            Part::PowerMenu => Some(LogonAction::PowerMenu),
            Part::Layout => Some(LogonAction::NextLayout),
            Part::EaseOfAccess if !self.offers_ease_of_access() => None,
            Part::EaseOfAccess => Some(LogonAction::EaseOfAccess),
            Part::Media(t) => {
                (self.media.as_ref()).filter(|np| np.can(t)).map(|_| LogonAction::Media(t))
            }
            Part::MessageOk => {
                self.note(Change::MessageOk);
                self.message = None;
                self.screen = self.back;
                self.focus = self.home();
                None
            }
        }
    }

    fn submit(&mut self) -> Option<LogonAction> {
        match self.user() {
            Some(user) => Some(LogonAction::Submit { user }),
            None => {
                if self.screen == Screen::Typed {
                    self.focus = Part::Name;
                }
                None
            }
        }
    }

    fn escape(&mut self) -> Option<LogonAction> {
        match self.purpose {
            Purpose::Admin(_) => return self.leave_admin(),
            Purpose::Unlock { .. } if self.screen == Screen::Message => {
                return self.press(Part::MessageOk);
            }
            Purpose::Unlock { .. } => return self.clear(),
            Purpose::Login => {}
        }
        let listed = !self.users.is_empty();
        match (self.interface, self.screen) {
            (_, Screen::Message) => self.press(Part::MessageOk),
            (_, Screen::Tiles) => None,
            (Interface::Blue | Interface::Glass, Screen::Tile(_)) => self.open(Screen::Tiles),
            (Interface::Glass, Screen::Typed) if listed => self.open(Screen::Tiles),
            _ => self.clear(),
        }
    }

    /// The empty administrator's form for `action`; the host has already dropped any login in
    /// progress.
    pub fn admin(&mut self, action: PowerAction) {
        if !matches!(self.purpose, Purpose::Admin(_)) {
            self.admin_from = match (self.screen, self.focus) {
                (Screen::Tiles, part) | (_, part @ Part::Power) => part,
                (Screen::Tile(i), _) => Part::Tile(i),
                (Screen::Typed, _) if self.interface == Interface::Glass => Part::OtherUser,
                _ => Part::Tile(self.selected().unwrap_or(0)),
            };
        }
        self.note(Change::Admin);
        self.starting = false;
        self.purpose = Purpose::Admin(action);
        self.going_down = None;
        self.busy = false;
        self.forget();
        self.name = TextEdit::new("", false);
        self.screen = Screen::Typed;
        self.back = Screen::Typed;
        self.focus = Part::Name;
    }

    /// Back to the screen a login starts on, with the focus where it was; None on a login's form.
    fn leave_admin(&mut self) -> Option<LogonAction> {
        if !matches!(self.purpose, Purpose::Admin(_)) {
            return None;
        }
        self.purpose = Purpose::Login;
        if self.interface != Interface::Classic && !self.users.is_empty() {
            self.name = TextEdit::new("", false);
            self.open(Screen::Tiles);
            let from = self.admin_from;
            if self.stops().contains(&from) {
                self.focus = from;
                match from {
                    Part::Tile(i) => self.scroll_to(i),
                    Part::OtherUser => self.scroll_to(self.users.len()),
                    _ => {}
                }
            }
            return Some(LogonAction::Cancel);
        }
        self.clear()
    }

    /// The power request succeeded: the screen stays busy until the computer is down.
    pub fn going_down(&mut self, action: PowerAction) {
        self.note(if self.busy { Change::Status } else { Change::Busy });
        self.wipe_password();
        self.going_down = Some(action);
        self.busy = true;
        self.told = false;
    }

    /// Shown where a message goes when there is none. Only Classic's lock says it is locked there,
    /// having no tile to carry the note.
    pub fn heading(&self) -> Option<String> {
        if let Some(notice) = self.remote_notice() {
            return Some(notice);
        }
        match self.purpose {
            Purpose::Login => None,
            Purpose::Unlock { .. } if self.interface == Interface::Classic => {
                Some(tr!("logon-locked-heading"))
            }
            Purpose::Unlock { .. } => None,
            Purpose::Admin(PowerAction::PowerOff) => Some(tr!("logon-admin-shut-down")),
            Purpose::Admin(PowerAction::Reboot) => Some(tr!("logon-admin-restart")),
        }
    }

    pub fn remote_notice(&self) -> Option<String> {
        match (self.purpose, &self.remote_since) {
            (Purpose::Unlock { .. }, Some(since)) => Some(since.notice()),
            _ => None,
        }
    }

    /// The message came in during the check that still runs.
    pub fn told(&self) -> bool {
        self.busy && self.told
    }

    /// The texts every look keeps room for whole: a remote client's notice, and any message.
    pub fn whole_texts(&self) -> impl Iterator<Item = String> {
        (self.remote_notice().into_iter()).chain(self.message.clone()).chain(self.refused())
    }

    /// What went wrong, over what the administrator's form is for. None in Glass, whose message is
    /// a page of its own.
    fn refused(&self) -> Option<String> {
        let form = matches!(self.purpose, Purpose::Admin(_)) && self.interface != Interface::Glass;
        let message = self.message.as_ref().filter(|_| form)?;
        Some(format!("{message}\n{}", self.heading()?))
    }

    pub fn shows_whole_text(&self) -> bool {
        (self.said()).is_some_and(|said| self.whole_texts().any(|t| t == said))
    }

    pub fn busy_text(&self) -> String {
        match self.going_down {
            Some(PowerAction::PowerOff) => tr!("logon-shutting-down"),
            Some(PowerAction::Reboot) => tr!("logon-restarting"),
            None if self.starting => tr!("logon-welcome"),
            None => tr!("logon-verifying"),
        }
    }

    pub fn said(&self) -> Option<String> {
        if self.busy && !self.told {
            return Some(self.busy_text());
        }
        self.standing()
    }

    pub fn standing(&self) -> Option<String> {
        (self.refused())
            .or_else(|| self.message.clone())
            .or_else(|| self.hint.clone())
            .or_else(|| self.heading())
    }

    /// Switch User's screen, with the focus on `left`, the account that switched away. A lock, an
    /// administrator's form and a check in progress stay.
    pub fn pick_user(&mut self, left: Option<&str>) -> Option<LogonAction> {
        if self.busy || self.purpose != Purpose::Login {
            return None;
        }
        let listed = self.interface != Interface::Classic && !self.users.is_empty();
        let action = self.open(if listed { Screen::Tiles } else { Screen::Typed });
        let tile = left.and_then(|n| self.users.iter().position(|u| u.name == n));
        if let (Screen::Tiles, Some(i)) = (self.screen, tile) {
            self.focus = Part::Tile(i);
            self.scroll_to(i);
        }
        action
    }

    /// Tile, focus and way back follow their user by name. If the shown user is gone, the screen
    /// lists the users and a waiting prompt is cancelled; the first user listed opens the tiles
    /// from an untouched empty name.
    pub fn set_users(&mut self, users: Vec<LogonUser>) -> Option<LogonAction> {
        let names: Vec<&str> = users.iter().map(|u| u.name.as_str()).collect();
        if users == self.users || !self.takes_users(&names) {
            return None;
        }
        let moved = |i: usize| {
            let name = &self.users.get(i)?.name;
            users.iter().position(|u| u.name == *name)
        };
        let shown = |s: Screen| match s {
            Screen::Tile(i) => moved(i).map(Screen::Tile),
            s => Some(s),
        };
        let tile = |p: Part| match p {
            Part::Tile(i) => moved(i).map(Part::Tile),
            p => Some(p),
        };
        let (screen, back) = (shown(self.screen), shown(self.back));
        let gone = screen.is_none() || (self.screen == Screen::Message && back.is_none());
        let focus = tile(self.focus);
        let admin_from = tile(self.admin_from).unwrap_or(Part::Tile(0));
        let was_listed = !self.users.is_empty();
        self.users = users;
        self.admin_from = admin_from;
        if self.lit.is_some_and(|(p, _)| matches!(p, Part::Tile(_))) {
            self.lit = None;
        }
        let listed = self.interface != Interface::Classic && !self.users.is_empty();
        let untouched = self.purpose == Purpose::Login
            && self.screen == Screen::Typed
            && !self.busy
            && self.prompt.is_none()
            && self.name.text().is_empty();
        if gone || (self.screen == Screen::Tiles && !listed) || (listed && !was_listed && untouched)
        {
            return self.open(if listed { Screen::Tiles } else { Screen::Typed });
        }
        self.screen = screen.unwrap_or(self.screen);
        self.back = back.unwrap_or(Screen::Typed);
        self.focus = match (focus, self.focus) {
            (Some(p), _) => p,
            (None, Part::Tile(i)) => Part::Tile(i.min(self.users.len().saturating_sub(1))),
            (None, _) => self.home(),
        };
        if let Part::Tile(i) = self.focus {
            self.scroll_to(i);
        }
        None
    }

    /// Whether [`Logon::set_users`] takes `names` now: never on a lock, nor when it drops the shown
    /// user while a check is in flight.
    pub fn takes_users(&self, names: &[&str]) -> bool {
        if self.unlocking() {
            return false;
        }
        let stays = |s: Screen| match s {
            Screen::Tile(i) => {
                (self.users.get(i)).is_some_and(|u| names.contains(&u.name.as_str()))
            }
            _ => true,
        };
        let gone = !stays(self.screen) || (self.screen == Screen::Message && !stays(self.back));
        !(gone && self.busy)
    }

    /// Cancel: empties the fields, but a lock keeps its name.
    fn clear(&mut self) -> Option<LogonAction> {
        self.forget();
        if self.unlocking() {
            self.focus = Part::Password;
        } else {
            self.name = TextEdit::new("", false);
            self.focus = Part::Name;
        }
        Some(LogonAction::Cancel)
    }

    /// Goes to `screen` with an empty password and no message; leaving a waiting prompt cancels it.
    fn open(&mut self, screen: Screen) -> Option<LogonAction> {
        if let Some(change) = self.opening(screen) {
            self.note(change);
        }
        let waiting = self.prompt.is_some();
        self.forget();
        let selected = self.selected();
        self.screen = screen;
        match screen {
            Screen::Tile(i) => self.name = TextEdit::new(self.users[i].name.clone(), false),
            Screen::Typed => self.name = TextEdit::new("", false),
            _ => {}
        }
        self.focus = match screen {
            Screen::Tiles => Part::Tile(selected.unwrap_or(0)),
            _ => self.home(),
        };
        if let Part::Tile(i) = self.focus {
            self.scroll_to(i);
        }
        waiting.then_some(LogonAction::Cancel)
    }

    fn forget(&mut self) {
        self.wipe_password();
        self.prompt = None;
        self.message = None;
        self.name.set_read_only(self.unlocking());
    }

    fn wipe_password(&mut self) {
        self.again = false;
        self.leaves = false;
        self.password.wipe();
        if !self.password.is_secret() {
            self.password = self.fresh_password(false);
        }
    }

    fn fresh_password(&self, echo: bool) -> TextEdit {
        let mut edit = match echo {
            true => TextEdit::new("", false),
            false => TextEdit::secret(),
        };
        if self.unlocking() {
            edit.set_limit(Limit::Bytes(UNLOCK_MAX));
        }
        edit
    }

    fn focused_edit(&mut self) -> Option<&mut TextEdit> {
        match self.focus {
            Part::Name => Some(&mut self.name),
            Part::Password => Some(&mut self.password),
            _ => None,
        }
    }

    fn step(&mut self, forward: bool) -> Option<LogonAction> {
        let i = match self.focus {
            Part::Tile(i) => i,
            Part::OtherUser if self.screen == Screen::Tiles => self.users.len(),
            _ => return None,
        };
        let last = self.tiles().saturating_sub(1);
        self.focus_tile(if forward { (i + 1).min(last) } else { i.saturating_sub(1) });
        None
    }

    /// Glass's row ends at Other user.
    fn tiles(&self) -> usize {
        let row = self.interface == Interface::Glass && self.screen == Screen::Tiles;
        self.users.len() + usize::from(row)
    }

    fn focus_tile(&mut self, i: usize) {
        self.focus = if i == self.users.len() { Part::OtherUser } else { Part::Tile(i) };
        self.scroll_to(i);
    }

    /// Focuses the first tile of the page, as the tiles in view follow the focus.
    fn page(&mut self, later: bool) -> Option<LogonAction> {
        let action = match self.screen {
            Screen::Tiles => None,
            _ => self.open(Screen::Tiles),
        };
        self.first_tile = match later {
            true => (self.first_tile + self.column).min(self.tiles().saturating_sub(self.column)),
            false => self.first_tile.saturating_sub(self.column),
        };
        self.focus_tile(self.first_tile);
        action
    }

    fn scroll_to(&mut self, i: usize) {
        scroll_into_view(&mut self.first_tile, i, self.column);
    }

    /// The password field takes the answer; the name stays fixed until the conversation ends. An
    /// Escape from during the check then leaves, as one pressed now would, but not on a lock.
    pub fn ask(&mut self, prompt: Prompt) -> Option<LogonAction> {
        self.note(Change::Ask);
        self.starting = false;
        let leaves = self.leaves && self.password.text().is_empty();
        self.wipe_password();
        self.password = self.fresh_password(prompt.echo);
        self.name.set_read_only(true);
        self.prompt = Some(prompt);
        self.busy = false;
        if self.screen == Screen::Message {
            self.screen = self.back;
        }
        self.focus = Part::Password;
        (leaves && !self.unlocking()).then(|| self.escape()).flatten()
    }

    /// The name stays, and of the password what was typed during the check; Enter after it submits
    /// that. Glass shows `text` on its own screen, whose OK comes back here, unless typing goes on.
    pub fn fail(&mut self, text: String) -> Option<LogonAction> {
        self.note(Change::Fail);
        self.starting = false;
        if !self.busy {
            self.wipe_password();
        }
        self.going_down = None;
        self.prompt = None;
        self.name.set_read_only(self.unlocking());
        self.busy = false;
        self.message = Some(text);
        self.failures = self.failures.wrapping_add(1);
        self.focus = self.home();
        let typing = !self.password.text().is_empty();
        if self.interface == Interface::Glass && self.screen != Screen::Message && !typing {
            self.back = self.screen;
            self.screen = Screen::Message;
            self.focus = Part::MessageOk;
        }
        let again = std::mem::take(&mut self.again);
        again.then(|| self.submit()).flatten()
    }

    /// [`Logon::fail`] of a shutdown. It ends an administrator's form, where the next password, typed
    /// to log on, would ask for the shutdown again.
    pub fn power_failed(&mut self, text: String) -> Option<LogonAction> {
        self.leave_admin();
        self.fail(text)
    }

    /// The conversation ended at a prompt nobody answered: the field takes a password again and
    /// nothing is said.
    pub fn reset(&mut self) {
        self.note(Change::Idle);
        self.forget();
        self.busy = false;
    }

    pub fn info(&mut self, text: String) {
        self.message = Some(text);
        self.told = self.busy;
    }

    /// Ending a check without an answer is [`Change::Idle`].
    pub fn set_busy(&mut self, busy: bool) {
        match (self.busy, busy) {
            (false, true) => self.note(Change::Busy),
            (true, false) => {
                self.note(Change::Idle);
                self.wipe_password();
            }
            _ => {}
        }
        self.busy = busy;
        self.starting &= busy;
    }

    /// For a screen reader.
    pub fn name_of(&self, part: Part) -> String {
        match part {
            Part::Name => split_mnemonic(&tr!("logon-user-name")).0,
            Part::Password => self
                .prompt
                .as_ref()
                .map_or_else(|| split_mnemonic(&tr!("logon-password")).0, |p| p.text.clone()),
            Part::Submit | Part::MessageOk => tr!("ok"),
            Part::Cancel => tr!("cancel"),
            Part::Tile(i) => self.users.get(i).map(|u| u.shown().to_owned()).unwrap_or_default(),
            Part::Earlier => tr!("logon-earlier-users"),
            Part::Later => tr!("logon-later-users"),
            Part::OtherUser => tr!("logon-other-user"),
            Part::SwitchUser => tr!("powerpanel-switch-user"),
            Part::Power => power_name(self.interface),
            Part::PowerMenu => tr!("logon-power-options"),
            Part::Layout => self.layout.clone().unwrap_or_default(),
            Part::EaseOfAccess => tr!("logon-ease-of-access"),
            Part::Media(t) => (self.media.as_ref()).map(|np| np.glyph(t).1).unwrap_or_default(),
        }
    }
}

/// The words the power button says.
pub(crate) fn power_name(interface: Interface) -> String {
    match interface {
        Interface::Classic => tr!("logon-shut-down"),
        Interface::Blue => tr!("logon-turn-off"),
        Interface::Glass => tr!("logon-power-off"),
    }
}

/// Design px.
const EASE_MARK_W: f64 = 1.8;

/// A ring with its right half filled, `radius` design px, centred on the `w` x `h` design px box at
/// device `at`.
pub(crate) fn draw_ease_mark(
    c: &mut Canvas,
    at: (i32, i32),
    (w, h): (i32, i32),
    radius: f64,
    ink: crate::shape::Px,
    s: i32,
) {
    use crate::shape::{self, ellipse};
    let k = f64::from(s);
    let (cx, cy) = (f64::from(w / 2) * k, f64::from(h / 2) * k);
    let (outer, inner) = (radius * k, (radius - EASE_MARK_W) * k);
    let mark = shape::draw(w, h, s, |x, y| {
        let disc = ellipse(x, y, cx, cy, outer, outer);
        let ring = disc - ellipse(x, y, cx, cy, inner, inner);
        let half = if x + 0.5 > cx { disc } else { 0.0 };
        shape::scale(ink, ring.max(half).clamp(0.0, 1.0))
    });
    c.blit_over(at.0, at.1, &mark);
}

/// In design px within `output`. `said` is the rows the Caps Lock notice and the message draw in;
/// `media` is all the now-playing strip paints, its buttons among the parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogonLayout {
    pub output: Rect,
    pub parts: Vec<(Part, Rect)>,
    pub dialog: Option<Rect>,
    pub said: Option<Rect>,
    pub media: Option<Rect>,
}

impl LogonLayout {
    pub fn rect(&self, part: Part) -> Option<Rect> {
        self.parts.iter().find(|(p, _)| *p == part).map(|(_, r)| *r)
    }
}

/// From [`Logon::touched_since`]. `said` is the Caps Lock notice with the message or hint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub fields: bool,
    pub said: bool,
    pub badge: bool,
}

/// Where the notes and the badge draw, design px within the output: every pixel they can change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub said: Option<Rect>,
    pub badge: Option<Rect>,
}

/// `Chrome` is what never moves: the power button, the badge, the marks and Blue's backdrop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    All,
    Chrome,
    AllBut(Part),
}

pub fn hit(l: &LogonLayout, x: i32, y: i32) -> Option<Part> {
    l.parts.iter().find(|(_, r)| r.contains(x, y)).map(|(p, _)| *p)
}

/// The message is a polite live region with a new id per failure, so a reader also speaks one that
/// repeats the last.
pub fn access(m: &Logon, l: &LogonLayout, tree: &mut Tree) {
    let parent = match l.dialog {
        Some(r) => tree.push(ROOT, "dialog", ax::titled(Role::Dialog, r, &m.title())),
        None => ROOT,
    };
    let live = |p: Part| match p {
        Part::Media(_) => m.media_live(p),
        _ => !m.busy || p == Part::Power,
    };
    let strip = match (&m.media, l.media) {
        (Some(np), Some(r)) => {
            let group =
                tree.push(ROOT, "media", ax::named(Role::Group, r, &tr!("logon-now-playing")));
            let said = media::label(np);
            if !said.is_empty() {
                tree.push(group, "media text", ax::static_text(r, &said, true));
            }
            Some(group)
        }
        _ => None,
    };
    let mut focus: Option<NodeId> = None;
    for &(part, r) in &l.parts {
        let label = m.name_of(part);
        let node = match part {
            Part::Name | Part::Password => {
                let (role, value) = match part {
                    Part::Name => (Role::TextInput, m.name.text().to_string()),
                    _ if m.password.is_secret() => {
                        (Role::PasswordInput, m.password.masked().text().to_string())
                    }
                    _ => (Role::TextInput, m.password.text().to_string()),
                };
                let mut n = ax::named(role, r, &label);
                ax::focusable(&mut n, live(part));
                n.set_value(value);
                if part == Part::Name && m.name.is_read_only() {
                    n.set_read_only();
                }
                n
            }
            Part::Tile(i) => {
                let mut n = ax::titled(Role::ListItem, r, &label);
                n.set_selected(m.focus == part || m.screen == Screen::Tile(i));
                if let Some(note) = m.users.get(i).and_then(|u| u.note) {
                    n.set_description(note.text());
                }
                ax::focusable(&mut n, live(part));
                n
            }
            _ => ax::button(r, &label, live(part), part == Part::Submit),
        };
        let under = match part {
            Part::Media(_) => strip.unwrap_or(parent),
            _ => parent,
        };
        let id = tree.push(under, part, node);
        if m.focus == part {
            focus = Some(id);
        }
    }
    let notice = (m.caps_lock && l.rect(Part::Password).is_some()).then(|| tr!("caps-lock-on"));
    let message = m.standing();
    let said: Vec<String> = notice.into_iter().chain(message).collect();
    if !said.is_empty() {
        let r = l.said.or(l.dialog).unwrap_or(l.output);
        let mut n = ax::label(r, &said.join(" "), true);
        n.set_live(Live::Polite);
        tree.push(parent, ("message", m.failures), n);
    }
    if let Some(id) = focus {
        tree.set_focus(id);
    }
}

/// Wrapped as [`message_lines`] wraps it; `width` is in device px.
pub fn wrapped_rows(text: &TextRenderer, msg: &str, width: i32, px: u32) -> usize {
    crate::text::wrap(text, msg, width, px).len()
}

pub fn message_lines(
    text: &TextRenderer,
    msg: &str,
    width: i32,
    px: u32,
    room: usize,
) -> Vec<String> {
    let lines = crate::text::wrap_capped(text, msg, width, px, false, room);
    lines.iter().map(|l| text.ellipsize(l, width, false, px).into_owned()).collect()
}

/// `label` cut to `width` on its words alone; its access key's marker stays while the key survives
/// the cut.
pub fn fitted_label(text: &TextRenderer, label: &str, width: i32, px: u32) -> String {
    let (words, key) = split_mnemonic(label);
    let cut = text.ellipsize(&words, width, false, px);
    let kept = match *cut == *words {
        true => usize::MAX,
        false => cut.chars().count().saturating_sub("...".len()),
    };
    let mut marked = String::with_capacity(label.len());
    for (i, ch) in cut.chars().enumerate() {
        if key == Some(i) && i < kept {
            marked.push('&');
        }
        if ch == '&' {
            marked.push('&');
        }
        marked.push(ch);
    }
    marked
}

#[cfg(test)]
pub(crate) mod tests;
