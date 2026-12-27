//! The login an 802.1X ("WPA Enterprise") network asks for. Remember off greys and empties the
//! password row, as the secret agent asks at each connect, the first included. TLS keeps its key
//! password row, empty for a key that has none. A saved profile that leaves the method's secret to
//! a running reprise-netagent greys its row too, as it keeps no value typed here.

use std::path::{Path, PathBuf};

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::combo::ListItem;
use reprisekit::controls::form::{self, CANCEL, CHECK, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};

use crate::nm::{AgentLogin, CaSource, Eap, Enterprise, Inner, Psk, Ssid};

pub const CLIENT: (i32, i32) = (420, 520);

const MARGIN: i32 = 12;
const TEXT_W: i32 = CLIENT.0 - 2 * MARGIN;
const TEXT_COLS: usize = 66;
const LABEL_W: i32 = 132;
const FIELD_X: i32 = 150;
const FIELD_W: i32 = CLIENT.0 - MARGIN - FIELD_X;
const FIELD_H: i32 = 20;
const BROWSE_W: i32 = BUTTON_W;
const PATH_W: i32 = FIELD_W - BUTTON_GAP - BROWSE_W;
const BROWSE_X: i32 = CLIENT.0 - MARGIN - BROWSE_W;
/// Past it the view scrolls across too.
const NARROW_MAX: i32 = 60;
const LABEL_DY: i32 = 4;
const PITCH: i32 = 28;

/// For a long SSID, or the note that the agent asks.
const INTRO_LINES: i32 = 3;
const METHOD_Y: i32 = 60;
const ANON_Y: i32 = METHOD_Y + PITCH;
const CA_Y: i32 = ANON_Y + PITCH;
const SYSTEM_CA_Y: i32 = CA_Y + PITCH + 2;
const NO_CA_Y: i32 = SYSTEM_CA_Y + 20;
const DOMAIN_Y: i32 = NO_CA_Y + 24;
const WARNING_Y: i32 = DOMAIN_Y + FIELD_H + 6;
const INNER_Y: i32 = WARNING_Y + 2 * LINE_H + 6;
const USER_Y: i32 = INNER_Y + PITCH;
const PASSWORD_Y: i32 = USER_Y + PITCH;
const CERT_Y: i32 = PASSWORD_Y + PITCH;
const PKEY_Y: i32 = CERT_Y + PITCH;
const PKEY_PW_Y: i32 = PKEY_Y + PITCH;
const SHOW_Y: i32 = PKEY_PW_Y + FIELD_H + 7;
const REMEMBER_Y: i32 = SHOW_Y + CHECK + 6;
const STATUS_Y: i32 = REMEMBER_Y + CHECK + 6 + LINE_H;

