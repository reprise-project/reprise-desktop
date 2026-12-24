//! The login screen's model, hit and access. Each interface's `logon` module lays it out and
//! paints it; `interfaces::logon` picks the one in force.

use crate::access::accesskit::{Live, NodeId, Role};
use crate::access::{self as ax, ROOT, Tree};
use crate::interface::Interface;
use crate::media::{NowPlaying, Transport};
use crate::person::{self, Named};
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, access_key, split_mnemonic};
use crate::textedit::{EditKey, Limit, TextEdit};

pub mod media;
mod motion;
pub use motion::{Change, Motion, Moves, Plan, Slice, Was, Window};

/// The login screen's strings, one accessor per Fluent id.
pub mod text {
    pub fn title() -> String {
        tr!("logon-title")
    }
    pub fn user_name() -> String {
        tr!("logon-user-name")
    }
    pub fn password() -> String {
        tr!("logon-password")
    }
    pub fn ok() -> String {
        tr!("ok")
    }
    pub fn cancel() -> String {
        tr!("cancel")
    }
    pub fn shut_down() -> String {
        tr!("logon-shut-down")
    }
    pub fn begin() -> String {
        tr!("logon-begin")
    }
    pub fn turn_off() -> String {
        tr!("logon-turn-off")
    }
    pub fn switch_user() -> String {
        tr!("powerpanel-switch-user")
    }
    pub fn other_user() -> String {
        tr!("logon-other-user")
    }
    pub fn logged_on() -> String {
        tr!("logon-logged-on")
    }
    pub fn password_cue() -> String {
        tr!("logon-password-cue")
    }
    pub fn incorrect() -> String {
        tr!("logon-incorrect")
    }
    pub fn caps_lock() -> String {
        tr!("logon-caps-lock")
    }
    pub fn now_playing() -> String {
        tr!("logon-now-playing")
    }
    pub fn power_refused() -> String {
        tr!("logon-power-refused")
    }
    pub fn power_failed() -> String {
        tr!("logon-power-failed")
    }
    pub fn failed() -> String {
        tr!("logon-failed")
    }
    pub fn backoff() -> String {
        tr!("logon-backoff")
    }
    pub fn checking() -> String {
        tr!("logon-checking")
    }
    pub fn session_ended_early() -> String {
        tr!("logon-session-ended-early")
    }
    pub fn restart() -> String {
        tr!("powerpanel-restart")
    }
    pub fn power_off() -> String {
        tr!("logon-power-off")
    }
    pub fn verifying() -> String {
        tr!("logon-verifying")
    }
    pub fn welcome() -> String {
        tr!("logon-welcome")
    }
    pub fn power_options() -> String {
        tr!("logon-power-options")
    }
    pub fn user_name_cue() -> String {
        tr!("logon-user-name-cue")
    }
    pub fn admin_shut_down() -> String {
        tr!("logon-admin-shut-down")
    }
    pub fn admin_restart() -> String {
        tr!("logon-admin-restart")
    }
    pub fn shutting_down() -> String {
        tr!("logon-shutting-down")
    }
    pub fn restarting() -> String {
        tr!("logon-restarting")
    }
    pub fn remote() -> String {
        tr!("logon-remote")
    }
    pub fn locked() -> String {
        tr!("logon-locked")
    }
    pub fn unlock_title() -> String {
        tr!("logon-unlock-title")
    }
    pub fn ease_of_access() -> String {
        tr!("logon-ease-of-access")
    }
    pub fn locked_heading() -> String {
        tr!("logon-locked-heading")
    }
    pub fn remote_in_use(since: &super::RemoteSince) -> String {
        let today = if since.date.is_none() { "yes" } else { "no" };
        let date = since.date.as_deref().unwrap_or_default();
        let Some(address) = since.clients.first() else {
            return tr!(
                "logon-remote-in-use",
                today = today,
                date = date,
                time = since.time.as_str()
            );
        };
        tr!(
            "logon-remote-in-use-from",
            address = address.as_str(),
            others = since.clients.len() - 1,
            today = today,
            date = date,
            time = since.time.as_str()
        )
    }
    pub fn unlock_begin() -> String {
        tr!("logon-unlock-begin")
    }
    pub fn stand_by() -> String {
        tr!("powerpanel-stand-by")
    }
    pub fn turn_off_row() -> String {
        tr!("powerpanel-turn-off")
    }
    pub fn unlock_to_power() -> String {
        tr!("logon-unlock-to-power")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogonUser {
    pub name: String,
    pub real_name: String,
    pub picture: Option<Canvas>,
    pub note: Option<UserNote>,
    /// The stock picture Blue shows without `picture`, an index into `art::userpic::ALL`.
    pub stock: usize,
}

impl LogonUser {
    /// What a tile is called: the real name, else the login name.
    pub fn shown(&self) -> &str {
        if self.real_name.is_empty() {
            &self.name
        } else {
            &self.real_name
        }
    }

    /// Both names, for the name field of this user's lock: another may have the same full name.
    pub fn named(&self) -> Named {
        person::named(&self.real_name, &self.name)
    }
}

/// A lock's name field, which shows `name` and takes no typing.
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
    /// The line under the user's name.
    pub fn text(self) -> String {
        match self {
            UserNote::LoggedOn => text::logged_on(),
            UserNote::Remote => text::remote(),
            UserNote::Locked => text::locked(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    PowerOff,
    Reboot,
}

/// What the name and password are asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    #[default]
    Login,
    /// An administrator's, to turn the computer off or restart it while others are logged on.
    Admin(PowerAction),
    /// The one user's password, to unlock their session; Switch User is offered when
    /// `switch_user`, the power button and menu when `power`.
    Unlock { switch_user: bool, power: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// User name and password fields.
    Typed,
    /// The users to pick from.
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
    OtherUser,
    SwitchUser,
    Power,
    PowerMenu,
    Layout,
    MessageOk,
    /// The login screen's Ease of Access button, while its host offers it.
    EaseOfAccess,
    /// A button of the lock's now-playing strip.
    Media(Transport),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogonAction {
    /// Log `user` on with the password field's text, or answer the waiting prompt with it.
    Submit {
        user: String,
    },
    /// Drop the conversation in progress, if there is one.
    Cancel,
    Power,
    PowerMenu,
    NextLayout,
    /// Leave the lock for the login screen; the session stays locked.
    SwitchUser,
    /// Press the lock's player's button: the host calls its Previous, PlayPause or Next.
    Media(Transport),
    /// The host asks whether to switch High Contrast.
    EaseOfAccess,
}

/// A question the login conversation asks after the password; `echo` shows the answer as typed.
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
    /// Alt with a letter (lowercase): moves to the field whose label carries it as its access
    /// key, never types.
    Access(char),
    /// Alt alone.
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

/// How many tiles a screen shows at once unless the host says otherwise.
pub const COLUMN: usize = 5;

/// The most a lock's field holds, in bytes: the lock's PAM conversation reads no longer line.
pub const UNLOCK_MAX: usize = 512;

/// When a remote client took the session, worded by the host in its locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSince {
    pub time: String,
    /// The date, when it was not today.
    pub date: Option<String>,
    /// The IP addresses the clients connect from, when the host knows them.
    pub clients: Vec<String>,
}

/// `name` holds the user the screen is about, typed or the tile's; on a lock, what the user is
/// called. The host reads `password.text`
/// on [`LogonAction::Submit`] and sets `caps_lock`, `layout` (the badge's short name) and `lit`.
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
    /// Standing text the message area shows while there is no message (a fingerprint reader's
    /// prompt); the host sets and clears it.
    pub hint: Option<String>,
    /// While a remote client holds the session, when it took it: a lock then says that unlocking
    /// it here disconnects the client.
    pub remote_since: Option<RemoteSince>,
    pub busy: bool,
    pub caps_lock: bool,
    pub layout: Option<String>,
    pub focus: Part,
    pub lit: Option<(Part, Interaction)>,
    /// The first tile in view.
    pub first_tile: usize,
    /// How many tiles are in view at once, for keeping the selection in view.
    pub column: usize,
    /// The screen lies over a picture: Classic leaves the space around its dialog clear, Blue dims
    /// its field.
    pub over_picture: bool,
    /// The host offers the Ease of Access button; a lock never shows it.
    pub ease_of_access: bool,
    /// The labels underline their access keys: Alt, alone or held with a key, brings the
    /// underlines out for the screen's life.
    pub underlined: bool,
    /// The busy ring's step, which the host advances while the screen is busy.
    pub spin: u32,
    /// The lock's player, which the now-playing strip shows; set through [`Logon::set_media`].
    pub media: Option<NowPlaying>,
    /// The host's say in whether changes are noted in `motion`.
    pub moves: Moves,
    /// The last change the host has not taken yet.
    pub motion: Option<Motion>,
    /// The password was right and the session is starting.
    starting: bool,
    /// The screen [`Screen::Message`]'s OK goes back to.
    back: Screen,
    /// An administrator's power request succeeded and the computer is going down.
    going_down: bool,
    /// Where the tiles' focus goes when the administrator's form is left.
    admin_from: Part,
    /// Failed attempts so far; each gives the reader's message node a new id.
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
            back: Screen::Typed,
            going_down: false,
            admin_from: Part::Tile(0),
            failures: 0,
        };
        m.focus = m.home();
        if let Part::Tile(i) = m.focus {
            m.scroll_to(i);
        }
        m
    }

    /// The lock screen for `user`'s session: only their password, the name fixed, their tile
    /// noted Locked, and no other user listed.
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

    /// The user of the lock is called `real_name` from now on. True when that changes the screen.
    pub fn rename(&mut self, real_name: &str) -> bool {
        if !self.unlocking() || self.users[0].real_name == real_name {
            return false;
        }
        self.users[0].real_name = real_name.into();
        self.name = fixed_name(self.users[0].named().text);
        true
    }

    /// `self` as it draws, the password's text never copied: a secret one masked, an echoed answer
    /// left empty. A host keeps one to tell later what a change touched ([`Logon::touched_since`]).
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

    /// What changed since `was`, a [`Logon::drawn`]; None when anything but the fields, the notes
    /// and the badge did. An echoed answer counts as touched, as `was` holds none.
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

    /// The lock's player now, or none; a login screen never shows one. A button the focus or the
    /// pointer was on that goes or greys gives the focus back to the password.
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

    /// False for a media button the player can't press now, or with no player.
    fn media_live(&self, part: Part) -> bool {
        match (part, &self.media) {
            (Part::Media(t), Some(np)) => np.can(t),
            (Part::Media(_), None) => false,
            _ => true,
        }
    }

    /// Whether the screen shows Switch User: the lock's when its host offers it, the login
    /// screen's when it lists users.
    pub fn offers_switch_user(&self) -> bool {
        match self.purpose {
            Purpose::Unlock { switch_user, .. } => switch_user,
            _ => !self.users.is_empty(),
        }
    }

    /// Whether the screen shows the Ease of Access button: a login screen whose host offers it.
    pub fn offers_ease_of_access(&self) -> bool {
        self.ease_of_access && !self.unlocking()
    }

    /// Whether the screen shows the power button and menu: always, except on a lock whose host
    /// has no power to offer.
    pub fn offers_power(&self) -> bool {
        !matches!(self.purpose, Purpose::Unlock { power: false, .. })
    }

    /// The dialog's title, where the screen has one.
    pub fn title(&self) -> String {
        match self.purpose {
            Purpose::Unlock { .. } => text::unlock_title(),
            _ => text::title(),
        }
    }

    /// The user a submit logs on: the lock's own, else the name shown, trimmed, unless it is empty
    /// or the screen only lists the users.
    pub fn user(&self) -> Option<String> {
        let name = match self.unlocking() {
            true => self.users[0].name.as_str(),
            false => self.name.text().trim(),
        };
        (self.screen != Screen::Tiles && !name.is_empty()).then(|| name.to_owned())
    }

    /// The tile `name` belongs to, if any.
    fn selected(&self) -> Option<usize> {
        if self.unlocking() {
            return Some(0);
        }
        self.users.iter().position(|u| u.name == self.name.text())
    }

    /// Where the focus starts on the current screen.
    fn home(&self) -> Part {
        match self.screen {
            Screen::Typed if self.name.text().is_empty() => Part::Name,
            Screen::Typed | Screen::Tile(_) => Part::Password,
            Screen::Tiles => Part::Tile(self.selected().unwrap_or(0)),
            Screen::Message => Part::MessageOk,
        }
    }

    /// The parts Tab visits on the current screen, in reading order.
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
            (Interface::Blue, _) if unlocking => [Password, Submit]
                .into_iter()
                .chain(badge)
                .chain([Power])
                .chain(switch)
                .collect(),
            (Interface::Classic, _) => [Name, Password]
                .into_iter()
                .chain(badge)
                .chain(ease)
                .chain([Submit, Cancel, Power])
                .collect(),
            (Interface::Blue, Screen::Tiles) => tiles.chain([Power]).chain(ease).collect(),
            (Interface::Blue, Screen::Tile(_)) => [Password, Submit]
                .into_iter()
                .chain(badge)
                .chain([Power])
                .chain(ease)
                .collect(),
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
            stops.extend(
                (Transport::ALL.into_iter())
                    .filter(|&t| np.can(t))
                    .map(Media),
            );
        }
        stops
    }

    /// While busy only Tab, and Enter or Space on a focused Power or media button, do anything.
    /// Space presses a focused button; on the lock, other typing types into the password.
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
                _ => None,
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
                // Classic keeps OK's default ring while the badge has focus, so Enter presses OK.
                Part::Layout if self.interface == Interface::Classic => self.press(Part::Submit),
                part => self.press(part),
            },
            LogonKey::Escape => self.escape(),
            LogonKey::Tab { back } => self.tab(back),
            LogonKey::Up => self.step(false),
            LogonKey::Down => self.step(true),
        }
    }

    /// The field whose shown label underlines `key`: Classic's and Blue's typed screen label
    /// User name and Password, unless a prompt stands in for Password's.
    fn labelled(&self, key: char) -> Option<Part> {
        if self.screen != Screen::Typed || self.interface == Interface::Glass {
            return None;
        }
        let stops = self.stops();
        let password = self
            .prompt
            .is_none()
            .then(|| (Part::Password, text::password()));
        [(Part::Name, text::user_name())]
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

    /// A click on `part`: a field takes the focus, anything else is pressed. While busy only
    /// Power and the media buttons answer.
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
            Part::OtherUser => self.open(Screen::Typed),
            Part::SwitchUser if !self.offers_switch_user() => None,
            Part::SwitchUser if self.unlocking() => Some(LogonAction::SwitchUser),
            Part::SwitchUser => self.leave_admin().or_else(|| self.open(Screen::Tiles)),
            Part::Power => Some(LogonAction::Power),
            Part::PowerMenu => Some(LogonAction::PowerMenu),
            Part::Layout => Some(LogonAction::NextLayout),
            Part::EaseOfAccess if !self.offers_ease_of_access() => None,
            Part::EaseOfAccess => Some(LogonAction::EaseOfAccess),
            Part::Media(t) => (self.media.as_ref())
                .filter(|np| np.can(t))
                .map(|_| LogonAction::Media(t)),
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

    /// The administrator's form for `action`, empty, in place of whatever the screen showed. The
    /// host has dropped any login in progress.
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
        self.going_down = false;
        self.busy = false;
        self.forget();
        self.name = TextEdit::new("", false);
        self.screen = Screen::Typed;
        self.back = Screen::Typed;
        self.focus = Part::Name;
    }

    /// Back from the administrator's form to the screen a login starts on, the tiles' focus where
    /// it was, with a [`LogonAction::Cancel`] for the conversation; None on a login's form.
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

    /// The administrator's power request succeeded: the form stays busy until the computer is
    /// down.
    pub fn going_down(&mut self) {
        self.note(Change::Status);
        self.wipe_password();
        self.going_down = true;
        self.busy = true;
    }

    /// The administrator's form's heading, shown where a message goes when there is none. Classic's
    /// lock says it is locked there, having no tile to carry the note. A lock whose session a remote
    /// client holds says so instead, in every look.
    pub fn heading(&self) -> Option<String> {
        if let Some(notice) = self.remote_notice() {
            return Some(notice);
        }
        match self.purpose {
            Purpose::Login => None,
            Purpose::Unlock { .. } if self.interface == Interface::Classic => {
                Some(text::locked_heading())
            }
            Purpose::Unlock { .. } => None,
            Purpose::Admin(PowerAction::PowerOff) => Some(text::admin_shut_down()),
            Purpose::Admin(PowerAction::Reboot) => Some(text::admin_restart()),
        }
    }

    /// A lock's notice while a remote client holds the session, standing in for its heading.
    pub fn remote_notice(&self) -> Option<String> {
        match (self.purpose, &self.remote_since) {
            (Purpose::Unlock { .. }, Some(since)) => Some(text::remote_in_use(since)),
            _ => None,
        }
    }

    /// The texts every look keeps room for whole, the Caps Lock notice above them: a remote
    /// client's notice, and what the conversation says beside its question.
    pub fn whole_texts(&self) -> impl Iterator<Item = String> {
        let beside = self.message.clone().filter(|_| self.prompt.is_some());
        self.remote_notice().into_iter().chain(beside)
    }

    /// Whether the message area shows one of [`Logon::whole_texts`].
    pub fn shows_whole_text(&self) -> bool {
        (self.said()).is_some_and(|said| self.whole_texts().any(|t| t == said))
    }

    /// What the screen says while busy.
    pub fn busy_text(&self) -> String {
        match self.purpose {
            Purpose::Admin(PowerAction::PowerOff) if self.going_down => text::shutting_down(),
            Purpose::Admin(PowerAction::Reboot) if self.going_down => text::restarting(),
            _ if self.starting => text::welcome(),
            _ => text::verifying(),
        }
    }

    /// The message area's text: the busy text, else [`Logon::standing`].
    pub fn said(&self) -> Option<String> {
        if self.busy {
            return Some(self.busy_text());
        }
        self.standing()
    }

    /// The message, else the hint, else the heading.
    pub fn standing(&self) -> Option<String> {
        (self.message.clone())
            .or_else(|| self.hint.clone())
            .or_else(|| self.heading())
    }

    /// Switch User's screen: Blue and Glass show the users to pick from with the focus on
    /// `left`'s tile (the account that switched away), Classic and a screen listing no one an
    /// empty name, a waiting prompt cancelled. A lock, an administrator's form and a check in
    /// progress stay.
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

    /// The listed users become `users`, as accounts come and go: the shown tile, the focus and
    /// Glass's way back from its message follow their user by name. A shown user who is gone
    /// sends the screen to the users to pick from, cancelling a waiting prompt; while a check is
    /// in flight the list stays until the next one. The first user listed opens the tiles from
    /// an untouched empty name. A lock keeps its one user.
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

    /// Whether [`Logon::set_users`] takes a list of users named `names` now. It turns down any
    /// list on a lock, and one dropping the shown user while a check is in flight.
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

    /// Cancel: both fields emptied, the conversation dropped and the focus on the name. The lock
    /// keeps its name and empties only the password.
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

    /// Go to `screen` with an empty password and no prompt or message. A tile shows its user;
    /// the tiles select the user shown; typed starts empty. Leaving a waiting prompt cancels it.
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

    /// The password wiped, the prompt and message gone, the name editable again unless locked.
    fn forget(&mut self) {
        self.wipe_password();
        self.prompt = None;
        self.message = None;
        self.name.set_read_only(self.unlocking());
    }

    fn wipe_password(&mut self) {
        self.password.wipe();
        if !self.password.is_secret() {
            self.password = self.fresh_password(false);
        }
    }

    /// An empty password or prompt answer field, capped at [`UNLOCK_MAX`] on a lock.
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

    /// The focus to the next or previous tile; Glass's row ends at Other user.
    fn step(&mut self, forward: bool) -> Option<LogonAction> {
        let n = self.users.len();
        let row = self.interface == Interface::Glass && self.screen == Screen::Tiles;
        let i = match self.focus {
            Part::Tile(i) => i,
            Part::OtherUser if row => n,
            _ => return None,
        };
        let last = if row { n } else { n.saturating_sub(1) };
        let j = if forward {
            (i + 1).min(last)
        } else {
            i.saturating_sub(1)
        };
        self.focus = if j == n {
            Part::OtherUser
        } else {
            Part::Tile(j)
        };
        self.scroll_to(j);
        None
    }

    fn scroll_to(&mut self, i: usize) {
        let column = self.column.max(1);
        if i < self.first_tile {
            self.first_tile = i;
        } else if i >= self.first_tile + column {
            self.first_tile = i + 1 - column;
        }
    }

    /// The conversation asks `prompt`: the password field takes its answer, emptied, and the name
    /// stays fixed until the conversation ends.
    pub fn ask(&mut self, prompt: Prompt) {
        self.note(Change::Ask);
        self.starting = false;
        self.password = self.fresh_password(prompt.echo);
        self.name.set_read_only(true);
        self.prompt = Some(prompt);
        self.busy = false;
        if self.screen == Screen::Message {
            self.screen = self.back;
        }
        self.focus = Part::Password;
    }

    /// The login failed with `text`: the password is wiped, the name stays and the focus goes home.
    /// Glass shows the text on its own screen, whose OK comes back here without it.
    pub fn fail(&mut self, text: String) {
        self.note(Change::Fail);
        self.starting = false;
        self.wipe_password();
        self.going_down = false;
        self.prompt = None;
        self.name.set_read_only(self.unlocking());
        self.busy = false;
        self.message = Some(text);
        self.failures = self.failures.wrapping_add(1);
        self.focus = self.home();
        if self.interface == Interface::Glass && self.screen != Screen::Message {
            self.back = self.screen;
            self.screen = Screen::Message;
            self.focus = Part::MessageOk;
        }
    }

    /// The conversation ended at a prompt nobody answered: the field takes a password again and
    /// nothing is said.
    pub fn reset(&mut self) {
        self.note(Change::Idle);
        self.forget();
        self.busy = false;
    }

    /// Text the conversation shows without asking anything.
    pub fn info(&mut self, text: String) {
        self.message = Some(text);
    }

    /// Busy or not; ending a check without an answer is [`Change::Idle`].
    pub fn set_busy(&mut self, busy: bool) {
        match (self.busy, busy) {
            (false, true) => self.note(Change::Busy),
            (true, false) => self.note(Change::Idle),
            _ => {}
        }
        self.busy = busy;
        self.starting &= busy;
    }

    /// What a part is called to a screen reader.
    pub fn name_of(&self, part: Part) -> String {
        match part {
            Part::Name => split_mnemonic(&text::user_name()).0,
            Part::Password => self
                .prompt
                .as_ref()
                .map_or_else(|| split_mnemonic(&text::password()).0, |p| p.text.clone()),
            Part::Submit | Part::MessageOk => text::ok(),
            Part::Cancel => text::cancel(),
            Part::Tile(i) => self
                .users
                .get(i)
                .map(|u| u.shown().to_owned())
                .unwrap_or_default(),
            Part::OtherUser => text::other_user(),
            Part::SwitchUser => text::switch_user(),
            Part::Power => match self.interface {
                Interface::Classic => text::shut_down(),
                Interface::Blue => text::turn_off(),
                Interface::Glass => text::power_off(),
            },
            Part::PowerMenu => text::power_options(),
            Part::Layout => self.layout.clone().unwrap_or_default(),
            Part::EaseOfAccess => text::ease_of_access(),
            Part::Media(t) => (self.media.as_ref())
                .map(|np| np.glyph(t).1)
                .unwrap_or_default(),
        }
    }
}

