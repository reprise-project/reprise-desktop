//! An account's Properties: a sheet with four tabs (General, Picture, Password, Fingerprints).
//! On your own account Password asks for the current password first, unless it has none. Apply
//! and OK hand the host a list of [`Op`]s for what changed; the sheet is a pure model and the
//! host loads pictures, opens the file dialog and runs the calls. Password ends with the Remote Desktop password
//! section the host hands [`Props::show_remote`], and Fingerprints shows what the host hands
//! [`Props::show_fingers`]. General ends with the check box for logging on from another computer,
//! which [`Props::show_log_on`] lights.

use std::cell::Cell;
use std::path::PathBuf;

use reprisekit::art::userpic;
use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::fingerprints::{self, Finger};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::remotepassword::{self, Action, Section};
use reprisekit::controls::userpicture::{self, BROWSE, PREVIEW, STOCK};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::TextEdit;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use zeroize::Zeroizing;

use reprise_accounts_helper::remote as helper;

use crate::acct::{Op, PasswordMode, User, only_admin};
use crate::picture::Source;
use crate::remote::LogOn;

pub const CLIENT: (i32, i32) = (398, 410);
fn tabs() -> [String; 4] {
    [
        tr!("props-tab-general"),
        tr!("props-tab-picture"),
        tr!("props-tab-password"),
        tr!("props-tab-fingerprints"),
    ]
}
pub const TAB_GENERAL: usize = 0;
pub const TAB_PICTURE: usize = 1;
pub const TAB_PASSWORD: usize = 2;
pub const TAB_FINGERS: usize = 3;

const NAME: &str = "name";
const STANDARD: &str = "standard";
const ADMIN: &str = "admin";
const KIND: &str = "kind";
const FACE: &str = "face";
const REMOTE: &str = "remote";
const REMOTE_NOTE: &str = "remote_d";
const OFF: &str = "off";
const CURRENT_L: &str = "current_l";
const CURRENT: &str = "current";
const NEW: &str = "new";
const CONFIRM: &str = "confirm";
const AT_LOGIN: &str = "at_login";

const FACE_PX: u32 = 48;
pub use userpicture::PREVIEW_PX;

/// Why the box alone is refused on an account with no password.
pub fn no_password() -> String {
    tr!("props-no-password")
}
/// Why the box alone is refused on an account that may have none until its next login.
pub fn maybe_no_password() -> String {
    tr!("props-may-have-no-password")
}

const X: i32 = 16;
const FIELD_X: i32 = 150;
const FIELD_W: i32 = 232;
const FIELD_H: i32 = 21;
/// The Remote Desktop password section's top on the Password page.
const REMOTE_Y: i32 = 184;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Apply(Vec<Op>),
    ApplyAndClose(Vec<Op>),
    /// Something typed cannot be applied; the host shows why.
    Refuse(String),
    Browse,
    /// The Remote Desktop password section asked for `Action`'s dialog.
    RemotePassword(Action),
    /// The Fingerprints page asked for an add or a delete.
    Fingers(fingerprints::Action),
    Close,
}

pub struct Props {
    pub sheet: PropSheet,
    pub user: User,
    /// Whether this is the only administrator, who cannot be made
    /// standard.
    last_admin: bool,
    /// A picture picked and not yet applied.
    picture: Option<Source>,
    /// The text size the pictures were made for.
    units: TextUnits,
    /// The Remote Desktop password section on Password; `None` hides it.
    remote: Option<Section>,
    fingers: fingerprints::Section,
    /// A change is under way: Apply and OK grey until it lands.
    busy: bool,
    /// The user is no administrator, so AccountsService asks for an administrator's password.
    standard: bool,
}

fn secret(id: &'static str, y: i32) -> Item {
    Item::new(
        id,
        Rect::new(FIELD_X, y, FIELD_W, FIELD_H),
        Control::Edit {
            edit: TextEdit::secret(),
            first: Cell::new(0),
            enabled: true,
        },
    )
}

fn general_page(user: &User, face: Canvas, last_admin: bool) -> Form {
    let gy = 168;
    let mut items = vec![
        Item::new(
            FACE,
            Rect::new(X, 40, FACE_PX as i32 + 4, FACE_PX as i32 + 4),
            Control::Picture {
                canvas: Some(face),
                frame: 2,
                sharp: None,
            },
        )
        .grows(),
        Item::label_at("login", 84, 50, 290, &user.login),
        Item::label_at(KIND, 84, 50 + LINE_H + 4, 290, &user.kind()),
        Item::new(
            "sep",
            Rect::new(X, 104, CLIENT.0 - 2 * X, 2),
            Control::Separator,
        ),
        Item::label_at("name_l", X, 122, 120, &tr!("props-full-name")),
        Item::edit(
            NAME,
            Rect::new(FIELD_X - 50, 118, FIELD_W + 50, FIELD_H),
            &user.real_name,
            true,
        ),
        Item::label_at("login_l", X, 148, 80, &tr!("props-user-name")),
        Item::label_at("login_v", FIELD_X - 50, 148, FIELD_W + 50, &user.login),
        Item::group(
            "kind_g",
            Rect::new(X, gy, CLIENT.0 - 2 * X, 98),
            &tr!("props-account-type"),
        ),
        Item::radio(STANDARD, X + 12, gy + 20, &tr!("props-standard"), "kind")
            .checked(!user.admin)
            .enabled(!last_admin),
        Item::lines_at(
            "standard_d",
            X + 30,
            gy + 38,
            320,
            &[&tr!("props-standard-desc")],
        ),
        Item::radio(ADMIN, X + 12, gy + 56, &tr!("props-admin"), "kind").checked(user.admin),
        Item::lines_at("admin_d", X + 30, gy + 74, 320, &[&tr!("props-admin-desc")]),
        Item::check(REMOTE, X, gy + 106, &tr!("props-remote"))
            .checked(user.remote == Some(true))
            .enabled(false),
        Item::lines(
            REMOTE_NOTE,
            Rect::new(X + 18, gy + 124, CLIENT.0 - 2 * X - 18, 3 * LINE_H),
            &[],
        ),
    ];
    if !user.you {
        items.push(
            Item::check(OFF, X, gy + 168, &off_label(user))
                .checked(user.off)
                .enabled(may_switch(user, last_admin)),
        );
    }
    Form::new(items)
}

/// What the box that switches `user` off says: ticked for a password that is only locked, it must
/// not tell that nobody can log on.
fn off_label(user: &User) -> String {
    match user.off && !user.expired {
        true => tr!("props-locked"),
        false => tr!("props-off"),
    }
}

/// Whether the helper switches `user` off or on.
fn may_switch(user: &User, last_admin: bool) -> bool {
    !user.you && !last_admin && helper::takes(user.uid, &user.login)
}

/// The longest group name `groupadd` takes; a longer one in the settings is cut to it.
const GROUP_CHARS: usize = 32;

/// Whether the helper changes who `user` may log on as from another computer.
fn may_log_on(user: &User, log_on: &LogOn) -> bool {
    user.remote.is_some() && log_on.settable() && helper::takes(user.uid, &user.login)
}

/// What the page says under the check box for `user`: why it greys, else what it does now.
fn log_on_note(user: &User, log_on: &LogOn) -> String {
    match log_on {
        _ if user.remote.is_none() => tr!("props-remote-unread"),
        LogOn::Missing => tr!("props-remote-missing"),
        LogOn::OtherGroup(group) => {
            let group: String = group.chars().take(GROUP_CHARS).collect();
            tr!("props-remote-other-group", group = group)
        }
        _ if !may_log_on(user, log_on) => tr!("props-remote-fixed"),
        LogOn::Stopped => tr!("props-remote-stopped"),
        LogOn::Off => remotepassword::remote_off(),
        LogOn::Ready => tr!("props-remote-session"),
    }
}

fn picture_page(face: Canvas, u: TextUnits) -> Form {
    let mut items = vec![Item::lines_at(
        "intro",
        X,
        40,
        CLIENT.0 - 2 * X,
        &tr!("props-picture-intro").lines().collect::<Vec<_>>(),
    )];
    items.extend(userpicture::items(X, 80, face, u));
    Form::new(items)
}

