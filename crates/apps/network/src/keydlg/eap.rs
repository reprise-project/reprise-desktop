//! The login an 802.1X ("WPA Enterprise") network asks for: the EAP method, its certificates and
//! the user's credentials, laid out on one page with the rows a method does not use greyed.
//! Remember off greys and empties the password row: the secret agent asks for the password at
//! each connect, so the first connect asks it there too. TLS keeps its key password row, empty
//! for a key that has none; one typed with Remember off is asked at each connect the same way.
//! A saved profile whose flags leave the method's secret to a running reprise-netagent greys its
//! row too, and the intro says it is asked for as the network connects, as the profile keeps no
//! value typed here.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::combo::ListItem;
use reprisekit::controls::form::{self, CHECK, Control, Form, Item};
use reprisekit::controls::formscroll::FormScroll;
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::{kit_tr, tr};

use crate::nm::{AgentLogin, CaSource, Eap, Enterprise, Inner, Psk, Ssid};

pub const CLIENT: (i32, i32) = (420, 507);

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
/// The most [`lay`] narrows the form by; past it the view scrolls across too.
const NARROW_MAX: i32 = 60;
const LABEL_DY: i32 = 4;
const PITCH: i32 = 28;

/// The intro's room above the first row, for a long SSID or the note that the agent asks.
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
const STATUS_Y: i32 = REMEMBER_Y + CHECK + 6;

const BTN_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const CANCEL_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const CONNECT_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

/// The path fields, each with its Browse... button `<id>_browse`.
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
    /// The radio it was raised for, which its login dials on.
    pub device: String,
    pub ssid: Ssid,
    pub ap: String,
    /// The network is in no scan: its profile probes for it by name.
    pub hidden: bool,
    pub form: Form,
    /// The rows scroll in a window held shorter than [`CLIENT`] at the text size, Connect and
    /// Cancel staying in its bottom-right corner.
    pub fit: FormScroll,
    /// The intro, warning or status lines changed since the last fit, which wraps them: the host
    /// fits the form again.
    pub refit: bool,
    /// The status line was just written, the same words again included: the host scrolls it into
    /// view ([`EapDialog::show_status`]).
    pub said: bool,
    /// The secrets the saved profile leaves to the agent.
    agent: AgentLogin,
    shared: bool,
}

impl EapDialog {
    pub fn new(device: &str, ssid: &Ssid, ap: &str) -> EapDialog {
        let intro = intro_lines(&ssid.to_string(), None);
        let intro: Vec<&str> = intro.iter().map(String::as_str).collect();
        let methods: Vec<&str> = Eap::ALL.iter().map(|m| m.label()).collect();
        let label = |id, y, text: &str| Item::label_at(id, MARGIN, y + LABEL_DY, LABEL_W, text);
        let items = vec![
            Item::lines(
                "intro",
                Rect::new(MARGIN, MARGIN, TEXT_W, INTRO_LINES * LINE_H),
                &intro,
            ),
            label("method_l", METHOD_Y, &tr!("eap-method")),
            Item::combo(
                "method",
                FIELD_X,
                METHOD_Y,
                FIELD_W,
                &methods,
                methods.len(),
            ),
            label("anon_l", ANON_Y, &tr!("eap-anonymous")),
            Item::edit("anon", field_r(ANON_Y, FIELD_W), "", true),
            label("ca_l", CA_Y, &tr!("eap-ca")),
            Item::edit("ca", field_r(CA_Y, PATH_W), "", true),
            browse("ca_browse", "ca", CA_Y),
            Item::check("system_ca", FIELD_X, SYSTEM_CA_Y, &tr!("eap-system-ca")),
            Item::check("no_ca", FIELD_X, NO_CA_Y, &tr!("eap-no-ca")),
            label("domain_l", DOMAIN_Y, &tr!("eap-domain")),
            Item::edit("domain", field_r(DOMAIN_Y, FIELD_W), "", true),
            Item::lines(
                "warning",
                Rect::new(MARGIN, WARNING_Y, TEXT_W, 2 * LINE_H),
                &[],
            ),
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
            super::status(STATUS_Y, TEXT_W),
            Item::button(
                "connect",
                Rect::new(CONNECT_X, BTN_Y, BUTTON_W, BUTTON_H),
                &tr!("eap-connect"),
                false,
                true,
            ),
            Item::button_at(
                "cancel",
                CANCEL_X,
                BTN_Y,
                BUTTON_W,
                &kit_tr!("cancel"),
                true,
            ),
        ];
        let mut d = EapDialog {
            device: device.into(),
            ssid: ssid.clone(),
            ap: ap.into(),
            hidden: false,
            form: super::armed(items),
            fit: FormScroll::new(&["connect", "cancel"], lay)
                .head(&["intro"])
                .inset(0, BTN_Y - (STATUS_Y + LINE_H)),
            refit: false,
            said: false,
            agent: AgentLogin::default(),
            shared: false,
        };
        d.sync_method();
        d
    }

