//! The VPN Properties sheets: WireGuard, OpenVPN, and any other plugin's `key = value` settings.

use std::cell::Cell;

use reprisekit::classic::widgets::BUTTON_H;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listbox::ListBox;
use reprisekit::controls::propsheet::{self, Buttons, PropSheet};
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::tr;

use crate::nm::{self, Psk};
use crate::ovpn;
use crate::wg::{self, Field};

pub const CLIENT: (i32, i32) = (420, 384);
pub fn tabs() -> [String; 2] {
    [tr!("vpn-tab-wireguard"), tr!("vpn-tab-peers")]
}
const TAB_IFACE: usize = 0;
const TAB_PEERS: usize = 1;

const LABEL_X: i32 = 18;
const LABEL_W: i32 = 104;
const FIELD_X: i32 = 124;
const FIELD_RIGHT: i32 = CLIENT.0 - 18;
const FIELD_W: i32 = FIELD_RIGHT - FIELD_X;
const FIELD_H: i32 = 20;
const ROW_Y: i32 = 46;
const PITCH: i32 = 30;
const LABEL_DY: i32 = 4;
const GEN_W: i32 = 75;

const LIST: Rect = Rect::new(LABEL_X, ROW_Y, 290, 82);
const SIDE_X: i32 = LABEL_X + 290 + 8;
const SIDE_W: i32 = FIELD_RIGHT - SIDE_X;
const GROUP: Rect = Rect::new(12, ROW_Y + 94, CLIENT.0 - 24, 176);
const PEER_LABEL_X: i32 = 26;
const PEER_FIELD_X: i32 = FIELD_X;
const PEER_FIELD_W: i32 = CLIENT.0 - 26 - PEER_FIELD_X;
const PEER_ROW_Y: i32 = GROUP.y + 22;
pub fn keep_cue() -> String {
    tr!("vpn-keep-key-cue")
}