fn password_page(user: &User, remote: Option<&Section>) -> Form {
    let mut items = login_password(user);
    if let Some(s) = remote {
        items.extend(remotepassword::items(s, X, REMOTE_Y, CLIENT.0 - 2 * X).0);
    }
    let mut page = Form::new(items);
    follow_mode(&mut page, user);
    page
}

/// Your account without a password has no current one to type: the field greys where it
/// stands, empty and out of the focus.
fn follow_mode(page: &mut Form, user: &User) {
    let current = !(user.you && user.password_mode == PasswordMode::Empty);
    let focused = page.focus() == page.index_of(CURRENT);
    page.set_enabled(CURRENT_L, current);
    page.set_enabled(CURRENT, current);
    if !current {
        wipe(page, CURRENT);
        if focused {
            page.focus_id(NEW);
        }
    }
}

fn fingers_page(s: &fingerprints::Section) -> Form {
    Form::new(fingerprints::items(s, X, 40, CLIENT.0 - 2 * X).0)
}

fn login_password(user: &User) -> Vec<Item> {
    if user.you {
        let intro = match user.password_mode {
            PasswordMode::Empty => tr!("props-password-intro-none"),
            PasswordMode::Regular | PasswordMode::AtLogin => tr!("props-password-intro-change"),
        };
        return vec![
            Item::lines_at(
                "intro",
                X,
                40,
                CLIENT.0 - 2 * X,
                &intro.lines().collect::<Vec<_>>(),
            ),
            Item::label_at(CURRENT_L, X, 84, 130, &tr!("props-current-password")),
            secret(CURRENT, 80),
            Item::label_at("new_l", X, 114, 130, &tr!("props-new-password")),
            secret(NEW, 110),
            Item::label_at("confirm_l", X, 144, 130, &tr!("props-confirm-new-password")),
            secret(CONFIRM, 140),
        ];
    }
    let intro = match (user.off, user.expired) {
        (true, true) => tr!("props-password-intro-off"),
        (true, false) => tr!("props-password-intro-locked"),
        (false, _) => tr!("props-password-intro-other"),
    };
    vec![
        Item::lines_at(
            "intro",
            X,
            40,
            CLIENT.0 - 2 * X,
            &intro.lines().collect::<Vec<_>>(),
        ),
        Item::label_at("new_l", X, 98, 130, &tr!("props-new-password")),
        secret(NEW, 94),
        Item::label_at("confirm_l", X, 128, 130, &tr!("props-confirm-new-password")),
        secret(CONFIRM, 124),
        Item::check(AT_LOGIN, X, 160, &tr!("props-at-next-login")),
    ]
}

fn wipe(form: &mut Form, id: &str) {
    if let Some(Control::Edit { edit, .. }) = form.item_mut(id).map(|i| &mut i.control) {
        edit.wipe();
    }
}

impl Props {
    /// The sheet for `user` with text grown by `u`. `face` is its picture at [`PREVIEW_PX`]
    /// grown by `u`; `last_admin` greys Standard on the only administrator.
    pub fn new(user: User, face: Canvas, last_admin: bool, u: TextUnits) -> Props {
        let small = face_of(&face, u);
        let fingers = fingerprints::section(&fingerprints::Facts {
            reader: fingerprints::Reader::Looking,
            yours: user.you,
            busy: false,
        });
        let pages = vec![
            general_page(&user, small, last_admin),
            picture_page(face, u),
            password_page(&user, None),
            fingers_page(&fingers),
        ];
        let mut p = Props {
            sheet: PropSheet::new(&tabs().each_ref().map(String::as_str), pages, CLIENT),
            user,
            last_admin,
            picture: None,
            units: u,
            remote: None,
            fingers,
            busy: false,
            standard: false,
        };
        p.sync();
        p
    }

    /// Apply carries the administrator shield unless the user is an `admin`.
    pub fn shield_apply(&mut self, admin: bool) {
        self.standard = !admin;
        self.sync();
    }

    /// The size [`Props::browsed`] wants its preview at: [`PREVIEW_PX`] grown with the text.
    pub fn preview_px(&self) -> u32 {
        self.units.px(PREVIEW_PX)
    }

    /// The text size changed to `u`: the pictures are made again at their grown sizes, the
    /// picked one from its source, else the account's own from `face` at the px it is given.
    pub fn regrow(&mut self, u: TextUnits, face: impl FnOnce(&User, u32) -> Canvas) {
        self.units = u;
        let px = self.preview_px();
        let preview = match &self.picture {
            Some(src) => crate::picture::load(src, px),
            None => Some(face(&self.user, px)),
        };
        userpicture::regrow(&mut self.sheet.pages[TAB_PICTURE], u);
        if let Some(preview) = preview {
            self.sheet.pages[TAB_GENERAL].set_picture(FACE, face_of(&preview, u));
            self.sheet.pages[TAB_PICTURE].set_picture(PREVIEW, preview);
        }
    }

    pub fn window_title(&self) -> String {
        tr!("props-title", name = self.user.shown_name())
    }

    fn pending_name(&self) -> String {
        self.sheet.pages[TAB_GENERAL]
            .edit_text(NAME)
            .trim()
            .to_string()
    }

    fn pending_admin(&self) -> bool {
        self.sheet.pages[TAB_GENERAL]
            .checked(ADMIN)
            .unwrap_or(self.user.admin)
    }

    fn pending_remote(&self) -> Option<bool> {
        let now = self.user.remote?;
        Some(self.sheet.pages[TAB_GENERAL].checked(REMOTE).unwrap_or(now))
    }

    fn pending_off(&self) -> bool {
        let page = &self.sheet.pages[TAB_GENERAL];
        page.checked(OFF).unwrap_or(self.user.off)
    }

    fn password_typed(&self) -> bool {
        let page = &self.sheet.pages[TAB_PASSWORD];
        [CURRENT, NEW, CONFIRM]
            .iter()
            .any(|id| !page.edit_text(id).is_empty())
            || page.checked(AT_LOGIN) == Some(true)
    }

    pub fn dirty(&self) -> bool {
        self.pending_name() != self.user.real_name.trim()
            || self.pending_admin() != self.user.admin
            || self.pending_remote() != self.user.remote
            || self.pending_off() != self.user.off
            || self.picture.is_some()
            || self.password_typed()
    }