    /// The login for a network whose saved profile isn't this user's alone (`shared`): its flags
    /// are every user's, so Remember stays greyed, checked as the profile keeps the secret
    /// (`remembered`).
    pub fn shared(mut self, shared: bool, remembered: bool) -> EapDialog {
        self.shared = shared;
        if shared {
            self.form.set_check("remember", remembered);
        }
        self.sync();
        self
    }

    /// The login for a saved profile that leaves `agent`'s secrets to the agent.
    pub fn asked_by_agent(mut self, agent: AgentLogin) -> EapDialog {
        self.set_asked(agent);
        self
    }

    /// Takes the secrets the agent asks for now; a row that greys loses what was typed in it.
    pub fn set_asked(&mut self, agent: AgentLogin) {
        let notes = self.notes();
        let greys = [
            ("password", agent.password && !self.agent.password),
            ("pkey_pw", agent.key_password && !self.agent.key_password),
        ];
        for (id, _) in greys.into_iter().filter(|(_, g)| *g) {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
        self.agent = agent;
        self.sync();
        self.noted(notes);
    }

    /// Whether the agent asks for the chosen method's secret.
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

    /// What the intro, warning and status lines say.
    fn notes(&self) -> [Vec<String>; 3] {
        ["intro", "warning", "status"].map(|id| match self.form.item(id).map(|it| &it.control) {
            Some(Control::Lines(lines)) => lines.clone(),
            _ => Vec::new(),
        })
    }

    /// Marks what changed in the lines since they said `before` ([`EapDialog::notes`]).
    fn noted(&mut self, before: [Vec<String>; 3]) {
        let now = self.notes();
        self.refit |= now != before;
        self.said |= now[2] != before[2] && !now[2].is_empty();
    }

    /// Scrolls the status line into view while the form scrolls. True when the form moved.
    pub fn show_status(&mut self) -> bool {
        let Some(r) = self.form.item("status").map(|it| self.form.flowed(it)) else {
            return false;
        };
        let r = self.form.units().rect(r);
        self.fit.show(&mut self.form, r)
    }

    fn take(&mut self, ev: form::Event) -> Outcome {
        if super::too_early(&mut self.form, &ev, || tr!("eap-retype")) {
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
                    && let Some(Control::Edit { edit, .. }) =
                        self.form.item_mut("password").map(|i| &mut i.control)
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
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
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

    /// The path in field `id`, if one was typed or picked.
    pub fn path_of(&self, id: &str) -> Option<PathBuf> {
        let t = self.form.edit_text(id);
        (!t.is_empty()).then(|| PathBuf::from(t))
    }

    /// Put `path` in path field `id`, as Browse... does.
    pub fn set_path(&mut self, id: &str, path: &Path) {
        let notes = self.notes();
        if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control) {
            *edit = TextEdit::new(path.to_string_lossy(), false);
        }
        self.sync();
        self.noted(notes);
    }

    /// The method's own inner methods in the Inner authentication list, keeping the pick when
    /// the new method offers it too; then the rows it greys.
    fn sync_method(&mut self) {
        let was = self
            .form
            .item("inner")
            .and_then(|i| match &i.control {
                Control::Combo(c) => c.items.get(c.selected).map(|it| it.text.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let choices = self.method().inner();
        if let Some(Control::Combo(c)) = self.form.item_mut("inner").map(|i| &mut i.control) {
            c.items = choices.iter().map(|m| ListItem::new(m.label())).collect();
            c.selected = choices.iter().position(|m| m.label() == was).unwrap_or(0);
        }
        self.sync();
    }

    /// Grey what the method and the CA check boxes leave unused, and the Connect button until
    /// the login is complete.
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
        for id in [
            "cert_l",
            "cert",
            "cert_browse",
            "pkey_l",
            "pkey",
            "pkey_browse",
        ] {
            self.form.set_enabled(id, tls);
        }
        for id in ["pkey_pw_l", "pkey_pw"] {
            self.form.set_enabled(id, tls && !asked);
        }
        let intro = intro_lines(&self.ssid.to_string(), asked.then_some(tls));
        self.form.set_lines("intro", &intro);
        for id in ["ca_l", "ca", "ca_browse"] {
            self.form.set_enabled(id, !no_ca && !system_ca);
        }
        for id in ["system_ca", "domain_l", "domain"] {
            self.form.set_enabled(id, !no_ca);
        }
        let ca_chosen = system_ca || !self.form.edit_text("ca").is_empty();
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
        let focused = self.form.focus() == self.form.index_of("connect");
        self.form.set_enabled("connect", ok);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !ok {
            self.form.focus_edge(false);
        }
    }

    /// Whether Remember this password is checked; off, the join saves the secret NOT_SAVED.
    pub fn remembered(&self) -> bool {
        self.form.checked("remember") == Some(true)
    }

    /// What the form says, once it says enough to log in: a username, a CA (file or system)
    /// with the server's domain or no CA on purpose, and a password (PEAP, TTLS, unless
    /// Remember is off) or a certificate and key (TLS). Paths must be absolute, as
    /// NetworkManager keeps them.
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
        let mut e = Enterprise {
            eap,
            ca,
            domain,
            identity: identity.into(),
            ..Enterprise::default()
        };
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
                e.client_cert = Some(self.absolute("cert")?);
                e.private_key = Some(self.absolute("pkey")?);
                e.private_key_password = typed("pkey_pw");
            }
        }
        Some(e)
    }

    fn domain(&self) -> &str {
        self.form.edit_text("domain").trim()
    }

    fn absolute(&self, id: &str) -> Option<PathBuf> {
        self.path_of(id).filter(|p| p.is_absolute())
    }

    pub fn wipe(&mut self) {
        for id in SECRETS {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
    }
}

/// Whether `domain` has two labels or more and is not a country's public suffix such as
/// `co.uk`: NetworkManager suffix-matches it against the server certificate, so a bare `com`
/// would accept any server the CA certified under it.
fn full_domain(domain: &str) -> bool {
    const SECOND_LEVEL: [&str; 10] = [
        "ac", "co", "com", "edu", "go", "gov", "ne", "net", "or", "org",
    ];
    match domain
        .split('.')
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()[..]
    {
        [_] | [] => false,
        [first, cc] => {
            !(cc.len() == 2 && SECOND_LEVEL.contains(&first.to_ascii_lowercase().as_str()))
        }
        _ => true,
    }
}

// Wipes both password fields however the dialog closes.
impl Drop for EapDialog {
    fn drop(&mut self) {
        self.wipe();
    }
}

/// The intro, with a sentence saying the password (`Some(false)`) or the private key password
/// (`Some(true)`) is asked for as the network connects.
fn intro_lines(ssid: &str, asked_key: Option<bool>) -> Vec<String> {
    let mut text = tr!("eap-intro", ssid = ssid);
    if let Some(key) = asked_key {
        let secret = if key { "key" } else { "password" };
        text = format!("{text} {}", tr!("eap-asked", secret = secret));
    }
    reprisekit::text::wrap_chars(&text, TEXT_COLS)
}

/// Lays the form out `room.0` wide, as far as [`NARROW_MAX`] under [`CLIENT`]: the notes and
/// fields narrow and the Browse..., Connect and Cancel buttons move left by as much.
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

/// The Browse... button `id` for the file field `field` names (a `browse-name` selector).
fn browse(id: &'static str, field: &str, y: i32) -> Item {
    Item::button_at(id, BROWSE_X, y - 2, BROWSE_W, &tr!("eap-browse"), true)
        .named(tr!("browse-name", field = field))
}

fn secret(id: &'static str, y: i32) -> Item {
    Item::new(
        id,
        field_r(y, FIELD_W),
        Control::Edit {
            edit: TextEdit::secret(),
            first: Cell::new(0),
            enabled: true,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Canvas;

    fn dialog() -> EapDialog {
        EapDialog::new("/dev/1", &"eduroam".into(), "/ap/8")
    }

    #[test]
    fn the_login_has_its_own_title_apart_from_the_network_list() {
        assert_eq!(EapDialog::window_title(), "Enterprise Network Login");
    }

    fn type_into(d: &mut EapDialog, id: &str, s: &str) {
        d.form.focus_id(id);
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Char(ch));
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
        match &d.form.item(id).unwrap().control {
            Control::Button { enabled, .. }
            | Control::Edit { enabled, .. }
            | Control::Label { enabled, .. }
            | Control::Check { enabled, .. } => *enabled,
            Control::Combo(c) => c.enabled,
            other => panic!("{id} is {other:?}"),
        }
    }

    fn inner_labels(d: &EapDialog) -> Vec<String> {
        match &d.form.item("inner").unwrap().control {
            Control::Combo(c) => c.items.iter().map(|i| i.text.clone()).collect(),
            other => panic!("{other:?}"),
        }
    }

    fn warning(d: &EapDialog) -> String {
        let Control::Lines(lines) = &d.form.item("warning").unwrap().control else {
            panic!("the warning is a note");
        };
        lines.join(" ")
    }

    /// The dialog fits its text under every interface and text size, with each warning shown.
    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut d = dialog();
            tick_no_ca(&mut d);
            pick(&mut d, "method", 1);
            let mut domain = dialog();
            tick(&mut domain, "system_ca");
            let mut asked = dialog().asked_by_agent(AgentLogin {
                password: false,
                key_password: true,
            });
            pick(&mut asked, "method", 2);
            vec![
                ("eap".into(), d.form.clone()),
                ("eap-domain".into(), domain.form.clone()),
                ("eap-asked".into(), asked.form.clone()),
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
    fn no_ca_greys_the_ca_row_and_shows_the_warning() {
        let mut d = dialog();
        assert!(live(&d, "ca") && live(&d, "ca_browse"));
        assert_eq!(
            d.form.item("warning").unwrap().control,
            Control::Lines(vec![])
        );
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
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::None,
            "a CA file alone does not log in"
        );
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
            assert_eq!(
                warning(&d),
                "Enter the server's full domain, such as radius.example.org."
            );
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
        let shown = |d: &EapDialog, id: &str| match &d.form.item(id).unwrap().control {
            Control::Edit { edit, .. } => edit.is_shown(),
            other => panic!("{id} is {other:?}"),
        };
        assert!(!shown(&d, "password") && !shown(&d, "pkey_pw"));
        tick(&mut d, "show");
        assert!(shown(&d, "password") && shown(&d, "pkey_pw"));
    }

    #[test]
    fn remember_off_greys_and_empties_the_password_but_not_the_key_password() {
        let mut d = dialog();
        assert_eq!(
            d.form.checked("remember"),
            Some(true),
            "Remember starts checked"
        );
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
        assert_eq!(
            d.form.edit_text("password"),
            "",
            "the typed password is wiped"
        );
        assert!(live(&d, "connect"), "no password is needed now");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("no login");
        };
        assert!(!d.remembered() && e.password.is_empty());
        pick(&mut d, "method", 2);
        assert!(
            live(&d, "pkey_pw"),
            "the key password stays: empty, the key has none"
        );
    }

    #[test]
    fn a_secret_the_agent_asks_for_greys_its_row_and_the_intro_says_so() {
        let intro = |d: &EapDialog| match &d.form.item("intro").unwrap().control {
            Control::Lines(lines) => lines.join(" "),
            other => panic!("the intro is {other:?}"),
        };
        let password = AgentLogin {
            password: true,
            key_password: false,
        };
        let mut d = dialog().asked_by_agent(password);
        assert!(!live(&d, "password") && !live(&d, "password_l"));
        assert!(
            intro(&d).ends_with("The password is asked for as it connects."),
            "{}",
            intro(&d)
        );
        tick_no_ca(&mut d);
        type_into(&mut d, "user", "alice");
        let Outcome::Connect(e) = d.event(form::Event::Default) else {
            panic!("the login needs no password the agent asks for");
        };
        assert!(e.password.is_empty());
        pick(&mut d, "method", 2);
        assert!(live(&d, "pkey_pw"), "the profile keeps its key password");
        assert!(
            intro(&d).ends_with("and then click Connect."),
            "{}",
            intro(&d)
        );
        let mut tls = dialog().asked_by_agent(AgentLogin {
            password: false,
            key_password: true,
        });
        pick(&mut tls, "method", 2);
        assert!(!live(&tls, "pkey_pw") && !live(&tls, "pkey_pw_l"));
        assert!(
            intro(&tls).ends_with("The key password is asked for as it connects."),
            "{}",
            intro(&tls)
        );
    }

    #[test]
    fn browse_asks_for_its_own_field() {
        let mut d = dialog();
        assert_eq!(
            d.event(form::Event::Pressed("ca_browse")),
            Outcome::Browse("ca")
        );
        assert_eq!(
            d.event(form::Event::Pressed("pkey_browse")),
            Outcome::Browse("pkey")
        );
        assert_eq!(d.event(form::Event::Pressed("cancel")), Outcome::Cancel);
        assert_eq!(d.event(form::Event::Cancel), Outcome::Cancel);
    }

    #[test]
    fn each_browse_button_names_its_own_field() {
        let d = dialog();
        let name = |id| d.form.item(id).unwrap().name.clone().unwrap();
        assert_eq!(name("ca_browse"), "Browse for the CA certificate");
        assert_eq!(name("cert_browse"), "Browse for the user certificate");
        assert_eq!(name("pkey_browse"), "Browse for the private key");
    }

    #[test]
    fn the_secrets_are_secret_fields_and_wipe_in_place() {
        let mut d = dialog();
        pick(&mut d, "method", 2);
        type_into(&mut d, "pkey_pw", "swordfish");
        pick(&mut d, "method", 0);
        type_into(&mut d, "password", "hunter22");
        for id in SECRETS {
            assert!(matches!(
                &d.form.item(id).unwrap().control,
                Control::Edit { edit, .. } if edit.is_secret()
            ));
        }
        d.wipe();
        assert_eq!(d.form.edit_text("password"), "");
        assert_eq!(d.form.edit_text("pkey_pw"), "");
    }

    #[test]
    fn the_rows_stack_inside_the_client() {
        let d = dialog();
        let r = |id: &str| d.form.item(id).unwrap().rect;
        let rows = [
            "method",
            "anon",
            "ca",
            "system_ca",
            "no_ca",
            "domain",
            "warning",
            "inner",
            "user",
            "password",
            "cert",
            "pkey",
            "pkey_pw",
            "show",
            "remember",
            "status",
            "connect",
        ];
        for asked in [None, Some(false), Some(true)] {
            let lines = intro_lines(&"x".repeat(32), asked).len() as i32;
            assert!(lines <= INTRO_LINES, "{asked:?}: {lines} lines");
        }
        assert!(r("method").y > r("intro").y + INTRO_LINES * LINE_H);
        for w in rows.windows(2) {
            assert!(r(w[1]).y > r(w[0]).y, "{} sits below {}", w[1], w[0]);
        }
        for id in PATHS {
            let b = r(&format!("{id}_browse"));
            assert!(r(id).right() < b.x, "{id}'s field ends before its button");
            assert_eq!(b.right(), CLIENT.0 - MARGIN);
        }
        assert_eq!(r("cancel").right(), CLIENT.0 - MARGIN);
        assert!(r("cancel").bottom() <= CLIENT.1);
        assert!(r("connect").y > r("pkey_pw").bottom());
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
                assert!(
                    right <= width - MARGIN,
                    "{} ends at {right} in {width}",
                    it.id
                );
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
        let theme = reprisekit::theme::Theme {
            access_keys: true,
            ..reprisekit::theme::Theme::default()
        };
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut d = dialog();
        tick_no_ca(&mut d);
        type_into(&mut d, "user", "alice");
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(
            &mut c,
            &text,
            &theme.paint(),
            &d.form,
            false,
            theme.fonts.size_px,
        );
        reprisekit::raster::write_preview(&c, "wireless-eap.png");
    }
}