const BTN_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const CANCEL_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const CONNECT_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// Each has a Browse... button `<id>_browse`.
pub const PATHS: [&str; 3] = ["ca", "cert", "pkey"];
const SECRETS: [&str; 2] = ["password", "pkey_pw"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// Pick a file for path field `.0`.
    Browse(&'static str),
    Connect(Box<Enterprise>),
    Cancel,
}

pub struct EapDialog {
    pub device: String,
    pub ssid: Ssid,
    pub ap: String,
    /// The network is in no scan: its profile probes for it by name.
    pub hidden: bool,
    pub form: Form,
    /// Scrolls the rows in a window held shorter than [`CLIENT`]; Connect and Cancel stay put.
    pub fit: FormScroll,
    /// The intro, warning or status lines changed: the host fits the form again, which wraps them.
    pub refit: bool,
    /// The status line was just written: the host scrolls it into view
    /// ([`EapDialog::show_status`]).
    pub said: bool,
    /// The secrets the saved profile leaves to the agent.
    agent: AgentLogin,
    /// Of [`PATHS`], those the saved profile holds without a path. An empty field keeps them.
    kept: Vec<&'static str>,
    shared: bool,
}

impl EapDialog {
    pub fn new(device: &str, ssid: &Ssid, ap: &str) -> EapDialog {
        let intro = intro_lines(&ssid.shown(), None);
        let intro: Vec<&str> = intro.iter().map(String::as_str).collect();
        let methods: Vec<&str> = Eap::ALL.iter().map(|m| m.label()).collect();
        let label = |id, y, text: &str| Item::label_at(id, MARGIN, y + LABEL_DY, LABEL_W, text);
        let items = vec![
            Item::lines("intro", Rect::new(MARGIN, MARGIN, TEXT_W, INTRO_LINES * LINE_H), &intro),
            label("method_l", METHOD_Y, &tr!("eap-method")),
            Item::combo("method", FIELD_X, METHOD_Y, FIELD_W, &methods, methods.len()),
            label("anon_l", ANON_Y, &tr!("eap-anonymous")),
            Item::edit("anon", field_r(ANON_Y, FIELD_W), "", true),
            label("ca_l", CA_Y, &tr!("eap-ca")),
            Item::edit("ca", field_r(CA_Y, PATH_W), "", true),
            browse("ca_browse", "ca", CA_Y),
            Item::check("system_ca", FIELD_X, SYSTEM_CA_Y, &tr!("eap-system-ca")),
            Item::check("no_ca", FIELD_X, NO_CA_Y, &tr!("eap-no-ca")),
            label("domain_l", DOMAIN_Y, &tr!("eap-domain")),
            Item::edit("domain", field_r(DOMAIN_Y, FIELD_W), "", true),
            Item::lines("warning", Rect::new(MARGIN, WARNING_Y, TEXT_W, 2 * LINE_H), &[]).live(),
            label("inner_l", INNER_Y, &tr!("eap-inner")),
            Item::combo("inner", FIELD_X, INNER_Y, FIELD_W, &[], 3),
            label("user_l", USER_Y, &tr!("eap-user")),
            Item::edit("user", field_r(USER_Y, FIELD_W), "", true),
            label("password_l", PASSWORD_Y, &tr!("eap-password")),
            secret("password", PASSWORD_Y),
            label("cert_l", CERT_Y, &tr!("eap-cert")),
            Item::edit("cert", field_r(CERT_Y, PATH_W), "", true),
            browse("cert_browse", "cert", CERT_Y),
            label("pkey_l", PKEY_Y, &tr!("eap-pkey")),
            Item::edit("pkey", field_r(PKEY_Y, PATH_W), "", true),
            browse("pkey_browse", "key", PKEY_Y),
            label("pkey_pw_l", PKEY_PW_Y, &tr!("eap-pkey-password")),
            secret("pkey_pw", PKEY_PW_Y),
            Item::check("show", FIELD_X, SHOW_Y, &tr!("eap-show")),
            Item::check("remember", FIELD_X, REMEMBER_Y, &tr!("eap-remember")).checked(true),
            crate::caps_note(MARGIN, SHOW_Y, LABEL_W),
            super::status(STATUS_Y, TEXT_W, 1),
            Item::push_button("connect", CONNECT_X, BTN_Y, &tr!("folder-connect"))
                .enabled(false)
                .default(),
            Item::push_button(CANCEL, CANCEL_X, BTN_Y, &kit_tr!("cancel")),
        ];
        let mut d = EapDialog {
            device: device.into(),
            ssid: ssid.clone(),
            ap: ap.into(),
            hidden: false,
            form: super::armed(items),
            fit: FormScroll::new(&["connect", CANCEL], lay)
                .head(&["intro"])
                .inset(0, BTN_Y - (STATUS_Y + LINE_H)),
            refit: false,
            said: false,
            agent: AgentLogin::default(),
            kept: Vec::new(),
            shared: false,
        };
        d.sync_method();
        d
    }

    /// A profile that isn't this user's alone (`shared`) has every user's flags, so Remember stays
    /// greyed, checked as the profile keeps the secret (`remembered`).
    pub fn shared(mut self, shared: bool, remembered: bool) -> EapDialog {
        self.shared = shared;
        if shared {
            self.form.set_check("remember", remembered);
        }
        self.sync();
        self
    }

    pub fn asked_by_agent(mut self, agent: AgentLogin) -> EapDialog {
        self.set_asked(agent);
        self
    }

    /// With the `saved` login to correct.
    pub fn filled(mut self, saved: &Enterprise) -> EapDialog {
        let index = |at: Option<usize>| at.unwrap_or_default();
        self.form.set_combo("method", index(Eap::ALL.iter().position(|e| *e == saved.eap)));
        self.sync_method();
        let inner = saved.eap.inner().iter().position(|i| *i == saved.inner);
        self.form.set_combo("inner", index(inner));
        for (id, text) in [
            ("anon", &saved.anonymous_identity),
            ("domain", &saved.domain),
            ("user", &saved.identity),
        ] {
            self.fill(id, text);
        }
        for key in saved.keeps() {
            let id = match key {
                "ca-cert" => "ca",
                "client-cert" => "cert",
                _ => "pkey",
            };
            self.kept.push(id);
            if let Some(edit) = self.form.edit_mut(id) {
                edit.set_cue(tr!("eap-keep-cue"));
            }
        }
        let ca = match &saved.ca {
            CaSource::File(file) => Some(file),
            CaSource::None | CaSource::System | CaSource::Kept => None,
        };
        for (id, path) in
            [("ca", ca), ("cert", saved.client_cert.as_ref()), ("pkey", saved.private_key.as_ref())]
        {
            if let Some(path) = path {
                self.fill(id, &path.to_string_lossy());
            }
        }
        self.form.set_check("system_ca", saved.ca == CaSource::System);
        self.form.set_check("no_ca", saved.ca == CaSource::None);
        self.sync();
        if self.form.enabled("password") == Some(true) {
            self.form.focus_id("password");
        }
        self
    }

    fn fill(&mut self, id: &str, text: &str) {
        if let Some(edit) = self.form.edit_mut(id) {
            let cue = edit.cue().to_owned();
            *edit = TextEdit::new(text, false);
            edit.set_cue(cue);
        }
    }

    /// A row that greys loses what was typed in it.
    pub fn set_asked(&mut self, agent: AgentLogin) {
        let notes = self.notes();
        let greys = [
            ("password", agent.password && !self.agent.password),
            ("pkey_pw", agent.key_password && !self.agent.key_password),
        ];
        for (id, _) in greys.into_iter().filter(|(_, g)| *g) {
            if let Some(edit) = self.form.edit_mut(id) {
                edit.wipe();
            }
        }
        self.agent = agent;
        self.sync();
        self.noted(notes);
    }

    /// For the chosen method's secret.
    fn agent_asks(&self) -> bool {
        match self.method() {
            Eap::Tls => self.agent.key_password,
            Eap::Peap | Eap::Ttls => self.agent.password,
        }
    }

    pub fn window_title() -> String {
        tr!("eap-title")
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        let notes = self.notes();
        let out = self.take(ev);
        self.noted(notes);
        out
    }

    fn notes(&self) -> [Vec<String>; 3] {
        ["intro", "warning", "status"].map(|id| self.form.lines(id).unwrap_or_default().to_vec())
    }

    /// `before` is an earlier [`EapDialog::notes`].
    fn noted(&mut self, before: [Vec<String>; 3]) {
        let now = self.notes();
        self.refit |= now != before;
        self.said |= now[2] != before[2] && !now[2].is_empty();
    }

    /// True when the form moved.
    pub fn show_status(&mut self) -> bool {
        let Some(r) = self.form.item("status").map(|it| self.form.flowed(it)) else {
            return false;
        };
        let r = self.form.units().rect(r);
        self.fit.show(&mut self.form, r)
    }

    fn take(&mut self, ev: form::Event) -> Outcome {
        if super::too_early(&mut self.form, &ev) {
            self.wipe();
            self.sync();
            self.said = true;
            return Outcome::Redraw;
        }
        match ev {
            form::Event::Changed("method") => {
                self.sync_method();
                Outcome::Redraw
            }
            form::Event::Changed("show") => {
                let shown = self.form.checked("show") == Some(true);
                for id in SECRETS {
                    self.form.set_shown(id, shown);
                }
                Outcome::Redraw
            }
            form::Event::Changed("remember") => {
                if !self.remembered()
                    && let Some(edit) = self.form.edit_mut("password")
                {
                    edit.wipe();
                }
                self.sync();
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed("connect") | form::Event::Default => match self.login() {
                Some(e) => Outcome::Connect(Box::new(e)),
                None => Outcome::None,
            },
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Pressed(id) => PATHS
                .into_iter()
                .find(|p| id.strip_suffix("_browse") == Some(p))
                .map_or(Outcome::None, Outcome::Browse),
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    pub fn method(&self) -> Eap {
        let i = self.form.combo_selected("method").unwrap_or(0);
        Eap::ALL.get(i).copied().unwrap_or_default()
    }

    fn inner(&self) -> Inner {
        let i = self.form.combo_selected("inner").unwrap_or(0);
        self.method().inner().get(i).copied().unwrap_or_default()
    }

    pub fn path_of(&self, id: &str) -> Option<PathBuf> {
        let t = self.form.edit_text(id);
        (!t.is_empty()).then(|| PathBuf::from(t))
    }

    pub fn set_path(&mut self, id: &str, path: &Path) {
        let notes = self.notes();
        self.fill(id, &path.to_string_lossy());
        self.sync();
        self.noted(notes);
    }

    /// The inner method picked stays when the new method offers it too.
    fn sync_method(&mut self) {
        let was = (self.form.combo("inner").and_then(|c| c.items.get(c.selected)))
            .map(|it| it.text.clone())
            .unwrap_or_default();
        let choices = self.method().inner();
        if let Some(c) = self.form.combo_mut("inner") {
            c.items = choices.iter().map(|m| ListItem::new(m.label())).collect();
            c.selected = choices.iter().position(|m| m.label() == was).unwrap_or(0);
        }
        self.sync();
    }

    fn sync(&mut self) {
        let tls = self.method() == Eap::Tls;
        let no_ca = self.form.checked("no_ca") == Some(true);
        let system_ca = self.form.checked("system_ca") == Some(true);
        let remembered = self.remembered();
        for id in ["anon_l", "anon", "inner_l", "inner"] {
            self.form.set_enabled(id, !tls);
        }
        self.form.set_enabled("remember", !self.shared);
        let asked = self.agent_asks();
        for id in ["password_l", "password"] {
            self.form.set_enabled(id, !tls && remembered && !asked);
        }
        for id in ["cert_l", "cert", "cert_browse", "pkey_l", "pkey", "pkey_browse"] {
            self.form.set_enabled(id, tls);
        }
        for id in ["pkey_pw_l", "pkey_pw"] {
            self.form.set_enabled(id, tls && !asked);
        }
        let intro = intro_lines(&self.ssid.shown(), asked.then_some(tls));
        self.form.set_lines("intro", &intro);
        for id in ["ca_l", "ca", "ca_browse"] {
            self.form.set_enabled(id, !no_ca && !system_ca);
        }
        for id in ["system_ca", "domain_l", "domain"] {
            self.form.set_enabled(id, !no_ca);
        }
        let ca_chosen = system_ca || !self.form.edit_text("ca").is_empty() || self.keeps("ca");
        let warning = if no_ca {
            reprisekit::text::wrap_chars(&tr!("eap-no-ca-warning"), TEXT_COLS)
        } else if ca_chosen && self.domain().is_empty() {
            reprisekit::text::wrap_chars(&tr!("eap-domain-needed"), TEXT_COLS)
        } else if ca_chosen && !full_domain(self.domain()) {
            reprisekit::text::wrap_chars(&tr!("eap-domain-partial"), TEXT_COLS)
        } else {
            Vec::new()
        };
        self.form.set_lines("warning", &warning);
        let ok = self.login().is_some();
        self.form.set_enabled("connect", ok);
    }

    pub fn remembered(&self) -> bool {
        self.form.checked("remember") == Some(true)
    }

    /// None until the form says enough to log in: the server's domain with a CA, or no CA on
    /// purpose. Paths must be absolute, as NetworkManager keeps them.
    pub fn login(&self) -> Option<Enterprise> {
        let eap = self.method();
        let identity = self.form.edit_text("user");
        if identity.is_empty() {
            return None;
        }
        let (ca, domain) = if self.form.checked("no_ca") == Some(true) {
            (CaSource::None, String::new())
        } else {
            let ca = if self.form.checked("system_ca") == Some(true) {
                CaSource::System
            } else if self.keeps("ca") {
                CaSource::Kept
            } else {
                CaSource::File(self.absolute("ca")?)
            };
            let domain = self.domain();
            if !full_domain(domain) {
                return None;
            }
            (ca, domain.into())
        };
        let remembered = self.remembered();
        let asked = self.agent_asks();
        let typed = |id| match asked {
            true => Psk::new(""),
            false => Psk::new(self.form.edit_text(id)),
        };
        let mut e =
            Enterprise { eap, ca, domain, identity: identity.into(), ..Enterprise::default() };
        match eap {
            Eap::Peap | Eap::Ttls => {
                let password = typed("password");
                if remembered && !asked && password.is_empty() {
                    return None;
                }
                e.anonymous_identity = self.form.edit_text("anon").into();
                e.inner = self.inner();
                e.password = password;
            }
            Eap::Tls => {
                let file = |id| match self.keeps(id) {
                    true => Some(None),
                    false => self.absolute(id).map(Some),
                };
                e.client_cert = file("cert")?;
                e.private_key = file("pkey")?;
                e.private_key_password = typed("pkey_pw");
            }
        }
        Some(e)
    }

    fn domain(&self) -> &str {
        self.form.edit_text("domain").trim()
    }

    fn keeps(&self, id: &str) -> bool {
        self.kept.contains(&id) && self.form.edit_text(id).is_empty()
    }

    fn absolute(&self, id: &str) -> Option<PathBuf> {
        self.path_of(id).filter(|p| p.is_absolute())
    }

    pub fn wipe(&mut self) {
        for id in SECRETS {
            if let Some(edit) = self.form.edit_mut(id) {
                edit.wipe();
            }
        }
    }
}

/// NetworkManager suffix-matches the domain against the server certificate, so a bare `com` or a
/// public suffix such as `co.uk` would accept any server the CA certified under it.
fn full_domain(domain: &str) -> bool {
    const SECOND_LEVEL: [&str; 10] =
        ["ac", "co", "com", "edu", "go", "gov", "ne", "net", "or", "org"];
    match domain.split('.').filter(|l| !l.is_empty()).collect::<Vec<_>>()[..] {
        [_] | [] => false,
        [first, cc] => {
            !(cc.len() == 2 && SECOND_LEVEL.contains(&first.to_ascii_lowercase().as_str()))
        }
        _ => true,
    }
}

/// `asked_key` says the key password (true) or the password is asked for while connecting.
fn intro_lines(ssid: &str, asked_key: Option<bool>) -> Vec<String> {
    let mut text = tr!("eap-intro", ssid = ssid);
    if let Some(key) = asked_key {
        let secret = if key { "key" } else { "password" };
        text = format!("{text} {}", tr!("eap-asked", secret = secret));
    }
    reprisekit::text::wrap_chars(&text, TEXT_COLS)
}

/// At most [`NARROW_MAX`] under [`CLIENT`]: the fields narrow and the buttons move left.
fn lay(form: &mut Form, room: (i32, i32)) -> (i32, i32) {
    let narrow = (CLIENT.0 - room.0).clamp(0, NARROW_MAX);
    for it in &mut form.items {
        let r = &mut it.rect;
        match it.id {
            "intro" | "warning" | "status" => r.width = TEXT_W - narrow,
            "ca" | "cert" | "pkey" => r.width = PATH_W - narrow,
            "ca_browse" | "cert_browse" | "pkey_browse" => r.x = BROWSE_X - narrow,
            "connect" => r.x = CONNECT_X - narrow,
            "cancel" => r.x = CANCEL_X - narrow,
            "method" | "anon" | "domain" | "inner" | "user" | "password" | "pkey_pw" => {
                r.width = FIELD_W - narrow
            }
            _ => {}
        }
    }
    (CLIENT.0 - narrow, CLIENT.1)
}

fn field_r(y: i32, w: i32) -> Rect {
    Rect::new(FIELD_X, y, w, FIELD_H)
}

/// `field` is a `browse-name` selector.
fn browse(id: &'static str, field: &str, y: i32) -> Item {
    Item::button_at(id, BROWSE_X, y - 2, BROWSE_W, &tr!("eap-browse"), true)
        .named(tr!("browse-name", field = field))
}

fn secret(id: &'static str, y: i32) -> Item {
    Item::secret(id, field_r(y, FIELD_W))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::form::Control;
    use reprisekit::raster::Canvas;

    fn dialog() -> EapDialog {
        EapDialog::new("/dev/1", &"eduroam".into(), "/ap/8")
    }

    fn type_into(d: &mut EapDialog, id: &str, s: &str) {
        d.form.focus_id(id);
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Edit(reprisekit::textedit::EditKey::Insert(ch.into())));
            d.event(ev);
        }
    }

    fn pick(d: &mut EapDialog, id: &'static str, i: usize) {
        d.form.set_combo(id, i);
        d.event(form::Event::Changed(id));
    }

    fn tick(d: &mut EapDialog, id: &'static str) {
        d.form.set_check(id, true);
        d.event(form::Event::Changed(id));
    }

    fn tick_no_ca(d: &mut EapDialog) {
        tick(d, "no_ca");
    }

    fn live(d: &EapDialog, id: &str) -> bool {
        d.form.enabled(id).unwrap()
    }

    fn inner_labels(d: &EapDialog) -> Vec<String> {
        d.form.combo("inner").unwrap().items.iter().map(|i| i.text.clone()).collect()
    }

    fn warning(d: &EapDialog) -> String {
        reprisekit::interfaces::read_out(&d.form).concat()
    }

    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut d = dialog();
            tick_no_ca(&mut d);
            pick(&mut d, "method", 1);
            d.form.focus_id("password");
            crate::show_caps_note(&mut d.form, crate::CAPS, true);
            let mut domain = dialog();
            tick(&mut domain, "system_ca");
            let mut asked =
                dialog().asked_by_agent(AgentLogin { password: false, key_password: true });
            pick(&mut asked, "method", 2);
            vec![
                ("eap".into(), d.form.fits(d.fit)),
                ("eap-domain".into(), domain.form.fits(domain.fit)),
                ("eap-asked".into(), asked.form.fits(asked.fit)),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_peap_login_needs_a_ca_a_username_and_a_password() {
        let mut d = dialog();
        assert_eq!(d.method(), Eap::Peap);
        assert!(!live(&d, "connect"));
        type_into(&mut d, "user", "alice@uni.example");
        type_into(&mut d, "password", "hunter22");
        assert!(!live(&d, "connect"), "no CA certificate yet");
        d.set_path("ca", Path::new("certs/uni.pem"));
        assert!(!live(&d, "connect"), "a relative path is refused");
        d.set_path("ca", Path::new("/etc/ssl/certs/uni.pem"));
        assert!(!live(&d, "connect"), "no domain yet");
        type_into(&mut d, "domain", "radius.uni.example");
        assert!(live(&d, "connect"));
        type_into(&mut d, "anon", "anonymous@uni.example");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("no login");
        };
        assert_eq!(
            *e,
            Enterprise {
                eap: Eap::Peap,
                anonymous_identity: "anonymous@uni.example".into(),
                ca: CaSource::File("/etc/ssl/certs/uni.pem".into()),
                domain: "radius.uni.example".into(),
                inner: Inner::Mschapv2,
                identity: "alice@uni.example".into(),
                password: Psk::new("hunter22"),
                ..Enterprise::default()
            }
        );
    }

    #[test]
    fn a_saved_login_needs_only_its_password_and_keeps_what_it_holds_by_value() {
        let peap = Enterprise {
            ca: CaSource::File("/etc/ssl/certs/uni.pem".into()),
            domain: "radius.uni.example".into(),
            identity: "alice".into(),
            anonymous_identity: "anonymous@uni.example".into(),
            inner: Inner::Gtc,
            ..Enterprise::default()
        };
        let kept = Enterprise { ca: CaSource::Kept, ..peap.clone() };
        let ttls = Enterprise { eap: Eap::Ttls, ca: CaSource::System, ..peap.clone() };
        let open = Enterprise { ca: CaSource::None, domain: String::new(), ..peap.clone() };
        for saved in [peap, kept, ttls, open] {
            let mut d = dialog().filled(&saved);
            assert_eq!(d.form.items[d.form.focus().unwrap()].id, "password");
            assert_eq!(d.login(), None, "no password yet");
            type_into(&mut d, "password", "hunter22");
            let typed = Enterprise { password: Psk::new("hunter22"), ..saved };
            assert_eq!(d.login(), Some(typed));
        }
        let tls = Enterprise {
            eap: Eap::Tls,
            ca: CaSource::Kept,
            domain: "radius.uni.example".into(),
            identity: "alice".into(),
            ..Enterprise::default()
        };
        let mut d = dialog().filled(&tls);
        assert_eq!(d.login(), Some(tls.clone()));
        d.set_path("cert", Path::new("/home/alice/new.crt"));
        d.set_path("ca", Path::new("/home/alice/ca.crt"));
        let new = Enterprise {
            ca: CaSource::File("/home/alice/ca.crt".into()),
            client_cert: Some("/home/alice/new.crt".into()),
            ..tls
        };
        assert_eq!(d.login(), Some(new));
    }

    #[test]
    fn no_ca_greys_the_ca_row_and_shows_the_warning() {
        let mut d = dialog();
        assert!(live(&d, "ca") && live(&d, "ca_browse"));
        assert_eq!(d.form.item("warning").unwrap().control, Control::Lines(vec![]));
        tick_no_ca(&mut d);
        assert!(!live(&d, "ca") && !live(&d, "ca_browse") && !live(&d, "ca_l"));
        assert!(warning(&d).starts_with("Not using a Certificate Authority (CA)"));
        for id in ["system_ca", "domain_l", "domain"] {
            assert!(!live(&d, id), "{id} greys without a CA");
        }
        type_into(&mut d, "user", "bob");
        type_into(&mut d, "password", "hunter22");
        assert!(matches!(
            d.event(form::Event::Pressed("connect")),
            Outcome::Connect(e) if e.ca == CaSource::None && e.domain.is_empty()
        ));
    }

    #[test]
    fn a_ca_without_a_domain_is_refused_with_a_note() {
        let mut d = dialog();
        type_into(&mut d, "user", "alice");
        type_into(&mut d, "password", "hunter22");
        assert_eq!(warning(&d), "", "no CA picked yet");
        d.set_path("ca", Path::new("/etc/ssl/certs/uni.pem"));
        assert!(!live(&d, "connect"));
        assert_eq!(d.event(form::Event::Default), Outcome::None, "a CA file alone does not log in");
        assert!(warning(&d).starts_with("A domain is needed so this network's server"));
        type_into(&mut d, "domain", "   ");
        assert!(!live(&d, "connect"), "blanks are no domain");
        type_into(&mut d, "domain", "uni.example");
        assert!(live(&d, "connect"));
        assert_eq!(warning(&d), "");
    }

    #[test]
    fn a_domain_of_one_label_or_a_country_suffix_is_refused_with_a_note() {
        for partial in ["com", "com.", ".edu", "co.uk", "AC.uk", "com.au"] {
            let mut d = dialog();
            type_into(&mut d, "user", "alice");
            type_into(&mut d, "password", "hunter22");
            tick(&mut d, "system_ca");
            type_into(&mut d, "domain", partial);
            assert!(!live(&d, "connect"), "{partial} is refused");
            assert_eq!(warning(&d), "Enter the server's full domain, such as radius.example.org.");
        }
        for full in ["uni.ac.uk", "uni.de", "co.example"] {
            let mut d = dialog();
            type_into(&mut d, "user", "alice");
            type_into(&mut d, "password", "hunter22");
            tick(&mut d, "system_ca");
            type_into(&mut d, "domain", full);
            assert!(live(&d, "connect"), "{full} is a server's domain");
        }
    }

    #[test]
    fn system_cas_grey_the_file_row_and_still_need_a_domain() {
        let mut d = dialog();
        type_into(&mut d, "user", "alice");
        type_into(&mut d, "password", "hunter22");
        tick(&mut d, "system_ca");
        assert!(!live(&d, "ca") && !live(&d, "ca_browse") && !live(&d, "ca_l"));
        assert!(live(&d, "domain"));
        assert!(!live(&d, "connect"));
        assert!(warning(&d).starts_with("A domain is needed"));
        type_into(&mut d, "domain", "radius.uni.example");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("no login");
        };
        assert_eq!(e.ca, CaSource::System);
        assert_eq!(e.domain, "radius.uni.example");
    }

    #[test]
    fn each_method_offers_its_own_inner_methods() {
        let mut d = dialog();
        assert_eq!(inner_labels(&d), ["MSCHAPv2", "GTC"]);
        pick(&mut d, "inner", 1);
        pick(&mut d, "method", 1);
        assert_eq!(d.method(), Eap::Ttls);
        assert_eq!(inner_labels(&d), ["MSCHAPv2", "PAP", "GTC"]);
        assert_eq!(d.inner(), Inner::Gtc, "the pick survives the switch");
        pick(&mut d, "inner", 1);
        assert_eq!(d.inner(), Inner::Pap);
        pick(&mut d, "method", 0);
        assert_eq!(d.inner(), Inner::Mschapv2, "PEAP has no PAP");
    }

    #[test]
    fn tls_trades_the_password_for_a_certificate_and_key() {
        let mut d = dialog();
        assert!(!live(&d, "cert") && !live(&d, "pkey") && !live(&d, "pkey_pw"));
        pick(&mut d, "method", 2);
        for id in ["inner", "password", "anon"] {
            assert!(!live(&d, id), "{id} greys under TLS");
        }
        for id in ["cert", "cert_browse", "pkey", "pkey_browse", "pkey_pw"] {
            assert!(live(&d, id), "{id} is live under TLS");
        }
        tick_no_ca(&mut d);
        type_into(&mut d, "user", "alice");
        d.set_path("cert", Path::new("/home/alice/alice.crt"));
        assert!(!live(&d, "connect"), "no private key yet");
        d.set_path("pkey", Path::new("/home/alice/alice.key"));
        assert!(live(&d, "connect"), "a key without a password is fine");
        type_into(&mut d, "pkey_pw", "swordfish");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("no login");
        };
        assert_eq!(e.eap, Eap::Tls);
        assert_eq!(e.client_cert, Some("/home/alice/alice.crt".into()));
        assert_eq!(e.private_key, Some("/home/alice/alice.key".into()));
        assert_eq!(&*e.private_key_password, "swordfish");
        assert!(e.password.is_empty());
    }

    #[test]
    fn show_characters_unmasks_both_secrets() {
        let mut d = dialog();
        type_into(&mut d, "password", "hunter22");
        let shown = |d: &EapDialog, id: &str| d.form.edit(id).unwrap().is_shown();
        assert!(!shown(&d, "password") && !shown(&d, "pkey_pw"));
        tick(&mut d, "show");
        assert!(shown(&d, "password") && shown(&d, "pkey_pw"));
    }

    #[test]
    fn remember_off_greys_and_empties_the_password_but_not_the_key_password() {
        let mut d = dialog();
        assert_eq!(d.form.checked("remember"), Some(true));
        tick_no_ca(&mut d);
        type_into(&mut d, "user", "alice");
        type_into(&mut d, "password", "hunter22");
        let Outcome::Connect(kept) = d.event(form::Event::Default) else {
            panic!("no login");
        };
        assert!(d.remembered() && &*kept.password == "hunter22");
        d.form.set_check("remember", false);
        d.event(form::Event::Changed("remember"));
        assert!(!live(&d, "password") && !live(&d, "password_l"));
        assert_eq!(d.form.edit_text("password"), "");
        assert!(live(&d, "connect"), "no password is needed now");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("no login");
        };
        assert!(!d.remembered() && e.password.is_empty());
        pick(&mut d, "method", 2);
        assert!(live(&d, "pkey_pw"), "the key password stays: empty, the key has none");
    }

    #[test]
    fn a_secret_the_agent_asks_for_greys_its_row_and_the_intro_says_so() {
        let intro = |d: &EapDialog| d.form.lines("intro").unwrap().join(" ");
        let password = AgentLogin { password: true, key_password: false };
        let named = EapDialog::new("/dev/1", &"edu\u{202e}roam".into(), "/ap/8");
        assert!(intro(&named).starts_with("The network 'eduroam' asks"), "{}", intro(&named));
        let mut d = named.asked_by_agent(password);
        assert!(intro(&d).starts_with("The network 'eduroam' asks"), "{}", intro(&d));
        assert!(!live(&d, "password") && !live(&d, "password_l"));
        assert!(intro(&d).ends_with("The password is asked for as it connects."), "{}", intro(&d));
        tick_no_ca(&mut d);
        type_into(&mut d, "user", "alice");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("the login needs no password the agent asks for");
        };
        assert!(e.password.is_empty());
        pick(&mut d, "method", 2);
        assert!(live(&d, "pkey_pw"), "the profile keeps its key password");
        assert!(intro(&d).ends_with("and then click Connect."), "{}", intro(&d));
        let mut tls = dialog().asked_by_agent(AgentLogin { password: false, key_password: true });
        pick(&mut tls, "method", 2);
        assert!(!live(&tls, "pkey_pw") && !live(&tls, "pkey_pw_l"));
        assert!(
            intro(&tls).ends_with("The key password is asked for as it connects."),
            "{}",
            intro(&tls)
        );
    }

    #[test]
    fn each_browse_button_asks_for_and_names_its_own_field() {
        let mut d = dialog();
        for (button, field, name) in [
            ("ca_browse", "ca", "Browse for the CA certificate"),
            ("cert_browse", "cert", "Browse for the user certificate"),
            ("pkey_browse", "pkey", "Browse for the private key"),
        ] {
            assert_eq!(d.event(form::Event::Pressed(button)), Outcome::Browse(field));
            assert_eq!(d.form.item(button).unwrap().name.as_deref(), Some(name));
        }
        assert_eq!(d.event(form::Event::Pressed("cancel")), Outcome::Cancel);
        assert_eq!(d.event(form::Event::Cancel), Outcome::Cancel);
    }

    #[test]
    fn the_secrets_are_secret_fields_and_wipe_in_place() {
        let mut d = dialog();
        pick(&mut d, "method", 2);
        type_into(&mut d, "pkey_pw", "swordfish");
        pick(&mut d, "method", 0);
        type_into(&mut d, "password", "hunter22");
        for id in SECRETS {
            assert!(d.form.edit(id).unwrap().is_secret());
        }
        d.wipe();
        assert_eq!(d.form.edit_text("password"), "");
        assert_eq!(d.form.edit_text("pkey_pw"), "");
    }

    #[test]
    fn the_intro_of_the_longest_name_fits_its_lines() {
        for asked in [None, Some(false), Some(true)] {
            let lines = intro_lines(&"x".repeat(32), asked).len() as i32;
            assert!(lines <= INTRO_LINES, "{asked:?}: {lines} lines");
        }
    }

    #[test]
    fn at_200_percent_the_caps_lock_note_shows_on_a_screen_of_1080_lines() {
        let theme = reprisekit::theme::Theme::default().with_text_size(200);
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        for (method, secret) in [(0, "password"), (2, "pkey_pw")] {
            let mut d = dialog();
            pick(&mut d, "method", method);
            d.form.focus_id(secret);
            crate::show_caps_note(&mut d.form, crate::CAPS, true);
            d.form.drawn_with(&theme.paint());
            // What Glass's title bar and taskbar leave.
            d.fit.fit(&mut d.form, (2 * CLIENT.0, 960), &text, theme.fonts.size_px);
            let note = d.form.item(crate::CAPS).map(|it| d.form.flowed(it)).unwrap();
            let r = d.form.units().rect(note);
            let clip = d.fit.clip(&d.form);
            assert_eq!(clip.intersect(&r), r, "{secret}: {clip:?}");
        }
    }

    #[test]
    fn the_form_narrows_to_its_room_down_to_its_least_width() {
        let mut d = dialog();
        for (room, width) in [
            (CLIENT.0 + 40, CLIENT.0),
            (CLIENT.0 - 17, CLIENT.0 - 17),
            (CLIENT.0 - 200, CLIENT.0 - NARROW_MAX),
        ] {
            assert_eq!(lay(&mut d.form, (room, CLIENT.1)), (width, CLIENT.1));
            for it in &d.form.items {
                let r = it.rect;
                let right = match it.control {
                    Control::Check { .. } => r.x,
                    _ => r.right(),
                };
                assert!(right <= width - MARGIN, "{} ends at {right} in {width}", it.id);
            }
            for id in PATHS {
                let r = |id: &str| d.form.item(id).unwrap().rect;
                let b = r(&format!("{id}_browse"));
                assert_eq!(r(id).right() + BUTTON_GAP, b.x, "{id} keeps its gap");
                assert_eq!(b.right(), width - MARGIN);
            }
        }
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_eapdlg() {
        let theme =
            reprisekit::theme::Theme { access_keys: true, ..reprisekit::theme::Theme::default() };
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut d = dialog();
        tick_no_ca(&mut d);
        type_into(&mut d, "user", "alice");
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(&mut c, &text, &theme.paint(), &d.form, false, theme.fonts.size_px);
        reprisekit::raster::write_preview(&c, "wireless-eap.png");
    }
}