    /// Apply and OK follow the change and the busy state. Apply is shielded for a Standard
    /// account on another account's sheet, and on their own while the account type or the remote
    /// log on changes: the rest of their own sheet needs no administrator.
    fn sync(&mut self) {
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty && !self.busy);
        let administers =
            self.pending_admin() != self.user.admin || self.pending_remote() != self.user.remote;
        let shield = self.standard && (!self.user.you || administers);
        for page in &mut self.sheet.pages {
            page.set_enabled(propsheet::OK, !self.busy);
            page.set_shield(propsheet::APPLY, shield);
        }
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.sync();
    }

    /// Whether `ev` would apply a typed password, which the account's password mode decides:
    /// the host reads the mode again and hands `ev` back through [`Props::event`].
    pub fn applies_password(&self, ev: &propsheet::Event) -> bool {
        matches!(ev, propsheet::Event::Apply | propsheet::Event::Ok)
            && !self.busy
            && self.password_typed()
    }

    /// The account's password mode as it is now; the Password page turns to it, keeping what
    /// is typed.
    pub fn set_password_mode(&mut self, mode: PasswordMode) {
        if self.user.password_mode != mode {
            self.user.password_mode = mode;
            self.rebuild_password();
            self.sync();
        }
    }

    /// The account was switched off or on, or it is known to have `expired` now.
    pub fn set_off(&mut self, off: bool, expired: bool) {
        if (self.user.off, self.user.expired) != (off, expired) {
            let page = &mut self.sheet.pages[TAB_GENERAL];
            if self.user.off != off {
                page.set_check(OFF, off);
            }
            (self.user.off, self.user.expired) = (off, expired);
            page.set_text(OFF, &off_label(&self.user));
            self.rebuild_password();
            self.sync();
        }
    }

    /// Build the Password page again for the account and the Remote Desktop password section,
    /// keeping what is typed on it.
    fn rebuild_password(&mut self) {
        let mut page = password_page(&self.user, self.remote.as_ref());
        page.carry(&self.sheet.pages[TAB_PASSWORD]);
        follow_mode(&mut page, &self.user);
        for (a, lit) in self.remote.iter().flat_map(|s| &s.actions) {
            page.set_enabled(a.id(), *lit);
        }
        self.sheet.set_page(TAB_PASSWORD, page);
    }

    /// The calls for what changed, or why it cannot be applied.
    /// `picture_file` saves a picked picture for AccountsService.
    pub fn ops(
        &self,
        picture_file: impl FnOnce(&Source) -> Result<PathBuf, String>,
    ) -> Result<Vec<Op>, String> {
        let mut ops = Vec::new();
        let path = self.user.path.clone();
        let page = &self.sheet.pages[TAB_PASSWORD];
        let at_login = page.checked(AT_LOGIN) == Some(true);
        if self.password_typed() {
            let (new, confirm) = (page.edit_text(NEW), page.edit_text(CONFIRM));
            if self.user.you
                && self.user.password_mode != PasswordMode::Empty
                && page.edit_text(CURRENT).is_empty()
            {
                return Err(tr!("props-need-current"));
            }
            // The box alone keeps the account's password; it only has to be changed at login.
            let keeps = at_login && new.is_empty() && confirm.is_empty();
            if new.is_empty() && !keeps {
                return Err(tr!("props-need-new"));
            }
            match self.user.password_mode {
                PasswordMode::Empty if keeps => return Err(no_password()),
                PasswordMode::AtLogin if keeps => return Err(maybe_no_password()),
                _ => {}
            }
            if new != confirm {
                return Err(tr!("props-new-differ"));
            }
            if self.new_is_current() {
                return Err(tr!("props-new-same"));
            }
        }
        let name = self.pending_name();
        if name != self.user.real_name.trim() {
            if name.contains([':', ',', '\n']) {
                return Err(tr!("props-name-chars"));
            }
            ops.push(Op::RealName {
                path: path.clone(),
                name,
            });
        }
        if self.pending_admin() != self.user.admin {
            if self.last_admin && !self.pending_admin() {
                return Err(only_admin());
            }
            ops.push(Op::Admin {
                path: path.clone(),
                admin: self.pending_admin(),
            });
        }
        let login = self.user.login.clone();
        let typed = Zeroizing::new(page.edit_text(NEW).to_string());
        let new_password = (!self.user.you && !typed.is_empty()).then_some(typed);
        if self.user.off && (!self.pending_off() || new_password.is_some()) {
            ops.push(Op::SwitchOn {
                path: path.clone(),
                login: login.clone(),
                password: new_password.clone(),
            });
        }
        if let Some(src) = &self.picture {
            ops.push(Op::Picture {
                path: path.clone(),
                file: picture_file(src)?,
                you: self.user.you,
            });
        }
        if self.user.you && self.password_typed() {
            ops.push(Op::OwnPassword {
                current: Zeroizing::new(page.edit_text(CURRENT).to_string()),
                new: Zeroizing::new(page.edit_text(NEW).to_string()),
            });
        } else if let Some(password) = new_password
            && !self.user.off
        {
            ops.push(Op::Password {
                path: path.clone(),
                password,
            });
        }
        // After any new password: setting one marks it changed today.
        if at_login && !self.user.you {
            ops.push(Op::Expire {
                path: self.user.path.clone(),
            });
        }
        // Last, as it asks for a password of its own: a dismissed prompt leaves the rest made.
        if let Some(on) = self.pending_remote()
            && self.user.remote != Some(on)
        {
            ops.push(Op::RemoteLogOn {
                login: self.user.login.clone(),
                on,
            });
        }
        if !self.user.off && self.pending_off() {
            ops.push(Op::SwitchOff { path, login });
        }
        Ok(ops)
    }

    fn submit(
        &mut self,
        close: bool,
        picture_file: impl FnOnce(&Source) -> Result<PathBuf, String>,
    ) -> Outcome {
        if !self.dirty() {
            return if close {
                Outcome::Close
            } else {
                Outcome::Redraw
            };
        }
        match self.ops(picture_file) {
            Ok(ops) if close => Outcome::ApplyAndClose(ops),
            Ok(ops) => {
                self.sheet.set_apply_enabled(false);
                Outcome::Apply(ops)
            }
            Err(why) => {
                if self.new_is_current() {
                    let page = &mut self.sheet.pages[TAB_PASSWORD];
                    wipe(page, NEW);
                    wipe(page, CONFIRM);
                    page.focus_id(NEW);
                    self.sync();
                }
                Outcome::Refuse(why)
            }
        }
    }

    /// Your own new password, typed, is the current one.
    fn new_is_current(&self) -> bool {
        let page = &self.sheet.pages[TAB_PASSWORD];
        let new = page.edit_text(NEW);
        self.user.you && !new.is_empty() && new == page.edit_text(CURRENT)
    }

    pub fn event(
        &mut self,
        ev: propsheet::Event,
        picture_file: impl FnOnce(&Source) -> Result<PathBuf, String>,
    ) -> Outcome {
        match ev {
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Search
            | propsheet::Event::Row => Outcome::None,
            propsheet::Event::Redraw => Outcome::Redraw,
            propsheet::Event::Page(_, form::Event::Pressed(BROWSE)) => Outcome::Browse,
            propsheet::Event::Page(_, ref ev) if remotepassword::action(ev).is_some() => {
                remotepassword::action(ev).map_or(Outcome::None, Outcome::RemotePassword)
            }
            propsheet::Event::Page(TAB_FINGERS, ref ev) => {
                let page = &mut self.sheet.pages[TAB_FINGERS];
                if let Some(a) = fingerprints::action(ev, page, &self.fingers) {
                    return Outcome::Fingers(a);
                }
                fingerprints::follow(page, &self.fingers);
                Outcome::Redraw
            }
            propsheet::Event::Page(_, form::Event::Changed(STOCK)) => {
                if let Some(p) = userpicture::picked(&self.sheet.pages[TAB_PICTURE]) {
                    self.show_picture(Source::Stock(p), userpic::draw(p, self.preview_px()));
                }
                Outcome::Redraw
            }
            propsheet::Event::Page(..) => {
                self.sync();
                Outcome::Redraw
            }
            propsheet::Event::Apply | propsheet::Event::Ok if self.busy => Outcome::None,
            propsheet::Event::Apply => self.submit(false, picture_file),
            propsheet::Event::Ok => self.submit(true, picture_file),
            propsheet::Event::Cancel => Outcome::Close,
        }
    }

    fn show_picture(&mut self, src: Source, preview: Canvas) {
        let small = face_of(&preview, self.units);
        self.sheet.pages[TAB_PICTURE].set_picture(PREVIEW, preview);
        self.sheet.pages[TAB_GENERAL].set_picture(FACE, small);
        self.picture = Some(src);
        self.sync();
    }

    /// The account's own picture is stock picture `p`: it is picked in the Picture tab's grid.
    pub fn pick_stock(&mut self, p: Option<userpic::Picture>) {
        userpicture::select(&mut self.sheet.pages[TAB_PICTURE], p);
    }

    /// Browse... came back with a picture file, `preview` its square at
    /// [`Props::preview_px`]. The stock pick, if any, is let go.
    pub fn browsed(&mut self, path: PathBuf, preview: Canvas) {
        userpicture::select(&mut self.sheet.pages[TAB_PICTURE], None);
        self.show_picture(Source::File(path), preview);
    }

    /// The host carried the change out and read `user` back: the new
    /// baseline. The password fields empty.
    pub fn applied(&mut self, user: User) {
        let last_admin = self.last_admin;
        let shown = |u: &User| (u.password_mode, u.off, u.expired);
        let turned = shown(&user) != shown(&self.user);
        self.user = user;
        if turned {
            self.rebuild_password();
        }
        self.picture = None;
        let page = &mut self.sheet.pages[TAB_GENERAL];
        page.set_text("login", &self.user.login);
        page.set_text(KIND, &self.user.kind());
        if let Some(Control::Edit { edit, .. }) = page.item_mut(NAME).map(|i| &mut i.control) {
            edit.set_selected(self.user.real_name.clone());
        }
        page.set_enabled(STANDARD, !last_admin);
        page.set_check(REMOTE, self.user.remote == Some(true));
        page.set_check(OFF, self.user.off);
        page.set_text(OFF, &off_label(&self.user));
        page.set_enabled(OFF, may_switch(&self.user, last_admin));
        self.wipe_passwords();
        self.sync();
    }

    /// A failed Apply leaves the edits pending, but never a typed
    /// password.
    pub fn unapplied(&mut self) {
        self.wipe_passwords();
        self.sync();
    }

    fn wipe_passwords(&mut self) {
        let page = &mut self.sheet.pages[TAB_PASSWORD];
        for id in [CURRENT, NEW, CONFIRM] {
            wipe(page, id);
        }
        page.set_check(AT_LOGIN, false);
    }

    /// `last` makes this the only administrator: Standard greys, and a pick of it goes back
    /// to Administrator.
    pub fn set_last_admin(&mut self, last: bool) {
        self.last_admin = last;
        let page = &mut self.sheet.pages[TAB_GENERAL];
        page.set_enabled(STANDARD, !last);
        page.set_enabled(OFF, may_switch(&self.user, last));
        if last {
            page.set_check(OFF, false);
            page.set_check(STANDARD, false);
            page.set_check(ADMIN, true);
        }
        self.sync();
    }

    /// Show `remote` as the Password page's Remote Desktop password section, keeping what is
    /// typed on the page. True when it changed.
    pub fn show_remote(&mut self, remote: Option<Section>) -> bool {
        if self.remote == remote {
            return false;
        }
        self.remote = remote;
        self.rebuild_password();
        self.sync();
        true
    }

    /// `log_on` lights the check box for logging on from another computer, or greys it as the
    /// account stands, and says so under it.
    pub fn show_log_on(&mut self, log_on: &LogOn) {
        let lit = may_log_on(&self.user, log_on);
        let page = &mut self.sheet.pages[TAB_GENERAL];
        page.set_enabled(REMOTE, lit);
        if !lit {
            page.set_check(REMOTE, self.user.remote == Some(true));
        }
        page.set_text(REMOTE_NOTE, &log_on_note(&self.user, log_on));
        self.sync();
    }

    /// Show `s` on the Fingerprints page, keeping the row picked and the focus. True when it
    /// changed.
    pub fn show_fingers(&mut self, s: fingerprints::Section) -> bool {
        if self.fingers == s {
            return false;
        }
        let old = &self.sheet.pages[TAB_FINGERS];
        let picked = match old.item(fingerprints::LIST).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => {
                list.selected.and_then(|i| self.fingers.fingers.get(i))
            }
            _ => None,
        };
        let row = picked.and_then(|f| s.fingers.iter().position(|g| g == f));
        let focus = old.focus().and_then(|i| old.items.get(i)).map(|i| i.id);
        let mut page = fingers_page(&s);
        if let Some(Control::ListBox { list, .. }) =
            page.item_mut(fingerprints::LIST).map(|i| &mut i.control)
        {
            list.selected = row;
        }
        if let Some(id) = focus.filter(|id| page.can_focus(id)) {
            page.focus_id(id);
        }
        fingerprints::follow(&mut page, &s);
        page.carry_pointer(old);
        self.sheet.set_page(TAB_FINGERS, page);
        self.fingers = s;
        true
    }

    /// The fingers the Fingerprints page lists.
    pub fn fingers(&self) -> &[Finger] {
        &self.fingers.fingers
    }

    pub fn paste(&mut self, t: String) -> Outcome {
        let ev = self.sheet.paste(t);
        self.event(ev, |_| Err(String::new()))
    }
}