/// The Ease of Access mark's stroke, design px.
const EASE_MARK_W: f64 = 1.8;

/// The Ease of Access mark in `ink`, `radius` design px, centred on the `w` x `h` design px box
/// at device `at`: a ring with its right half filled.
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

/// Where an interface put the screen's parts, in design px within `output`. `dialog` is the
/// dialog's frame when the parts sit in one; `said` the rows the Caps Lock notice and the message
/// draw in; `media` is all the now-playing strip paints, its buttons among the parts.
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

/// The parts of the screen a change touched, from [`Logon::touched_since`]: the name and password
/// fields, the notes (the Caps Lock notice with the message or hint) and the layout badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Touched {
    pub fields: bool,
    pub said: bool,
    pub badge: bool,
}

/// Where an interface draws the notes and the badge, in design px within the output; each rect
/// holds every pixel they can change on their layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub said: Option<Rect>,
    pub badge: Option<Rect>,
}

/// What a painter draws: the whole screen, the chrome alone (what never moves: the power button,
/// the badge, the marks and Blue's backdrop), or the whole screen but one part's picture frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    All,
    Chrome,
    AllBut(Part),
}

pub fn hit(l: &LogonLayout, x: i32, y: i32) -> Option<Part> {
    l.parts
        .iter()
        .find(|(_, r)| r.contains(x, y))
        .map(|(p, _)| *p)
}