/// The cue of a greyed VPN secret field: reprise-netagent asks for it at each connect.
pub fn asked_cue() -> String {
    tr!("vpn-asked-cue")
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Save(Box<wg::Config>),
    SavePlugin {
        name: String,
        data: Vec<(String, String)>,
    },
    SaveOpenVpn(Box<ovpn::Config>),
    /// The edit field to pick a file for.
    Browse(&'static str),
    /// The sheet stays open on the wrong field, and the host says why.
    Problem(String),
    Close,
}

fn edit(id: &'static str, x: i32, y: i32, w: i32, text: &str, secret: bool) -> Item {
    let mut e = if secret {
        TextEdit::secret()
    } else {
        TextEdit::new(text, false)
    };
    if secret {
        e.paste(text, &[]);
    }
    Item::new(
        id,
        Rect::new(x, y, w, FIELD_H),
        Control::Edit {
            edit: e,
            first: Cell::new(0),
            enabled: true,
        },
    )
}

/// The caret goes to the end; a secret field is wiped first.
fn set_field(f: &mut Form, id: &str, s: &str) {
    if let Some(Control::Edit { edit, first, .. }) = f.item_mut(id).map(|i| &mut i.control) {
        if edit.is_secret() {
            edit.wipe();
            edit.paste(s, &[]);
        } else {
            *edit = TextEdit::new(s, false);
        }
        first.set(0);
    }
}

fn set_cue(f: &mut Form, id: &str, cue: &str) {
    if let Some(Control::Edit { edit, .. }) = f.item_mut(id).map(|i| &mut i.control) {
        edit.set_cue(cue);
    }
}

/// What an empty preshared key field stands for. One shown here and cleared is dropped, not asked.
fn psk_cue(peer: &wg::Peer) -> String {
    if !peer.held_psk.is_empty() {
        String::new()
    } else if peer.psk_flags != 0 {
        asked_cue()
    } else if peer.keeps_psk() {
        keep_cue()
    } else {
        String::new()
    }
}

fn row_y(i: i32) -> i32 {
    ROW_Y + i * PITCH
}

fn label(id: &'static str, i: i32, text: &str) -> Item {
    Item::label_at(id, LABEL_X, row_y(i) + LABEL_DY, LABEL_W, text)
}

fn iface_page(cfg: &wg::Config) -> Form {
    let port = cfg.listen_port.map(|p| p.to_string()).unwrap_or_default();
    let note = tr!("wg-note");
    let mut f = Form::new(vec![
        label("name_l", 0, &tr!("vpn-connection-name")),
        edit("name", FIELD_X, row_y(0), FIELD_W, &cfg.name, false),
        label("iface_l", 1, &tr!("wg-interface")),
        edit("iface", FIELD_X, row_y(1), FIELD_W, &cfg.iface, false),
        label("key_l", 2, &tr!("wg-private-key")),
        edit(
            "key",
            FIELD_X,
            row_y(2),
            FIELD_W - GEN_W - 6,
            &cfg.private_key,
            true,
        ),
        Item::button_at(
            "generate",
            FIELD_RIGHT - GEN_W,
            row_y(2) - (BUTTON_H - FIELD_H) / 2,
            GEN_W,
            &tr!("wg-generate"),
            true,
        ),
        label("pub_l", 3, &tr!("wg-public-key")),
        Item::edit(
            "pub",
            Rect::new(FIELD_X, row_y(3), FIELD_W, FIELD_H),
            &wg::public_key(&cfg.private_key).unwrap_or_default(),
            true,
        )
        .read_only(),
        label("addr_l", 4, &tr!("wg-addresses")),
        edit(
            "addr",
            FIELD_X,
            row_y(4),
            FIELD_W,
            &wg::join(&cfg.addresses),
            false,
        ),
        label("dns_l", 5, &tr!("wg-dns")),
        edit(
            "dns",
            FIELD_X,
            row_y(5),
            FIELD_W,
            &wg::join(&cfg.dns),
            false,
        ),
        label("port_l", 6, &tr!("wg-listen-port")),
        edit("port", FIELD_X, row_y(6), 70, &port, false),
        Item::label_at(
            "port_hint",
            FIELD_X + 80,
            row_y(6) + LABEL_DY,
            FIELD_W - 80,
            &tr!("wg-port-hint"),
        ),
        Item::lines_at(
            "note",
            LABEL_X,
            row_y(7) + 8,
            FIELD_RIGHT - LABEL_X,
            &note.lines().collect::<Vec<_>>(),
        ),
    ]);
    if cfg.key_flags != 0 {
        if cfg.agent_key.is_empty() {
            set_cue(&mut f, "key", &asked_cue());
        }
        f.set_enabled("key", wg::typed(cfg.key_flags));
        f.set_enabled("generate", wg::typed(cfg.key_flags));
    } else if cfg.stored_key {
        set_cue(&mut f, "key", &keep_cue());
    }
    f
}

pub fn peer_line(i: usize, p: &wg::Peer) -> String {
    let what = if !p.endpoint.is_empty() {
        p.endpoint.clone()
    } else if !p.public_key.is_empty() {
        p.public_key.chars().take(16).collect::<String>() + "..."
    } else {
        tr!("wg-peer-new")
    };
    tr!("wg-peer-line", number = (i + 1).to_string(), what = what)
}

fn peer_label(id: &'static str, i: i32, text: &str) -> Item {
    Item::label_at(
        id,
        PEER_LABEL_X,
        PEER_ROW_Y + i * PITCH + LABEL_DY,
        96,
        text,
    )
}

fn peers_page(peers: &[wg::Peer]) -> Form {
    let lines: Vec<String> = peers
        .iter()
        .enumerate()
        .map(|(i, p)| peer_line(i, p))
        .collect();
    let selected = (!peers.is_empty()).then_some(0);
    Form::new(vec![
        Item::new(
            "peers",
            LIST,
            Control::ListBox {
                list: ListBox::new(lines, selected),
                icons: vec![],
            },
        )
        .named(tr!("wg-peer-list")),
        Item::button_at("add", SIDE_X, LIST.y, SIDE_W, &tr!("wg-add"), true),
        Item::button_at(
            "remove",
            SIDE_X,
            LIST.y + BUTTON_H + 6,
            SIDE_W,
            &tr!("wg-remove"),
            selected.is_some(),
        ),
        Item::group("peer_g", GROUP, &tr!("wg-peer-group")),
        peer_label("pk_l", 0, &tr!("wg-peer-public-key")),
        edit("pk", PEER_FIELD_X, PEER_ROW_Y, PEER_FIELD_W, "", false),
        peer_label("psk_l", 1, &tr!("wg-peer-preshared")),
        edit(
            "psk",
            PEER_FIELD_X,
            PEER_ROW_Y + PITCH,
            PEER_FIELD_W,
            "",
            true,
        ),
        peer_label("endpoint_l", 2, &tr!("wg-peer-endpoint")),
        edit(
            "endpoint",
            PEER_FIELD_X,
            PEER_ROW_Y + 2 * PITCH,
            PEER_FIELD_W,
            "",
            false,
        ),
        peer_label("allowed_l", 3, &tr!("wg-peer-allowed")),
        edit(
            "allowed",
            PEER_FIELD_X,
            PEER_ROW_Y + 3 * PITCH,
            PEER_FIELD_W,
            "",
            false,
        ),
        peer_label("keepalive_l", 4, &tr!("wg-peer-keepalive")),
        edit(
            "keepalive",
            PEER_FIELD_X,
            PEER_ROW_Y + 4 * PITCH,
            60,
            "",
            false,
        ),
        Item::label_at(
            "keepalive_hint",
            PEER_FIELD_X + 70,
            PEER_ROW_Y + 4 * PITCH + LABEL_DY,
            PEER_FIELD_W - 70,
            &tr!("wg-keepalive-hint"),
        ),
    ])
}

const PEER_FIELDS: [&str; 5] = ["pk", "psk", "endpoint", "allowed", "keepalive"];

/// The fields write through to `peers` on every change.
pub struct WgSheet {
    pub sheet: PropSheet,
    pub conn_path: Option<String>,
    peers: Vec<wg::Peer>,
    shown: Option<usize>,
    /// The sheet shows no MTU; a loaded or imported one rides along.
    mtu: Option<u32>,
    /// An import's routing lines, which the sheet shows no more than the MTU.
    peer_routes: Option<bool>,
    route_table: Option<u32>,
    fwmark: Option<u32>,
    stored_key: bool,
    key_flags: u32,
    agent_key: Psk,
}

impl WgSheet {
    pub fn new(cfg: &wg::Config, conn_path: Option<String>) -> WgSheet {
        let pages = vec![iface_page(cfg), peers_page(&cfg.peers)];
        let mut s = WgSheet {
            sheet: PropSheet::with_buttons(
                &tabs().each_ref().map(String::as_str),
                pages,
                CLIENT,
                Buttons::OkCancel,
            ),
            conn_path,
            peers: cfg.peers.clone(),
            shown: None,
            mtu: cfg.mtu,
            peer_routes: cfg.peer_routes,
            route_table: cfg.route_table,
            fwmark: cfg.fwmark,
            stored_key: cfg.stored_key,
            key_flags: cfg.key_flags,
            agent_key: cfg.agent_key.clone(),
        };
        s.show_peer((!cfg.peers.is_empty()).then_some(0));
        s.sheet.pages[TAB_IFACE].focus_id("name");
        s
    }

    pub fn fresh(existing: &[nm::Vpn], ifaces: &[String]) -> WgSheet {
        let n = (1..)
            .find(|n| {
                let name = format!("WireGuard {n}");
                !existing.iter().any(|v| v.name == name)
            })
            .unwrap_or(1);
        let cfg = wg::Config {
            name: format!("WireGuard {n}"),
            iface: wg::free_iface("wg0", ifaces),
            private_key: wg::generate_key().unwrap_or_default(),
            peers: vec![wg::Peer::default()],
            ..wg::Config::default()
        };
        WgSheet::new(&cfg, None)
    }

    pub fn window_title(&self) -> String {
        if self.conn_path.is_none() {
            tr!("vpn-wg-title-new")
        } else {
            tr!(
                "vpn-wg-title",
                name = self.sheet.pages[TAB_IFACE].edit_text("name")
            )
        }
    }

    fn peers_form(&mut self) -> &mut Form {
        &mut self.sheet.pages[TAB_PEERS]
    }

    fn show_peer(&mut self, i: Option<usize>) {
        self.shown = i.filter(|&i| i < self.peers.len());
        let peer = self
            .shown
            .map(|i| self.peers[i].clone())
            .unwrap_or_default();
        let live = self.shown.is_some();
        let f = self.peers_form();
        set_field(f, "pk", &peer.public_key);
        set_field(f, "psk", &peer.preshared_key);
        set_cue(f, "psk", &psk_cue(&peer));
        set_field(f, "endpoint", &peer.endpoint);
        set_field(f, "allowed", &wg::join(&peer.allowed_ips));
        set_field(
            f,
            "keepalive",
            &peer.keepalive.map(|k| k.to_string()).unwrap_or_default(),
        );
        for id in PEER_FIELDS {
            f.set_enabled(id, live);
        }
        f.set_enabled("psk", live && wg::typed(peer.psk_flags));
        f.set_enabled("remove", live);
    }

    fn sync_list(&mut self) {
        let lines: Vec<String> = self
            .peers
            .iter()
            .enumerate()
            .map(|(i, p)| peer_line(i, p))
            .collect();
        let shown = self.shown;
        if let Some(Control::ListBox { list, .. }) =
            self.peers_form().item_mut("peers").map(|i| &mut i.control)
        {
            list.items = lines;
            list.selected = shown;
            list.top = list.top.min(list.items.len().saturating_sub(1));
        }
    }

    fn take_peer_fields(&mut self) {
        let Some(i) = self.shown else {
            return;
        };
        let f = &self.sheet.pages[TAB_PEERS];
        let keepalive = f.edit_text("keepalive").trim();
        let peer = wg::Peer {
            public_key: f.edit_text("pk").trim().to_string(),
            preshared_key: Psk::new(f.edit_text("psk").trim()),
            endpoint: f.edit_text("endpoint").trim().to_string(),
            allowed_ips: wg::split(f.edit_text("allowed")),
            keepalive: keepalive.parse::<u16>().ok().filter(|&k| k != 0),
            ..self.peers[i].clone()
        };
        let cue = psk_cue(&peer);
        self.peers[i] = peer;
        set_cue(self.peers_form(), "psk", &cue);
    }

    pub fn config(&self) -> wg::Config {
        let f = &self.sheet.pages[TAB_IFACE];
        let port = f.edit_text("port").trim();
        wg::Config {
            name: f.edit_text("name").trim().to_string(),
            iface: f.edit_text("iface").trim().to_string(),
            private_key: Psk::new(f.edit_text("key").trim()),
            addresses: wg::split(f.edit_text("addr")),
            dns: wg::split(f.edit_text("dns")),
            listen_port: port.parse::<u16>().ok().filter(|&p| p != 0),
            mtu: self.mtu,
            peer_routes: self.peer_routes,
            route_table: self.route_table,
            fwmark: self.fwmark,
            peers: self.peers.clone(),
            stored_key: self.stored_key,
            key_flags: self.key_flags,
            agent_key: self.agent_key.clone(),
        }
    }

    /// Focuses a listen port that is no port and says so.
    fn wrong_port(&mut self) -> Option<Outcome> {
        let port = self.sheet.pages[TAB_IFACE].edit_text("port").trim();
        if port.is_empty() || port.parse::<u16>().is_ok_and(|p| p != 0) {
            return None;
        }
        self.sheet.open_tab(TAB_IFACE);
        self.sheet.pages[TAB_IFACE].focus_id("port");
        Some(Outcome::Problem(tr!("wg-check-port")))
    }

    /// The same for the shown peer's keepalive, before another peer takes its fields.
    fn wrong_keepalive(&mut self) -> Option<Outcome> {
        let i = self.shown?;
        let keepalive = self.sheet.pages[TAB_PEERS].edit_text("keepalive").trim();
        if keepalive.is_empty() || keepalive.parse::<u16>().is_ok() {
            return None;
        }
        self.sync_list();
        self.sheet.open_tab(TAB_PEERS);
        self.sheet.pages[TAB_PEERS].focus_id("keepalive");
        let number = (i + 1).to_string();
        Some(Outcome::Problem(tr!("wg-check-keepalive", number = number)))
    }

    fn focus_field(&mut self, field: Field) {
        let (tab, id, peer) = match field {
            Field::Name => (TAB_IFACE, "name", None),
            Field::Iface => (TAB_IFACE, "iface", None),
            Field::PrivateKey => (TAB_IFACE, "key", None),
            Field::Addresses => (TAB_IFACE, "addr", None),
            Field::Dns => (TAB_IFACE, "dns", None),
            Field::PublicKey(i) => (TAB_PEERS, "pk", Some(i)),
            Field::PresharedKey(i) => (TAB_PEERS, "psk", Some(i)),
            Field::Endpoint(i) => (TAB_PEERS, "endpoint", Some(i)),
            Field::AllowedIps(i) => (TAB_PEERS, "allowed", Some(i)),
        };
        if let Some(i) = peer {
            self.show_peer(Some(i));
            self.sync_list();
        }
        self.sheet.open_tab(tab);
        self.sheet.pages[tab].focus_id(id);
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::Cancel => Outcome::Close,
            propsheet::Event::Ok => {
                if let Some(wrong) = self.wrong_port().or_else(|| self.wrong_keepalive()) {
                    return wrong;
                }
                self.take_peer_fields();
                let cfg = self.config();
                match wg::check(&cfg) {
                    Some(p) => {
                        self.focus_field(p.field);
                        Outcome::Problem(p.text)
                    }
                    None => Outcome::Save(Box::new(cfg)),
                }
            }
            propsheet::Event::Page(TAB_IFACE, e) => self.iface_event(e),
            propsheet::Event::Page(TAB_PEERS, e) => self.peers_event(e),
            propsheet::Event::Redraw | propsheet::Event::Page(..) => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    fn iface_event(&mut self, e: form::Event) -> Outcome {
        let f = &mut self.sheet.pages[TAB_IFACE];
        match e {
            form::Event::Pressed("generate") => {
                if let Some(k) = wg::generate_key() {
                    set_field(f, "key", &k);
                }
                let public = wg::public_key(f.edit_text("key")).unwrap_or_default();
                f.show_edit_text("pub", &public);
                Outcome::Redraw
            }
            form::Event::Changed("key") => {
                let public = wg::public_key(f.edit_text("key")).unwrap_or_default();
                f.show_edit_text("pub", &public);
                Outcome::Redraw
            }
            form::Event::Default => self.event(propsheet::Event::Ok),
            form::Event::Cancel => Outcome::Close,
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }

    fn peers_event(&mut self, e: form::Event) -> Outcome {
        match e {
            form::Event::Changed("peers") => {
                if let Some(wrong) = self.wrong_keepalive() {
                    return wrong;
                }
                self.take_peer_fields();
                let picked = match self.peers_form().item("peers").map(|i| &i.control) {
                    Some(Control::ListBox { list, .. }) => list.selected,
                    _ => None,
                };
                self.show_peer(picked);
                self.sync_list();
                Outcome::Redraw
            }
            form::Event::Changed(id) if PEER_FIELDS.contains(&id) => {
                self.take_peer_fields();
                self.sync_list();
                Outcome::Redraw
            }
            form::Event::Pressed("add") => {
                if let Some(wrong) = self.wrong_keepalive() {
                    return wrong;
                }
                self.take_peer_fields();
                self.peers.push(wg::Peer::default());
                self.show_peer(Some(self.peers.len() - 1));
                self.sync_list();
                self.peers_form().focus_id("pk");
                Outcome::Redraw
            }
            form::Event::Pressed("remove") => {
                if let Some(i) = self.shown {
                    self.peers.remove(i);
                    let next = (!self.peers.is_empty()).then(|| i.min(self.peers.len() - 1));
                    self.show_peer(next);
                    self.sync_list();
                    self.peers_form()
                        .focus_id(if next.is_some() { "remove" } else { "add" });
                }
                Outcome::Redraw
            }
            form::Event::Default => self.event(propsheet::Event::Ok),
            form::Event::Cancel => Outcome::Close,
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

pub const PLUGIN_CLIENT: (i32, i32) = (380, 360);
const MEMO: Rect = Rect::new(LABEL_X, ROW_Y + 2 * PITCH + 18, PLUGIN_CLIENT.0 - 36, 176);

/// `key = value`, one a line.
pub fn data_text(data: &[(String, String)]) -> String {
    data.iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A line with no `=` is a key with an empty value.
pub fn parse_data(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| match l.split_once('=') {
            Some((k, v)) => (k.trim().to_string(), v.trim().to_string()),
            None => (l.to_string(), String::new()),
        })
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

pub struct PluginSheet {
    pub sheet: PropSheet,
    pub conn_path: String,
}

impl PluginSheet {
    pub fn new(conn_path: &str, name: &str, kind: &str, data: &[(String, String)]) -> PluginSheet {
        let w = PLUGIN_CLIENT.0 - 18 - FIELD_X;
        let page = Form::new(vec![
            label("name_l", 0, &tr!("vpn-connection-name")),
            edit("name", FIELD_X, row_y(0), w, name, false),
            label("kind_l", 1, &tr!("plugin-type")),
            Item::label_at(
                "kind",
                FIELD_X,
                row_y(1) + LABEL_DY,
                w,
                &nm::vpn_kind_label(kind),
            ),
            Item::label_at(
                "data_l",
                LABEL_X,
                ROW_Y + 2 * PITCH,
                PLUGIN_CLIENT.0 - 36,
                &tr!("plugin-settings"),
            ),
            Item::memo("data", MEMO, &data_text(data), true).enter_breaks(),
            Item::lines_at(
                "note",
                LABEL_X,
                MEMO.bottom() + 6,
                PLUGIN_CLIENT.0 - 36,
                &[&tr!("plugin-note")],
            ),
        ]);
        let mut sheet = PropSheet::with_buttons(
            &[&tr!("vpn-tab-general")],
            vec![page],
            PLUGIN_CLIENT,
            Buttons::OkCancel,
        );
        sheet.pages[0].focus_id("name");
        PluginSheet {
            sheet,
            conn_path: conn_path.to_string(),
        }
    }

    pub fn window_title(&self) -> String {
        tr!(
            "vpn-plugin-title",
            name = self.sheet.pages[0].edit_text("name")
        )
    }

    pub fn values(&self) -> (String, Vec<(String, String)>) {
        let f = &self.sheet.pages[0];
        let data = match f.item("data").map(|i| &i.control) {
            Some(Control::Memo(m)) => parse_data(&m.edit.text()),
            _ => vec![],
        };
        (f.edit_text("name").trim().to_string(), data)
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        let save = || {
            let (name, data) = self.values();
            if name.is_empty() {
                return Outcome::Problem(tr!("plugin-need-name"));
            }
            Outcome::SavePlugin { name, data }
        };
        match ev {
            propsheet::Event::Cancel | propsheet::Event::Page(_, form::Event::Cancel) => {
                Outcome::Close
            }
            propsheet::Event::Ok | propsheet::Event::Page(_, form::Event::Default) => save(),
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Page(_, form::Event::None) => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

pub fn ovpn_tabs() -> [String; 2] {
    [tr!("vpn-tab-general"), tr!("vpn-tab-authentication")]
}
const TAB_GENERAL: usize = 0;
const TAB_AUTH: usize = 1;
const BROWSE_W: i32 = 75;
pub fn keep_password_cue() -> String {
    tr!("vpn-keep-password-cue")
}

/// Empty when the type has no such secret or none is saved.
fn secret_cue(used: bool, greyed: bool, saved: bool) -> String {
    match (used, greyed, saved) {
        (false, _, _) => String::new(),
        (true, true, _) => asked_cue(),
        (true, false, true) => keep_password_cue(),
        (true, false, false) => String::new(),
    }
}
const STATIC_GROUP: Rect = Rect::new(12, ROW_Y + 4 * PITCH + 2, CLIENT.0 - 24, 4 * PITCH + 34);
const STATIC_ROW_Y: i32 = STATIC_GROUP.y + 22;

/// `browse` is a `browse-name` selector.
fn file_row(id: &'static str, browse: &'static str, y: i32, text: &str) -> [Item; 2] {
    [
        edit(id, FIELD_X, y, FIELD_W - BROWSE_W - 6, text, false),
        Item::button_at(
            browse,
            FIELD_RIGHT - BROWSE_W,
            y - (BUTTON_H - FIELD_H) / 2,
            BROWSE_W,
            &tr!("ovpn-browse"),
            true,
        )
        .named(tr!("browse-name", field = id)),
    ]
}

fn static_label(id: &'static str, i: i32, text: &str) -> Item {
    Item::label_at(
        id,
        PEER_LABEL_X,
        STATIC_ROW_Y + i * PITCH + LABEL_DY,
        FIELD_X - PEER_LABEL_X - 2,
        text,
    )
}

fn general_page(cfg: &ovpn::Config) -> Form {
    let labels: Vec<String> = ovpn::Auth::ALL.iter().map(|a| a.label()).collect();
    let types: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut f = Form::new(vec![
        label("name_l", 0, &tr!("vpn-connection-name")),
        edit("name", FIELD_X, row_y(0), FIELD_W, &cfg.name, false),
        label("gateway_l", 1, &tr!("ovpn-gateway")),
        edit("gateway", FIELD_X, row_y(1), FIELD_W, &cfg.gateway, false),
        label("type_l", 2, &tr!("ovpn-type")),
        Item::combo("type", FIELD_X, row_y(2), FIELD_W, &types, types.len()),
        label("user_l", 3, &tr!("ovpn-user")),
        edit("user", FIELD_X, row_y(3), FIELD_W, &cfg.user, false),
        label("password_l", 4, &tr!("ovpn-password")),
        edit("password", FIELD_X, row_y(4), FIELD_W, "", true),
        Item::lines_at(
            "note",
            LABEL_X,
            row_y(5) + 8,
            FIELD_RIGHT - LABEL_X,
            &tr!("ovpn-note").lines().collect::<Vec<_>>(),
        ),
    ]);
    f.set_combo("type", cfg.auth.index());
    f
}

fn auth_page(cfg: &ovpn::Config) -> Form {
    let mut items = vec![label("ca_l", 0, &tr!("ovpn-ca"))];
    items.extend(file_row("ca", "ca_browse", row_y(0), &cfg.ca));
    items.push(label("cert_l", 1, &tr!("ovpn-cert")));
    items.extend(file_row("cert", "cert_browse", row_y(1), &cfg.cert));
    items.push(label("key_l", 2, &tr!("ovpn-key")));
    items.extend(file_row("key", "key_browse", row_y(2), &cfg.key));
    items.push(label("keypass_l", 3, &tr!("ovpn-key-password")));
    items.push(edit("keypass", FIELD_X, row_y(3), FIELD_W, "", true));
    items.push(Item::group(
        "static_g",
        STATIC_GROUP,
        &tr!("ovpn-static-group"),
    ));
    items.push(static_label("static_l", 0, &tr!("ovpn-static-file")));
    items.extend(file_row(
        "static",
        "static_browse",
        STATIC_ROW_Y,
        &cfg.static_key,
    ));
    items.push(static_label("direction_l", 1, &tr!("ovpn-direction")));
    let none = tr!("ovpn-direction-none");
    let directions: Vec<&str> = std::iter::once(none.as_str())
        .chain(ovpn::DIRECTIONS)
        .collect();
    items.push(Item::combo(
        "direction",
        FIELD_X,
        STATIC_ROW_Y + PITCH,
        70,
        &directions,
        directions.len(),
    ));
    items.push(static_label("local_l", 2, &tr!("ovpn-local-ip")));
    items.push(edit(
        "local",
        FIELD_X,
        STATIC_ROW_Y + 2 * PITCH,
        FIELD_W - 12,
        &cfg.local_ip,
        false,
    ));
    items.push(static_label("remote_l", 3, &tr!("ovpn-remote-ip")));
    items.push(edit(
        "remote",
        FIELD_X,
        STATIC_ROW_Y + 3 * PITCH,
        FIELD_W - 12,
        &cfg.remote_ip,
        false,
    ));
    let mut f = Form::new(items);
    f.set_combo("direction", cfg.direction);
    f
}

const FILE_FIELDS: [(&str, &str); 4] = [
    ("ca_browse", "ca"),
    ("cert_browse", "cert"),
    ("key_browse", "key"),
    ("static_browse", "static"),
];

/// The type greys the fields it does not use; their values stay and are saved as they are.
pub struct OvpnSheet {
    pub sheet: PropSheet,
    pub conn_path: String,
    rest: Vec<(String, String)>,
    /// The password and the key's password: a secret agent asks for them at each connect.
    greyed: (bool, bool),
    /// Whether a password and a key's password are saved.
    saved: (bool, bool),
    held: Option<Vec<String>>,
}

impl OvpnSheet {
    pub fn new(conn_path: &str, cfg: &ovpn::Config) -> OvpnSheet {
        let pages = vec![general_page(cfg), auth_page(cfg)];
        let mut s = OvpnSheet {
            sheet: PropSheet::with_buttons(
                &ovpn_tabs().each_ref().map(String::as_str),
                pages,
                CLIENT,
                Buttons::OkCancel,
            ),
            conn_path: conn_path.to_string(),
            rest: cfg.rest.clone(),
            greyed: (cfg.greyed("password-flags"), cfg.greyed("cert-pass-flags")),
            saved: (cfg.saved("password-flags"), cfg.saved("cert-pass-flags")),
            held: cfg.held.clone(),
        };
        s.sync_enabled();
        s.sheet.pages[TAB_GENERAL].focus_id("name");
        s
    }

    pub fn window_title(&self) -> String {
        tr!(
            "vpn-ovpn-title",
            name = self.sheet.pages[TAB_GENERAL].edit_text("name")
        )
    }

    fn auth(&self) -> ovpn::Auth {
        let i = self.sheet.pages[TAB_GENERAL]
            .combo_selected("type")
            .unwrap_or(0);
        ovpn::Auth::ALL.get(i).copied().unwrap_or_default()
    }

    fn sync_enabled(&mut self) {
        let a = self.auth();
        let g = &mut self.sheet.pages[TAB_GENERAL];
        for id in ["user_l", "user", "password_l"] {
            g.set_enabled(id, a.user());
        }
        g.set_enabled("password", a.user() && !self.greyed.0);
        set_cue(
            g,
            "password",
            &secret_cue(a.user(), self.greyed.0, self.saved.0),
        );
        let p = &mut self.sheet.pages[TAB_AUTH];
        for id in ["ca_l", "ca", "ca_browse"] {
            p.set_enabled(id, a.ca());
        }
        for id in [
            "cert_l",
            "cert",
            "cert_browse",
            "key_l",
            "key",
            "key_browse",
            "keypass_l",
        ] {
            p.set_enabled(id, a.certs());
        }
        p.set_enabled("keypass", a.certs() && !self.greyed.1);
        set_cue(
            p,
            "keypass",
            &secret_cue(a.certs(), self.greyed.1, self.saved.1),
        );
        for id in [
            "static_l",
            "static",
            "static_browse",
            "direction_l",
            "direction",
            "local_l",
            "local",
            "remote_l",
            "remote",
        ] {
            p.set_enabled(id, a == ovpn::Auth::StaticKey);
        }
    }

    pub fn config(&self) -> ovpn::Config {
        let g = &self.sheet.pages[TAB_GENERAL];
        let p = &self.sheet.pages[TAB_AUTH];
        let t = |f: &Form, id| f.edit_text(id).trim().to_string();
        ovpn::Config {
            name: t(g, "name"),
            gateway: t(g, "gateway"),
            auth: self.auth(),
            user: t(g, "user"),
            password: Psk::new(g.edit_text("password")),
            ca: t(p, "ca"),
            cert: t(p, "cert"),
            key: t(p, "key"),
            cert_pass: Psk::new(p.edit_text("keypass")),
            static_key: t(p, "static"),
            direction: p.combo_selected("direction").unwrap_or(0),
            local_ip: t(p, "local"),
            remote_ip: t(p, "remote"),
            rest: self.rest.clone(),
            held: self.held.clone(),
        }
    }

    pub fn path_of(&self, id: &str) -> Option<std::path::PathBuf> {
        let t = self.sheet.pages[TAB_AUTH].edit_text(id).trim();
        (!t.is_empty()).then(|| t.into())
    }

    pub fn set_path(&mut self, id: &str, path: &str) {
        let p = &mut self.sheet.pages[TAB_AUTH];
        set_field(p, id, path);
        p.focus_id(id);
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::Cancel | propsheet::Event::Page(_, form::Event::Cancel) => {
                Outcome::Close
            }
            propsheet::Event::Ok | propsheet::Event::Page(_, form::Event::Default) => {
                let cfg = self.config();
                match ovpn::check(&cfg) {
                    Some((id, text)) => {
                        let tab = if ["name", "gateway", "user", "password"].contains(&id) {
                            TAB_GENERAL
                        } else {
                            TAB_AUTH
                        };
                        self.sheet.open_tab(tab);
                        self.sheet.pages[tab].focus_id(id);
                        Outcome::Problem(text)
                    }
                    None => Outcome::SaveOpenVpn(Box::new(cfg)),
                }
            }
            propsheet::Event::Page(TAB_GENERAL, form::Event::Changed("type")) => {
                self.sync_enabled();
                Outcome::Redraw
            }
            propsheet::Event::Page(TAB_AUTH, form::Event::Pressed(b)) => FILE_FIELDS
                .iter()
                .find(|(button, _)| *button == b)
                .map_or(Outcome::Redraw, |(_, id)| Outcome::Browse(id)),
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Page(_, form::Event::None) => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::raster::Canvas;

    const KEY_A: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    const KEY_B: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";

    fn cfg() -> wg::Config {
        wg::Config {
            name: "Away".into(),
            iface: "wg0".into(),
            private_key: Psk::new(KEY_A),
            addresses: vec!["10.0.0.2/24".into()],
            dns: vec!["10.0.0.1".into()],
            listen_port: Some(51820),
            mtu: Some(1380),
            peer_routes: Some(false),
            route_table: Some(1234),
            fwmark: Some(51820),
            peers: vec![wg::Peer {
                public_key: KEY_B.into(),
                endpoint: "vpn.example.org:51820".into(),
                allowed_ips: vec!["0.0.0.0/0".into()],
                keepalive: Some(25),
                ..wg::Peer::default()
            }],
            ..wg::Config::default()
        }
    }

    /// A profile whose keys NetworkManager would not give out.
    fn kept() -> wg::Config {
        let mut c = cfg();
        c.private_key = Psk::new("");
        c.stored_key = true;
        c.peers[0].stored_psk = true;
        c.peers[0].saved_key = KEY_B.into();
        c
    }

    fn cue_of<'a>(f: &'a Form, id: &str) -> &'a str {
        match f.item(id).map(|i| &i.control) {
            Some(Control::Edit { edit, .. }) => edit.cue(),
            _ => "",
        }
    }

    #[test]
    fn the_sheets_fit_their_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let wg = WgSheet::new(&cfg(), None).sheet.pages;
            let plugin = PluginSheet::new("/Settings/3", "Work", "openvpn", &[])
                .sheet
                .pages;
            let openvpn = OvpnSheet::new("/Settings/5", &ovpn_cfg()).sheet.pages;
            tabs()
                .into_iter()
                .zip(wg)
                .chain(plugin.into_iter().map(|p| ("plugin".into(), p)))
                .chain(ovpn_tabs().into_iter().zip(openvpn))
                .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn empty_stored_key_fields_say_they_keep_the_saved_key() {
        let s = WgSheet::new(&kept(), Some("/Settings/4".into()));
        assert_eq!(cue_of(&s.sheet.pages[TAB_IFACE], "key"), keep_cue());
        assert_eq!(cue_of(&s.sheet.pages[TAB_PEERS], "psk"), keep_cue());
        let s = WgSheet::new(&cfg(), Some("/Settings/4".into()));
        assert_eq!(cue_of(&s.sheet.pages[TAB_IFACE], "key"), "");
        assert_eq!(cue_of(&s.sheet.pages[TAB_PEERS], "psk"), "");
    }

    #[test]
    fn ok_on_untouched_stored_keys_saves_them_as_kept() {
        let mut s = WgSheet::new(&kept(), Some("/Settings/4".into()));
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::Save(Box::new(kept()))
        );
    }

    #[test]
    fn a_new_preshared_key_beside_a_kept_private_key_asks_for_both() {
        let mut s = WgSheet::new(&kept(), Some("/Settings/4".into()));
        set_field(&mut s.sheet.pages[TAB_PEERS], "psk", KEY_A);
        s.take_peer_fields();
        assert!(matches!(s.event(propsheet::Event::Ok), Outcome::Problem(_)));
        assert_eq!(
            s.sheet.tabs.open, TAB_IFACE,
            "the sheet turns to the private key"
        );
        let f = &s.sheet.pages[TAB_IFACE];
        assert_eq!(f.focus(), f.index_of("key"));
    }

    fn edit_peer(s: &mut WgSheet, id: &'static str, text: &str) {
        set_field(&mut s.sheet.pages[TAB_PEERS], id, text);
        let changed = form::Event::Changed(id);
        s.event(propsheet::Event::Page(TAB_PEERS, changed));
    }

    #[test]
    fn a_stored_preshared_key_is_kept_with_its_own_public_key_alone() {
        let mut s = WgSheet::new(&kept(), Some("/Settings/4".into()));
        for (public_key, keeps, cue) in [(KEY_A, false, String::new()), (KEY_B, true, keep_cue())] {
            edit_peer(&mut s, "pk", public_key);
            assert_eq!(s.config().peers[0].keeps_psk(), keeps, "{public_key}");
            assert_eq!(cue_of(&s.sheet.pages[TAB_PEERS], "psk"), cue);
        }
    }

    fn type_into(f: &mut Form, id: &str, s: &str) -> form::Event {
        f.focus_id(id);
        let mut last = form::Event::None;
        for ch in s.chars() {
            last = f.key(form::Key::Char(ch));
        }
        last
    }

    fn shown_key(s: &WgSheet) -> String {
        s.sheet.pages[TAB_IFACE].edit_text("pub").to_string()
    }

    #[test]
    fn the_public_key_can_be_copied_but_not_edited() {
        const PUBLIC_A: &str = "HIgo9xNzJMWLKASShiTqIybxZ0U3wGLiUeJ1PKf8ykw=";
        let mut s = WgSheet::new(&cfg(), None);
        let copied = |s: &mut WgSheet| {
            let f = &mut s.sheet.pages[TAB_IFACE];
            f.focus_id("pub");
            f.key(form::Key::Edit(reprisekit::textedit::EditKey::SelectAll));
            f.focused_edit().and_then(|e| e.copy_text())
        };
        assert_eq!(copied(&mut s).as_deref(), Some(PUBLIC_A));
        type_into(&mut s.sheet.pages[TAB_IFACE], "pub", "x");
        assert_eq!(copied(&mut s).as_deref(), Some(PUBLIC_A));

        s.event(propsheet::Event::Page(
            TAB_IFACE,
            form::Event::Pressed("generate"),
        ));
        let public = shown_key(&s);
        assert_ne!(public, PUBLIC_A);
        type_into(&mut s.sheet.pages[TAB_IFACE], "pub", "x");
        assert_eq!(copied(&mut s), Some(public), "still read-only");
    }

    #[test]
    fn a_wrong_port_or_keepalive_keeps_the_sheet_open_on_it() {
        let port = tr!("wg-check-port");
        let keepalive = tr!("wg-check-keepalive", number = "1");
        for (tab, id, typed, problem) in [
            (TAB_IFACE, "port", "70000", Some(&port)),
            (TAB_IFACE, "port", "5182O", Some(&port)),
            (TAB_IFACE, "port", "0", Some(&port)),
            (TAB_IFACE, "port", "", None),
            (TAB_IFACE, "port", " 65535 ", None),
            (TAB_PEERS, "keepalive", "25s", Some(&keepalive)),
            (TAB_PEERS, "keepalive", "70000", Some(&keepalive)),
            (TAB_PEERS, "keepalive", "0", None),
            (TAB_PEERS, "keepalive", "", None),
        ] {
            let mut s = WgSheet::new(&cfg(), None);
            set_field(&mut s.sheet.pages[tab], id, typed);
            let out = s.event(propsheet::Event::Ok);
            let Some(problem) = problem else {
                assert!(matches!(out, Outcome::Save(_)), "{id} {typed:?}: {out:?}");
                continue;
            };
            assert_eq!(out, Outcome::Problem(problem.clone()), "{id} {typed:?}");
            assert_eq!(s.sheet.tabs.open, tab);
            let f = &s.sheet.pages[tab];
            assert_eq!(f.focus(), f.index_of(id));
            assert_eq!(f.edit_text(id), typed);
        }
    }

    #[test]
    fn a_wrong_keepalive_keeps_its_peer_shown() {
        let mut c = cfg();
        c.peers.push(wg::Peer::default());
        let mut s = WgSheet::new(&c, None);
        set_field(&mut s.sheet.pages[TAB_PEERS], "keepalive", "25s");
        s.sheet.pages[TAB_PEERS].select_list("peers", Some(1));
        for ev in [form::Event::Changed("peers"), form::Event::Pressed("add")] {
            let out = s.event(propsheet::Event::Page(TAB_PEERS, ev));
            assert!(matches!(out, Outcome::Problem(_)), "{ev:?}: {out:?}");
            assert_eq!((s.shown, s.peers.len()), (Some(0), 2));
            let f = &s.sheet.pages[TAB_PEERS];
            assert_eq!(f.edit_text("keepalive"), "25s");
            match f.item("peers").map(|i| &i.control) {
                Some(Control::ListBox { list, .. }) => assert_eq!(list.selected, Some(0)),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn ok_hands_back_the_connection_as_it_was_loaded() {
        let mut s = WgSheet::new(&cfg(), Some("/Settings/4".into()));
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::Save(Box::new(cfg()))
        );
        assert_eq!(s.window_title(), "Away Properties");
    }

    #[test]
    fn generate_puts_a_new_key_in_and_shows_its_public_half() {
        let mut s = WgSheet::new(&cfg(), None);
        s.event(propsheet::Event::Page(
            TAB_IFACE,
            form::Event::Pressed("generate"),
        ));
        let key = s.sheet.pages[TAB_IFACE].edit_text("key").to_string();
        assert_ne!(key, KEY_A);
        assert_eq!(Some(shown_key(&s)), wg::public_key(&key));
    }

    #[test]
    fn peers_are_added_edited_and_removed_through_the_list() {
        let mut s = WgSheet::new(&cfg(), None);
        let page = |s: &mut WgSheet, e| s.event(propsheet::Event::Page(TAB_PEERS, e));
        page(&mut s, form::Event::Pressed("add"));
        assert_eq!(s.shown, Some(1));
        let ev = type_into(&mut s.sheet.pages[TAB_PEERS], "pk", KEY_A);
        page(&mut s, ev);
        let ev = type_into(&mut s.sheet.pages[TAB_PEERS], "allowed", "10.9.0.0/16");
        page(&mut s, ev);
        let lines = match &s.sheet.pages[TAB_PEERS].item("peers").unwrap().control {
            Control::ListBox { list, .. } => list.items.clone(),
            _ => vec![],
        };
        assert_eq!(
            lines,
            [
                "Peer 1: vpn.example.org:51820",
                "Peer 2: yAnz5TF+lXXJte14..."
            ]
        );
        let saved = match s.event(propsheet::Event::Ok) {
            Outcome::Save(c) => c,
            other => panic!("{other:?}"),
        };
        assert_eq!(saved.peers.len(), 2);
        assert_eq!(saved.peers[1].allowed_ips, ["10.9.0.0/16"]);
        s.show_peer(Some(0));
        page(&mut s, form::Event::Pressed("remove"));
        assert_eq!(s.peers.len(), 1);
        assert_eq!(s.sheet.pages[TAB_PEERS].edit_text("pk"), KEY_A);
        page(&mut s, form::Event::Pressed("remove"));
        assert!(s.peers.is_empty());
        assert!(matches!(
            s.sheet.pages[TAB_PEERS].item("pk").unwrap().control,
            Control::Edit { enabled: false, .. }
        ));
    }

    #[test]
    fn a_bad_field_keeps_the_sheet_open_on_it() {
        let mut s = WgSheet::new(&cfg(), None);
        set_field(&mut s.sheet.pages[TAB_PEERS], "endpoint", "nowhere");
        s.take_peer_fields();
        let out = s.event(propsheet::Event::Ok);
        assert_eq!(
            out,
            Outcome::Problem(
                "Peer 1's endpoint must be host:port, such as vpn.example.org:51820.".into()
            )
        );
        assert_eq!(s.sheet.tabs.open, TAB_PEERS);
        let f = &s.sheet.pages[TAB_PEERS];
        assert_eq!(f.focus(), f.index_of("endpoint"));
    }

    #[test]
    fn a_fresh_sheet_has_a_key_a_free_name_and_one_peer() {
        let saved = |name: &str, iface: &str| nm::Vpn {
            name: name.into(),
            iface: iface.into(),
            ..nm::Vpn::default()
        };
        let fresh = |taken: &[nm::Vpn]| {
            let ifaces: Vec<String> = taken.iter().map(|v| v.iface.clone()).collect();
            WgSheet::fresh(taken, &ifaces).config()
        };
        let c = fresh(&[saved("Home", "wg0"), saved("Office", "wg2")]);
        assert_eq!((&*c.name, &*c.iface), ("WireGuard 1", "wg1"));
        let c = fresh(&[saved("WireGuard 1", "away")]);
        assert_eq!((&*c.name, &*c.iface), ("WireGuard 2", "wg0"));
        assert!(wg::decode_key(&c.private_key).is_some());
        assert_eq!(c.peers.len(), 1);
    }

    #[test]
    fn plugin_settings_round_trip_through_the_memo() {
        let data = vec![
            ("dev".to_string(), "tun".to_string()),
            ("remote".to_string(), "vpn.example.org".to_string()),
        ];
        assert_eq!(data_text(&data), "dev = tun\nremote = vpn.example.org");
        assert_eq!(parse_data(&data_text(&data)), data);
        assert_eq!(
            parse_data("a=1\n\n  flag  \n= x\n"),
            [
                ("a".to_string(), "1".to_string()),
                ("flag".into(), "".into())
            ]
        );
        let mut s = PluginSheet::new("/Settings/3", "Work", "openvpn", &data);
        assert_eq!(s.window_title(), "Work Properties");
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::SavePlugin {
                name: "Work".into(),
                data
            }
        );
    }

    #[test]
    fn enter_in_the_settings_memo_starts_a_line_and_ctrl_enter_saves() {
        let data = vec![("dev".to_string(), "tun".to_string())];
        let mut s = PluginSheet::new("/Settings/3", "Work", "vpnc", &data);
        s.sheet.pages[0].focus_id("data");
        s.sheet.key(
            form::Key::DocEdge {
                end: true,
                select: false,
            },
            None,
        );
        let ev = s.sheet.key(form::Key::Enter, None);
        assert_eq!(s.event(ev), Outcome::Redraw);
        for ch in "mtu=1400".chars() {
            s.sheet.key(form::Key::Char(ch), None);
        }
        let ev = s.sheet.key(form::Key::NewLine, None);
        assert_eq!(
            s.event(ev),
            Outcome::SavePlugin {
                name: "Work".into(),
                data: vec![
                    ("dev".to_string(), "tun".to_string()),
                    ("mtu".into(), "1400".into())
                ]
            }
        );
    }

    /// Clear of the button row, too.
    #[test]
    fn the_pages_fit_the_sheet() {
        let s = WgSheet::new(&cfg(), None);
        let o = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        let page_bottom = CLIENT.1 - 36;
        for page in s.sheet.pages.iter().chain(&o.sheet.pages) {
            for item in &page.items {
                if matches!(item.id, propsheet::OK | propsheet::CANCEL) {
                    continue;
                }
                let r = item.rect;
                assert!(
                    r.x >= 6 && r.right() <= CLIENT.0 - 6 && r.bottom() <= page_bottom,
                    "{} at {r:?} is outside the page",
                    item.id
                );
            }
        }
    }

    #[test]
    fn the_wireguard_page_draws_its_fields() {
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let s = WgSheet::new(&cfg(), None);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(
            &mut c,
            &text,
            &theme.paint(),
            &s.sheet,
            true,
            theme.fonts.size_px,
        );
        let f = &s.sheet.pages[TAB_IFACE];
        let key = f.item("key").unwrap().rect;
        let field = |r: Rect| (r.x + 4..r.right() - 4).map(move |x| (x, r.y + r.height / 2));
        // The bullets put dark ink on the middle row of the window-coloured field.
        assert_eq!(
            c.get(key.x + 3, key.y + 3) & 0xffffff,
            theme.colors.window.argb() & 0xffffff,
            "the key field's face is the window colour"
        );
        assert!(
            field(key).any(|(x, y)| c.get(x, y) & 0xffffff == 0),
            "the key's bullets are drawn"
        );
        let generate = f.item("generate").unwrap().rect;
        assert_eq!(
            c.get(generate.x, generate.y) & 0xffffff,
            theme.colors.button_hilight.argb() & 0xffffff,
            "Generate's raised top-left edge"
        );
        let public = f.item("pub").unwrap().rect;
        assert!(
            (public.x..public.right())
                .any(|x| c.get(x, public.y + 6) & 0xffffff
                    == theme.colors.button_text.argb() & 0xffffff),
            "the public key's ink"
        );
    }

    fn ovpn_cfg() -> ovpn::Config {
        let mut cfg = ovpn::from_data(
            "Office",
            &[
                ("connection-type".into(), "password-tls".into()),
                ("remote".into(), "vpn.example.org:1194".into()),
                ("username".into(), "u".into()),
                ("ca".into(), "/srv/vpn/ca.crt".into()),
                ("cert".into(), "/srv/vpn/u.crt".into()),
                ("key".into(), "/srv/vpn/u.key".into()),
                ("dev".into(), "tun".into()),
            ],
        );
        cfg.held = Some(vec!["cert-pass".into(), "password".into()]);
        cfg
    }

    fn live(f: &Form, id: &str) -> bool {
        match &f.item(id).unwrap().control {
            Control::Edit { enabled, .. } | Control::Button { enabled, .. } => *enabled,
            Control::Combo(c) => c.enabled,
            other => panic!("{id} is {other:?}"),
        }
    }

    #[test]
    fn ok_on_an_untouched_openvpn_sheet_saves_it_as_loaded() {
        let mut s = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        assert_eq!(s.window_title(), "Office Properties");
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::SaveOpenVpn(Box::new(ovpn_cfg()))
        );
        assert_eq!(
            cue_of(&s.sheet.pages[TAB_GENERAL], "password"),
            keep_password_cue()
        );
    }

    fn secret_cues(s: &OvpnSheet) -> (String, String) {
        (
            cue_of(&s.sheet.pages[TAB_GENERAL], "password").to_string(),
            cue_of(&s.sheet.pages[TAB_AUTH], "keypass").to_string(),
        )
    }

    #[test]
    fn each_type_cues_only_the_saved_secrets_it_uses() {
        let keep = keep_password_cue;
        let none = String::new;
        let cases = [
            (ovpn::Auth::Tls, (none(), keep())),
            (ovpn::Auth::Password, (keep(), none())),
            (ovpn::Auth::PasswordTls, (keep(), keep())),
            (ovpn::Auth::StaticKey, (none(), none())),
        ];
        for (auth, cues) in cases {
            let mut cfg = ovpn_cfg();
            cfg.auth = auth;
            assert_eq!(
                secret_cues(&OvpnSheet::new("/Settings/5", &cfg)),
                cues,
                "{auth:?}"
            );
            cfg.held = Some(vec![]);
            assert_eq!(
                secret_cues(&OvpnSheet::new("/Settings/5", &cfg)),
                (none(), none()),
                "{auth:?} with nothing saved"
            );
        }
    }

    #[test]
    fn a_certificate_profile_without_a_password_has_no_password_cue() {
        let cfg = ovpn::from_data(
            "Office",
            &[
                ("connection-type".into(), "tls".into()),
                ("remote".into(), "vpn.example.org".into()),
                ("password-flags".into(), "2".into()),
            ],
        );
        let s = OvpnSheet::new("/Settings/5", &cfg);
        assert_eq!(secret_cues(&s), (String::new(), String::new()));
    }

    #[test]
    fn a_type_change_moves_the_cues_with_it() {
        let mut cfg = ovpn_cfg();
        cfg.auth = ovpn::Auth::Tls;
        let mut s = OvpnSheet::new("/Settings/5", &cfg);
        s.sheet.pages[TAB_GENERAL].set_combo("type", ovpn::Auth::Password.index());
        s.event(propsheet::Event::Page(
            TAB_GENERAL,
            form::Event::Changed("type"),
        ));
        assert_eq!(secret_cues(&s), (keep_password_cue(), String::new()));
    }

    #[test]
    fn a_password_asked_at_each_connect_is_greyed_and_a_kept_one_can_be_retyped() {
        let mut kept = ovpn_cfg();
        kept.rest.push(("password-flags".into(), "1".into()));
        let s = OvpnSheet::new("/Settings/5", &kept);
        let g = &s.sheet.pages[TAB_GENERAL];
        assert_eq!(cue_of(g, "password"), keep_password_cue());
        assert!(live(g, "password"));
        let mut cfg = ovpn_cfg();
        cfg.rest.push(("password-flags".into(), "2".into()));
        let mut s = OvpnSheet::new("/Settings/5", &cfg);
        let g = &s.sheet.pages[TAB_GENERAL];
        assert_eq!(cue_of(g, "password"), "Asked when it connects");
        assert!(!live(g, "password"));
        let a = &s.sheet.pages[TAB_AUTH];
        assert_eq!(cue_of(a, "keypass"), keep_password_cue());
        assert!(live(a, "keypass"));
        assert!(
            matches!(s.event(propsheet::Event::Ok), Outcome::SaveOpenVpn(_)),
            "OK saves without a password"
        );
    }

    #[test]
    fn keys_asked_at_each_connect_are_greyed_and_say_they_are_asked() {
        let mut c = cfg();
        c.key_flags = 2;
        c.peers[0].psk_flags = 2;
        let mut s = WgSheet::new(&c, Some("/Settings/4".into()));
        let f = &s.sheet.pages[TAB_IFACE];
        assert_eq!(cue_of(f, "key"), asked_cue());
        assert!(!live(f, "key") && !live(f, "generate"));
        let p = &s.sheet.pages[TAB_PEERS];
        assert_eq!(cue_of(p, "psk"), asked_cue());
        assert!(!live(p, "psk"));
        s.take_peer_fields();
        assert_eq!(s.config().key_flags, 2);
        assert_eq!(s.config().peers[0].psk_flags, 2);
    }

    #[test]
    fn keys_the_keyring_keeps_can_be_typed_again_and_keep_flags_1() {
        let mut c = cfg();
        c.private_key = Psk::new("");
        c.key_flags = 1;
        c.peers[0].psk_flags = 1;
        let mut s = WgSheet::new(&c, Some("/Settings/4".into()));
        let f = &s.sheet.pages[TAB_IFACE];
        assert_eq!(cue_of(f, "key"), asked_cue());
        assert!(live(f, "key") && live(f, "generate"));
        assert!(live(&s.sheet.pages[TAB_PEERS], "psk"));
        set_field(&mut s.sheet.pages[TAB_IFACE], "key", KEY_A);
        set_field(&mut s.sheet.pages[TAB_PEERS], "psk", KEY_B);
        s.take_peer_fields();
        let out = s.config();
        assert_eq!((out.key_flags, out.peers[0].psk_flags), (1, 1));
        assert_eq!(&*out.private_key, KEY_A);
        assert_eq!(&*out.peers[0].preshared_key, KEY_B);
    }

    #[test]
    fn an_agent_held_preshared_key_that_is_cleared_goes_whatever_became_of_the_public_key() {
        let mut c = cfg();
        c.key_flags = 1;
        c.agent_key = Psk::new(KEY_A);
        c.peers[0].psk_flags = 1;
        c.peers[0].preshared_key = Psk::new(KEY_A);
        c.peers[0].held_psk = Psk::new(KEY_A);
        c.peers[0].saved_key = KEY_B.into();
        let sent = |s: &WgSheet| {
            let text = |v: &zbus::Variant| String::try_from(v.clone()).unwrap();
            let wireguard = &wg::settings(&s.config(), None)["wireguard"];
            let peers = Vec::<std::collections::HashMap<String, zbus::Variant>>::try_from(
                wireguard["peers"].clone(),
            )
            .unwrap();
            (
                peers[0].get("preshared-key").map(text),
                u32::try_from(peers[0]["preshared-key-flags"].clone()).unwrap(),
                wireguard.get("private-key").map(text),
            )
        };
        let key = || Some(KEY_A.to_string());
        for (public_key, untouched) in [(KEY_B, (None, 1, None)), (KEY_A, (key(), 1, None))] {
            let mut s = WgSheet::new(&c, Some("/Settings/4".into()));
            for (page, id) in [(TAB_IFACE, "key"), (TAB_PEERS, "psk")] {
                let cue = cue_of(&s.sheet.pages[page], id);
                assert_eq!(
                    cue, "",
                    "{id}: clearing it drops the key, nothing asks for it"
                );
            }
            edit_peer(&mut s, "pk", KEY_A);
            edit_peer(&mut s, "pk", public_key);
            assert_eq!(sent(&s), untouched, "{public_key}");
            edit_peer(&mut s, "psk", "");
            assert_eq!(
                sent(&s),
                (None, crate::rules::NOT_REQUIRED, key()),
                "{public_key}: not asked at a connect, and the update carries a secret"
            );
        }
    }

    #[test]
    fn the_type_greys_the_fields_it_does_not_use() {
        let mut s = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        let (g, a) = (TAB_GENERAL, TAB_AUTH);
        assert!(live(&s.sheet.pages[g], "user") && live(&s.sheet.pages[a], "cert"));
        assert!(!live(&s.sheet.pages[a], "static_browse"));
        for (auth, user, ca, certs, stat) in [
            (ovpn::Auth::Tls, false, true, true, false),
            (ovpn::Auth::Password, true, true, false, false),
            (ovpn::Auth::StaticKey, false, false, false, true),
        ] {
            s.sheet.pages[g].set_combo("type", auth.index());
            s.event(propsheet::Event::Page(g, form::Event::Changed("type")));
            let (gp, ap) = (&s.sheet.pages[g], &s.sheet.pages[a]);
            assert_eq!(live(gp, "password"), user, "{auth:?} password");
            assert_eq!(live(ap, "ca_browse"), ca, "{auth:?} CA");
            assert_eq!(live(ap, "keypass"), certs, "{auth:?} key password");
            assert_eq!(live(ap, "direction"), stat, "{auth:?} direction");
        }
        assert_eq!(
            s.config().cert,
            "/srv/vpn/u.crt",
            "a greyed field keeps its value"
        );
    }

    #[test]
    fn browse_names_its_field_and_the_pick_fills_it() {
        let mut s = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        assert_eq!(
            s.event(propsheet::Event::Page(
                TAB_AUTH,
                form::Event::Pressed("key_browse")
            )),
            Outcome::Browse("key")
        );
        s.set_path("key", "/srv/vpn/new.key");
        assert_eq!(s.config().key, "/srv/vpn/new.key");
        assert_eq!(
            s.path_of("ca"),
            Some(std::path::PathBuf::from("/srv/vpn/ca.crt"))
        );
    }

    #[test]
    fn each_browse_button_names_its_own_field() {
        let s = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        let auth = &s.sheet.pages[TAB_AUTH];
        let name = |id| auth.item(id).unwrap().name.clone().unwrap();
        assert_eq!(name("ca_browse"), "Browse for the CA certificate");
        assert_eq!(name("cert_browse"), "Browse for the user certificate");
        assert_eq!(name("key_browse"), "Browse for the private key");
        assert_eq!(name("static_browse"), "Browse for the static key file");
    }

    #[test]
    fn a_typed_password_saves_and_a_missing_file_keeps_the_sheet_open_on_it() {
        let mut s = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        set_field(&mut s.sheet.pages[TAB_GENERAL], "password", "hunter2");
        match s.event(propsheet::Event::Ok) {
            Outcome::SaveOpenVpn(c) => assert_eq!(&*c.password, "hunter2"),
            other => panic!("{other:?}"),
        }
        set_field(&mut s.sheet.pages[TAB_AUTH], "ca", " ");
        assert_eq!(
            s.event(propsheet::Event::Ok),
            Outcome::Problem("Choose the CA certificate file.".into())
        );
        assert_eq!(s.sheet.tabs.open, TAB_AUTH);
        let f = &s.sheet.pages[TAB_AUTH];
        assert_eq!(f.focus(), f.index_of("ca"));
    }

    #[test]
    fn the_openvpn_authentication_page_draws_live_and_greyed_fields() {
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut s = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        s.sheet.open_tab(TAB_AUTH);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(
            &mut c,
            &text,
            &theme.paint(),
            &s.sheet,
            true,
            theme.fonts.size_px,
        );
        let f = &s.sheet.pages[TAB_AUTH];
        let rgb = |x, y| c.get(x, y) & 0xffffff;
        let face = |id: &str| {
            let r = f.item(id).unwrap().rect;
            rgb(r.right() - 4, r.y + 3)
        };
        let window = theme.colors.window.argb() & 0xffffff;
        let button = theme.colors.button_face.argb() & 0xffffff;
        assert_eq!(face("ca"), window, "a live file field");
        assert_eq!(face("static"), button, "a greyed file field");
        assert_eq!(face("local"), button, "a greyed address");
        let b = f.item("ca_browse").unwrap().rect;
        assert_eq!(
            rgb(b.x, b.y),
            theme.colors.button_hilight.argb() & 0xffffff,
            "Browse...'s raised top-left edge"
        );
        let ca = f.item("ca").unwrap().rect;
        assert!(
            (ca.x + 4..ca.right() - 4).any(|x| rgb(x, ca.y + ca.height / 2) == 0),
            "the CA path's ink"
        );
    }

    /// Writes target/vpn-sheet-*.png.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_vpn_sheets() {
        let theme = reprisekit::theme::Theme {
            access_keys: true,
            ..reprisekit::theme::Theme::default()
        };
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let mut s = WgSheet::new(&cfg(), None);
        for (i, name) in ["vpn-sheet-wireguard.png", "vpn-sheet-peers.png"]
            .iter()
            .enumerate()
        {
            s.sheet.open_tab(i);
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(
                &mut c,
                &text,
                &theme.paint(),
                &s.sheet,
                true,
                theme.fonts.size_px,
            );
            reprisekit::raster::write_preview(&c, name);
        }
        let p = PluginSheet::new(
            "/Settings/3",
            "Work",
            "openvpn",
            &[("remote".into(), "vpn.example.org".into())],
        );
        let mut c = Canvas::new(PLUGIN_CLIENT.0 as u32, PLUGIN_CLIENT.1 as u32);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        propsheet::draw(
            &mut c,
            &text,
            &theme.paint(),
            &p.sheet,
            true,
            theme.fonts.size_px,
        );
        reprisekit::raster::write_preview(&c, "vpn-sheet-plugin.png");
        let mut o = OvpnSheet::new("/Settings/5", &ovpn_cfg());
        for (i, name) in ["vpn-sheet-openvpn.png", "vpn-sheet-openvpn-auth.png"]
            .iter()
            .enumerate()
        {
            o.sheet.open_tab(i);
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(
                &mut c,
                &text,
                &theme.paint(),
                &o.sheet,
                true,
                theme.fonts.size_px,
            );
            reprisekit::raster::write_preview(&c, name);
        }
    }
}