/// General's picture: `preview` at [`FACE_PX`] grown by `u`.
fn face_of(preview: &Canvas, u: TextUnits) -> Canvas {
    let px = u.px(FACE_PX);
    preview.resample_box(px, px)
}

impl Drop for Props {
    fn drop(&mut self) {
        self.wipe_passwords();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acct::User;
    use reprisekit::controls::iconlist;

    /// A picture for the sheet at [`PREVIEW_PX`].
    fn silhouette() -> Canvas {
        userpic::silhouette(PREVIEW_PX)
    }

    fn user(you: bool, admin: bool) -> User {
        User {
            path: "/u/1000".into(),
            uid: 1000,
            login: "jo".into(),
            real_name: "Jo Doe".into(),
            admin,
            icon: String::new(),
            stock: 0,
            home: "/home/jo".into(),
            you,
            logged_on: false,
            online: false,
            password_mode: PasswordMode::Regular,
            off: false,
            expired: false,
            remote: Some(false),
        }
    }

    fn type_into(p: &mut Props, tab: usize, id: &str, s: &str) {
        p.sheet.tabs.open = tab;
        let page = p.sheet.open_mut();
        page.focus_id(id);
        for ch in s.chars() {
            let ev = page.key(form::Key::Char(ch));
            assert_eq!(
                ev,
                form::Event::Changed(match id {
                    NAME => NAME,
                    CURRENT => CURRENT,
                    NEW => NEW,
                    _ => CONFIRM,
                })
            );
        }
        p.event(
            propsheet::Event::Page(tab, form::Event::Changed("x")),
            no_file,
        );
    }

    fn click_remote(p: &mut Props) {
        p.sheet.tabs.open = TAB_GENERAL;
        let page = p.sheet.open_mut();
        page.focus_id(REMOTE);
        let ev = page.key(form::Key::Space);
        assert_eq!(ev, form::Event::Changed(REMOTE));
        p.event(propsheet::Event::Page(TAB_GENERAL, ev), no_file);
    }

    fn remote_box(p: &Props) -> (bool, bool) {
        let page = &p.sheet.pages[TAB_GENERAL];
        let lit = page.can_focus(REMOTE);
        (page.checked(REMOTE).expect("a check box"), lit)
    }

    fn remote_note(p: &Props) -> String {
        match p.sheet.pages[TAB_GENERAL]
            .item(REMOTE_NOTE)
            .map(|i| &i.control)
        {
            Some(Control::Lines(lines)) => lines.concat(),
            _ => panic!("no note"),
        }
    }

    #[test]
    fn the_remote_log_on_box_shows_the_account_and_its_change_is_one_call() {
        for remote in [false, true] {
            let u = User {
                remote: Some(remote),
                ..user(false, false)
            };
            let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
            assert_eq!(remote_box(&p), (remote, false), "grey until read");
            p.show_log_on(&LogOn::Ready);
            assert_eq!(remote_box(&p), (remote, true));
            assert!(!p.dirty());
            click_remote(&mut p);
            assert!(p.dirty());
            let call = Op::RemoteLogOn {
                login: "jo".into(),
                on: !remote,
            };
            assert_eq!(p.ops(no_file), Ok(vec![call]));
            p.applied(User {
                remote: Some(!remote),
                ..user(false, false)
            });
            assert_eq!(remote_box(&p).0, !remote);
            assert!(!p.dirty());
        }
    }

    fn sheet_of(user: User, last_admin: bool) -> Props {
        Props::new(user, silhouette(), last_admin, TextUnits::default())
    }

    fn switch(on: bool) -> Op {
        let User { path, login, .. } = user(false, false);
        match on {
            false => Op::SwitchOff { path, login },
            true => Op::SwitchOn {
                path,
                login,
                password: None,
            },
        }
    }

    #[test]
    fn another_account_is_switched_off_and_on_and_never_your_own_or_the_last_administrator() {
        let off = |p: &Props| {
            let page = &p.sheet.pages[TAB_GENERAL];
            page.item(OFF).map(|_| page.can_focus(OFF))
        };
        assert_eq!(off(&sheet_of(user(true, true), false)), None);
        assert_eq!(off(&sheet_of(user(false, true), true)), Some(false));
        let mut p = sheet_of(user(false, false), false);
        assert_eq!(off(&p), Some(true));
        assert!(!p.dirty());
        p.sheet.pages[TAB_GENERAL].set_check(OFF, true);
        assert!(p.dirty());
        assert_eq!(p.ops(no_file), Ok(vec![switch(false)]));
        let mut p = sheet_of(user(false, true), false);
        p.sheet.pages[TAB_GENERAL].set_check(OFF, true);
        assert!(p.dirty());
        p.set_last_admin(true);
        assert!(!p.dirty(), "it became the only administrator");
        let mut p = sheet_of(
            User {
                off: true,
                ..user(false, false)
            },
            false,
        );
        p.sheet.pages[TAB_GENERAL].set_check(OFF, false);
        assert_eq!(p.ops(no_file), Ok(vec![switch(true)]));
    }

    #[test]
    fn a_new_password_for_a_switched_off_account_switches_it_on_in_the_same_call() {
        let mut p = sheet_of(
            User {
                off: true,
                expired: true,
                ..user(false, false)
            },
            false,
        );
        assert_eq!(
            intro(&p)[0],
            "This account is switched off. Setting a new password"
        );
        type_into(&mut p, TAB_PASSWORD, NEW, "new");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "new");
        let u = user(false, false);
        let one = Op::SwitchOn {
            path: u.path,
            login: u.login,
            password: Some(Zeroizing::new("new".into())),
        };
        assert_eq!(p.ops(no_file), Ok(vec![one.clone()]));
        p.sheet.pages[TAB_GENERAL].set_check(OFF, false);
        assert_eq!(p.ops(no_file), Ok(vec![one]));
        // Switched off elsewhere meanwhile: the page says so and keeps what is typed.
        let mut p = sheet_of(user(false, false), false);
        type_into(&mut p, TAB_PASSWORD, NEW, "new");
        p.set_off(true, true);
        assert_eq!(p.sheet.pages[TAB_GENERAL].checked(OFF), Some(true));
        assert_eq!(p.sheet.pages[TAB_PASSWORD].edit_text(NEW), "new");
        assert!(intro(&p)[0].contains("switched off"));
    }