/// The screen's fields and buttons under `tree`'s root, inside a dialog node when there is one,
/// with the focus on the focused part. The message, with the Caps Lock notice on a screen with a
/// password field, is a label in a polite live region, so a reader speaks each new one. Each
/// failure adds it afresh, so a failure repeating the last one's text is spoken too.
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
            let group = tree.push(
                ROOT,
                "media",
                ax::named(Role::Group, r, &text::now_playing()),
            );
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
    let notice = (m.caps_lock && l.rect(Part::Password).is_some()).then(text::caps_lock);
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

/// `msg` wrapped to `width`, cut to `room` lines, with "..." closing the last line when text was
/// cut and on any line still too wide.
/// How many lines `msg` takes at `width` device px, wrapped as [`message_lines`] wraps it.
pub fn wrapped_rows(text: &TextRenderer, msg: &str, width: i32, px: u32) -> usize {
    crate::text::wrap(text.lang_of(msg), msg, width, px).len()
}

pub fn message_lines(
    text: &TextRenderer,
    msg: &str,
    width: i32,
    px: u32,
    room: usize,
) -> Vec<crate::text::Cut<'static>> {
    let text = text.lang_of(msg);
    let mut lines = crate::text::wrap(text, msg, width, px);
    if lines.len() > room {
        lines.truncate(room);
        if let Some(last) = lines.last_mut() {
            let last = last.text.to_mut();
            while text.measure(&format!("{last}..."), false, px) > width && last.pop().is_some() {}
            last.truncate(last.trim_end().len());
            last.push_str("...");
        }
    }
    lines
        .iter()
        .map(|l| text.ellipsize(&l.text, width, false, px).into_owned())
        .collect()
}

/// `label` cut to `width` on its words alone, with its access key's marker put back while the
/// key survives the cut, and the renderer pinned to the cut's language.
pub fn fitted_label<'r>(
    text: &'r TextRenderer,
    label: &str,
    width: i32,
    px: u32,
) -> (&'r TextRenderer, String) {
    let (words, key) = split_mnemonic(label);
    let cut = text.ellipsize(&words, width, false, px);
    let kept = match *cut.text == *words {
        true => usize::MAX,
        false => cut.text.chars().count().saturating_sub("...".len()),
    };
    let mut marked = String::with_capacity(label.len());
    for (i, ch) in cut.text.chars().enumerate() {
        if key == Some(i) && i < kept {
            marked.push('&');
        }
        if ch == '&' {
            marked.push('&');
        }
        marked.push(ch);
    }
    (text.pinned(cut.lang), marked)
}

#[cfg(test)]
pub(crate) mod tests;