    #[test]
    fn a_password_that_is_only_locked_is_not_called_switched_off() {
        let says = |p: &Props| match p.sheet.pages[TAB_GENERAL].item(OFF).map(|i| &i.control) {
            Some(Control::Check { label, checked, .. }) => (label.clone(), *checked),
            _ => panic!("the box"),
        };
        let locked = "This account's pass&word is locked (a key may still open it)";
        let off = "S&witch this account off, so that nobody can log on with it";
        let mut p = sheet_of(
            User {
                off: true,
                ..user(false, false)
            },
            false,
        );
        assert_eq!(says(&p), (locked.into(), true));
        assert_eq!(
            intro(&p)[0],
            "This account's password is locked. Setting a new one"
        );
        p.set_off(true, true);
        assert_eq!(says(&p), (off.into(), true));
        p.set_off(true, false);
        assert_eq!(says(&p), (locked.into(), true));
        p.applied(user(false, false));
        assert_eq!(says(&p), (off.into(), false));
    }

    #[test]
    fn a_failed_remote_log_on_change_stays_pending() {
        let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
        p.show_log_on(&LogOn::Ready);
        click_remote(&mut p);
        p.unapplied();
        assert_eq!((remote_box(&p).0, p.dirty()), (true, true));
    }

    #[test]
    fn the_remote_log_on_box_greys_with_a_reason_where_it_cannot_be_set() {
        let ready = {
            let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
            p.show_log_on(&LogOn::Ready);
            remote_note(&p)
        };
        for log_on in [LogOn::Missing, LogOn::OtherGroup("wheel".into())] {
            let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
            p.show_log_on(&LogOn::Ready);
            click_remote(&mut p);
            p.show_log_on(&log_on);
            assert_eq!(remote_box(&p), (false, false), "{log_on:?}");
            assert!(!p.dirty(), "{log_on:?} drops the tick");
            assert!(!remote_note(&p).is_empty() && remote_note(&p) != ready);
        }
        for log_on in [LogOn::Off, LogOn::Stopped] {
            let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
            p.show_log_on(&log_on);
            assert_eq!(remote_box(&p), (false, true), "{log_on:?}");
            assert_ne!(remote_note(&p), ready, "{log_on:?}");
        }
    }

    #[test]
    fn an_account_the_helper_refuses_shows_its_remote_log_on_and_that_it_cannot_change_here() {
        for uid in [0, 999, 60000, 60513] {
            for member in [false, true] {
                let u = User {
                    uid,
                    remote: Some(member),
                    ..user(true, true)
                };
                let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
                p.show_log_on(&LogOn::Ready);
                assert_eq!(remote_box(&p), (member, false), "uid {uid}");
                assert_eq!(
                    remote_note(&p),
                    "User Accounts can't change this for this account."
                );
            }
        }
    }

    #[test]
    fn the_remote_log_on_box_greys_when_who_may_log_on_could_not_be_read() {
        for log_on in [LogOn::Ready, LogOn::Off, LogOn::Missing] {
            let u = User {
                remote: None,
                ..user(false, false)
            };
            let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
            p.show_log_on(&log_on);
            assert_eq!(remote_box(&p), (false, false), "{log_on:?}");
            assert_eq!(
                remote_note(&p),
                "Reprise could not read who can log on from another computer."
            );
            assert!(!p.dirty());
            assert_eq!(p.ops(no_file), Ok(vec![]));
        }
    }

    #[test]
    fn letting_yourself_log_on_remotely_needs_an_administrator() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        p.shield_apply(false);
        p.show_log_on(&LogOn::Ready);
        let shield = |p: &Props| {
            let apply = p.sheet.pages[TAB_GENERAL].item(propsheet::APPLY);
            apply.expect("Apply").shield
        };
        assert!(!shield(&p));
        click_remote(&mut p);
        assert!(shield(&p));
        click_remote(&mut p);
        assert!(!shield(&p));
    }

    fn no_file(_: &Source) -> Result<PathBuf, String> {
        Ok(PathBuf::from("/run/user/1000/reprise-accounts/p.png"))
    }

    /// The tallest Remote Desktop password section for `u`: yours with a password, outside
    /// a long-named group, and another account's note.
    fn tallest_remote(u: &User) -> Option<Section> {
        use reprisekit::controls::remotepassword::{Access, Answer, Facts, Manager};
        remotepassword::section(&Facts {
            manager: Manager::Running(Answer::Has(true)),
            yours: u.you,
            access: Access::NotInGroup("remote desktop users of floor 3b".into()),
            busy: false,
        })
    }

    /// The Fingerprints page at its tallest: every finger listed, with a note.
    fn tallest_fingers(u: &User) -> fingerprints::Section {
        fingerprints::section(&fingerprints::Facts {
            reader: fingerprints::Reader::Found {
                name: "Synaptics Sensors Prometheus MIS Touch Fingerprint Reader".into(),
                fingers: Finger::ALL.to_vec(),
            },
            yours: u.you,
            busy: false,
        })
    }

    /// Every page fits its text under every interface and text size, for your account and
    /// for another one, with the Remote Desktop password section and Fingerprints at their
    /// tallest.
    #[test]
    fn every_page_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut empty = user(true, true);
            empty.password_mode = PasswordMode::Empty;
            [
                ("yours", user(true, true)),
                ("yours without a password", empty),
                ("another", user(false, false)),
                (
                    "another with a locked password",
                    User {
                        off: true,
                        ..user(false, false)
                    },
                ),
            ]
            .into_iter()
            .flat_map(|(whose, u)| {
                let log_on = match u.you {
                    true => LogOn::OtherGroup("m".repeat(40)),
                    false => LogOn::Off,
                };
                let remote = tallest_remote(&u);
                let fingers = tallest_fingers(&u);
                let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
                p.shield_apply(false);
                p.show_remote(remote);
                p.show_log_on(&log_on);
                p.show_fingers(fingers);
                let s = p.sheet.clone();
                let tabs = s
                    .tabs
                    .labels
                    .into_iter()
                    .map(move |t| format!("{whose} {t}"));
                tabs.zip(s.pages)
            })
            .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// Writes target/accounts-props-preview.png (your account's four tabs) for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_sheet() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let (w, h) = CLIENT;
        let mut out = Canvas::new(5 * w as u32, h as u32);
        let face = userpic::draw(userpic::Picture::Tree, PREVIEW_PX);
        for (i, (you, tab)) in [(true, 0), (true, 1), (true, 2), (true, 3), (false, 0)]
            .iter()
            .enumerate()
        {
            let mut p = Props::new(user(*you, true), face.clone(), false, TextUnits::ONE);
            p.show_log_on(&LogOn::Ready);
            p.sheet.tabs.open = *tab;
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(&mut c, &text, &theme.paint(), &p.sheet, false, 11);
            out.blit_canvas(i as i32 * w, 0, &c);
        }
        reprisekit::raster::write_preview(&out, "accounts-props-preview.png");
    }

    fn picture_size(p: &Props, tab: usize, id: &str) -> (u32, u32) {
        match p.sheet.pages[tab].item(id).map(|i| &i.control) {
            Some(Control::Picture {
                canvas: Some(c), ..
            }) => (c.width, c.height),
            _ => (0, 0),
        }
    }

    /// At 200% text General's picture is 96 px in a 100 px well; back at 100% it is 48 px.
    #[test]
    fn at_200_percent_generals_picture_doubles() {
        use reprisekit::theme::Theme;
        let face = userpic::draw(userpic::Picture::Tree, PREVIEW_PX);
        let mut p = Props::new(user(true, false), face, false, TextUnits::new(22, 11));
        assert_eq!(picture_size(&p, TAB_GENERAL, FACE), (96, 96));
        let page = &p.sheet.pages[TAB_GENERAL];
        page.drawn_with(&Theme::default().with_text_size(200).paint());
        assert_eq!(page.rect(FACE), Some(Rect::new(2 * X, 80, 100, 100)));
        p.regrow(TextUnits::ONE, |_, px| {
            userpic::draw(userpic::Picture::Tree, px)
        });
        assert_eq!(picture_size(&p, TAB_GENERAL, FACE), (48, 48));
    }

    /// At 200% text the Picture page's preview is 192 px in a 196 px well with Browse... 28 px
    /// under it, and the stock grid's cells double so its eight 96 px pictures fill its four
    /// columns and two rows. Back at 100% the pictures are 96 and 48 px again.
    #[test]
    fn at_200_percent_the_picture_page_grows_its_pictures() {
        use reprisekit::controls::metrics::ControlMetrics;
        use reprisekit::theme::Theme;
        let u = TextUnits::new(22, 11);
        let face = userpic::draw(userpic::Picture::Tree, u.px(PREVIEW_PX));
        let mut p = Props::new(user(true, false), face, false, u);
        let theme = Theme::default().with_text_size(200);
        let page = &p.sheet.pages[TAB_PICTURE];
        page.drawn_with(&theme.paint());
        let preview = page.rect(PREVIEW).unwrap();
        assert_eq!(preview, Rect::new(2 * 268, 160, 196, 196));
        assert_eq!(page.rect(BROWSE).unwrap().y - preview.bottom(), 28);
        let stock = page.rect(STOCK).unwrap();
        assert!(
            stock.right() + 40 <= preview.x,
            "the list clears the preview"
        );
        let Some(Control::IconList(l)) = page.item(STOCK).map(|i| &i.control) else {
            unreachable!()
        };
        let lay = iconlist::layout_grown(l.flow, stock, &ControlMetrics::CLASSIC.grown(u), u);
        assert_eq!(lay.cols, 4);
        let last = l.cell_rect(&lay, 7).unwrap();
        assert!(lay.cells.contains(last.right() - 1, last.bottom() - 1));
        assert!(
            l.icons
                .iter()
                .all(|c| c.as_ref().is_some_and(|c| c.width == 96))
        );
        assert_eq!(picture_size(&p, TAB_PICTURE, PREVIEW), (192, 192));

        p.sheet.pages[TAB_PICTURE].focus_id(STOCK);
        let ev = p.sheet.pages[TAB_PICTURE].key(form::Key::Down);
        p.event(propsheet::Event::Page(TAB_PICTURE, ev), no_file);
        assert_eq!(
            picture_size(&p, TAB_PICTURE, PREVIEW),
            (192, 192),
            "a stock pick"
        );
        assert_eq!(picture_size(&p, TAB_GENERAL, FACE), (96, 96));

        p.regrow(TextUnits::ONE, |_, px| userpic::silhouette(px));
        assert_eq!(picture_size(&p, TAB_PICTURE, PREVIEW), (96, 96));
        assert_eq!(picture_size(&p, TAB_GENERAL, FACE), (48, 48));
        let Some(Control::IconList(l)) = p.sheet.pages[TAB_PICTURE].item(STOCK).map(|i| &i.control)
        else {
            unreachable!()
        };
        assert!(
            l.icons
                .iter()
                .all(|c| c.as_ref().is_some_and(|c| c.width == 48))
        );
    }

    #[test]
    fn the_remote_desktop_section_ends_above_the_sheets_buttons() {
        for you in [true, false] {
            let u = user(you, false);
            let remote = tallest_remote(&u);
            let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
            assert!(p.show_remote(remote.clone()));
            assert!(
                !p.show_remote(remote),
                "the same section again changes nothing"
            );
            let page = &p.sheet.pages[TAB_PASSWORD];
            let bottom = page.items.iter().filter(|i| i.id.starts_with("remote_"));
            let bottom = bottom.map(|i| i.rect.bottom()).max().unwrap();
            let ok = page.item(propsheet::OK).unwrap().rect;
            assert!(bottom + 10 <= ok.y, "{you}: {bottom} against {ok:?}");
        }
    }

    #[test]
    fn a_press_on_the_remote_desktop_section_asks_for_its_dialog() {
        let u = user(true, false);
        let remote = tallest_remote(&u);
        let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
        p.show_remote(remote);
        let ev = propsheet::Event::Page(TAB_PASSWORD, form::Event::Pressed(remotepassword::REMOVE));
        assert_eq!(
            p.event(ev, no_file),
            Outcome::RemotePassword(Action::Remove)
        );
        assert!(!p.dirty(), "the section is no edit to apply");
    }

    #[test]
    fn the_fingerprints_page_ends_above_the_sheets_buttons() {
        let u = user(true, false);
        let fingers = tallest_fingers(&u);
        let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
        assert!(p.show_fingers(fingers.clone()));
        assert!(
            !p.show_fingers(fingers),
            "the same page again changes nothing"
        );
        let page = &p.sheet.pages[TAB_FINGERS];
        let ok = page.item(propsheet::OK).unwrap().rect;
        let bottom = page.items.iter().filter(|i| i.rect.y < ok.y);
        let bottom = bottom.map(|i| i.rect.bottom()).max().unwrap();
        assert!(bottom + 10 <= ok.y, "{bottom} against {ok:?}");
    }

    fn two_fingers() -> fingerprints::Section {
        fingerprints::section(&fingerprints::Facts {
            reader: fingerprints::Reader::Found {
                name: "Virtual reader".into(),
                fingers: vec![Finger::LeftThumb, Finger::RightIndex],
            },
            yours: true,
            busy: false,
        })
    }

    fn pick_row(p: &mut Props, row: usize) {
        p.sheet.tabs.open = TAB_FINGERS;
        let page = p.sheet.open_mut();
        page.focus_id(fingerprints::LIST);
        let mut ev = page.key(form::Key::Home);
        for _ in 0..row {
            ev = page.key(form::Key::Down);
        }
        p.event(propsheet::Event::Page(TAB_FINGERS, ev), no_file);
    }

    #[test]
    fn a_press_on_the_fingerprints_page_asks_for_its_action() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        p.show_fingers(two_fingers());
        let press = |p: &mut Props, id| {
            let ev = propsheet::Event::Page(TAB_FINGERS, form::Event::Pressed(id));
            p.event(ev, no_file)
        };
        assert_eq!(
            press(&mut p, fingerprints::ADD),
            Outcome::Fingers(fingerprints::Action::Add)
        );
        assert_eq!(
            press(&mut p, fingerprints::DELETE),
            Outcome::Redraw,
            "no row picked"
        );
        pick_row(&mut p, 1);
        assert_eq!(
            press(&mut p, fingerprints::DELETE),
            Outcome::Fingers(fingerprints::Action::Delete(Finger::RightIndex))
        );
        assert!(!p.dirty(), "the page is no edit to apply");
    }

    #[test]
    fn a_new_list_keeps_the_picked_finger() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        p.show_fingers(two_fingers());
        pick_row(&mut p, 1);
        let three = fingerprints::section(&fingerprints::Facts {
            reader: fingerprints::Reader::Found {
                name: "Virtual reader".into(),
                fingers: vec![Finger::LeftThumb, Finger::LeftIndex, Finger::RightIndex],
            },
            yours: true,
            busy: false,
        });
        assert!(p.show_fingers(three));
        let page = &p.sheet.pages[TAB_FINGERS];
        assert!(matches!(
            page.item(fingerprints::LIST).map(|i| &i.control),
            Some(Control::ListBox { list, .. }) if list.selected == Some(2)
        ));
        assert!(matches!(
            page.item(fingerprints::DELETE).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        ));
    }

    #[test]
    fn nothing_changed_applies_nothing() {
        let mut p = Props::new(user(true, true), silhouette(), false, TextUnits::ONE);
        assert!(!p.dirty());
        assert_eq!(p.event(propsheet::Event::Ok, no_file), Outcome::Close);
        assert_eq!(p.window_title(), "Jo Doe Properties");
    }

    #[test]
    fn a_new_name_and_type_become_their_calls() {
        let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
        type_into(&mut p, TAB_GENERAL, NAME, " Jr");
        let page = &mut p.sheet.pages[TAB_GENERAL];
        page.focus_id(ADMIN);
        let ev = page.key(form::Key::Space);
        p.event(propsheet::Event::Page(TAB_GENERAL, ev), no_file);
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Apply(vec![
                Op::RealName {
                    path: "/u/1000".into(),
                    name: "Jo Doe Jr".into()
                },
                Op::Admin {
                    path: "/u/1000".into(),
                    admin: true
                },
            ])
        );
    }

    #[test]
    fn the_only_administrator_cannot_be_made_standard() {
        let p = Props::new(user(true, true), silhouette(), true, TextUnits::ONE);
        assert!(matches!(
            p.sheet.pages[TAB_GENERAL]
                .item(STANDARD)
                .map(|i| &i.control),
            Some(Control::Radio { enabled: false, .. })
        ));
    }

    #[test]
    fn standard_picked_before_becoming_the_only_administrator_goes_back() {
        let mut p = Props::new(user(true, true), silhouette(), false, TextUnits::ONE);
        let page = &mut p.sheet.pages[TAB_GENERAL];
        page.focus_id(STANDARD);
        let ev = page.key(form::Key::Space);
        p.event(propsheet::Event::Page(TAB_GENERAL, ev), no_file);
        assert!(
            p.dirty(),
            "Standard picked while another administrator was there"
        );
        p.set_last_admin(true);
        assert_eq!(p.sheet.pages[TAB_GENERAL].checked(ADMIN), Some(true));
        assert!(!p.dirty(), "nothing is left to apply");
        assert_eq!(p.event(propsheet::Event::Ok, no_file), Outcome::Close);
    }

    #[test]
    fn the_only_administrator_is_never_demoted() {
        let mut p = Props::new(user(true, true), silhouette(), false, TextUnits::ONE);
        let page = &mut p.sheet.pages[TAB_GENERAL];
        page.set_check(ADMIN, false);
        page.set_check(STANDARD, true);
        p.last_admin = true;
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Refuse(only_admin())
        );
    }

    #[test]
    fn apply_is_shielded_for_a_standard_account_where_an_administrator_must_allow_it() {
        let shielded = |p: &Props| {
            (p.sheet.pages.iter())
                .map(|pg| pg.item(propsheet::APPLY).expect("Apply").shield)
                .collect::<Vec<_>>()
        };
        let mut other = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
        assert!(
            shielded(&other).iter().all(|on| !on),
            "no shield until asked"
        );
        other.shield_apply(false);
        assert!(
            shielded(&other).iter().all(|on| *on),
            "another account's sheet"
        );
        other.shield_apply(true);
        assert!(shielded(&other).iter().all(|on| !on), "an administrator's");

        let mut own = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        own.shield_apply(false);
        type_into(&mut own, TAB_GENERAL, NAME, " Jr");
        assert!(own.dirty());
        assert!(shielded(&own).iter().all(|on| !on), "their own name");
        let page = &mut own.sheet.pages[TAB_GENERAL];
        page.set_check(STANDARD, false);
        page.set_check(ADMIN, true);
        own.event(
            propsheet::Event::Page(TAB_GENERAL, form::Event::Changed(ADMIN)),
            no_file,
        );
        assert!(
            shielded(&own).iter().all(|on| *on),
            "their own account type"
        );
    }

    #[test]
    fn apply_and_ok_grey_while_a_change_is_under_way() {
        let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
        type_into(&mut p, TAB_GENERAL, NAME, " Jr");
        p.set_busy(true);
        let ok_lit = |p: &Props| {
            matches!(
                p.sheet.pages[TAB_GENERAL]
                    .item(propsheet::OK)
                    .map(|i| &i.control),
                Some(Control::Button { enabled: true, .. })
            )
        };
        assert!(!ok_lit(&p));
        assert_eq!(p.event(propsheet::Event::Ok, no_file), Outcome::None);
        assert_eq!(p.event(propsheet::Event::Apply, no_file), Outcome::None);
        p.set_busy(false);
        assert!(ok_lit(&p));
        assert!(matches!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Apply(_)
        ));
    }

    #[test]
    fn your_password_needs_the_current_one_and_a_match() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        type_into(&mut p, TAB_PASSWORD, NEW, "newpass1");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "newpass1");
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Refuse("Type your current password first.".into())
        );
        type_into(&mut p, TAB_PASSWORD, CURRENT, "old");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "x");
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Refuse("The new passwords do not match. Type them again.".into())
        );
        let page = &mut p.sheet.pages[TAB_PASSWORD];
        wipe(page, CONFIRM);
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "newpass1");
        assert_eq!(
            p.event(propsheet::Event::Ok, no_file),
            Outcome::ApplyAndClose(vec![Op::OwnPassword {
                current: Zeroizing::new("old".into()),
                new: Zeroizing::new("newpass1".into())
            }])
        );
        p.unapplied();
        assert_eq!(p.sheet.pages[TAB_PASSWORD].edit_text(CURRENT), "");
        assert!(!p.dirty());
    }

    #[test]
    fn your_current_password_as_the_new_one_is_refused_and_only_the_new_boxes_empty() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        type_into(&mut p, TAB_PASSWORD, CURRENT, "same-pw1");
        type_into(&mut p, TAB_PASSWORD, NEW, "same-pw1");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "same-pw1");
        assert_eq!(
            p.event(propsheet::Event::Ok, no_file),
            Outcome::Refuse("The new password is the same as the current one.".into())
        );
        let page = &p.sheet.pages[TAB_PASSWORD];
        assert_eq!(page.edit_text(CURRENT), "same-pw1");
        assert_eq!((page.edit_text(NEW), page.edit_text(CONFIRM)), ("", ""));
        assert_eq!(page.focus(), page.index_of(NEW));
    }

    #[test]
    fn your_account_without_a_password_needs_no_current_one() {
        let mut u = user(true, false);
        u.password_mode = PasswordMode::Empty;
        let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
        type_into(&mut p, TAB_PASSWORD, NEW, "newpass1");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "newpass1");
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Apply(vec![Op::OwnPassword {
                current: Zeroizing::new(String::new()),
                new: Zeroizing::new("newpass1".into())
            }])
        );
    }

    fn intro(p: &Props) -> Vec<String> {
        match p.sheet.pages[TAB_PASSWORD]
            .item("intro")
            .map(|i| &i.control)
        {
            Some(Control::Lines(l)) => l.clone(),
            _ => Vec::new(),
        }
    }

    fn lit(p: &Props, id: &str) -> bool {
        match p.sheet.pages[TAB_PASSWORD].item(id).map(|i| &i.control) {
            Some(Control::Label { enabled, .. } | Control::Edit { enabled, .. }) => *enabled,
            _ => false,
        }
    }

    const NO_PASSWORD_INTRO: [&str; 2] = [
        "Your account has no password. To set one, type the",
        "new password twice.",
    ];

    #[test]
    fn your_account_without_a_password_greys_the_current_one_where_it_stands() {
        let rects = |p: &Props| {
            ["current_l", CURRENT, NEW, CONFIRM]
                .map(|id| p.sheet.pages[TAB_PASSWORD].item(id).map(|i| i.rect))
        };
        let with = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        let mut u = user(true, false);
        u.password_mode = PasswordMode::Empty;
        let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
        assert_eq!(intro(&p), NO_PASSWORD_INTRO);
        assert!(!lit(&p, "current_l") && !lit(&p, CURRENT));
        assert!(lit(&p, NEW) && lit(&p, CONFIRM));
        assert_eq!(rects(&p), rects(&with), "nothing moves");
        let page = &mut p.sheet.pages[TAB_PASSWORD];
        assert!(!page.can_focus(CURRENT));
        page.focus_id(NEW);
        assert_eq!(page.key(form::Key::Access('c')), form::Event::None);
        assert_eq!(
            page.focus().and_then(|i| page.items.get(i)).map(|i| i.id),
            Some(NEW),
            "Alt+C goes nowhere"
        );
    }

    #[test]
    fn your_password_page_follows_its_mode_and_keeps_the_new_password_typed() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        let regular = intro(&p);
        type_into(&mut p, TAB_PASSWORD, NEW, "newpass1");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "newpass1");
        type_into(&mut p, TAB_PASSWORD, CURRENT, "old");
        p.set_password_mode(PasswordMode::Empty);
        assert_eq!(intro(&p), NO_PASSWORD_INTRO);
        let page = &p.sheet.pages[TAB_PASSWORD];
        assert!(!lit(&p, "current_l") && !lit(&p, CURRENT));
        assert_eq!(page.edit_text(CURRENT), "", "a greyed field holds nothing");
        assert_eq!(
            page.focus().and_then(|i| page.items.get(i)).map(|i| i.id),
            Some(NEW),
            "the focus leaves the greyed field"
        );
        assert_eq!(
            (page.edit_text(NEW), page.edit_text(CONFIRM)),
            ("newpass1", "newpass1")
        );
        p.set_password_mode(PasswordMode::Regular);
        assert_eq!(intro(&p), regular);
        assert!(lit(&p, "current_l") && lit(&p, CURRENT));
        let page = &p.sheet.pages[TAB_PASSWORD];
        assert_eq!(
            (page.edit_text(NEW), page.edit_text(CONFIRM)),
            ("newpass1", "newpass1")
        );
        let mut empty = user(true, false);
        empty.password_mode = PasswordMode::Empty;
        p.applied(empty);
        assert_eq!(intro(&p), NO_PASSWORD_INTRO, "an Apply's read turns it too");
    }

    #[test]
    fn another_account_and_one_asked_at_login_keep_their_text_without_a_password() {
        for (you, mode) in [(false, PasswordMode::Empty), (true, PasswordMode::AtLogin)] {
            let base = Props::new(user(you, true), silhouette(), false, TextUnits::ONE);
            let mut u = user(you, true);
            u.password_mode = mode;
            let p = Props::new(u, silhouette(), false, TextUnits::ONE);
            assert_eq!(intro(&p), intro(&base), "{mode:?}");
            assert_eq!(lit(&p, CURRENT), you, "{mode:?}");
        }
    }

    fn tick_at_login(p: &mut Props) {
        let page = &mut p.sheet.pages[TAB_PASSWORD];
        page.focus_id(AT_LOGIN);
        let ev = page.key(form::Key::Space);
        p.event(propsheet::Event::Page(TAB_PASSWORD, ev), no_file);
    }

    #[test]
    fn asking_for_a_new_password_at_the_next_login_keeps_the_one_they_have() {
        let mut p = Props::new(user(false, true), silhouette(), false, TextUnits::ONE);
        assert!(p.sheet.pages[TAB_PASSWORD].item(CURRENT).is_none());
        tick_at_login(&mut p);
        assert!(matches!(
            p.sheet.pages[TAB_PASSWORD].item(NEW).map(|i| &i.control),
            Some(Control::Edit { enabled: true, .. })
        ));
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Apply(vec![Op::Expire {
                path: "/u/1000".into()
            }])
        );
    }

    #[test]
    fn a_new_password_for_another_account_can_be_asked_for_again_at_login() {
        let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
        type_into(&mut p, TAB_PASSWORD, NEW, "temp-pw1");
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "temp-pw1");
        let set = Op::Password {
            path: "/u/1000".into(),
            password: Zeroizing::new("temp-pw1".into()),
        };
        tick_at_login(&mut p);
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Apply(vec![
                set.clone(),
                Op::Expire {
                    path: "/u/1000".into()
                }
            ]),
            "the new password is set first, then made to need changing"
        );
        tick_at_login(&mut p);
        assert_eq!(
            p.event(propsheet::Event::Ok, no_file),
            Outcome::ApplyAndClose(vec![set])
        );
    }

    #[test]
    fn the_box_alone_is_refused_on_an_account_that_may_have_no_password() {
        for (mode, why) in [
            (PasswordMode::Empty, no_password()),
            (PasswordMode::AtLogin, maybe_no_password()),
        ] {
            let mut u = user(false, false);
            u.password_mode = mode;
            let mut p = Props::new(u, silhouette(), false, TextUnits::ONE);
            tick_at_login(&mut p);
            assert_eq!(
                p.event(propsheet::Event::Apply, no_file),
                Outcome::Refuse(why),
                "{mode:?}"
            );
            type_into(&mut p, TAB_PASSWORD, NEW, "temp-pw1");
            type_into(&mut p, TAB_PASSWORD, CONFIRM, "temp-pw1");
            assert!(
                matches!(p.event(propsheet::Event::Apply, no_file), Outcome::Apply(ops) if ops.len() == 2),
                "{mode:?}: a typed password goes with the box"
            );
        }
    }

    #[test]
    fn a_half_typed_password_is_refused_with_the_box_ticked() {
        let mut p = Props::new(user(false, false), silhouette(), false, TextUnits::ONE);
        tick_at_login(&mut p);
        type_into(&mut p, TAB_PASSWORD, CONFIRM, "temp-pw1");
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Refuse("Type a new password.".into())
        );
        type_into(&mut p, TAB_PASSWORD, NEW, "temp-pw2");
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Refuse("The new passwords do not match. Type them again.".into())
        );
    }

    #[test]
    fn a_stock_pick_shows_and_applies_as_a_picture() {
        let mut p = Props::new(user(true, false), silhouette(), false, TextUnits::ONE);
        if let Some(Control::IconList(l)) = p.sheet.pages[TAB_PICTURE]
            .item_mut(STOCK)
            .map(|i| &mut i.control)
        {
            l.selected = Some(4);
        }
        p.event(
            propsheet::Event::Page(TAB_PICTURE, form::Event::Changed(STOCK)),
            no_file,
        );
        assert!(p.dirty());
        assert_eq!(
            p.picture,
            Some(Source::Stock(reprisekit::art::userpic::Picture::Planet))
        );
        let shown = match p.sheet.pages[TAB_GENERAL].item(FACE).map(|i| &i.control) {
            Some(Control::Picture {
                canvas: Some(c), ..
            }) => (c.width, c.height),
            _ => (0, 0),
        };
        assert_eq!(shown, (FACE_PX, FACE_PX), "General shows it too");
        assert_eq!(
            p.event(propsheet::Event::Apply, no_file),
            Outcome::Apply(vec![Op::Picture {
                path: "/u/1000".into(),
                file: "/run/user/1000/reprise-accounts/p.png".into(),
                you: true
            }])
        );
        let browse = p.sheet.pages[TAB_PICTURE].item(BROWSE).unwrap().rect;
        assert!(
            browse.bottom() < CLIENT.1 - 40,
            "Browse clears the sheet's buttons"
        );
    }
}
