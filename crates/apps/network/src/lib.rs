//! Network Connections: one process with a tray icon following NetworkManager, the Network
//! Connections folder behind it and the windows they open. `--tray`, which the autostart entry
//! passes, starts with the folder hidden. Closing the folder hides it while the icon is up.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("network");

mod chooser;
mod details;
mod folder;
mod hotspot;
mod import;
mod ipprops;
mod keydlg;
pub mod keyfile;
mod netlink;
mod nm;
mod ovpn;
pub mod rules;
mod savedkeys;
mod speed;
mod stations;
mod status;
#[cfg(test)]
mod testdir;
mod tray;
pub mod vpnplugin;
mod vpnsheet;
mod wg;
mod wifiprops;

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use repriseapp::asks::{Answer, Asks};
use repriseapp::filedlg::{Driven, Host, path_text};
use repriseapp::formscroll;
use repriseapp::keys::{
    dialog_input, has_password_field, password_typed, sheet_dialog_input, show_caps_note,
};
use repriseapp::listjob::Job;
use repriseapp::oneshot::MsgBox;
use repriseapp::{
    App, Child, Ctx, DropForm, Event, FileDrop, HeldKey, PointerInput, ReaderForm, Reply, WinId,
};
use reprisebus::airplane::Mode;
use reprisebus::instance::Handoff;
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{DlgMode, Fields, FileDlg};
use reprisekit::controls::form::{self, CANCEL};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview;

use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::taskpane;
use reprisekit::raster::Canvas;
use reprisekit::theme::TextUnits;
use reprisekit::trayart::TrayArt;
use reprisekit::{kit_tr, tr};
use zeroize::Zeroizing;

/// One Status sheet and one VPN sheet at a time: opening another replaces it, except a VPN sheet
/// with unsaved edits, which comes forward instead.
const CHOOSER: WinId = WinId::named("chooser");
const KEY: WinId = WinId::named("key");
const EAP: WinId = WinId::named("eap");
const PROPS: WinId = WinId::named("wifiprops");
const STATUS: WinId = WinId::named("status");
const STATUS_BOX: WinId = WinId::named("statusbox");
const VPN: WinId = WinId::named("vpn");
const IMPORT: WinId = WinId::named("import");
const HOTSPOT: WinId = WinId::named("hotspot");
const KEYS: WinId = WinId::named("savedkeys");

/// For a NetworkManager with no check address of its own.
const FALLBACK_CHECK_URI: &str = "http://nmcheck.gnome.org/check_network_status.txt";

enum VpnWin {
    WireGuard(vpnsheet::WgSheet),
    OpenVpn(vpnsheet::OvpnSheet),
    Plugin(vpnsheet::PluginSheet),
}

impl VpnWin {
    fn sheet(&self) -> &PropSheet {
        match self {
            VpnWin::WireGuard(s) => &s.sheet,
            VpnWin::OpenVpn(s) => &s.sheet,
            VpnWin::Plugin(s) => &s.sheet,
        }
    }

    fn sheet_mut(&mut self) -> &mut PropSheet {
        match self {
            VpnWin::WireGuard(s) => &mut s.sheet,
            VpnWin::OpenVpn(s) => &mut s.sheet,
            VpnWin::Plugin(s) => &mut s.sheet,
        }
    }

    fn title(&self) -> String {
        match self {
            VpnWin::WireGuard(s) => s.window_title(),
            VpnWin::OpenVpn(s) => s.window_title(),
            VpnWin::Plugin(s) => s.window_title(),
        }
    }

    fn values(&self) -> VpnValues {
        match self {
            VpnWin::WireGuard(s) => VpnValues::WireGuard(Box::new(s.config())),
            VpnWin::OpenVpn(s) => VpnValues::OpenVpn(Box::new(s.config())),
            VpnWin::Plugin(s) => VpnValues::Plugin(s.values()),
        }
    }

    /// OK greys while NetworkManager answers.
    fn set_saving(&mut self, saving: bool) {
        for page in &mut self.sheet_mut().pages {
            page.set_enabled(form::OK, !saving);
        }
    }

    fn saving(&self) -> bool {
        self.sheet().open().enabled(form::OK) == Some(false)
    }

    /// A WireGuard connection NetworkManager does not have yet.
    fn is_new(&self) -> bool {
        matches!(self, VpnWin::WireGuard(s) if s.uuid.is_none())
    }
}

const IMPORT_MAX: usize = 1 << 20;

/// None past [`IMPORT_MAX`].
type ReadFile = std::io::Result<Option<Zeroizing<Vec<u8>>>>;

/// The buffer never grows, which would leave a copy of a private key behind.
fn read_import(path: &std::path::Path) -> ReadFile {
    use std::io::Read;
    let mut bytes = Zeroizing::new(Vec::with_capacity(IMPORT_MAX + 1));
    let file = std::fs::File::open(path)?;
    file.take(IMPORT_MAX as u64 + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() <= IMPORT_MAX).then_some(bytes))
}

/// Whether a sheet waiting for its save takes `ev`: a change made then would close with the sheet,
/// so only a press on Cancel (`cancels`), Escape and what changes nothing pass.
fn passes_saving(ev: &Event, cancels: impl FnOnce(i32, i32) -> bool) -> bool {
    match ev {
        Event::Key(k) => k.sym == reprisekit::textedit::keysym::ESCAPE,
        Event::Pointer(PointerInput::Press { x, y, .. }) => cancels(*x, *y),
        Event::Pointer(PointerInput::Scroll { .. })
        | Event::Pasted(_)
        | Event::PastedPrimary(_) => false,
        _ => true,
    }
}

fn on_sheet_cancel(sheet: &PropSheet, x: i32, y: i32, ctx: &Ctx) -> bool {
    let px = sheet.open().units().px(ctx.base_px());
    let cancel = sheet.open().index_of(form::CANCEL);
    matches!(
        sheet.hit(x, y, &ctx.text, px),
        Some(propsheet::Hit::Control(h)) if Some(h.item) == cancel
    )
}

fn on_form_cancel(form: &form::Form, x: i32, y: i32, ctx: &Ctx) -> bool {
    let hit = form.hit(x, y, &ctx.text, form.units().px(ctx.base_px()));
    hit.is_some_and(|h| Some(h.item) == form.index_of(CANCEL))
}

#[derive(PartialEq)]
enum VpnValues {
    WireGuard(Box<wg::Config>),
    OpenVpn(Box<ovpn::Config>),
    Plugin((String, Vec<(String, String)>)),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Browse {
    /// `sheet` is a [`NetApp::vpn_opened`].
    Ovpn {
        field: &'static str,
        sheet: u64,
    },
    Eap(&'static str),
}

enum StatusBox {
    Details(details::Details),
    Ip4(ipprops::IpProps),
}

impl StatusBox {
    fn form_mut(&mut self) -> &mut form::Form {
        match self {
            StatusBox::Details(b) => &mut b.form,
            StatusBox::Ip4(p) => &mut p.form,
        }
    }

    fn title(&self) -> String {
        match self {
            StatusBox::Details(_) => details::Details::title(),
            StatusBox::Ip4(_) => ipprops::IpProps::title(),
        }
    }

    fn client(&self) -> (i32, i32) {
        match self {
            StatusBox::Details(b) => b.client,
            StatusBox::Ip4(_) => ipprops::CLIENT,
        }
    }
}

/// The window an OK box covers, and leaves with.
enum Over {
    Main,
    /// A [`NetApp::vpn_opened`].
    Vpn(u64),
    /// The saved network's Properties sheet.
    Props,
    /// The TCP/IP Properties sheet.
    Ip4,
    Chooser,
    /// The key dialog of a network that logs on with a name.
    Eap,
}

enum Notice {
    Tell(Over),
    /// Yes deletes this saved connection, and the files the question spoke of.
    Delete {
        uuid: String,
        files: BTreeSet<PathBuf>,
    },
    /// Yes turns IPv6 on in the tunnel of this uuid.
    KeepIp6(String),
    /// Yes deletes every profile radio `device` joins `ssid` with.
    Forget {
        device: String,
        ssid: nm::Ssid,
    },
    /// Yes removes the keys kept for this profile uuid.
    RemoveKeys(String),
}

#[derive(Default)]
struct NetApp {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<Receiver<reprisetray::Raised>>,
    nm_rx: Option<Receiver<nm::NmMsg>>,
    nm: Option<nm::NmHandle>,
    snapshot: nm::Snapshot,
    edges: tray::Edges,
    folder: folder::Folder,
    /// What connects a VPN, sent once its click's token is here ([`Event::Handoff`]), in the order
    /// clicked.
    starting: VecDeque<nm::Cmd>,
    held_key: HeldKey,
    chooser: Option<chooser::Chooser>,
    /// Saved networks whose last join failed on the key, which the chooser asks for again.
    refused: HashSet<nm::Ssid>,
    key: Option<keydlg::KeyDialog>,
    eap: Option<keydlg::eap::EapDialog>,
    /// This session's reprise-netagent answered as the login opened.
    eap_agent: bool,
    /// Stands in for the bus's answer to whether the agent runs ([`NetApp::netagent_runs`]).
    netagent: Option<bool>,
    props: Option<wifiprops::WifiProps>,
    status: Option<status::Status>,
    status_box: Option<StatusBox>,
    /// None while nothing of the Status sheet shows.
    speed: Option<speed::Ticker>,
    waker: Option<repriseapp::Waker>,
    vpn: Option<VpnWin>,
    /// The VPN sheets opened so far: the number of the one in `vpn`.
    vpn_opened: u64,
    vpn_opened_with: Option<VpnValues>,
    /// With the field a Browse... opened it for; none for Import.
    import: Option<(FileDlg, Option<Browse>)>,
    import_host: Host,
    /// The file being read ([`NetApp::import_file`]).
    importing: Option<(PathBuf, Job<ReadFile>)>,
    hotspot: Option<hotspot::HotspotDialog>,
    keys: Option<savedkeys::SavedKeys>,
    notices: Asks<Notice>,
    /// The icon theme's "network-vpn" at the rows' art size; see `read_icons`.
    vpn_icon: Option<Canvas>,
    /// The rows' icon edge and the scale; 0 before the first fetch.
    icons_at: (i32, i32),
    /// The rows changed: the folder's next draw fits its last column.
    refit: bool,
    hidden: bool,
}

const CAPS: &str = "caps_lock";

/// Says that Caps Lock is on ([`show_caps_note`]).
fn caps_note(x: i32, y: i32, w: i32) -> form::Item {
    form::Item::label_at(CAPS, x, y, w, "").live()
}

impl NetApp {
    /// A sheet's open page.
    fn open_form(&mut self, win: WinId) -> Option<&mut form::Form> {
        Some(match repriseapp::Extended::reader_form(self, win)? {
            ReaderForm::Form(d) => d.form,
            ReaderForm::Sheet(s) => s.open_mut(),
        })
    }

    fn show_caps_lock(&mut self, win: WinId, on: bool) {
        if let Some(form) = self.open_form(win) {
            show_caps_note(form, CAPS, on);
        }
    }

    fn send(&self, cmd: nm::Cmd) {
        if let Some(h) = &self.nm {
            h.send(cmd);
        }
    }

    /// Cancel in `sheet`, whose save may wait for a password.
    fn cancelled(&self, sheet: WinId) {
        if let Some(h) = &self.nm {
            h.prompted.cancel(sheet);
        }
    }

    /// A sheet already showing `path` stays. One that was open comes back as the window to raise,
    /// since it is already mapped.
    fn open_status(&mut self, path: &str) -> Option<WinId> {
        if self.status.as_ref().is_some_and(|s| s.device_path == path) {
            return Some(STATUS);
        }
        let d = self.snapshot.devices.iter().find(|d| d.path == path)?;
        let next = status::Status::new(d, self.folder.interface);
        let was_open = self.status.is_some();
        self.close_status();
        self.status = Some(next);
        self.read_speed();
        was_open.then_some(STATUS)
    }

    fn read_speed(&mut self) {
        let shown = self.status.as_ref().map(|s| &s.device_path);
        let device = self.snapshot.devices.iter().find(|d| Some(&d.path) == shown);
        self.speed = (device.zip(self.waker.as_ref()))
            .map(|(d, w)| speed::start(d.iface.clone(), w.waking()));
    }

    fn close_status(&mut self) {
        self.speed = None;
        self.status = None;
        self.status_box = None;
    }

    /// A chooser already showing `path` stays with its pick and prompts. One that was open comes
    /// back as the window to raise, since it is already mapped. A new one asks for a scan, as a
    /// connected radio may not have scanned for minutes.
    fn open_chooser(&mut self, path: &str) -> Option<WinId> {
        if self.chooser.as_ref().is_some_and(|c| c.device_path == path) {
            return Some(CHOOSER);
        }
        let c = (self.snapshot.devices.iter())
            .find(|d| d.path == path && d.kind == nm::Kind::Wifi)
            .map(|d| chooser::Chooser::new(d, repriseapp::start_forms().text))?;
        let was_open = self.chooser.is_some();
        self.close_chooser();
        self.chooser = Some(c);
        self.sync_refused();
        self.send(nm::Cmd::Scan(path.to_string()));
        was_open.then_some(CHOOSER)
    }

    fn netagent_runs(&self) -> bool {
        self.netagent.unwrap_or_else(|| {
            let session = reprisebus::netagent::session(repriseapp::compositor_pid().ok());
            reprisebus::wait(reprisebus::netagent::running(&session))
        })
    }

    /// The saved profile a join of `ssid` on radio `device` activates, as the last snapshot saw it,
    /// in the scan or not.
    fn known_profile(&self, device: &str, ssid: &nm::Ssid) -> Option<&nm::SavedProfile> {
        let radio = self.snapshot.devices.iter().find(|d| d.path == device);
        let wifi = radio.and_then(|d| d.wifi.as_ref())?;
        wifi.saved.get(ssid)?.profiles.first()
    }

    /// None when the agent did not run as the login opened ([`NetApp::eap_agent`]).
    fn asked_by_agent(&self, device: &str, ssid: &nm::Ssid) -> nm::AgentLogin {
        match self.known_profile(device, ssid) {
            Some(p) if self.eap_agent => p.agent_login,
            _ => nm::AgentLogin::default(),
        }
    }

    /// Whether the saved profile isn't this user's alone, and whether it keeps its secret.
    fn shared_profile(&self, device: &str, ssid: &nm::Ssid) -> (bool, bool) {
        match self.known_profile(device, ssid) {
            Some(p) if !p.mine => (true, p.remembered),
            _ => (false, true),
        }
    }

    /// With the login of the saved profile, if there is one.
    fn open_eap(&mut self, device: &str, ssid: &nm::Ssid, ap: &str, hidden: bool) {
        self.eap_agent = self.netagent_runs();
        let agent = self.asked_by_agent(device, ssid);
        let (shared, remembered) = self.shared_profile(device, ssid);
        let mut d = keydlg::eap::EapDialog::new(device, ssid, ap)
            .shared(shared, remembered)
            .asked_by_agent(agent);
        if let Some(login) = self.known_profile(device, ssid).and_then(|p| p.login.as_ref()) {
            d = d.filled(login);
        }
        d.hidden = hidden;
        self.eap = Some(d);
    }

    fn sync_refused(&mut self) {
        if let Some(c) = &mut self.chooser {
            c.refused = self.refused.clone();
        }
    }

    fn close_chooser(&mut self) {
        self.chooser = None;
        self.key = None;
        self.eap = None;
        self.props = None;
    }

    fn primary_path(&self) -> Option<String> {
        tray::primary(&self.snapshot).map(|d| d.path.clone())
    }

    fn wifi_path(&self) -> Option<String> {
        tray::wifi_device(&self.snapshot).map(|d| d.path.clone())
    }

    fn push_state(&self) {
        if let Some(t) = &self.tray {
            let (icon, vpn) = tray::icon_for(&self.snapshot);
            t.set_state(tray::shown(
                TrayArt::Net { icon, vpn, limited: tray::limited(&self.snapshot) },
                tray::tooltip(&self.snapshot),
                self.snapshot.nm_running && !self.snapshot.devices.is_empty(),
                &tray::menu_shape(&self.snapshot),
            ));
        }
    }

    /// Every snapshot goes through here, so a burst drained in one wake still shows each edge.
    fn announce(&mut self, s: &nm::Snapshot) {
        for b in self.edges.feed(s) {
            if let Some(t) = &self.tray {
                t.notify_art(&b.summary, &b.body, b.tag, b.art.id());
            }
        }
    }

    /// The browser goes to the address NetworkManager checks with, and the network's portal
    /// redirects it. `handoff` is the balloon click's, so the browser window may take the focus.
    fn sign_in(&self, handoff: Handoff) {
        let uri = if self.snapshot.check_uri.is_empty() {
            FALLBACK_CHECK_URI
        } else {
            &self.snapshot.check_uri
        };
        log::info!("opening the sign-in page through {uri}");
        repriseapp::spawn_off_loop(vec!["xdg-open".into(), uri.into()], None, handoff);
    }

    fn tell(&mut self, title: &str, text: &str) {
        self.tell_over(Over::Main, title, text);
    }

    fn tell_from_sheet(&mut self, title: &str, text: &str) {
        self.tell_over(Over::Vpn(self.vpn_opened), title, text);
    }

    fn tell_over(&mut self, over: Over, title: &str, text: &str) {
        self.raise_over(
            over,
            MsgBox::ask(title, text, Some(repriseapp::box_icon(repriseapp::WARNING_ICON))),
        );
    }

    fn raise_over(&mut self, over: Over, b: MsgBox) {
        match self.window_of(&over) {
            Some(win) => self.notices.ask_over(win, b, Notice::Tell(over)),
            None => self.notices.ask(b, Notice::Tell(over)),
        }
    }

    /// `None` once it closed or shows something else.
    fn window_of(&self, over: &Over) -> Option<WinId> {
        match over {
            Over::Main => Some(repriseapp::MAIN),
            Over::Vpn(n) => (self.vpn.is_some() && *n == self.vpn_opened).then_some(VPN),
            Over::Eap => self.eap.as_ref().map(|_| EAP),
            Over::Props => self.props.as_ref().map(|_| PROPS),
            Over::Ip4 => matches!(self.status_box, Some(StatusBox::Ip4(_))).then_some(STATUS_BOX),
            Over::Chooser => self.chooser.as_ref().map(|_| CHOOSER),
        }
    }

    fn browse_over(&self) -> Option<WinId> {
        match self.import {
            Some((_, Some(Browse::Ovpn { sheet, .. }))) => self.window_of(&Over::Vpn(sheet)),
            Some((_, Some(Browse::Eap(_)))) => self.window_of(&Over::Eap),
            _ => Some(repriseapp::MAIN),
        }
    }

    fn withdraw_orphans(&mut self) {
        let mut notices = std::mem::take(&mut self.notices);
        notices.withdraw(|n| match n {
            Notice::Tell(over) => self.window_of(over).is_none(),
            Notice::Forget { .. } => self.chooser.is_none(),
            Notice::RemoveKeys(_) => self.keys.is_none(),
            Notice::KeepIp6(uuid) => {
                !self.snapshot.vpns.iter().any(|v| v.uuid == *uuid && v.ip6_off())
            }
            Notice::Delete { .. } => false,
        });
        self.notices = notices;
        if self.import.is_some() && self.browse_over().is_none() {
            self.picked(None);
        }
    }

    /// With the copy of its settings, which holds its keys.
    fn close_vpn(&mut self) {
        self.vpn = None;
        self.vpn_opened_with = None;
    }

    /// A sheet holding what NetworkManager does not stays, and comes back as the window to raise.
    fn show_vpn(&mut self, w: VpnWin) -> Option<WinId> {
        let unsaved = (self.vpn.as_ref())
            .is_some_and(|v| v.is_new() || Some(v.values()) != self.vpn_opened_with);
        if unsaved {
            return Some(VPN);
        }
        self.vpn_opened += 1;
        self.vpn_opened_with = Some(w.values());
        self.vpn = Some(w);
        None
    }

    fn ask_delete(&mut self, conn_path: &str) -> Reply {
        let Some(v) = self.snapshot.vpns.iter().find(|v| v.conn_path == conn_path) else {
            return Reply::none();
        };
        let files = reprisexdg::data_home()
            .map(|home| ovpn::imported_files(&home, &v.files))
            .unwrap_or_default();
        let too = if files.is_empty() { "no" } else { "yes" };
        let b = MsgBox::ask(
            tr!("network-delete-title"),
            tr!("network-delete-text", name = v.name.as_str(), files = too),
            Some(repriseapp::box_icon(repriseapp::QUESTION_ICON)),
        )
        .yes_no(1);
        self.notices.ask(b, Notice::Delete { uuid: v.uuid.clone(), files });
        Reply::redraw_all()
    }

    fn ask_ip6(&mut self, conn_path: &str) {
        let Some(v) = self.snapshot.vpns.iter().find(|v| v.conn_path == conn_path) else {
            return;
        };
        let live = if v.live() { "yes" } else { "no" };
        let b = MsgBox::warn(
            tr!("network-ip6-title"),
            tr!("network-ip6-text", name = v.name.as_str(), live = live),
            Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
        )
        .yes_no(0);
        self.notices.ask(b, Notice::KeepIp6(v.uuid.clone()));
    }

    /// No is the default.
    fn ask_forget(&mut self, device: String, ssid: nm::Ssid) -> Reply {
        let Some(row) =
            (self.chooser.as_ref()).and_then(|c| c.rows.iter().find(|r| r.ap.ssid == ssid))
        else {
            return Reply::redraw_all();
        };
        let name = match row.ap.profiles.as_slice() {
            [one] => rules::network_name(&ssid.shown(), &one.id),
            _ => ssid.shown(),
        };
        let shared = if row.ap.profiles.iter().any(|p| p.shared) { "yes" } else { "no" };
        let text = tr!(
            "chooser-forget-ask",
            name = name.as_str(),
            profiles = row.ap.profiles.len().max(1),
            shared = shared
        );
        let b = MsgBox::warn(
            tr!("chooser-forget-title"),
            text,
            Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
        )
        .yes_no(1);
        self.notices.ask_over(CHOOSER, b, Notice::Forget { device, ssid });
        Reply::redraw_all()
    }

    fn toggle_vpn(&mut self, key: u64, token: Option<String>) {
        let vpns = &self.snapshot.vpns;
        let Some(v) = vpns.iter().find(|v| tray::vpn_key(&v.conn_path) == key) else {
            return;
        };
        let cmd = if v.live() {
            nm::Cmd::VpnDown(v.conn_path.clone())
        } else {
            nm::Cmd::VpnUp { connection: v.conn_path.clone(), token }
        };
        self.send(cmd);
    }

    /// An open dialog that holds typed input stays. One that was open comes back as the window to
    /// raise, since it is already mapped.
    fn open_hotspot(&mut self, device: &str) -> Option<WinId> {
        if self.hotspot.as_ref().is_some_and(hotspot::HotspotDialog::edited) {
            return Some(HOTSPOT);
        }
        let radio = self.snapshot.devices.iter().find(|d| d.path == device);
        let joined = radio.and_then(|d| d.wifi.as_ref()?.active_ssid.as_deref());
        let (spot, kept) = radio.and_then(|d| d.saved_hotspot.clone()).unwrap_or_else(|| {
            (nm::Hotspot { ssid: hotspot::default_ssid(), ..nm::Hotspot::default() }, false)
        });
        let was_open = self.hotspot.is_some();
        self.hotspot = Some(hotspot::HotspotDialog::new(device, spot, kept, joined));
        was_open.then_some(HOTSPOT)
    }

    /// One already open comes back as the window to raise.
    fn open_keys(&mut self) -> Option<WinId> {
        if self.keys.is_some() {
            return Some(KEYS);
        }
        self.keys = Some(savedkeys::SavedKeys::new());
        self.send(nm::Cmd::LoadKeys);
        None
    }

    fn open_import(&mut self, u: TextUnits) -> Reply {
        let dlg = self.import_host.open_last(
            home_dir,
            Fields {
                title: tr!("network-import-title"),
                accept_label: reprisekit::kit_tr!("open"),
                mode: DlgMode::Open,
                filters: vec![tr!("network-filter-vpn"), kit_tr!("filter-all-files")],
            },
            u,
        );
        self.import = Some((dlg, None));
        Reply::redraw_all()
    }

    /// Opens where the field's file is.
    fn open_browse(&mut self, to: Browse, u: TextUnits) -> Reply {
        let current = match to {
            Browse::Ovpn { field, .. } => match &self.vpn {
                Some(VpnWin::OpenVpn(s)) => s.path_of(field),
                _ => return Reply::redraw_all(),
            },
            Browse::Eap(field) => match &self.eap {
                Some(d) => d.path_of(field),
                None => return Reply::redraw_all(),
            },
        };
        let start = current.and_then(|p| p.parent().map(PathBuf::from));
        let fields = Fields {
            title: tr!("network-choose-file-title"),
            accept_label: reprisekit::kit_tr!("open"),
            mode: DlgMode::Open,
            filters: vec![tr!("network-filter-keys"), kit_tr!("filter-all-files")],
        };
        let dlg = self.import_host.open_at(start.as_deref(), home_dir, fields, u);
        self.import = Some((dlg, Some(to)));
        Reply::redraw_all()
    }

    /// The interface names in use: those of the saved VPNs and the kernel's, whose bridges and
    /// tunnels are not in the snapshot.
    fn ifaces(&self) -> Vec<String> {
        let kernel = std::fs::read_dir("/sys/class/net").into_iter().flatten();
        let kernel = kernel.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
        let saved = self.snapshot.vpns.iter().map(|v| v.iface.clone());
        saved.chain(kernel).collect()
    }

    /// Read on a thread, as the file can be on a drive that does not answer.
    fn import_file(&mut self, path: PathBuf) {
        let file = path.clone();
        let read = Job::spawn(self.waker.as_ref(), move || read_import(&file));
        self.importing = Some((path, read));
    }

    /// Comes back with the window to raise, as [`NetApp::show_vpn`] does.
    fn imported(&mut self) -> Option<WinId> {
        let read = self.importing.as_ref()?.1.take()?;
        let (path, _) = self.importing.take()?;
        let bytes = match read {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                let path = reprisefs::netshare::shown_path(&path);
                self.tell(
                    &tr!("network-import-title"),
                    &tr!("network-import-too-big", path = path),
                );
                return None;
            }
            Err(e) => {
                self.tell(
                    &tr!("network-import-title"),
                    &tr!(
                        "network-import-unreadable",
                        path = reprisefs::netshare::shown_path(&path),
                        why = reprisekit::ioerr::why(&e)
                    ),
                );
                return None;
            }
        };
        match import::plan(
            &path,
            std::str::from_utf8(&bytes).ok(),
            &vpnplugin::Plugins::default().names(),
        ) {
            Ok(import::Plan::WireGuard(mut cfg, skipped)) => {
                cfg.iface = wg::free_iface(&cfg.iface, &self.ifaces());
                let raise = self.show_vpn(VpnWin::WireGuard(vpnsheet::WgSheet::new(&cfg, None)));
                if raise.is_none() && !skipped.is_empty() {
                    let lines = skipped.join(", ");
                    self.tell_from_sheet(
                        &tr!("network-import-title"),
                        &tr!("network-import-commands", lines = lines),
                    );
                }
                return raise;
            }
            Ok(import::Plan::Plugins(kinds)) => self.send(nm::Cmd::Import { path, kinds }),
            Err(why) => self.tell(&tr!("network-import-title"), &why),
        }
        None
    }

    /// What is typed stays through a restart of NetworkManager, which numbers its device paths
    /// anew: the last devices are kept while it is away, and each window follows its interface.
    fn snapshot_in(&mut self, mut s: nm::Snapshot) {
        let before = std::mem::take(&mut self.snapshot.devices);
        if s.nm_running {
            let ip4 = match &mut self.status_box {
                Some(StatusBox::Ip4(p)) => Some(&mut p.device),
                _ => None,
            };
            let held = [
                self.status.as_mut().map(|s| &mut s.device_path),
                ip4,
                self.chooser.as_mut().map(|c| &mut c.device_path),
                self.key.as_mut().map(|k| &mut k.device),
                self.eap.as_mut().map(|d| &mut d.device),
                self.props.as_mut().map(|p| &mut p.device),
                self.hotspot.as_mut().map(|h| &mut h.device),
            ];
            for path in held.into_iter().flatten() {
                let iface = before.iter().find(|d| d.path == *path).map(|d| &d.iface);
                if let Some(now) = s.devices.iter().find(|d| Some(&d.iface) == iface) {
                    path.clone_from(&now.path);
                }
            }
        } else {
            s.devices = before;
        }
        self.snapshot = s;
        if let Some((device, ssid)) = self.eap.as_ref().map(|d| (d.device.clone(), d.ssid.clone()))
        {
            let agent = self.asked_by_agent(&device, &ssid);
            if let Some(d) = self.eap.as_mut() {
                d.set_asked(agent);
            }
        }
        let devices = &self.snapshot.devices;
        let joined = |ssid: &nm::Ssid| {
            (devices.iter().filter_map(|d| d.wifi.as_ref()))
                .any(|w| w.aps.iter().any(|a| a.active && &a.ssid == ssid))
        };
        let refused = self.refused.len();
        self.refused.retain(|s| !joined(s));
        if self.refused.len() != refused {
            self.sync_refused();
        }
        self.folder.refresh(&self.snapshot, self.vpn_icon.clone());
        self.refit = true;
        match self
            .chooser
            .as_ref()
            .and_then(|c| self.snapshot.devices.iter().find(|d| d.path == c.device_path))
        {
            Some(d) => {
                let d = d.clone();
                if let Some(c) = &mut self.chooser {
                    c.refresh(&d);
                }
            }
            None => self.close_chooser(),
        }
        match self
            .status
            .as_ref()
            .and_then(|s| self.snapshot.devices.iter().find(|d| d.path == s.device_path))
        {
            Some(d) => {
                let d = d.clone();
                if let Some(s) = &mut self.status {
                    s.refresh(&d);
                }
            }
            None => self.close_status(),
        }
        self.follow_scan();
        self.push_state();
    }

    /// Which access point a key prompt or login dialog dials: another carrying its network when
    /// its own one left the scan, and none named ("/", NetworkManager picks) while none does.
    /// Only its radio leaving closes it. A hidden network is in no scan.
    fn follow_scan(&mut self) {
        if let Some(k) = self.key.as_mut().filter(|k| !k.hidden) {
            k.ap = ap_for(&self.snapshot, &k.device, &k.ssid(), &k.ap);
        }
        if let Some(d) = self.eap.as_mut().filter(|d| !d.hidden) {
            d.ap = ap_for(&self.snapshot, &d.device, &d.ssid, &d.ap);
        }
    }

    fn wake(&mut self) -> Reply {
        let mut redraw_wins = Vec::new();
        while let Some((at, c)) = self.speed.as_ref().and_then(|t| t.rx.try_recv().ok()) {
            if let Some(s) = &mut self.status {
                s.counters(at, c);
                redraw_wins = vec![STATUS];
            }
        }
        let mut redraw_all = self.importing.is_some();
        let (mut latest, mut raise) = (None, self.imported());
        while let Some(msg) = self.nm_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            redraw_all |= !matches!(msg, nm::NmMsg::Snapshot(_));
            match msg {
                nm::NmMsg::Snapshot(s) => {
                    self.announce(&s);
                    latest = Some(s);
                }
                nm::NmMsg::Failed { title, body } => {
                    if let Some(t) = &self.tray {
                        t.notify(&title, &body);
                    }
                }
                nm::NmMsg::WifiSaved { uuid, why, note } => self.wifi_saved(&uuid, why, note),
                nm::NmMsg::Ip4Saved { uuid, why } => self.ip4_saved(&uuid, why),
                nm::NmMsg::VpnSaved { sheet, name, why, note } => {
                    self.vpn_saved(sheet, &name, why, note)
                }
                nm::NmMsg::Keys { list, why } => {
                    if let Some(d) = &mut self.keys {
                        d.show(list, why);
                    }
                }
                nm::NmMsg::RenameRefused { device, why } => {
                    let title = (self.snapshot.devices.iter())
                        .find(|d| d.path == device)
                        .map_or_else(|| tr!("network-title"), |d| d.name().to_string());
                    self.tell(&tr!("network-rename-refused", name = title), &why);
                }
                nm::NmMsg::FilesLeft(files) => {
                    self.tell(&tr!("network-title"), &tr!("network-files-left", files = files));
                }
                nm::NmMsg::KeyRefused { ssid, asked } => {
                    if let Some(c) =
                        self.chooser.as_mut().filter(|c| c.connecting == Some(ssid.clone()))
                    {
                        c.connecting = None;
                    }
                    // The agent asks for a login's password again, but not for its other fields.
                    let login = || {
                        (self.snapshot.devices.iter())
                            .filter_map(|d| self.known_profile(&d.path, &ssid))
                            .any(|p| p.login.is_some())
                    };
                    if !asked || login() {
                        self.refused.insert(ssid);
                        self.sync_refused();
                    }
                }
                nm::NmMsg::Vpn(edit) => {
                    raise = raise.or(self.show_vpn(match edit {
                        nm::VpnEdit::WireGuard { uuid, cfg } => {
                            VpnWin::WireGuard(vpnsheet::WgSheet::new(&cfg, Some(uuid)))
                        }
                        nm::VpnEdit::Plugin { uuid, name, kind, data, held }
                            if kind == "openvpn" =>
                        {
                            VpnWin::OpenVpn(vpnsheet::OvpnSheet::new(
                                &uuid,
                                &ovpn::Config { held, ..ovpn::from_data(&name, &data) },
                            ))
                        }
                        nm::VpnEdit::Plugin { uuid, name, kind, data, .. } => {
                            VpnWin::Plugin(vpnsheet::PluginSheet::new(&uuid, &name, &kind, &data))
                        }
                    }));
                    self.hidden = false;
                }
            }
        }
        let mut s = latest.unwrap_or_else(|| self.snapshot.clone());
        for d in &mut s.devices {
            d.hotspot_clients = hotspot_clients(d);
        }
        if s != self.snapshot {
            self.snapshot_in(s);
            redraw_all = true;
        }
        let mut activate = None;
        while let Some((raw, handoff)) = self.msgs.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let Some(msg) = tray::translate(raw, &tray::menu_shape(&self.snapshot)) else {
                continue;
            };
            redraw_all = true;
            let mut shown = None;
            match msg {
                tray::TrayMsg::Folder => {
                    self.hidden = false;
                    shown = Some(repriseapp::MAIN);
                }
                tray::TrayMsg::Status => {
                    if let Some(p) = self.primary_path() {
                        self.open_status(&p);
                        shown = Some(STATUS);
                    }
                }
                tray::TrayMsg::Wireless => {
                    if let Some(p) = self.wifi_path() {
                        self.open_chooser(&p);
                        shown = Some(CHOOSER);
                    }
                }
                tray::TrayMsg::Disable(p) => self.send(nm::Cmd::Disable(p)),
                tray::TrayMsg::Enable(p) => self.send(nm::Cmd::Enable(p)),
                tray::TrayMsg::Repair => {
                    if let Some(p) = self.primary_path() {
                        self.send(nm::Cmd::Repair(p));
                    }
                }
                tray::TrayMsg::Vpn(i) => {
                    self.toggle_vpn(i, handoff.clone().and_then(|h| h.token));
                }
                tray::TrayMsg::Wifi(on) => self.send(nm::Cmd::WifiRadio(on)),
                tray::TrayMsg::Airplane => {
                    if let Some(on) = self.snapshot.airplane.and_then(Mode::flipped) {
                        self.send(nm::Cmd::Airplane(on));
                    }
                }
                tray::TrayMsg::Hotspot => {
                    let radio = tray::wifi_device(&self.snapshot)
                        .map(|d| (d.path.clone(), d.hotspot.is_some()));
                    match radio {
                        Some((p, true)) => self.send(nm::Cmd::StopHotspot(p)),
                        Some((p, false)) => {
                            self.open_hotspot(&p);
                            shown = Some(HOTSPOT);
                        }
                        None => {}
                    }
                }
                tray::TrayMsg::SignIn => {
                    self.sign_in(handoff.clone().unwrap_or_default());
                }
                tray::TrayMsg::KeepIp6 => {
                    self.hidden = false;
                    shown = Some(repriseapp::MAIN);
                    let mut up = self.snapshot.vpns.iter().filter(|v| v.up());
                    if let Some(v) = up.find(|v| v.ip6_outside.is_some()).cloned() {
                        match v.ip6_off() {
                            true => self.ask_ip6(&v.conn_path),
                            false => self.send(nm::Cmd::LoadVpn(v.conn_path)),
                        }
                    }
                }
            }
            activate = shown.zip(handoff).or(activate);
        }
        Reply { activate, raise, redraw_all, redraw_wins, ..Reply::none() }
    }

    fn folder_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        // A repeat would disconnect the VPN that the first press is connecting.
        if self.held_key.repeated(&ev).is_some_and(repriseapp::KeyInput::is_enter) {
            return Reply::none();
        }
        if self.folder.follow_look(&self.snapshot, ctx) {
            self.refit = true;
        }
        if let Event::Pointer(p) = &ev {
            if let Some(out) = self.folder.rename_pointer(p, ctx) {
                return self.folder_outcome(out, ctx);
            }
            let (out, lit) = self.folder.shell_pointer(p, &self.snapshot, ctx);
            if let Some(out) = out {
                return self.folder_outcome(out, ctx);
            }
            if lit && !matches!(p, PointerInput::Press { .. } | PointerInput::Release { .. }) {
                let reply = self.folder_event_list(ev, ctx);
                return Reply::redraw().and(reply);
            }
        }
        if let Event::Pasted(text) | Event::PastedPrimary(text) = &ev {
            let out = self.folder.paste(text, &self.snapshot);
            return self.folder_outcome(out, ctx);
        }
        if let Event::KeyUp(k) = &ev {
            self.folder.key_up(k);
        }
        let clip = match &ev {
            Event::Key(k) => self.folder.clipboard(k, ctx),
            _ => Reply::none(),
        };
        self.folder_event_list(ev, ctx).with_clipboard(clip)
    }

    fn folder_event_list(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = match ev {
            Event::CloseRequest => {
                // Without the tray icon nothing brings the window up again, so close means quit.
                if self.tray.is_none() {
                    return Reply::quit();
                }
                self.hidden = true;
                return Reply::redraw();
            }
            Event::Resized => {
                self.refit = true;
                return Reply::redraw();
            }
            Event::Key(k) => self.folder.key(&k, &self.snapshot, ctx),
            Event::Pointer(PointerInput::Press { x, y, button, time, .. }) => {
                let at = ctx.theme.metrics.click(x, y, time);
                self.folder.press(at, button, &self.snapshot, ctx)
            }
            Event::Pointer(PointerInput::Motion { x, y }) => self.folder.motion(x, y, ctx),
            Event::Pointer(PointerInput::Release { .. }) => self.folder.release(ctx),
            Event::Tick => self.folder.tick(ctx),
            Event::Pointer(PointerInput::Leave) => self.folder.leave(ctx),
            Event::Pointer(PointerInput::Scroll { rows, .. }) => self.folder.wheel(rows, ctx),
            Event::Pointer(PointerInput::ScrollAcross { cols, .. }) => {
                self.folder.wheel_across(cols, ctx)
            }
            Event::Blink if self.folder.blinks() => folder::Outcome::Redraw,
            _ => return Reply::none(),
        };
        ctx.tick_while(self.folder.pane.bar.ticking());
        self.folder_outcome(out, ctx)
    }

    fn folder_outcome(&mut self, out: folder::Outcome, ctx: &Ctx) -> Reply {
        match out {
            folder::Outcome::None => Reply::none(),
            folder::Outcome::Redraw => Reply::redraw(),
            folder::Outcome::OpenStatus(p) => {
                Reply { raise: self.open_status(&p), ..Reply::redraw_all() }
            }
            folder::Outcome::DeviceProperties(p) => {
                let raise = self.open_status(&p);
                // One already open may hold what was typed.
                if !matches!(self.status_box, Some(StatusBox::Ip4(_))) {
                    self.status_outcome(status::Outcome::Properties);
                }
                Reply { raise, ..Reply::redraw_all() }
            }
            folder::Outcome::ViewWireless(p) => {
                Reply { raise: self.open_chooser(&p), ..Reply::redraw_all() }
            }
            folder::Outcome::Disable(p) => {
                self.send(nm::Cmd::Disable(p));
                Reply::redraw()
            }
            folder::Outcome::Enable(p) => {
                self.send(nm::Cmd::Enable(p));
                Reply::redraw()
            }
            folder::Outcome::Repair(p) => {
                self.send(nm::Cmd::Repair(p));
                Reply::redraw()
            }
            folder::Outcome::KeepIp6(p) => {
                self.ask_ip6(&p);
                Reply::redraw_all()
            }
            folder::Outcome::VpnUp(connection) => {
                self.starting.push_back(nm::Cmd::VpnUp { connection, token: None });
                Reply { handoffs: 1, ..Reply::redraw() }
            }
            folder::Outcome::VpnDown(p) => {
                self.send(nm::Cmd::VpnDown(p));
                Reply::redraw()
            }
            folder::Outcome::VpnProperties(p) => {
                self.send(nm::Cmd::LoadVpn(p));
                Reply::redraw()
            }
            folder::Outcome::VpnDelete(p) => self.ask_delete(&p),
            folder::Outcome::NewWireGuard => {
                let fresh = vpnsheet::WgSheet::fresh(&self.snapshot.vpns, &self.ifaces());
                Reply { raise: self.show_vpn(VpnWin::WireGuard(fresh)), ..Reply::redraw_all() }
            }
            folder::Outcome::Import => self.open_import(ctx.forms().text),
            folder::Outcome::CreateHotspot(p) => {
                Reply { raise: self.open_hotspot(&p), ..Reply::redraw_all() }
            }
            folder::Outcome::StopHotspot(p) => {
                self.send(nm::Cmd::StopHotspot(p));
                Reply::redraw()
            }
            folder::Outcome::SavedKeys => Reply { raise: self.open_keys(), ..Reply::redraw_all() },
            folder::Outcome::Spawn(argv) => Reply { spawn: vec![argv], ..Reply::none() },
            folder::Outcome::NotFound(typed) => {
                let text = repriseapp::navrow::panel::not_found(&typed);
                let nav = &mut self.folder.shell.nav;
                let b = MsgBox::ask(tr!("network-title"), text, nav.error_icon());
                nav.retype(&typed);
                self.raise_over(Over::Main, b.sounding(repriseapp::sound::Event::Error));
                Reply::redraw_all()
            }
            folder::Outcome::Refresh => {
                self.send(nm::Cmd::Refresh);
                Reply::none()
            }
            folder::Outcome::Rename(_) => Reply::redraw(),
            folder::Outcome::RenameProfile { device, uuid, name } => {
                self.send(nm::Cmd::RenameProfile { device, uuid, name });
                Reply::redraw()
            }
        }
    }

    fn vpn_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = {
            let Some(w) = self.vpn.as_mut() else {
                return Reply::none();
            };
            if w.saving() && !passes_saving(&ev, |x, y| on_sheet_cancel(w.sheet(), x, y, ctx)) {
                return Reply::none();
            }
            let ev = sheet_dialog_input(w.sheet_mut(), &ev, ctx);
            match w {
                VpnWin::WireGuard(s) => s.event(ev),
                VpnWin::OpenVpn(s) => s.event(ev),
                VpnWin::Plugin(s) => s.event(ev),
            }
        };
        match out {
            vpnsheet::Outcome::None => Reply::none(),
            vpnsheet::Outcome::Redraw => Reply::redraw(),
            vpnsheet::Outcome::Close => {
                self.cancelled(VPN);
                self.close_vpn();
                Reply::redraw_all()
            }
            vpnsheet::Outcome::Problem(text) => {
                let title = self.vpn.as_ref().map(VpnWin::title).unwrap_or_default();
                self.tell_from_sheet(&title, &text);
                Reply::redraw_all()
            }
            vpnsheet::Outcome::Save(cfg) => {
                let uuid = match &self.vpn {
                    Some(VpnWin::WireGuard(s)) => s.uuid.clone(),
                    _ => return Reply::none(),
                };
                let sheet = self.vpn_opened;
                self.save_vpn(nm::Cmd::SaveWireGuard { sheet, uuid, cfg })
            }
            vpnsheet::Outcome::SavePlugin { name, data } => {
                let uuid = match &self.vpn {
                    Some(VpnWin::Plugin(s)) => s.uuid.clone(),
                    _ => return Reply::none(),
                };
                let sheet = self.vpn_opened;
                self.save_vpn(nm::Cmd::SavePluginVpn { sheet, uuid, name, data, secrets: vec![] })
            }
            vpnsheet::Outcome::SaveOpenVpn(cfg) => {
                let uuid = match &self.vpn {
                    Some(VpnWin::OpenVpn(s)) => s.uuid.clone(),
                    _ => return Reply::none(),
                };
                let sheet = self.vpn_opened;
                self.save_vpn(nm::Cmd::SavePluginVpn {
                    sheet,
                    uuid,
                    name: cfg.name.clone(),
                    data: ovpn::to_data(&cfg),
                    secrets: ovpn::secrets(&cfg),
                })
            }
            vpnsheet::Outcome::Browse(field) => {
                let sheet = self.vpn_opened;
                self.open_browse(Browse::Ovpn { field, sheet }, ctx.forms().text)
            }
        }
    }

    fn save_vpn(&mut self, cmd: nm::Cmd) -> Reply {
        if let Some(w) = &mut self.vpn {
            w.set_saving(true);
        }
        self.send(cmd);
        Reply::redraw()
    }

    fn props_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        if p.saving() && !passes_saving(&ev, |x, y| on_form_cancel(&p.form, x, y, ctx)) {
            return Reply::none();
        }
        let ev = dialog_input(&mut p.form, &ev, ctx);
        let out = p.event(ev);
        match out {
            wifiprops::Outcome::None => Reply::none(),
            wifiprops::Outcome::Redraw => Reply::redraw(),
            wifiprops::Outcome::Cancel => {
                self.cancelled(PROPS);
                self.props = None;
                Reply::redraw_all()
            }
            wifiprops::Outcome::Login => {
                let (device, ssid) = (p.device.clone(), p.ssid.clone());
                let ap = ap_for(&self.snapshot, &device, &ssid, "/");
                self.open_eap(&device, &ssid, &ap, false);
                Reply::redraw_all()
            }
            wifiprops::Outcome::Save { autoconnect, remember, key } => {
                p.set_saving(true);
                let cmd = nm::Cmd::SaveWifi {
                    device: p.device.clone(),
                    uuid: p.uuid.clone(),
                    autoconnect,
                    remember,
                    key,
                };
                self.send(cmd);
                Reply::redraw()
            }
        }
    }

    fn status_box_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(b) = self.status_box.as_mut() else {
            return Reply::none();
        };
        if let StatusBox::Ip4(p) = b
            && p.saving()
            && !passes_saving(&ev, |x, y| on_form_cancel(&p.form, x, y, ctx))
        {
            return Reply::none();
        }
        let ev = dialog_input(b.form_mut(), &ev, ctx);
        match b {
            StatusBox::Details(d) => match d.event(ev) {
                details::Outcome::None => Reply::none(),
                details::Outcome::Redraw => Reply::redraw(),
                details::Outcome::Close => {
                    self.status_box = None;
                    Reply::redraw_all()
                }
            },
            StatusBox::Ip4(p) => match p.event(ev) {
                ipprops::Outcome::None => Reply::none(),
                ipprops::Outcome::Redraw => Reply::redraw(),
                ipprops::Outcome::Cancel => {
                    self.cancelled(STATUS_BOX);
                    self.status_box = None;
                    Reply::redraw_all()
                }
                ipprops::Outcome::Save(ip4) => {
                    p.set_saving(true);
                    let cmd =
                        nm::Cmd::SaveIp4 { device: p.device.clone(), uuid: p.uuid.clone(), ip4 };
                    self.send(cmd);
                    Reply::redraw()
                }
            },
        }
    }

    /// Whether window `win` is a sheet waiting for its save.
    fn saving(&self, win: WinId) -> bool {
        match win {
            VPN => self.vpn.as_ref().is_some_and(VpnWin::saving),
            PROPS => self.props.as_ref().is_some_and(wifiprops::WifiProps::saving),
            STATUS_BOX => matches!(&self.status_box, Some(StatusBox::Ip4(p)) if p.saving()),
            _ => false,
        }
    }

    /// Refused (`why`), the sheet stays with what was typed; a dismissed password prompt shows no
    /// box. An answer for a sheet closed before it came leaves a reopened one alone.
    fn ip4_saved(&mut self, uuid: &str, why: Option<String>) {
        let Some(StatusBox::Ip4(p)) = self.status_box.as_mut() else {
            return;
        };
        if !p.saving() || p.uuid != uuid {
            return;
        }
        match why {
            None => self.status_box = None,
            Some(why) => {
                p.set_saving(false);
                if !why.is_empty() {
                    self.tell_over(Over::Ip4, &ipprops::IpProps::title(), &why);
                }
            }
        }
    }

    /// As [`NetApp::ip4_saved`], with a box over the chooser for a `note`.
    fn wifi_saved(&mut self, uuid: &str, why: Option<String>, note: Option<String>) {
        let Some(p) = self.props.as_mut() else {
            return;
        };
        if !p.saving() || p.uuid != uuid {
            return;
        }
        match why {
            None => {
                let title = p.title();
                self.props = None;
                if let Some(note) = note {
                    self.tell_over(Over::Chooser, &title, &note);
                }
            }
            Some(why) => {
                p.set_saving(false);
                let title = p.title();
                if !why.is_empty() {
                    self.tell_over(Over::Props, &title, &why);
                }
            }
        }
    }

    /// As [`NetApp::wifi_saved`]. With its sheet gone, the answer is told over the folder and
    /// leaves a newer sheet alone.
    fn vpn_saved(&mut self, sheet: u64, name: &str, why: Option<String>, note: Option<String>) {
        let open = (self.vpn.as_mut()).filter(|_| sheet == self.vpn_opened);
        match (why, open) {
            (Some(why), Some(w)) => {
                w.set_saving(false);
                let title = w.title();
                if !why.is_empty() {
                    self.tell_from_sheet(&title, &why);
                }
            }
            (Some(why), None) if !why.is_empty() => self.tell(name, &why),
            (Some(_), None) => {}
            (None, open) => {
                if open.is_some() {
                    self.close_vpn();
                }
                if let Some(note) = note {
                    self.tell(name, &note);
                }
            }
        }
    }

    fn hotspot_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.hotspot.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut d.form, &ev, ctx);
        match d.event(ev) {
            hotspot::Outcome::None => Reply::none(),
            hotspot::Outcome::Redraw => Reply::redraw(),
            hotspot::Outcome::Cancel => {
                self.hotspot = None;
                Reply::redraw_all()
            }
            hotspot::Outcome::Start { spot, psk } => {
                if let Some(d) = self.hotspot.take() {
                    self.send(nm::Cmd::Hotspot { device: d.device, spot, psk });
                }
                Reply::redraw_all()
            }
        }
    }

    fn keys_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.keys.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut d.form, &ev, ctx);
        match d.event(ev) {
            savedkeys::Outcome::None => Reply::none(),
            savedkeys::Outcome::Redraw => Reply::redraw(),
            savedkeys::Outcome::Remove(k) => {
                let b = MsgBox::warn(
                    tr!("savedkeys-remove-title"),
                    savedkeys::ask(&k),
                    Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
                )
                .yes_no(1)
                .consent();
                self.notices.ask_over(KEYS, b, Notice::RemoveKeys(k.uuid));
                Reply::redraw_all()
            }
            savedkeys::Outcome::Close => {
                self.keys = None;
                Reply::redraw_all()
            }
        }
    }

    fn import_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some((d, _)) = &mut self.import else {
            return Reply::none();
        };
        let picked = match self.import_host.drive(d, &ev, ctx) {
            Driven::Reply(r) => return *r,
            Driven::Cancelled => None,
            Driven::Picked(path) => Some(path),
        };
        self.picked(picked);
        Reply::redraw_all()
    }

    fn picked(&mut self, picked: Option<PathBuf>) {
        let browse = self.import.take().and_then(|(_, browse)| browse);
        let (path, browse) = match (picked, browse) {
            (Some(path), Some(browse)) => (path, browse),
            (Some(path), None) => return self.import_file(path),
            (None, _) => return,
        };
        let text = match path_text(&path) {
            Ok(text) => text,
            Err(why) => {
                let over = match browse {
                    Browse::Ovpn { sheet, .. } => Over::Vpn(sheet),
                    Browse::Eap(_) => Over::Eap,
                };
                return self.tell_over(over, &tr!("network-choose-file-title"), &why);
            }
        };
        match (browse, &mut self.vpn, &mut self.eap) {
            (Browse::Ovpn { field, sheet }, Some(VpnWin::OpenVpn(s)), _)
                if sheet == self.vpn_opened =>
            {
                s.set_path(field, &text);
            }
            (Browse::Eap(field), _, Some(d)) => d.set_path(field, &path),
            _ => {}
        }
    }

    fn notice_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        match self.notices.event(win, &ev, &ctx.text, &ctx.forms()) {
            Answer::Closed(Notice::Delete { uuid, files }, Some(0)) => {
                self.send(nm::Cmd::DeleteVpn { uuid, files });
                Reply::redraw_all()
            }
            Answer::Closed(Notice::KeepIp6(uuid), Some(0)) => {
                let live = self.snapshot.vpns.iter().any(|v| v.uuid == uuid && v.live());
                self.starting.push_back(nm::Cmd::KeepIp6 { uuid, live, token: None });
                Reply { handoffs: 1, ..Reply::redraw_all() }
            }
            Answer::Closed(Notice::Forget { device, ssid }, Some(0)) => {
                self.send(nm::Cmd::Forget { device, ssid });
                Reply::redraw_all()
            }
            Answer::Closed(Notice::RemoveKeys(uuid), Some(0)) => {
                if let Some(d) = &mut self.keys {
                    d.removing();
                    self.send(nm::Cmd::RemoveKeys(uuid));
                }
                Reply::redraw_all()
            }
            Answer::Closed(..) => Reply::redraw_all(),
            Answer::Redraw => Reply::redraw(),
            Answer::None => Reply::none(),
        }
    }

    fn chooser_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = {
            let Some(c) = self.chooser.as_mut() else {
                return Reply::none();
            };
            c.units = ctx.theme.text;
            c.fit(ctx);
            match ev {
                Event::CloseRequest => chooser::Outcome::Close,
                Event::Key(k) => c.menu_key(&k, ctx).unwrap_or_else(|| c.key(&k, ctx)),
                Event::Pointer(PointerInput::Press { x, y, button, time, .. }) => {
                    c.press(ctx.theme.metrics.click(x, y, time), button, ctx)
                }
                Event::Pointer(PointerInput::Motion { x, y }) => c.motion(x, y, ctx),
                Event::Pointer(PointerInput::Release { .. }) => c.release(ctx),
                Event::Tick => c.tick(ctx),
                Event::Pointer(PointerInput::Leave) => c.leave(ctx),
                Event::Pointer(PointerInput::Scroll { rows, .. }) => c.scroll(rows),
                _ => return Reply::none(),
            }
        };
        ctx.tick_while(self.chooser.as_ref().is_some_and(chooser::Chooser::ticking));
        self.chooser_outcome(out)
    }

    fn chooser_outcome(&mut self, out: chooser::Outcome) -> Reply {
        let device = match &self.chooser {
            Some(c) => c.device_path.clone(),
            None => return Reply::none(),
        };
        let asks = matches!(
            out,
            chooser::Outcome::Forget(_)
                | chooser::Outcome::Properties(_)
                | chooser::Outcome::Hidden
                | chooser::Outcome::Connect { needs_key: true, .. }
        );
        let reply = match out {
            chooser::Outcome::None => Reply::none(),
            chooser::Outcome::Redraw => Reply::redraw(),
            chooser::Outcome::Close => {
                self.close_chooser();
                Reply { raise: self.status.as_ref().map(|_| STATUS), ..Reply::redraw_all() }
            }
            chooser::Outcome::Rescan => {
                self.send(nm::Cmd::Rescan(device));
                Reply::redraw()
            }
            chooser::Outcome::CreateHotspot => {
                Reply { raise: self.open_hotspot(&device), ..Reply::redraw_all() }
            }
            chooser::Outcome::WifiOn => {
                self.send(nm::Cmd::WifiRadio(true));
                Reply::redraw()
            }
            chooser::Outcome::Connections => {
                // The list would stand over the folder, as its child.
                self.close_chooser();
                let was_hidden = std::mem::replace(&mut self.hidden, false);
                Reply { raise: (!was_hidden).then_some(repriseapp::MAIN), ..Reply::redraw_all() }
            }
            chooser::Outcome::Disconnect => {
                self.send(nm::Cmd::Disconnect(device));
                Reply::redraw()
            }
            chooser::Outcome::Forget(ssid) => self.ask_forget(device, ssid),
            chooser::Outcome::Properties(ssid) => {
                let c = self.chooser.as_ref();
                let row = c.and_then(|c| c.rows.iter().find(|r| r.ap.ssid == ssid));
                self.props = row.and_then(|row| wifiprops::WifiProps::new(&device, row));
                Reply::redraw_all()
            }
            chooser::Outcome::Connect {
                ap,
                ssid,
                security: nm::Security::Enterprise,
                needs_key: true,
            } => {
                self.open_eap(&device, &ssid, &ap, false);
                Reply::redraw_all()
            }
            chooser::Outcome::Connect { ap, ssid, security, needs_key: true } => {
                let (shared, remembered) = self.shared_profile(&device, &ssid);
                let d = keydlg::KeyDialog::new(&device, &ssid, &ap, security);
                self.key = Some(d.shared(shared, remembered));
                Reply::redraw_all()
            }
            chooser::Outcome::Connect { ap, ssid, .. } => {
                self.dial(device, ap, ssid, None, false, false);
                Reply::redraw()
            }
            chooser::Outcome::Hidden => {
                self.key = Some(keydlg::KeyDialog::hidden(&device));
                Reply::redraw_all()
            }
        };
        // The sheet or box opened over the chooser has the pointer now.
        if let Some(c) = self.chooser.as_mut().filter(|_| asks) {
            c.let_go();
        }
        reply
    }

    fn key_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(k) = self.key.as_mut() else {
            return Reply::none();
        };
        let ev = dialog_input(&mut k.form, &ev, ctx);
        match k.event(ev) {
            keydlg::Outcome::None => Reply::none(),
            keydlg::Outcome::Redraw => Reply::redraw(),
            keydlg::Outcome::Cancel => {
                self.key = None;
                Reply::redraw_all()
            }
            keydlg::Outcome::Connect(key) => {
                let Some(k) = self.key.take() else {
                    return Reply::redraw_all();
                };
                let (ssid, unsaved) = (k.ssid(), key.is_some() && !k.remembered());
                self.dial(k.device, k.ap, ssid, key, k.hidden, unsaved);
                Reply::redraw_all()
            }
            keydlg::Outcome::Enterprise => {
                if let Some(k) = self.key.take() {
                    self.open_eap(&k.device, &k.ssid(), &k.ap, k.hidden);
                }
                Reply::redraw_all()
            }
        }
    }

    fn eap_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.eap.as_mut() else {
            return Reply::none();
        };
        follow_eap(d, ctx);
        if let Some(r) = formscroll::bar_input(&mut d.fit, &mut d.form, &ev) {
            return r;
        }
        let before = formscroll::focus(&d.form);
        let input = dialog_input(&mut d.form, &ev, ctx);
        let reply = match d.event(input) {
            keydlg::eap::Outcome::None => Reply::none(),
            keydlg::eap::Outcome::Redraw => Reply::redraw(),
            out => return self.eap_outcome(out, ctx),
        };
        let mut reply = formscroll::after_input(&mut d.fit, &mut d.form, &ev, before, reply);
        reply.redraw |= follow_eap(d, ctx);
        reply
    }

    fn eap_outcome(&mut self, out: keydlg::eap::Outcome, ctx: &Ctx) -> Reply {
        match out {
            keydlg::eap::Outcome::None => Reply::none(),
            keydlg::eap::Outcome::Redraw => Reply::redraw(),
            keydlg::eap::Outcome::Browse(field) => {
                self.open_browse(Browse::Eap(field), ctx.forms().text)
            }
            keydlg::eap::Outcome::Cancel => {
                self.eap = None;
                Reply::redraw_all()
            }
            keydlg::eap::Outcome::Connect(login) => {
                let Some(d) = self.eap.take() else {
                    return Reply::redraw_all();
                };
                let (key, unsaved) = (nm::Key::Enterprise(login), !d.remembered());
                self.dial(d.device, d.ap, d.ssid, Some(key), d.hidden, unsaved);
                Reply::redraw_all()
            }
        }
    }

    fn status_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        match ev {
            Event::Suspended(true) => self.speed = None,
            Event::Suspended(false) => self.read_speed(),
            _ => {}
        }
        let Some(s) = self.status.as_mut() else {
            return Reply::none();
        };
        let ev = sheet_dialog_input(&mut s.sheet, &ev, ctx);
        let out = s.event(ev);
        self.status_outcome(out)
    }

    fn status_outcome(&mut self, out: status::Outcome) -> Reply {
        let Some(device) = self.status.as_ref().map(|s| s.device_path.clone()) else {
            return Reply::none();
        };
        match out {
            status::Outcome::None => Reply::none(),
            status::Outcome::Redraw => Reply::redraw(),
            status::Outcome::Disable => {
                self.send(nm::Cmd::Disable(device));
                Reply::redraw()
            }
            status::Outcome::Enable => {
                self.send(nm::Cmd::Enable(device));
                Reply::redraw()
            }
            status::Outcome::Repair => {
                self.send(nm::Cmd::Repair(device));
                Reply::redraw()
            }
            status::Outcome::ViewWireless => {
                Reply { raise: self.open_chooser(&device), ..Reply::redraw_all() }
            }
            status::Outcome::Details | status::Outcome::Properties => {
                let d = self.snapshot.devices.iter().find(|d| d.path == device);
                self.status_box = match (out, d) {
                    (status::Outcome::Details, Some(d)) => {
                        Some(StatusBox::Details(details::Details::new(d)))
                    }
                    (_, Some(d)) => status::tcp_ip_profile(d).map(|(p, ip4)| {
                        StatusBox::Ip4(ipprops::IpProps::new(&device, &p.uuid, ip4))
                    }),
                    (_, None) => None,
                };
                Reply::redraw_all()
            }
            status::Outcome::Close => {
                self.close_status();
                Reply::redraw_all()
            }
        }
    }

    /// The chooser says so until the device settles.
    fn dial(
        &mut self,
        device: String,
        ap: String,
        ssid: nm::Ssid,
        key: Option<nm::Key>,
        hidden: bool,
        unsaved: bool,
    ) {
        if let Some(c) = &mut self.chooser {
            c.connecting = Some(ssid.clone());
        }
        if key.is_some() && self.refused.remove(&ssid) {
            self.sync_refused();
        }
        self.send(nm::Cmd::Connect { device, ap, ssid, key, hidden, unsaved });
    }

    /// Runs on the first event with a [`Ctx`], which `Event::Wake` does not carry, and before each
    /// draw: the icons follow the text size and the scale.
    fn read_icons(&mut self, ctx: &mut Ctx) {
        self.follow_look(ctx);
        self.folder.shell.nav.follow(&[folder::PLACE_ICON], ctx);
        let at = (listview::icon_px(ctx.theme.text), ctx.icons.scale());
        if self.icons_at == at {
            return;
        }
        let pane_px = taskpane::icon_px(ctx.theme.text);
        self.folder.wear_icons(pane_px, |name, px| ctx.icons.get(name, px));
        self.icons_at = at;
        self.folder.icon_px = at.0;
        self.folder.icon_scale = at.1;
        self.vpn_icon = ctx.icons.get("network-vpn", folder::art_px(at.0));
        self.folder.refresh(&self.snapshot, self.vpn_icon.clone());
        self.refit = true;
    }

    /// A look change reaches the program only as a draw.
    fn follow_look(&mut self, ctx: &Ctx) {
        let i = reprisekit::interfaces::interface_of(&ctx.theme);
        if self.folder.interface != i {
            self.folder.interface = i;
            self.folder.refresh(&self.snapshot, self.vpn_icon.clone());
        }
        if let Some(s) = &mut self.status
            && let Some(d) = (self.snapshot.devices.iter()).find(|d| d.path == s.device_path)
        {
            s.follow_look(i, ctx.form_units(), d);
        }
    }
}

impl App for NetApp {
    fn title(&self) -> String {
        tr!("network-title")
    }

    fn app_id(&self) -> String {
        "reprise.network".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(folder::CLIENT)
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let u = ctx.form_units();
        let mut out = Vec::new();
        if let Some(c) = &self.chooser {
            out.push(Child::sheet(CHOOSER, c.name.clone(), u.size(chooser::CLIENT)));
        }
        if let Some(k) = &self.key {
            out.push(Child::modal(KEY, keydlg::KeyDialog::window_title(), u.size(k.client())));
        }
        if let Some(p) = &self.props {
            out.push(Child::modal(PROPS, p.title(), u.size(p.client)));
        }
        if self.eap.is_some() {
            out.push(Child::modal(
                EAP,
                keydlg::eap::EapDialog::window_title(),
                u.size(keydlg::eap::CLIENT),
            ));
        }
        if let Some(s) = &self.status {
            let title = self
                .snapshot
                .devices
                .iter()
                .find(|d| d.path == s.device_path)
                .map(status::Status::window_title)
                .unwrap_or_else(|| tr!("network-status-title"));
            out.push(Child::sheet(STATUS, title, u.size(s.sheet.size)));
        }
        if let Some(b) = &self.status_box {
            out.push(Child::modal(STATUS_BOX, b.title(), u.size(b.client())));
        }
        if let Some(w) = &self.vpn {
            out.push(Child::sheet(VPN, w.title(), u.size(w.sheet().size)));
        }
        if let Some((d, _)) = &self.import {
            out.push(Child::resizable(IMPORT, d.title().into(), d.client()));
        }
        if let Some(h) = &self.hotspot {
            out.push(Child::sheet(
                HOTSPOT,
                hotspot::HotspotDialog::window_title(),
                u.size(h.client),
            ));
        }
        if let Some(d) = &self.keys {
            out.push(Child::sheet(KEYS, savedkeys::SavedKeys::window_title(), u.size(d.client)));
        }
        out.extend(self.notices.child(ctx));
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        // The tray goes first: it takes the bus name, and a second instance exits here.
        match tray::start(waker.clone()).or_exit(self.hidden) {
            Ok(up) => (self.tray, self.msgs) = up.unzip(),
            Err(code) => return repriseapp::Start::Exit(code),
        }
        self.waker = Some(waker.clone());
        let station_waker = waker.clone();
        stations::watch(move || station_waker.wake());
        let (rx, handle) = nm::watch(waker);
        self.nm_rx = Some(rx);
        self.nm = Some(handle);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            use repriseapp::Extended;
            let typed = [KEY, EAP, PROPS]
                .into_iter()
                .find(|&w| self.drop_form(w).is_some_and(|d| password_typed(d.form)));
            let reply = self.wake();
            self.withdraw_orphans();
            return Reply { withdrawn: typed.filter(|&w| self.reader_form(w).is_none()), ..reply };
        }
        if let Event::Handoff(handoff) = ev {
            if let Some(mut cmd) = self.starting.pop_front() {
                if let nm::Cmd::VpnUp { token, .. } | nm::Cmd::KeepIp6 { token, .. } = &mut cmd {
                    *token = handoff.token;
                }
                self.send(cmd);
            }
            return Reply::none();
        }
        self.read_icons(ctx);
        let reply = match win {
            CHOOSER => self.chooser_event(ev, ctx),
            KEY => self.key_event(ev, ctx),
            PROPS => self.props_event(ev, ctx),
            EAP => self.eap_event(ev, ctx),
            STATUS => self.status_event(ev, ctx),
            STATUS_BOX => self.status_box_event(ev, ctx),
            VPN => self.vpn_event(ev, ctx),
            HOTSPOT => self.hotspot_event(ev, ctx),
            KEYS => self.keys_event(ev, ctx),
            IMPORT => self.import_event(ev, ctx),
            w if self.notices.owns(w) => self.notice_event(w, ev, ctx),
            _ => self.folder_event(ev, ctx),
        };
        self.withdraw_orphans();
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.follow_look(ctx);
        self.show_caps_lock(win, repriseapp::caps_lock());
        match win {
            CHOOSER => {
                if let Some(ch) = &mut self.chooser {
                    ch.fit(ctx);
                    ch.draw(c, ctx);
                }
            }
            EAP => {
                let forms = ctx.forms();
                c.fill_rect(c.bounds(), forms.colors.button_face);
                if let Some(d) = &mut self.eap {
                    follow_eap(d, ctx);
                    let paint = forms.paint();
                    form::draw(c, &ctx.text, &paint, &d.form, true, forms.fonts.size_px);
                    d.fit.draw(c, &paint, &d.form);
                }
            }
            w if self.notices.owns(w) => self.notices.draw(c, &ctx.forms(), &ctx.text),
            // Only the folder's own draw has a `Ctx` that means its window, for its last column's
            // width.
            repriseapp::MAIN => {
                if self.folder.follow_look(&self.snapshot, ctx) {
                    self.refit = true;
                }
                if std::mem::take(&mut self.refit) {
                    self.folder.fit_columns(ctx);
                }
                self.folder.draw(c, ctx);
            }
            _ => repriseapp::draw_form_of(self, win, c, ctx),
        }
    }
}

impl repriseapp::Extended for NetApp {
    fn follow_scale(&mut self, win: WinId, _scale: i32, ctx: &mut Ctx) {
        if win == repriseapp::MAIN {
            self.read_icons(ctx);
        }
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn takes_password(&self, win: WinId) -> bool {
        match win {
            KEY => self.key.is_some(),
            EAP => self.eap.is_some(),
            // An administrator's password for the save opens over the sheet.
            _ if self.saving(win) => false,
            PROPS => (self.props.as_ref()).is_some_and(|p| has_password_field(&p.form)),
            VPN => (self.vpn.as_ref()).is_some_and(|w| has_password_field(w.sheet().open())),
            HOTSPOT => self.hotspot.is_some(),
            _ => false,
        }
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        let over = match win {
            EAP if self.props.is_some() => Some(PROPS),
            KEY | EAP | PROPS => self.chooser.as_ref().map(|_| CHOOSER),
            STATUS_BOX => self.status.as_ref().map(|_| STATUS),
            IMPORT => self.browse_over(),
            w => self.notices.parent(w),
        };
        Some(over.unwrap_or(repriseapp::MAIN))
    }

    /// Under the shell layout the folder keeps its nav row whole.
    fn min_size(&self, win: WinId, ctx: &Ctx) -> Option<(i32, i32)> {
        match &self.import {
            Some((d, _)) if win == IMPORT => Some(d.min_client()),
            _ if win == repriseapp::MAIN => folder::Folder::min_width(ctx).map(|w| (w, 1)),
            _ => None,
        }
    }

    /// Under the shell layout the nav row names the window.
    fn bare_caption(&self, win: WinId, theme: &reprisekit::theme::Theme) -> bool {
        win == repriseapp::MAIN && folder::Folder::bare_caption(theme)
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        match win {
            CHOOSER => {
                if let Some(ch) = &self.chooser {
                    ch.access(tree, ctx);
                }
            }
            EAP => {
                if let Some(d) = &mut self.eap {
                    follow_eap(d, ctx);
                    let (root, px) = (reprisekit::access::ROOT, ctx.form_units().px(ctx.base_px()));
                    if let Some(f) = d.fit.access(&d.form, tree, root, &ctx.text, px) {
                        tree.set_focus(f);
                    }
                }
            }
            w if self.notices.owns(w) => self.notices.access(tree, &ctx.text, &ctx.forms()),
            repriseapp::MAIN => self.folder.access(tree, ctx),
            _ => repriseapp::access_form_of(self, win, tree, ctx),
        }
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        if let (repriseapp::MAIN, repriseapp::Reader::Reveal { node, view: true, .. }) = (win, &act)
        {
            return self.folder.reveal_task(*node, ctx);
        }
        if let (CHOOSER, Some(c), repriseapp::Reader::Reveal { at: (x, y), row, .. }) =
            (win, self.chooser.as_mut(), &act)
        {
            let (_, list) = c.layout(ctx);
            return list.contains(*x, *y) && c.list.reveal(*row, list, &ctx.theme.controls());
        }
        match (win, self.eap.as_mut()) {
            (EAP, Some(d)) => formscroll::reader(Some(&mut d.fit), &mut d.form, act, ctx),
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == repriseapp::MAIN {
            return Some(Box::new(&mut self.folder.popup));
        }
        if win == CHOOSER {
            return Some(Box::new(&mut self.chooser.as_mut()?.popup));
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        if self.saving(win) {
            return None;
        }
        match self.reader_form(win)? {
            ReaderForm::Form(d) => Some(d),
            ReaderForm::Sheet(s) => Some(DropForm { form: s.open_mut(), px: None }),
        }
    }

    fn reader_form(&mut self, win: WinId) -> Option<ReaderForm<'_>> {
        let form = match win {
            STATUS => return Some(ReaderForm::Sheet(&mut self.status.as_mut()?.sheet)),
            VPN => return Some(ReaderForm::Sheet(self.vpn.as_mut()?.sheet_mut())),
            KEY => &mut self.key.as_mut()?.form,
            EAP => &mut self.eap.as_mut()?.form,
            PROPS => &mut self.props.as_mut()?.form,
            STATUS_BOX => self.status_box.as_mut()?.form_mut(),
            HOTSPOT => &mut self.hotspot.as_mut()?.form,
            KEYS => &mut self.keys.as_mut()?.form,
            _ => return None,
        };
        Some(ReaderForm::Form(DropForm { form, px: None }))
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        (win == IMPORT)
            .then_some(FileDrop { dlg: &mut self.import.as_mut()?.0, host: &mut self.import_host })
    }
}

/// True when it refit or scrolled. A notes refit keeps the view where it was and the focused
/// control in it: a fit alone would scroll back up to the intro.
fn follow_eap(d: &mut keydlg::eap::EapDialog, ctx: &Ctx) -> bool {
    let mut moved = formscroll::follow(&mut d.fit, &mut d.form, ctx);
    if std::mem::take(&mut d.refit) && !moved {
        let at = d.fit.offset();
        formscroll::refit(&mut d.fit, &mut d.form, ctx);
        d.fit.scroll_to(&mut d.form, at);
        d.fit.reveal_focus(&mut d.form);
        moved = true;
    }
    if std::mem::take(&mut d.said) {
        moved |= d.show_status();
    }
    moved
}

/// The access point radio `device` dials for network `ssid`: `held` while it is in the scan, else
/// the strongest one carrying `ssid`, "/" (NetworkManager picks) once none does.
fn ap_for(s: &nm::Snapshot, device: &str, ssid: &nm::Ssid, held: &str) -> String {
    let wifi = (s.devices.iter().find(|d| d.path == device)).and_then(|d| d.wifi.as_ref());
    let carrying = || (wifi.iter().flat_map(|w| &w.aps)).filter(|a| &a.ssid == ssid);
    (carrying().find(|a| a.path == held))
        .or(carrying().next())
        .map_or_else(|| "/".into(), |a| a.path.clone())
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn hotspot_clients(d: &nm::Device) -> Option<usize> {
    d.hotspot.as_ref().and_then(|_| stations::count(&d.iface))
}

pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, |hidden| NetApp { hidden, ..NetApp::default() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::{Extended, KeyInput, Mods};
    use reprisekit::interface::Interface;
    use reprisekit::textedit::{EditKey, keysym};
    use reprisekit::theme::Theme;

    /// Skips the scans a chooser asks for as it opens.
    fn next_cmd(
        sent: &async_channel::Receiver<nm::Cmd>,
    ) -> Result<nm::Cmd, async_channel::TryRecvError> {
        loop {
            match sent.try_recv() {
                Ok(nm::Cmd::Scan(_)) => {}
                r => return r,
            }
        }
    }

    fn ctrl_v() -> Event {
        let sym = u32::from(b'v');
        Event::Key(KeyInput::pressed(sym, None, Mods::CTRL))
    }

    /// The default theme and font, and an icon theme nothing carries.
    pub(crate) fn test_ctx(size: (i32, i32)) -> Ctx {
        Ctx::new(
            reprisekit::theme::Theme::default(),
            reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::waker(),
        )
        .with_size(size)
    }

    fn lab_row() -> chooser::NetRow {
        let saved = nm::SavedProfile {
            uuid: "uuid-Lab".into(),
            id: "Lab".into(),
            key_mgmt: "wpa-psk".into(),
            remembered: true,
            ..nm::SavedProfile::default()
        };
        chooser::NetRow {
            ap: nm::AccessPoint {
                path: "/ap/1".into(),
                ssid: "Lab".into(),
                strength: 70,
                security: nm::Security::Psk,
                known: true,
                profiles: vec![saved],
                ..nm::AccessPoint::default()
            },
            tag: String::new(),
        }
    }

    #[test]
    fn caps_lock_is_told_in_every_box_that_hides_a_password() {
        fn told(app: &mut NetApp, win: WinId, id: &str) {
            for (on, want) in [(true, kit_tr!("caps-lock-on")), (false, String::new())] {
                app.open_form(win).unwrap().focus_id(id);
                app.show_caps_lock(win, on);
                assert_eq!(app.open_form(win).unwrap().label(CAPS), Some(&*want), "{win:?} {id}");
            }
        }
        let key = keydlg::KeyDialog::new("/dev/1", &"Lab".into(), "/ap/7", nm::Security::Psk);
        let mut app = NetApp {
            hotspot: Some(hotspot::HotspotDialog::new(
                "/dev/1",
                nm::Hotspot::default(),
                false,
                None,
            )),
            key: Some(key),
            eap: Some(keydlg::eap::EapDialog::new("/dev/1", &"Lab".into(), "/ap/8")),
            props: wifiprops::WifiProps::new("/dev/1", &lab_row()),
            ..NetApp::default()
        };
        for (win, id) in [(HOTSPOT, "password"), (KEY, "key"), (EAP, "password"), (PROPS, "key")] {
            told(&mut app, win, id);
        }
        app.key = Some(keydlg::KeyDialog::hidden("/dev/1"));
        told(&mut app, KEY, "key");
        let both = ("connection-type".to_string(), "password-tls".to_string());
        let guard = wg::Config { peers: vec![wg::Peer::default()], ..wg::Config::default() };
        let ovpn = ovpn::from_data("Office", &[both]);
        for (sheet, ids) in [
            (VpnWin::WireGuard(vpnsheet::WgSheet::new(&guard, None)), ["key", "psk"]),
            (VpnWin::OpenVpn(vpnsheet::OvpnSheet::new("uuid-5", &ovpn)), ["password", "keypass"]),
        ] {
            app.vpn = Some(sheet);
            for (page, id) in ids.into_iter().enumerate() {
                app.vpn.as_mut().unwrap().sheet_mut().tabs.open = page;
                told(&mut app, VPN, id);
            }
        }
    }

    #[test]
    fn the_key_field_pastes_and_copies_nothing() {
        let mut ctx = test_ctx(keydlg::CLIENT);
        let mut app = NetApp {
            key: Some(keydlg::KeyDialog::new("/dev/1", &"Lab".into(), "/ap/7", nm::Security::Psk)),
            ..NetApp::default()
        };
        app.key.as_mut().unwrap().form.focus_id("key");
        key_ready(&mut app);
        let ctrl = |ch: u8| Event::Key(KeyInput::pressed(u32::from(ch), None, Mods::CTRL));
        app.event(KEY, ctrl(b'v'), &mut ctx);
        assert!(repriseapp::keys::take_clipboard_for_tests().paste);
        app.event(KEY, Event::Pasted("hunter22".into()), &mut ctx);
        app.event(KEY, ctrl(b'a'), &mut ctx);
        app.event(KEY, ctrl(b'c'), &mut ctx);
        assert_eq!(repriseapp::keys::take_clipboard_for_tests().copy, None);
        app.event(KEY, ctrl(b'x'), &mut ctx);
        assert_eq!(repriseapp::keys::take_clipboard_for_tests().copy, None);
    }

    #[test]
    fn the_rows_art_and_the_signal_bars_grow_with_the_text() {
        use reprisekit::art::signalbars;
        let device = |path: &str, kind| nm::Device {
            path: path.into(),
            kind,
            state: nm::State::Connected,
            managed: true,
            ..Default::default()
        };
        let mut wifi = device("/dev/2", nm::Kind::Wifi);
        wifi.wifi = Some(nm::Wifi { strength: 60, ..Default::default() });
        let mut app = NetApp {
            snapshot: nm::Snapshot {
                devices: vec![device("/dev/1", nm::Kind::Wired), wifi],
                nm_running: true,
                ..Default::default()
            },
            ..NetApp::default()
        };
        let mut ctx = test_ctx(folder::CLIENT);
        let worn = |app: &NetApp| app.folder.list.view.rows[0].icon.as_ref().map(|c| c.width);
        app.follow_scale(repriseapp::MAIN, 1, &mut ctx);
        assert_eq!(worn(&app), Some(16));
        ctx.theme = ctx.theme.with_text_size(200);
        app.follow_scale(repriseapp::MAIN, 1, &mut ctx);
        assert_eq!(worn(&app), Some(32), "the 32 px art at 200%");

        app.open_status("/dev/2");
        ctx.text_size = 200;
        app.draw(STATUS, &mut Canvas::new(1, 1), &ctx);
        let mut twice = Canvas::new(2 * signalbars::WIDTH as u32, 2 * signalbars::HEIGHT as u32);
        signalbars::draw_grown(&mut twice, 0, 0, 3, true, 2);
        let page = app.status.as_ref().expect("the status window").sheet.open();
        let Some(form::Control::Picture { canvas, .. }) = page.control("signal") else {
            panic!("no signal bars");
        };
        assert_eq!(canvas.as_ref(), Some(&twice));
    }

    fn shown(app: &NetApp) -> Option<(String, WinId)> {
        let (b, _) = app.notices.up()?;
        Some((b.fields.text.clone(), app.notices.win()?))
    }

    #[test]
    fn an_unknown_address_gets_the_cannot_find_box_and_edits_again() {
        let mut app = NetApp::default();
        let ctx = test_ctx(folder::CLIENT);
        app.folder_outcome(folder::Outcome::NotFound("zzz".into()), &ctx);
        let text = shown(&app).map(|(t, _)| t);
        let want = "Cannot find 'zzz'. Check the spelling and try again.";
        assert_eq!(text.as_deref(), Some(want));
        let edit = app.folder.shell.nav.row.crumbs.edit.combo.edit.as_ref();
        assert_eq!(edit.map(|e| e.selected_text()), Some("zzz"));
    }

    fn enter() -> Event {
        Event::Key(KeyInput::pressed(keysym::RETURN, None, Mods::default()))
    }

    fn with_vpns(paths: &[&str]) -> (NetApp, async_channel::Receiver<nm::Cmd>) {
        let (nm, sent) = nm::NmHandle::channel();
        let mut app = NetApp { nm: Some(nm), ..NetApp::default() };
        for (i, p) in paths.iter().enumerate() {
            app.snapshot.vpns.push(nm::Vpn {
                conn_path: p.to_string(),
                uuid: p.replace("/conn/", "uuid-"),
                name: format!("VPN {i}"),
                ..nm::Vpn::default()
            });
        }
        (app, sent)
    }

    #[test]
    fn a_held_enter_connects_a_vpn_and_leaves_it_connecting() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_vpns(&["/conn/a"]);
        app.snapshot.nm_running = true;
        app.folder.refresh(&app.snapshot, None);
        app.folder.list.view.selection.set_only(Some(0));
        assert_eq!(app.event(repriseapp::MAIN, enter(), &mut ctx).handoffs, 1);
        let handoff = Handoff { token: Some("t".into()), by_key: true };
        app.event(repriseapp::MAIN, Event::Handoff(handoff), &mut ctx);
        let up = nm::Cmd::VpnUp { connection: "/conn/a".into(), token: Some("t".into()) };
        assert_eq!(next_cmd(&sent), Ok(up));
        app.snapshot.vpns[0].state = nm::VpnState::Connecting;
        app.event(repriseapp::MAIN, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_err(), "the repeat sends nothing");
        let Event::Key(k) = enter() else { unreachable!() };
        app.event(repriseapp::MAIN, Event::KeyUp(k), &mut ctx);
        app.event(repriseapp::MAIN, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(nm::Cmd::VpnDown("/conn/a".into())));
    }

    #[test]
    fn only_a_yes_keeps_ipv6_in_the_tunnel_and_a_question_no_longer_true_goes() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_vpns(&["/conn/a"]);
        app.snapshot.vpns[0].ip6_outside = Some(wg::Ip6Outside::Off);
        for live in [false, true] {
            app.snapshot.vpns[0].state = if live { nm::VpnState::Up } else { nm::VpnState::Down };
            app.folder_outcome(folder::Outcome::KeepIp6("/conn/a".into()), &ctx);
            let (_, win) = shown(&app).expect("the question");
            assert_eq!(app.event(win, Event::CloseRequest, &mut ctx).handoffs, 0);
            assert!(next_cmd(&sent).is_err(), "closed is no yes");
            app.folder_outcome(folder::Outcome::KeepIp6("/conn/a".into()), &ctx);
            let (_, win) = shown(&app).expect("the question");
            assert_eq!(app.event(win, enter(), &mut ctx).handoffs, 1);
            let handoff = Handoff { token: Some("t".into()), by_key: true };
            app.event(repriseapp::MAIN, Event::Handoff(handoff), &mut ctx);
            let keep = nm::Cmd::KeepIp6 { uuid: "uuid-a".into(), live, token: Some("t".into()) };
            assert_eq!(next_cmd(&sent), Ok(keep));
        }
        app.folder_outcome(folder::Outcome::KeepIp6("/conn/a".into()), &ctx);
        app.snapshot.vpns[0].ip6_outside = None;
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.notices.is_empty());
    }

    #[test]
    fn the_ipv6_balloon_opens_the_question_or_the_properties_where_a_yes_would_change_nothing() {
        for why in [wg::Ip6Outside::Off, wg::Ip6Outside::NotRouted] {
            let (mut app, sent) = with_vpns(&["/conn/a"]);
            app.snapshot.vpns[0].state = nm::VpnState::Up;
            app.snapshot.vpns[0].ip6_outside = Some(why);
            app.hidden = true;
            let (tx, rx) = std::sync::mpsc::channel();
            app.msgs = Some(rx);
            tx.send((reprisetray::Msg::BalloonClicked(tray::TAG_IP6), None)).unwrap();
            app.wake();
            let asks = why == wg::Ip6Outside::Off;
            assert_eq!((app.hidden, shown(&app).is_some()), (false, asks));
            let loads = nm::Cmd::LoadVpn("/conn/a".into());
            assert_eq!(next_cmd(&sent).ok(), (!asks).then_some(loads));
        }
    }

    #[test]
    fn a_notice_told_while_one_is_open_opens_in_a_fresh_window_when_it_closes() {
        let mut ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp::default();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.tell("Import", "first");
        app.tell("Import", "second");
        let (text, first) = shown(&app).expect("a notice");
        assert_eq!(text, "first");
        app.event(first, Event::CloseRequest, &mut ctx);
        let (text, second) = shown(&app).expect("the queued notice");
        assert_eq!(text, "second");
        assert_ne!(second, first);
        app.event(second, Event::CloseRequest, &mut ctx);
        assert!(app.notices.is_empty());
    }

    #[test]
    fn a_notice_raised_under_confirm_delete_waits_and_comes_up_after_the_answer() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_vpns(&["/conn/a"]);
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.ask_delete("/conn/a");
        app.tell("Import", "unreadable");
        assert!(
            matches!(app.notices.up(), Some((_, Notice::Delete { uuid, .. }))if uuid == "uuid-a")
        );
        let icon = |app: &NetApp| app.notices.up().and_then(|(b, _)| b.fields.icon.clone());
        assert_eq!(icon(&app), Some(repriseapp::box_icon(repriseapp::QUESTION_ICON)));
        let (_, win) = shown(&app).unwrap();
        app.event(win, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_err(), "Enter on the question deletes nothing");
        assert_eq!(shown(&app).map(|(t, _)| t).as_deref(), Some("unreadable"));
        assert_eq!(icon(&app), Some(repriseapp::box_icon(repriseapp::WARNING_ICON)));
    }

    #[test]
    fn yes_on_confirm_delete_deletes_the_vpn_it_was_asked_about_with_a_notice_queued_behind() {
        use reprisebus::testsession::TestDir as _;
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_vpns(&["/conn/a", "/conn/b"]);
        let certs = "networkmanagement/certificates/nm-openvpn/asked-key.pem";
        let key = reprisexdg::data_home().unwrap().file(certs, "key");
        app.snapshot.vpns[0].files = [key.clone(), "/home/ann/own-ca.pem".into()].into();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.ask_delete("/conn/b");
        let (text, win) = shown(&app).unwrap();
        assert!(!text.contains("certificate"), "{text}");
        app.event(win, Event::CloseRequest, &mut ctx);
        app.ask_delete("/conn/a");
        app.tell("Import", "unreadable");
        let (text, win) = shown(&app).unwrap();
        assert!(text.contains("certificate"), "{text}");
        let y = KeyInput::pressed(u32::from('y'), Some("y"), Mods::default());
        app.event(win, Event::Key(y), &mut ctx);
        assert_eq!(
            next_cmd(&sent),
            Ok(nm::Cmd::DeleteVpn { uuid: "uuid-a".into(), files: [key].into() })
        );
        let (_, win) = shown(&app).expect("the notice is up after the answer");
        app.event(win, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_err(), "OK on the notice deletes nothing");
    }

    fn ovpn_sheet(conn: &str) -> VpnWin {
        VpnWin::OpenVpn(vpnsheet::OvpnSheet::new(conn, &ovpn::Config::default()))
    }

    fn ca_of(app: &NetApp) -> Option<PathBuf> {
        match &app.vpn {
            Some(VpnWin::OpenVpn(s)) => s.path_of("ca"),
            _ => None,
        }
    }

    #[test]
    fn a_browse_result_lands_in_the_sheet_that_asked() {
        let u = Theme::default().text;
        let mut app = NetApp::default();
        app.show_vpn(ovpn_sheet("/conn/a"));
        let sheet = app.vpn_opened;
        app.open_browse(Browse::Ovpn { field: "ca", sheet }, u);
        app.show_vpn(ovpn_sheet("/conn/b"));
        assert_eq!(app.parent(IMPORT), Some(repriseapp::MAIN));
        app.picked(Some("/certs/other.crt".into()));
        assert_eq!(ca_of(&app), None, "the sheet that replaced it keeps its field");

        let sheet = app.vpn_opened;
        app.open_browse(Browse::Ovpn { field: "ca", sheet }, u);
        assert_eq!(app.parent(IMPORT), Some(VPN));
        let odd: &std::ffi::OsStr = std::os::unix::ffi::OsStrExt::from_bytes(b"/certs/caf\xe9.crt");
        app.picked(Some(odd.into()));
        assert_eq!(ca_of(&app), None, "a name that no field can hold");
        assert!(matches!(app.notices.up(), Some((_, Notice::Tell(Over::Vpn(n)))) if *n == sheet));
        app.open_browse(Browse::Ovpn { field: "ca", sheet }, u);
        app.picked(Some("/certs/b.crt".into()));
        assert_eq!(ca_of(&app), Some("/certs/b.crt".into()));
    }

    /// NetworkManager's answer to Properties on OpenVPN connection `conn`, read by a wake.
    fn loaded(app: &mut NetApp, tx: &std::sync::mpsc::Sender<nm::NmMsg>, conn: &str) -> Reply {
        let edit = nm::VpnEdit::Plugin {
            uuid: conn.into(),
            name: conn.trim_start_matches("/conn/").into(),
            kind: "openvpn".into(),
            data: vec![],
            held: None,
        };
        tx.send(nm::NmMsg::Vpn(edit)).unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT))
    }

    #[test]
    fn an_imported_wireguard_file_gets_a_free_interface_and_its_commands_are_named() {
        let dir = testdir::TestDir::new();
        let conf = "[Interface]\nPostUp = a\nPreDown = b\n";
        let file = dir.file("wg0.conf", conf, 0o600);
        let mut app = NetApp::default();
        app.snapshot.vpns.push(nm::Vpn { iface: "wg0".into(), ..nm::Vpn::default() });
        let import = |app: &mut NetApp, file| {
            app.import_file(file);
            let start = std::time::Instant::now();
            while app.importing.is_some() && start.elapsed() < reprisebus::testbus::CEILING {
                app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT));
            }
        };
        let big = dir.file("big.conf", &"#".repeat(IMPORT_MAX + 1), 0o600);
        import(&mut app, big);
        let (text, win) = shown(&app).expect("a file too large is told");
        assert!(text.contains("too large"), "{text}");
        assert!(app.vpn.is_none());
        app.event(win, enter(), &mut test_ctx(folder::CLIENT));
        import(&mut app, file);
        match &app.vpn {
            Some(VpnWin::WireGuard(s)) => assert_eq!(s.config().iface, "wg1"),
            _ => panic!("the sheet is open"),
        }
        let (text, win) = shown(&app).expect("the skipped lines are told");
        assert!(text.contains("PostUp, PreDown"), "{text}");
        assert_eq!(app.parent(win), Some(VPN));
    }

    #[test]
    fn a_name_the_kernel_uses_is_no_free_interface() {
        let app = NetApp::default();
        assert_ne!(wg::free_iface("lo", &app.ifaces()), "lo");
    }

    #[test]
    fn what_networkmanager_answers_to_a_change_is_told_in_a_box_over_the_folder() {
        let refused = nm::NmMsg::RenameRefused {
            device: "/dev/1".into(),
            why: "Insufficient privileges.".into(),
        };
        let saved = nm::NmMsg::VpnSaved {
            sheet: 1,
            name: "Office".into(),
            why: None,
            note: Some("In the keyfile.".into()),
        };
        for (msg, title, text) in [
            (refused, "Could not rename Network Connections", "Insufficient privileges."),
            (saved, "Office", "In the keyfile."),
            (
                nm::NmMsg::FilesLeft("/c/key.pem: Access is denied".into()),
                "Network Connections",
                &tr!("network-files-left", files = "/c/key.pem: Access is denied"),
            ),
        ] {
            let (tx, rx) = std::sync::mpsc::channel();
            let mut app = NetApp { nm_rx: Some(rx), ..NetApp::default() };
            tx.send(msg).unwrap();
            app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT));
            assert_eq!(shown(&app).expect("a box is up").0, text);
            assert_eq!(app.notices.up().unwrap().0.title, title);
        }
    }

    #[test]
    fn cancel_in_a_sheet_gives_up_the_save_it_waits_for() {
        let ap = nm::AccessPoint {
            ssid: "home".into(),
            profiles: vec![nm::SavedProfile::default()],
            ..nm::AccessPoint::default()
        };
        let mut snapshot = radios(&["/dev/1"]);
        snapshot.devices[0].wifi = Some(nm::Wifi { aps: vec![ap], ..nm::Wifi::default() });
        for sheet in [VPN, PROPS, STATUS_BOX] {
            let mut ctx = test_ctx(folder::CLIENT);
            let (nm, _sent) = nm::NmHandle::channel();
            let prompted = nm.prompted.clone();
            let snapshot = snapshot.clone();
            let mut app = NetApp { nm: Some(nm), snapshot, ..NetApp::default() };
            app.show_vpn(VpnWin::Plugin(vpnsheet::PluginSheet::new("/conn/b", "Lab", "vpnc", &[])));
            app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
            app.chooser_outcome(chooser::Outcome::Properties("home".into()));
            let ip4 = ipprops::IpProps::new("/dev/1", "uuid-1", &nm::ProfileIp4::default());
            app.status_box = Some(StatusBox::Ip4(ip4));
            prompted.begin(sheet);
            for win in [VPN, PROPS, STATUS_BOX].into_iter().filter(|win| *win != sheet) {
                app.event(win, Event::CloseRequest, &mut ctx);
            }
            assert!(!prompted.end(), "another sheet's");
            prompted.begin(sheet);
            app.event(sheet, Event::CloseRequest, &mut ctx);
            assert!(prompted.end());
        }
    }

    #[test]
    fn a_refused_vpn_save_keeps_its_sheet_and_what_was_typed() {
        let key = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
        let wireguard = wg::Config {
            name: "Away".into(),
            iface: "wg0".into(),
            private_key: nm::Psk::new(key),
            ..wg::Config::default()
        };
        let openvpn = ovpn::Config {
            name: "Office".into(),
            gateway: "vpn.example.org".into(),
            user: "alice".into(),
            ca: "/certs/ca.crt".into(),
            auth: ovpn::Auth::Password,
            ..ovpn::Config::default()
        };
        let data = [("Xauth username".to_string(), "alice".to_string())];
        let sheets = [
            VpnWin::WireGuard(vpnsheet::WgSheet::new(&wireguard, None)),
            VpnWin::OpenVpn(vpnsheet::OvpnSheet::new("/conn/a", &openvpn)),
            VpnWin::Plugin(vpnsheet::PluginSheet::new("/conn/b", "Lab", "vpnc", &data)),
        ];
        for w in sheets {
            let mut ctx = test_ctx(folder::CLIENT);
            let (nm, sent) = nm::NmHandle::channel();
            let (tx, rx) = std::sync::mpsc::channel();
            let mut app = NetApp { nm: Some(nm), nm_rx: Some(rx), ..NetApp::default() };
            app.show_vpn(w);
            app.event(VPN, ctrl_v(), &mut ctx);
            app.event(VPN, Event::Pasted("2".into()), &mut ctx);
            let typed = app.vpn.as_ref().map(VpnWin::values);
            let answer = |app: &mut NetApp, ctx: &mut Ctx, sheet, why: Option<&str>| {
                tx.send(nm::NmMsg::VpnSaved {
                    sheet,
                    name: "Away".into(),
                    why: why.map(str::to_string),
                    note: None,
                })
                .unwrap();
                app.event(repriseapp::MAIN, Event::Wake, ctx);
            };

            let secret = |app: &NetApp| repriseapp::Extended::takes_password(app, VPN);
            let asks = secret(&app);
            app.event(VPN, enter(), &mut ctx);
            assert!(next_cmd(&sent).is_ok());
            assert!(!secret(&app), "polkit's box takes the keyboard");
            app.event(VPN, enter(), &mut ctx);
            assert!(next_cmd(&sent).is_err(), "OK is grey until the answer");
            app.event(VPN, ctrl_v(), &mut ctx);
            app.event(VPN, Event::Pasted("3".into()), &mut ctx);
            typed_in(&mut app, &mut ctx, VPN, "4");
            assert!(app.drop_form(VPN).is_none(), "a drop would be lost too");
            assert!(
                app.vpn.as_ref().map(VpnWin::values) == typed,
                "nothing changes what is being saved"
            );
            let sheet = app.vpn_opened;
            answer(&mut app, &mut ctx, sheet - 1, None);
            assert!(app.vpn.as_ref().is_some_and(VpnWin::saving), "not its own");

            answer(&mut app, &mut ctx, sheet, Some(""));
            assert!(shown(&app).is_none(), "a dismissed prompt shows no box");
            assert!(app.drop_form(VPN).is_some());
            assert_eq!(secret(&app), asks);
            app.event(VPN, enter(), &mut ctx);
            assert!(next_cmd(&sent).is_ok(), "OK is back");

            answer(&mut app, &mut ctx, sheet, Some("Not authorized."));
            let (text, win) = shown(&app).expect("a refusal is told");
            assert_eq!(text, "Not authorized.");
            assert_eq!(app.parent(win), Some(VPN));
            assert!(app.vpn.as_ref().map(VpnWin::values) == typed);
            app.event(win, enter(), &mut ctx);

            app.event(VPN, enter(), &mut ctx);
            assert!(next_cmd(&sent).is_ok());
            answer(&mut app, &mut ctx, sheet, None);
            assert!(app.vpn.is_none(), "saved closes the sheet");
        }
    }

    #[test]
    fn properties_on_another_vpn_replace_an_untouched_sheet_and_bring_an_edited_one_forward() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp { nm_rx: Some(rx), ..NetApp::default() };
        let title = |app: &NetApp| app.vpn.as_ref().map(VpnWin::title);
        loaded(&mut app, &tx, "/conn/office");
        assert_eq!(loaded(&mut app, &tx, "/conn/lab").raise, None);
        assert_eq!(title(&app).as_deref(), Some("lab Properties"));

        app.event(VPN, ctrl_v(), &mut ctx);
        app.event(VPN, Event::Pasted("2".into()), &mut ctx);
        let edited = title(&app);
        assert_ne!(edited.as_deref(), Some("lab Properties"), "the name took the paste");
        let r = loaded(&mut app, &tx, "/conn/office");
        assert_eq!(r.raise, Some(VPN));
        assert_eq!(title(&app), edited, "with its edit");
    }

    #[test]
    fn a_problem_on_a_vpn_sheet_covers_that_sheet_while_it_is_open() {
        let mut ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp::default();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.show_vpn(ovpn_sheet("/conn/a"));
        app.tell_from_sheet("VPN", "The gateway is missing.");
        let (_, win) = shown(&app).unwrap();
        assert_eq!(app.parent(win), Some(VPN));
    }

    #[test]
    fn a_problem_for_a_window_that_has_closed_covers_the_folder() {
        let mut ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp::default();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.tell_over(Over::Vpn(99), "VPN", "The gateway is missing.");
        let (text, win) = shown(&app).unwrap();
        assert_eq!(text, "The gateway is missing.");
        assert_eq!(app.parent(win), Some(repriseapp::MAIN));
    }

    #[test]
    fn a_known_network_not_the_users_alone_greys_remember_as_its_profile_keeps_the_key() {
        let ctx = test_ctx(folder::CLIENT);
        let remember = |form: &reprisekit::controls::form::Form| {
            (form.checked("remember").unwrap(), form.enabled("remember").unwrap())
        };
        // (mine, remembered by the profile, Remember checked, Remember live)
        for (mine, remembered, checked, live) in
            [(false, true, true, false), (false, false, false, false), (true, false, true, true)]
        {
            let mut snapshot = radios(&["/dev/1"]);
            snapshot.devices[0].wifi = Some(nm::Wifi {
                saved: saved_lab(nm::SavedProfile {
                    mine,
                    remembered,
                    ..nm::SavedProfile::default()
                }),
                ..nm::Wifi::default()
            });
            let mut app = NetApp { snapshot, netagent: Some(true), ..NetApp::default() };
            app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
            app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
            let k = app.key.as_mut().unwrap();
            k.event(form::Event::Changed("key"));
            let case = format!("mine: {mine}, remembered: {remembered}");
            assert_eq!(remember(&k.form), (checked, live), "key prompt, {case}");
            app.event(KEY, Event::CloseRequest, &mut test_ctx(folder::CLIENT));
            app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
            let d = app.eap.as_mut().unwrap();
            d.event(form::Event::Changed("user"));
            assert_eq!(remember(&d.form), (checked, live), "login, {case}");
        }
    }

    /// `profile` as the one saved for Lab.
    fn saved_lab(profile: nm::SavedProfile) -> std::collections::HashMap<nm::Ssid, nm::Saved> {
        let saved = nm::Saved { has_key: true, manual: false, profiles: vec![profile] };
        std::collections::HashMap::from([("Lab".into(), saved)])
    }

    /// An 802.1X profile, not the user's alone, whose password the agent asks for.
    fn asked_password() -> nm::SavedProfile {
        nm::SavedProfile {
            key_mgmt: "wpa-eap".into(),
            agent_login: nm::AgentLogin { password: true, key_password: false },
            remembered: true,
            ..nm::SavedProfile::default()
        }
    }

    /// Whether the login's field `id` takes input.
    fn live(app: &NetApp, id: &str) -> bool {
        app.eap.as_ref().unwrap().form.enabled(id).unwrap()
    }

    #[test]
    fn a_failed_login_opens_filled_from_connect_and_from_properties() {
        let mut ctx = test_ctx(chooser::CLIENT);
        let login = nm::Enterprise {
            ca: nm::CaSource::System,
            domain: "radius.uni.exmaple".into(),
            identity: "alice".into(),
            ..nm::Enterprise::default()
        };
        let profile = nm::SavedProfile { login: Some(Box::new(login)), ..asked_password() };
        let mut s = scanning(&[("/ap/1", "Lab")]);
        let w = s.devices[0].wifi.as_mut().unwrap();
        (w.aps[0].security, w.aps[0].known) = (nm::Security::Enterprise, true);
        w.aps[0].profiles = vec![profile.clone()];
        w.saved = saved_lab(profile);
        let (mut app, _sent) = with_radios(&["/dev/1"]);
        app.netagent = Some(true);
        scanned(&mut app, s);
        app.open_chooser("/dev/1");
        let (tx, rx) = std::sync::mpsc::channel();
        app.nm_rx = Some(rx);
        tx.send(nm::NmMsg::KeyRefused { ssid: "Lab".into(), asked: true }).unwrap();
        app.wake();
        for properties in [false, true] {
            app.eap = None;
            if properties {
                app.chooser_outcome(chooser::Outcome::Properties("Lab".into()));
                app.props.as_mut().unwrap().form.focus_id("login");
                app.event(PROPS, enter(), &mut ctx);
                assert_eq!(app.parent(EAP), Some(PROPS));
            } else {
                app.chooser.as_mut().unwrap().list.select_row(Some(0));
                app.event(CHOOSER, enter(), &mut ctx);
            }
            let form = &app.eap.as_ref().expect("the login").form;
            assert_eq!(form.edit_text("domain"), "radius.uni.exmaple");
            assert_eq!(form.edit_text("user"), "alice");
            assert_eq!(form.enabled("connect"), Some(true), "the agent asks for the password");
        }
    }

    #[test]
    fn a_login_greys_the_password_only_while_the_agent_runs_and_keeps_it() {
        let ctx = test_ctx(folder::CLIENT);
        let mut snapshot = radios(&["/dev/1"]);
        snapshot.devices[0].wifi =
            Some(nm::Wifi { saved: saved_lab(asked_password()), ..nm::Wifi::default() });
        for (runs, greyed) in [(true, true), (false, false)] {
            let mut app =
                NetApp { snapshot: snapshot.clone(), netagent: Some(runs), ..NetApp::default() };
            app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
            app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
            assert_eq!(!live(&app, "password"), greyed, "the agent runs: {runs}");
            assert!(live(&app, "user"));
        }
        let mut app =
            NetApp { snapshot: snapshot.clone(), netagent: Some(true), ..NetApp::default() };
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        let mut kept = snapshot.clone();
        kept.devices[0].wifi.as_mut().unwrap().saved = saved_lab(nm::SavedProfile {
            agent_login: nm::AgentLogin::default(),
            ..asked_password()
        });
        app.snapshot_in(kept);
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
        assert!(live(&app, "password"), "the profile keeps its password");
        app.snapshot_in(snapshot);
        assert!(!live(&app, "password"), "the agent took it over meanwhile");
    }

    #[test]
    fn a_saved_logins_greyed_rows_stay_when_its_network_leaves_the_scan_and_returns() {
        let with = |aps: &[(&str, &str)]| {
            let mut s = scanning(aps);
            let w = s.devices[0].wifi.as_mut().unwrap();
            w.saved = saved_lab(asked_password());
            for ap in &mut w.aps {
                ap.profiles = vec![asked_password()];
            }
            s
        };
        let (mut app, _sent) = with_radios(&["/dev/1"]);
        app.netagent = Some(true);
        scanned(&mut app, with(&[("/ap/1", "Lab")]));
        app.open_chooser("/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
        for aps in [&[][..], &[("/ap/1", "Lab")][..]] {
            scanned(&mut app, with(aps));
            assert!(!live(&app, "password"), "the agent asks for it: {aps:?}");
        }
        let _ = app.event(EAP, Event::CloseRequest, &mut test_ctx(folder::CLIENT));

        scanned(&mut app, with(&[]));
        app.chooser_outcome(needs_key("/", nm::Security::Enterprise));
        let d = app.eap.as_ref().unwrap();
        assert_eq!(
            d.form.enabled("remember"),
            Some(false),
            "a kept row's profile is not the user's alone"
        );
        assert!(!live(&app, "password"));
    }

    #[test]
    fn a_closed_chooser_leaves_the_keyboard_to_an_open_status_sheet() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, _sent) = with_radios(&["/dev/1"]);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        assert_eq!(app.event(CHOOSER, Event::CloseRequest, &mut ctx).raise, None);
        app.open_status("/dev/1");
        app.status_outcome(status::Outcome::ViewWireless);
        assert_eq!(app.event(CHOOSER, Event::CloseRequest, &mut ctx).raise, Some(STATUS));
        repriseapp::check_bar_room_for_tests(&mut app, STATUS, &mut ctx);
    }

    #[test]
    fn properties_open_over_the_chooser_and_ok_saves_the_profile() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let mut snapshot = radios(&["/dev/1"]);
        snapshot.devices[0].wifi = Some(nm::Wifi {
            aps: vec![nm::AccessPoint {
                path: "/ap/1".into(),
                ssid: "k6ap".into(),
                security: nm::Security::Psk,
                known: true,
                manual: true,
                profiles: vec![nm::SavedProfile {
                    uuid: "uuid-3".into(),
                    id: "k6ap".into(),
                    key_mgmt: "wpa-psk".into(),
                    remembered: true,
                    ..nm::SavedProfile::default()
                }],
                ..nm::AccessPoint::default()
            }],
            ..nm::Wifi::default()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp { nm: Some(nm), nm_rx: Some(rx), snapshot, ..NetApp::default() };
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        assert_eq!(
            sent.try_recv(),
            Ok(nm::Cmd::Scan("/dev/1".into())),
            "the chooser asks for a scan as it opens"
        );
        app.chooser_outcome(chooser::Outcome::Properties("k6ap".into()));
        let child = app.children(&ctx).into_iter().find(|c| c.id == PROPS);
        assert_eq!(child.map(|c| c.title).as_deref(), Some("k6ap Properties"));
        assert_eq!(app.parent(PROPS), Some(CHOOSER));
        app.event(PROPS, enter(), &mut ctx);
        assert!(app.props.is_none(), "OK with nothing changed closes at once");
        app.chooser_outcome(chooser::Outcome::Properties("k6ap".into()));
        let p = app.props.as_mut().unwrap();
        for id in ["key", "confirm"] {
            p.form.focus_id(id);
            for ch in "hunter22".chars() {
                let ev = p.form.key(form::Key::Edit(EditKey::Insert(ch.into())));
                p.event(ev);
            }
        }
        app.event(PROPS, enter(), &mut ctx);
        let save = || nm::Cmd::SaveWifi {
            device: "/dev/1".into(),
            uuid: "uuid-3".into(),
            autoconnect: false,
            remember: true,
            key: Some(nm::Key::Psk(nm::Psk::new("hunter22"))),
        };
        assert_eq!(next_cmd(&sent), Ok(save()));
        assert!(app.props.is_some(), "the sheet waits for NetworkManager");
        assert!(!repriseapp::Extended::takes_password(&app, PROPS));
        typed_in(&mut app, &mut ctx, PROPS, "9");
        assert!(app.drop_form(PROPS).is_none());
        tx.send(nm::NmMsg::WifiSaved {
            uuid: "uuid-3".into(),
            why: Some("Not authorized.".into()),
            note: None,
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(repriseapp::Extended::takes_password(&app, PROPS));
        let (text, win) = shown(&app).expect("a refusal is told");
        assert_eq!(text, "Not authorized.");
        assert_eq!(app.parent(win), Some(PROPS));
        assert!(app.props.is_some(), "a refused save keeps the sheet");
        app.event(win, enter(), &mut ctx);
        app.event(PROPS, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(save()), "typed while it waited: gone");
        tx.send(nm::NmMsg::WifiSaved {
            uuid: "uuid-3".into(),
            why: None,
            note: Some("In the keyfile.".into()),
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.props.is_none());
        let (text, win) = shown(&app).expect("where the key went is told");
        assert_eq!(text, "In the keyfile.");
        assert_eq!(app.parent(win), Some(CHOOSER));
    }

    #[test]
    fn a_save_answered_after_its_sheet_closed_leaves_the_reopened_sheet_alone() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let mut snapshot = radios(&["/dev/1"]);
        let ap = |ssid: &str, uuid: &str| nm::AccessPoint {
            path: format!("/ap/{ssid}"),
            ssid: ssid.into(),
            security: nm::Security::Psk,
            known: true,
            profiles: vec![nm::SavedProfile {
                uuid: uuid.into(),
                id: ssid.into(),
                key_mgmt: "wpa-psk".into(),
                remembered: true,
                autoconnect: true,
                ..nm::SavedProfile::default()
            }],
            ..nm::AccessPoint::default()
        };
        snapshot.devices[0].wifi = Some(nm::Wifi {
            aps: vec![ap("home", "uuid-1"), ap("cafe", "uuid-2")],
            ..nm::Wifi::default()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp { nm: Some(nm), nm_rx: Some(rx), snapshot, ..NetApp::default() };
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        app.chooser_outcome(chooser::Outcome::Properties("home".into()));
        let p = app.props.as_mut().unwrap();
        p.form.focus_id("auto");
        let ev = p.form.key(form::Key::Space);
        p.event(ev);
        app.event(PROPS, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_ok(), "the unchecked box is saved");
        app.event(PROPS, Event::CloseRequest, &mut ctx);
        let reply = |uuid: &str, why: Option<&str>| nm::NmMsg::WifiSaved {
            uuid: uuid.into(),
            why: why.map(str::to_string),
            note: None,
        };
        for uuid in ["uuid-1", "uuid-2"] {
            let ssid = if uuid.ends_with('1') { "home" } else { "cafe" };
            app.chooser_outcome(chooser::Outcome::Properties(ssid.into()));
            tx.send(reply("uuid-1", None)).unwrap();
            tx.send(reply("uuid-1", Some("Not authorized."))).unwrap();
            app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            assert_eq!(
                app.props.as_ref().map(|p| p.uuid.as_str()),
                Some(uuid),
                "the reopened sheet stays open"
            );
            assert!(shown(&app).is_none(), "no box over the reopened sheet");
            app.event(PROPS, Event::CloseRequest, &mut ctx);
        }
    }

    fn wired_on_dhcp() -> nm::Device {
        nm::Device {
            path: "/dev/1".into(),
            iface: "enp1s0".into(),
            shell_name: "Local Area Connection".into(),
            state: nm::State::Connected,
            managed: true,
            carrier: true,
            mac: "52:54:00:12:34:56".into(),
            ip4: Some(nm::Ip4 {
                addr: "192.168.1.241".into(),
                prefix: 24,
                gateway: "192.168.1.1".into(),
                dns: vec!["192.168.1.1".into()],
                dhcp: true,
                lease: None,
            }),
            profile: Some(nm::Profile {
                uuid: "uuid-1".into(),
                id: "Wired connection 1".into(),
                ip4: Some(nm::ProfileIp4::default()),
                ..nm::Profile::default()
            }),
            ..nm::Device::default()
        }
    }

    #[test]
    fn a_radio_s_status_properties_edits_the_profile_it_runs() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let radio = nm::Device {
            path: "/dev/2".into(),
            iface: "wlan0".into(),
            kind: nm::Kind::Wifi,
            shell_name: "Wireless Network Connection".into(),
            wifi: Some(nm::Wifi { active_ssid: Some("Home".into()), ..Default::default() }),
            profile: None,
            active_wifi: Some(nm::Profile {
                uuid: "uuid-4".into(),
                id: "Home".into(),
                ip4: Some(nm::ProfileIp4::default()),
                ..Default::default()
            }),
            ..wired_on_dhcp()
        };
        let mut app = NetApp {
            nm: Some(nm),
            snapshot: nm::Snapshot { devices: vec![radio], ..Default::default() },
            ..NetApp::default()
        };
        app.waker = Some(repriseapp::waker());
        app.open_status("/dev/2");
        for hidden in [true, false] {
            app.event(STATUS, Event::Suspended(hidden), &mut ctx);
            assert_eq!(app.speed.is_none(), hidden, "a hidden sheet reads no counters");
        }
        app.close_status();
        let properties = || folder::Outcome::DeviceProperties("/dev/2".into());
        app.folder_outcome(properties(), &ctx);
        let Some(StatusBox::Ip4(p)) = app.status_box.as_mut() else {
            panic!("the TCP/IP sheet");
        };
        p.form.focus_id("manual_dns");
        let ev = p.form.key(form::Key::Space);
        p.event(ev);
        p.form.focus_id("dns1");
        for ch in "9.9.9.9".chars() {
            let ev = p.form.key(form::Key::Edit(EditKey::Insert(ch.into())));
            p.event(ev);
        }
        app.event(STATUS_BOX, enter(), &mut ctx);
        let want = nm::ProfileIp4 {
            dns: vec!["9.9.9.9".into()],
            own_dns: true,
            ..nm::ProfileIp4::default()
        };
        assert_eq!(
            next_cmd(&sent),
            Ok(nm::Cmd::SaveIp4 { device: "/dev/2".into(), uuid: "uuid-4".into(), ip4: want })
        );
    }

    #[test]
    fn status_details_and_properties_open_boxes_over_the_sheet_and_ok_saves_the_profile() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            nm: Some(nm),
            nm_rx: Some(rx),
            snapshot: nm::Snapshot { devices: vec![wired_on_dhcp()], ..Default::default() },
            ..NetApp::default()
        };
        app.open_status("/dev/1");
        app.status_outcome(status::Outcome::Details);
        let child = app.children(&ctx).into_iter().find(|c| c.id == STATUS_BOX);
        assert_eq!(
            child.map(|c| (c.title, c.modal)),
            Some(("Network Connection Details".into(), true))
        );
        assert_eq!(app.parent(STATUS_BOX), Some(STATUS));
        app.event(STATUS_BOX, enter(), &mut ctx);
        assert!(app.status_box.is_none(), "Enter closes Details");

        app.status_outcome(status::Outcome::Properties);
        let child = app.children(&ctx).into_iter().find(|c| c.id == STATUS_BOX);
        assert_eq!(
            child.map(|c| c.title).as_deref(),
            Some("Internet Protocol (TCP/IP) Properties")
        );
        app.event(STATUS_BOX, enter(), &mut ctx);
        assert!(app.status_box.is_none(), "OK with nothing changed closes");
        assert!(next_cmd(&sent).is_err());

        app.status_outcome(status::Outcome::Properties);
        let Some(StatusBox::Ip4(p)) = app.status_box.as_mut() else {
            panic!("the TCP/IP sheet");
        };
        p.form.focus_id("manual_dns");
        let ev = p.form.key(form::Key::Space);
        p.event(ev);
        p.form.focus_id("dns1");
        for ch in "9.9.9.9".chars() {
            let ev = p.form.key(form::Key::Edit(EditKey::Insert(ch.into())));
            p.event(ev);
        }
        app.event(STATUS_BOX, enter(), &mut ctx);
        let save = |device: &str| nm::Cmd::SaveIp4 {
            device: device.into(),
            uuid: "uuid-1".into(),
            ip4: nm::ProfileIp4 {
                dns: vec!["9.9.9.9".into()],
                own_dns: true,
                ..nm::ProfileIp4::default()
            },
        };
        assert_eq!(next_cmd(&sent), Ok(save("/dev/1")));
        assert!(app.status_box.is_some(), "the sheet waits for NetworkManager");
        typed_in(&mut app, &mut ctx, STATUS_BOX, "9");
        assert!(app.drop_form(STATUS_BOX).is_none());
        tx.send(nm::NmMsg::Ip4Saved { uuid: "uuid-1".into(), why: Some("Not allowed.".into()) })
            .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.status_box.is_some(), "a refusal keeps what was typed");
        let boxes = app.children(&ctx).into_iter().filter(|c| app.notices.owns(c.id));
        assert_eq!(boxes.count(), 1, "under a box saying why");
        let renumbered = nm::Device { path: "/dev/7".into(), ..wired_on_dhcp() };
        let back =
            nm::Snapshot { nm_running: true, devices: vec![renumbered], ..Default::default() };
        for s in [nm::Snapshot::default(), back] {
            tx.send(nm::NmMsg::Snapshot(s)).unwrap();
            app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        }
        app.event(STATUS_BOX, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(save("/dev/7")), "typed while it waited: gone");
        tx.send(nm::NmMsg::Ip4Saved { uuid: "uuid-1".into(), why: None }).unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.status_box.is_none());
        app.status_outcome(status::Outcome::Close);
        assert!(app.status.is_none());
    }

    #[test]
    fn closing_the_status_sheet_closes_its_box() {
        let mut app = NetApp {
            snapshot: nm::Snapshot { devices: vec![wired_on_dhcp()], ..Default::default() },
            ..NetApp::default()
        };
        app.open_status("/dev/1");
        app.status_outcome(status::Outcome::Properties);
        assert!(app.status_box.is_some());
        app.status_outcome(status::Outcome::Close);
        assert!(app.status_box.is_none());
    }

    /// `theme` drawn in `family`, for a window of `size`.
    pub(crate) fn themed(theme: Theme, size: (i32, i32), family: &str) -> Ctx {
        let fonts =
            reprisekit::theme::FontConfig { family: vec![family.into()], ..theme.fonts.clone() };
        let mut ctx = test_ctx(size);
        ctx.text = reprisekit::text::TextRenderer::load(&fonts).into();
        ctx.theme = theme;
        ctx
    }

    fn pin_window(
        got: &mut Vec<(String, u64)>,
        name: &str,
        app: &mut NetApp,
        win: WinId,
        ctx: &mut Ctx,
    ) {
        for d in [1, 2] {
            let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, d);
            ctx.at_scale(d, |ctx| app.draw(win, &mut c, ctx));
            got.push((format!("{name} @{d}"), reprisekit::pins::fnv(&c)));
        }
    }

    #[test]
    fn the_status_boxes_are_pinned_in_every_interface_at_1_and_2() {
        reprisekit::pins::fonts();
        let d = wired_on_dhcp();
        let boxes = [
            ("details", StatusBox::Details(details::Details::new(&d))),
            (
                "tcp/ip",
                StatusBox::Ip4(ipprops::IpProps::new(
                    "/dev/1",
                    "uuid-1",
                    &nm::ProfileIp4 {
                        manual: true,
                        addr: "192.168.1.50".into(),
                        prefix: 24,
                        gateway: "192.168.1.1".into(),
                        dns: vec!["192.168.1.1".into()],
                        own_dns: true,
                    },
                )),
            ),
        ];
        let mut got = Vec::new();
        for (name, b) in boxes {
            let size = b.client();
            let mut app = NetApp { status_box: Some(b), ..NetApp::default() };
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                let mut ctx = themed(reprisekit::interfaces::theme_for(i), size, "Tahoma");
                let key = format!("{name} {}", i.name());
                pin_window(&mut got, &key, &mut app, STATUS_BOX, &mut ctx);
            }
        }
        reprisekit::check_pins!("statusbox", &got);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_status_boxes() {
        let d = wired_on_dhcp();
        let ip4 = nm::ProfileIp4 {
            dns: vec!["9.9.9.9".into()],
            own_dns: true,
            ..nm::ProfileIp4::default()
        };
        for (name, b) in [
            ("status-details.png", StatusBox::Details(details::Details::new(&d))),
            ("status-tcpip.png", StatusBox::Ip4(ipprops::IpProps::new("/dev/1", "uuid-1", &ip4))),
        ] {
            let size = b.client();
            let mut app = NetApp { status_box: Some(b), ..NetApp::default() };
            let ctx = test_ctx(size);
            let mut c = Canvas::new(size.0 as u32, size.1 as u32);
            app.draw(STATUS_BOX, &mut c, &ctx);
            reprisekit::raster::write_preview(&c, name);
        }
    }

    #[test]
    fn the_properties_sheet_is_pinned_in_every_interface_at_1_and_2() {
        reprisekit::pins::fonts();
        let row = chooser::NetRow {
            ap: nm::AccessPoint {
                path: "/ap/1".into(),
                ssid: "Home".into(),
                strength: 70,
                security: nm::Security::Psk,
                known: true,
                profiles: vec![nm::SavedProfile {
                    id: "Home".into(),
                    autoconnect: true,
                    key_mgmt: "wpa-psk".into(),
                    remembered: true,
                    mine: true,
                    ..nm::SavedProfile::default()
                }],
                ..nm::AccessPoint::default()
            },
            tag: String::new(),
        };
        let mut app =
            NetApp { props: wifiprops::WifiProps::new("/dev/1", &row), ..NetApp::default() };
        let size = app.props.as_ref().unwrap().client;
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = themed(reprisekit::interfaces::theme_for(i), size, "Tahoma");
            pin_window(&mut got, i.name(), &mut app, PROPS, &mut ctx);
        }
        reprisekit::check_pins!("wifiprops", &got);
    }

    fn kept_keys() -> Vec<nm::KeptKey> {
        let key = |uuid: &str, name: Option<&str>, kind| nm::KeptKey {
            uuid: uuid.into(),
            name: name.map(Into::into),
            kind,
            shared: false,
            private: false,
        };
        vec![
            key("u-home", Some("Home"), nm::NetType::Wireless),
            key("u-office", Some("Office"), nm::NetType::Vpn),
            key("u-gone", None, nm::NetType::Wireless),
        ]
    }

    #[test]
    fn saved_network_keys_reads_the_keyring_and_remove_sends_the_picked_network() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp { nm: Some(nm), nm_rx: Some(rx), ..NetApp::default() };
        let r = app.folder_outcome(folder::Outcome::SavedKeys, &ctx);
        assert_eq!(r.raise, None, "a new window maps itself");
        assert_eq!(sent.try_recv(), Ok(nm::Cmd::LoadKeys));
        let child = app.children(&ctx).into_iter().find(|c| c.id == KEYS);
        assert_eq!(child.map(|c| c.title).as_deref(), Some("Saved Network Keys"));
        let r = app.folder_outcome(folder::Outcome::SavedKeys, &ctx);
        assert_eq!(r.raise, Some(KEYS), "an open one comes forward");
        assert!(sent.try_recv().is_err(), "without reading again");

        tx.send(nm::NmMsg::Keys {
            list: Ok(nm::KeptList { keys: kept_keys(), partly_locked: false }),
            why: None,
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        let d = app.keys.as_mut().unwrap();
        let list = d.form.list_mut("keys").unwrap();
        assert_eq!(list.items, ["Home", "Office", "Removed connection"]);
        list.selected = Some(1);
        d.form.focus_id("keys");
        let ev = d.form.key(form::Key::Down);
        d.event(ev);
        d.form.focus_id("remove");
        app.event(KEYS, enter(), &mut ctx);
        assert!(sent.try_recv().is_err(), "Remove asks first");
        let (text, win) = shown(&app).unwrap();
        assert_eq!(text, "Remove the saved key of a connection that no longer exists?");
        assert_eq!(app.parent(win), Some(KEYS));
        let b = app.notices.up_mut().unwrap();
        b.consent_focused(std::time::Instant::now() - form::CONSENT_ARM);
        let key = |alt| {
            Event::Key(KeyInput::pressed('y' as u32, Some("y"), Mods { alt, ..Default::default() }))
        };
        app.event(win, key(false), &mut ctx);
        assert!(sent.try_recv().is_err(), "a consent box's letter needs Alt");
        app.event(win, key(true), &mut ctx);
        assert_eq!(sent.try_recv(), Ok(nm::Cmd::RemoveKeys("u-gone".into())));
        app.event(KEYS, Event::CloseRequest, &mut ctx);
        assert!(app.keys.is_none());
    }

    #[test]
    fn saved_network_keys_pins() {
        let mut app = NetApp { keys: Some(savedkeys::SavedKeys::new()), ..NetApp::default() };
        let mut got = Vec::new();
        for (state, list) in [
            ("listed", Ok(nm::KeptList { keys: kept_keys(), partly_locked: false })),
            ("locked", Err(nm::KeysWhy::Locked)),
        ] {
            let d = app.keys.as_mut().unwrap();
            d.show(list, None);
            if let Some(list) = d.form.list_mut("keys") {
                list.selected = (!list.items.is_empty()).then_some(0);
            }
            d.event(form::Event::Changed("keys"));
            let mut ctx = themed(Theme::default(), d.client, "Tahoma");
            pin_window(&mut got, state, &mut app, KEYS, &mut ctx);
        }
        reprisekit::check_pins!("savedkeys", &got);
    }

    #[test]
    fn forget_asks_over_the_chooser_and_only_yes_forgets() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let mut snapshot = radios(&["/dev/1"]);
        let ssid = "k6\u{202e}ap";
        snapshot.devices[0].wifi = Some(nm::Wifi {
            aps: vec![nm::AccessPoint {
                path: "/ap/1".into(),
                ssid: ssid.into(),
                security: nm::Security::Psk,
                known: true,
                profiles: vec![nm::SavedProfile {
                    id: "k6-ask".into(),
                    shared: false,
                    ..nm::SavedProfile::default()
                }],
                ..nm::AccessPoint::default()
            }],
            ..nm::Wifi::default()
        });
        let mut app = NetApp { nm: Some(nm), snapshot, ..NetApp::default() };
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        let forget = || chooser::Outcome::Forget(ssid.into());
        app.chooser_outcome(forget());
        let (text, win) = shown(&app).expect("Forget asks first");
        assert_eq!(
            text,
            "Forget k6ap (k6-ask)? Its saved settings, with any key or password, are deleted."
        );
        let icon = app.notices.up().and_then(|(b, _)| b.fields.icon.as_ref());
        assert!(icon.is_some(), "the Forget box wears the warning icon");
        assert_eq!(app.parent(win), Some(CHOOSER));
        app.event(win, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_err(), "Enter answers No");
        let row = &mut app.chooser.as_mut().unwrap().rows[0];
        row.ap.profiles[0].shared = true;
        row.ap.profiles.push(nm::SavedProfile::default());
        app.chooser_outcome(forget());
        let (text, win) = shown(&app).unwrap();
        assert_eq!(
            text,
            "Forget k6ap? Its 2 saved profiles, with any keys or passwords, are deleted for every \
             user of this computer."
        );
        let yes = Event::Key(KeyInput::pressed('y' as u32, Some("y"), Mods::default()));
        app.event(win, yes, &mut ctx);
        assert_eq!(
            next_cmd(&sent),
            Ok(nm::Cmd::Forget { device: "/dev/1".into(), ssid: ssid.into() })
        );
    }

    #[test]
    fn a_box_raised_from_the_chooser_covers_it_and_leaves_with_it() {
        let mut ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp { snapshot: radios(&["/dev/1"]), ..NetApp::default() };
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        let connect = |security| chooser::Outcome::Connect {
            ap: "/ap/1".into(),
            ssid: "Lab".into(),
            security,
            needs_key: true,
        };
        app.chooser_outcome(connect(nm::Security::Psk));
        assert_eq!(app.parent(KEY), Some(CHOOSER));
        app.event(KEY, Event::CloseRequest, &mut ctx);
        app.chooser_outcome(connect(nm::Security::Enterprise));
        assert_eq!(app.parent(EAP), Some(CHOOSER));
        app.open_browse(Browse::Eap("ca"), ctx.theme.text);
        assert_eq!(app.parent(IMPORT), Some(EAP));

        app.event(CHOOSER, Event::CloseRequest, &mut ctx);
        assert!(app.eap.is_none());
        assert!(app.import.is_none());
    }

    fn with_radios(paths: &[&str]) -> (NetApp, async_channel::Receiver<nm::Cmd>) {
        let (nm, sent) = nm::NmHandle::channel();
        let app = NetApp { nm: Some(nm), snapshot: radios(paths), ..NetApp::default() };
        (app, sent)
    }

    fn needs_key(ap: &str, security: nm::Security) -> chooser::Outcome {
        chooser::Outcome::Connect { ap: ap.into(), ssid: "Lab".into(), security, needs_key: true }
    }

    /// The key prompt's arm, as if it got the keyboard [`form::CONSENT_ARM`] ago.
    fn key_ready(app: &mut NetApp) {
        let armed = std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM;
        app.key.as_mut().unwrap().form.consent_focused(armed);
    }

    /// Radio /dev/1's chooser asking for /ap/1's WPA key.
    fn key_prompt(app: &mut NetApp) {
        let view = folder::Outcome::ViewWireless("/dev/1".into());
        app.folder_outcome(view, &test_ctx(folder::CLIENT));
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
    }

    /// Past the window's arm first.
    fn to(app: &mut NetApp, ctx: &mut Ctx, win: WinId, ev: Event) {
        if !app.holds_back(win, &ev) {
            app.event(win, ev, ctx);
        }
    }

    fn to_key(app: &mut NetApp, ctx: &mut Ctx, ev: Event) {
        to(app, ctx, KEY, ev);
    }

    fn typed(app: &mut NetApp, ctx: &mut Ctx, s: &str) {
        typed_in(app, ctx, KEY, s);
    }

    fn typed_in(app: &mut NetApp, ctx: &mut Ctx, win: WinId, s: &str) {
        for c in s.chars() {
            let k = KeyInput::pressed(c as u32, Some(&c.to_string()), Default::default());
            to(app, ctx, win, Event::Key(k));
        }
    }

    /// Radio /dev/1's chooser, /ap/1, no agent running.
    fn login_prompt(app: &mut NetApp) {
        app.netagent = Some(false);
        let view = folder::Outcome::ViewWireless("/dev/1".into());
        app.folder_outcome(view, &test_ctx(folder::CLIENT));
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
    }

    /// The login's arm, as if it got the keyboard [`form::CONSENT_ARM`] ago.
    fn login_ready(app: &mut NetApp) {
        let armed = std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM;
        app.eap.as_mut().unwrap().form.consent_focused(armed);
    }

    #[test]
    fn keys_typed_as_the_login_takes_the_keyboard_are_dropped_and_enter_clears_the_password() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1"]);
        login_prompt(&mut app);
        while sent.try_recv().is_ok() {}
        let focus = |app: &mut NetApp, id| app.eap.as_mut().unwrap().form.focus_id(id);
        focus(&mut app, "password");
        to(&mut app, &mut ctx, EAP, Event::Focus(true));
        typed_in(&mut app, &mut ctx, EAP, "hun");
        let d = app.eap.as_ref().unwrap();
        assert_eq!(d.form.edit_text("password"), "", "no password lands during the wait");
        login_ready(&mut app);
        let d = app.eap.as_mut().unwrap();
        d.form.set_check("no_ca", true);
        d.event(form::Event::Changed("no_ca"));
        focus(&mut app, "user");
        typed_in(&mut app, &mut ctx, EAP, "alice");
        focus(&mut app, "password");
        typed_in(&mut app, &mut ctx, EAP, "ter22");
        to(&mut app, &mut ctx, EAP, enter());
        assert!(sent.try_recv().is_err());
        let d = app.eap.as_ref().unwrap();
        assert_eq!(d.form.edit_text("password"), "");
        assert_eq!(d.form.edit_text("user"), "alice", "only the secrets are cleared");
        assert_eq!(d.form.lines("status").unwrap(), [kit_tr!("keys-too-early")]);

        typed_in(&mut app, &mut ctx, EAP, "hunter22");
        to(&mut app, &mut ctx, EAP, enter());
        assert!(matches!(
            sent.try_recv(),
            Ok(nm::Cmd::Connect { key: Some(nm::Key::Enterprise(_)), .. })
        ));
    }

    #[test]
    fn the_armed_login_pins_its_pixels_in_every_look() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for retyped in [false, true] {
                let theme = reprisekit::interfaces::theme_for(i);
                let mut ctx = themed(theme, keydlg::eap::CLIENT, "Tahoma");
                let (mut app, _sent) = with_radios(&["/dev/1"]);
                login_prompt(&mut app);
                if retyped {
                    app.eap.as_mut().unwrap().form.focus_id("password");
                    to(&mut app, &mut ctx, EAP, Event::Focus(true));
                    typed_in(&mut app, &mut ctx, EAP, "x");
                    login_ready(&mut app);
                    to(&mut app, &mut ctx, EAP, Event::Tick);
                    typed_in(&mut app, &mut ctx, EAP, "y");
                    to(&mut app, &mut ctx, EAP, enter());
                }
                let state = if retyped { "retyped" } else { "waiting" };
                let key = format!("{} {state}", i.name());
                pin_window(&mut got, &key, &mut app, EAP, &mut ctx);
            }
        }
        reprisekit::check_pins!("eapdlg", &got);
    }

    #[test]
    fn keys_typed_as_the_key_prompt_takes_the_keyboard_are_dropped_and_enter_clears_the_rest() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1"]);
        key_prompt(&mut app);
        // The chooser's scan on open.
        while sent.try_recv().is_ok() {}
        to_key(&mut app, &mut ctx, Event::Focus(true));
        typed(&mut app, &mut ctx, "hun");
        let k = app.key.as_ref().unwrap();
        assert_eq!(k.form.edit_text("key"), "", "no key lands during the wait");
        key_ready(&mut app);
        typed(&mut app, &mut ctx, "ter22");
        to_key(&mut app, &mut ctx, enter());
        assert!(sent.try_recv().is_err());
        let k = app.key.as_ref().unwrap();
        assert_eq!(k.form.edit_text("key"), "");
        assert_eq!(k.form.lines("status").unwrap(), [kit_tr!("keys-too-early")]);

        type_key(&mut app, &mut ctx, "hunter22");
        to_key(&mut app, &mut ctx, enter());
        assert_eq!(sent.try_recv(), Ok(psk_dial("/dev/1", "/ap/1", "hunter22")));
    }

    #[test]
    fn a_half_typed_key_box_that_goes_with_its_adapter_is_called_withdrawn() {
        for (win, text, cut) in [(KEY, "hun", true), (KEY, "", false), (PROPS, "hun", true)] {
            let (mut app, _sent) = with_radios(&["/dev/1"]);
            key_prompt(&mut app);
            if win == KEY {
                type_key(&mut app, &mut test_ctx(keydlg::CLIENT), text);
            } else {
                app.event(KEY, Event::CloseRequest, &mut test_ctx(keydlg::CLIENT));
                let mut saved = radios(&["/dev/1"]);
                saved.devices[0].wifi.as_mut().unwrap().aps = vec![nm::AccessPoint {
                    ssid: "Lab".into(),
                    profiles: vec![nm::SavedProfile {
                        key_mgmt: "wpa-psk".into(),
                        remembered: true,
                        ..Default::default()
                    }],
                    ..Default::default()
                }];
                scanned(&mut app, saved);
                app.chooser_outcome(chooser::Outcome::Properties("Lab".into()));
                app.props.as_mut().unwrap().form.focus_id("key");
                typed_in(&mut app, &mut test_ctx(keydlg::CLIENT), PROPS, text);
            }
            let reply = scanned(&mut app, radios(&[]));
            assert!(app.key.is_none() && app.props.is_none());
            assert_eq!(reply.withdrawn, cut.then_some(win), "{text:?}");
        }
    }

    #[test]
    fn the_key_prompt_pins_its_pixels_in_every_look() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for state in ["waiting", "retyped", "short", "hidden"] {
                let theme = reprisekit::interfaces::theme_for(i);
                let mut ctx = themed(theme, keydlg::CLIENT, "Tahoma");
                let (mut app, _sent) = with_radios(&["/dev/1"]);
                key_prompt(&mut app);
                if state == "hidden" {
                    app.key = Some(keydlg::KeyDialog::hidden("/dev/1"));
                }
                if state == "short" {
                    type_key(&mut app, &mut ctx, "hunter2");
                    let k = app.key.as_mut().unwrap();
                    k.form.set_check("show", true);
                    k.event(reprisekit::controls::form::Event::Changed("show"));
                }
                if state == "retyped" {
                    to_key(&mut app, &mut ctx, Event::Focus(true));
                    typed(&mut app, &mut ctx, "x");
                    key_ready(&mut app);
                    to_key(&mut app, &mut ctx, Event::Tick);
                    typed(&mut app, &mut ctx, "y");
                    to_key(&mut app, &mut ctx, enter());
                }
                ctx.size = app.key.as_ref().unwrap().client();
                let key = format!("{} {state}", i.name());
                pin_window(&mut got, &key, &mut app, KEY, &mut ctx);
            }
        }
        reprisekit::check_pins!("keydlg", &got);
    }

    #[test]
    fn the_key_prompt_waits_again_each_time_it_gets_the_keyboard_back() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, _sent) = with_radios(&["/dev/1"]);
        key_prompt(&mut app);
        key_ready(&mut app);
        typed(&mut app, &mut ctx, "a");
        to_key(&mut app, &mut ctx, Event::Focus(false));
        to_key(&mut app, &mut ctx, Event::Focus(true));
        typed(&mut app, &mut ctx, "b");
        assert_eq!(app.key.as_ref().unwrap().form.edit_text("key"), "a");
    }

    fn type_key(app: &mut NetApp, ctx: &mut Ctx, key: &str) {
        key_ready(app);
        app.key.as_mut().unwrap().form.focus_id("key");
        app.event(KEY, ctrl_v(), ctx);
        app.event(KEY, Event::Pasted(key.into()), ctx);
    }

    fn psk_dial(device: &str, ap: &str, key: &str) -> nm::Cmd {
        nm::Cmd::Connect {
            device: device.into(),
            ap: ap.into(),
            ssid: "Lab".into(),
            key: Some(nm::Key::Psk(nm::Psk::new(key))),
            hidden: false,
            unsaved: false,
        }
    }

    #[test]
    fn a_key_prompt_or_login_dialog_closes_unanswered_when_the_chooser_moves_to_another_radio() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1", "/dev/2"]);
        let view = |app: &mut NetApp, radio: &str| {
            let out = folder::Outcome::ViewWireless(radio.into());
            app.folder_outcome(out, &test_ctx(folder::CLIENT));
            app.withdraw_orphans();
        };
        view(&mut app, "/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "hunter22");
        view(&mut app, "/dev/2");
        assert!(app.key.is_none());
        assert!(next_cmd(&sent).is_err());

        view(&mut app, "/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
        app.open_browse(Browse::Eap("ca"), ctx.theme.text);
        view(&mut app, "/dev/2");
        assert!(app.eap.is_none());
        assert!(app.import.is_none());
        assert!(next_cmd(&sent).is_err());

        app.chooser_outcome(needs_key("/ap/2", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "radio2key");
        app.event(KEY, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(psk_dial("/dev/2", "/ap/2", "radio2key")));
    }

    #[test]
    fn a_radios_chooser_is_titled_after_its_connection() {
        let ctx = test_ctx(folder::CLIENT);
        let mut snapshot = radios(&["/dev/1", "/dev/2"]);
        let kinds: Vec<_> = snapshot.devices.iter().map(|d| d.kind).collect();
        for (d, name) in snapshot.devices.iter_mut().zip(nm::shell_names(&kinds)) {
            d.shell_name = name;
        }
        let mut app = NetApp { snapshot, ..NetApp::default() };
        let title = |app: &NetApp| {
            app.children(&ctx).into_iter().find(|c| c.id == CHOOSER).map(|c| c.title)
        };
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/2".into()), &ctx);
        assert_eq!(title(&app).as_deref(), Some("Wireless Network Connection 2"));
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        assert_eq!(title(&app).as_deref(), Some("Wireless Network Connection"));
    }

    #[test]
    fn a_key_prompt_answered_on_its_radio_dials_what_it_was_raised_for() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1", "/dev/2"]);
        let view = |app: &mut NetApp, radio: &str| {
            let out = folder::Outcome::ViewWireless(radio.into());
            app.folder_outcome(out, &test_ctx(folder::CLIENT)).raise
        };
        view(&mut app, "/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "hunter22");
        assert_eq!(view(&mut app, "/dev/1"), Some(CHOOSER));
        let typed = app.key.as_ref().map(|k| k.form.edit_text("key").to_string());
        assert_eq!(typed.as_deref(), Some("hunter22"));
        app.chooser.as_mut().unwrap().list.select_row(Some(0));
        app.event(KEY, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(psk_dial("/dev/1", "/ap/1", "hunter22")));
    }

    /// `aps` are `(path, ssid)`.
    fn scanning(aps: &[(&str, &str)]) -> nm::Snapshot {
        let mut s = radios(&["/dev/1"]);
        s.devices[0].wifi = Some(nm::Wifi {
            aps: (aps.iter())
                .map(|(path, ssid)| nm::AccessPoint {
                    path: path.to_string(),
                    ssid: (*ssid).into(),
                    security: nm::Security::Psk,
                    ..nm::AccessPoint::default()
                })
                .collect(),
            ..nm::Wifi::default()
        });
        s
    }

    fn scanned(app: &mut NetApp, s: nm::Snapshot) -> Reply {
        let (tx, rx) = std::sync::mpsc::channel();
        app.nm_rx = Some(rx);
        tx.send(nm::NmMsg::Snapshot(s)).unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT))
    }

    #[test]
    fn a_held_arrow_scrolls_the_networks_on_until_the_release() {
        let (mut app, _sent) = with_radios(&["/dev/1"]);
        let names: Vec<_> = (0..40).map(|i| (format!("/ap/{i}"), format!("Net {i}"))).collect();
        let aps: Vec<_> = names.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
        scanned(&mut app, scanning(&aps));
        app.open_chooser("/dev/1");
        let mut ctx = test_ctx((chooser::CLIENT.0, 200));
        app.event(CHOOSER, Event::Resized, &mut ctx);
        let (pane, list) = app.chooser.as_ref().unwrap().layout(&ctx);
        for (r, in_pane) in [(pane, true), (list, false)] {
            let down = (r.right() - 7, r.bottom() - 7);
            repriseapp::hold_arrow_for_tests(&mut app, CHOOSER, down, &mut ctx, |a| {
                let c = a.chooser.as_ref().unwrap();
                if in_pane { c.pane.top as usize } else { c.list.top }
            });
        }
        let at = (list.x + 20, list.y + 20);
        let last =
            repriseapp::Reader::Reveal { at, row: 39, node: Default::default(), view: false };
        assert!(app.reader(CHOOSER, last, &ctx));
    }

    #[test]
    fn a_key_prompt_keeps_its_text_when_its_network_leaves_the_scan_and_names_no_access_point() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1"]);
        let (with, without) = (
            || scanning(&[("/ap/1", "Lab"), ("/ap/2", "Cafe")]),
            || scanning(&[("/ap/2", "Cafe")]),
        );
        let ap = |app: &NetApp| app.key.as_ref().map(|k| k.ap.clone());
        scanned(&mut app, with());
        app.open_chooser("/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "hunter22");
        scanned(&mut app, without());
        assert_eq!(ap(&app).as_deref(), Some("/"));
        scanned(&mut app, with());
        assert_eq!(ap(&app).as_deref(), Some("/ap/1"), "back in the scan");
        scanned(&mut app, without());
        app.event(KEY, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(psk_dial("/dev/1", "/", "hunter22")));

        app.chooser_outcome(chooser::Outcome::Hidden);
        scanned(&mut app, scanning(&[]));
        assert!(app.key.is_some(), "a hidden network is in no scan");
        assert!(next_cmd(&sent).is_err());
    }

    #[test]
    fn a_login_dialog_keeps_its_text_and_browse_when_its_network_leaves_the_scan() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1"]);
        scanned(&mut app, scanning(&[("/ap/1", "Lab")]));
        login_prompt(&mut app);
        login_ready(&mut app);
        app.eap.as_mut().unwrap().form.focus_id("user");
        typed_in(&mut app, &mut ctx, EAP, "alice");
        app.open_browse(Browse::Eap("ca"), ctx.theme.text);
        let login = |app: &NetApp| {
            let d = app.eap.as_ref().unwrap();
            (d.ap.clone(), d.form.edit_text("user").to_string())
        };
        scanned(&mut app, scanning(&[]));
        assert_eq!(login(&app), ("/".into(), "alice".into()));
        assert!(app.import.is_some(), "Browse stays with the login dialog");
        scanned(&mut app, scanning(&[("/ap/3", "Lab")]));
        assert_eq!(login(&app), ("/ap/3".into(), "alice".into()));

        scanned(&mut app, radios(&[]));
        assert!(app.eap.is_none(), "the login dialog left with its radio");
        assert!(app.import.is_none(), "Browse left with the login dialog");
        assert!(next_cmd(&sent).is_err());
    }

    #[test]
    fn a_key_prompt_from_a_row_kept_past_its_network_survives_the_next_snapshots() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1"]);
        let left = |aps: &[(&str, &str)]| {
            let mut s = scanning(aps);
            s.devices[0].state = nm::State::Disconnected;
            s
        };
        scanned(&mut app, left(&[("/ap/1", "Lab"), ("/ap/2", "Cafe")]));
        app.open_chooser("/dev/1");
        scanned(&mut app, left(&[("/ap/2", "Cafe")]));
        let rows = &app.chooser.as_ref().unwrap().rows;
        let kept = rows.iter().find(|r| r.ap.ssid == "Lab".into()).unwrap();
        assert_eq!(kept.ap.path, "/");
        app.chooser_outcome(needs_key("/", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "hunter22");
        scanned(&mut app, left(&[("/ap/2", "Cafe")]));
        app.event(KEY, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(psk_dial("/dev/1", "/", "hunter22")));
    }

    #[test]
    fn a_key_prompt_whose_access_point_left_dials_another_carrying_its_network() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_radios(&["/dev/1"]);
        scanned(&mut app, scanning(&[("/ap/1", "Lab"), ("/ap/3", "Lab")]));
        app.open_chooser("/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "hunter22");
        scanned(&mut app, scanning(&[("/ap/3", "Lab")]));
        app.event(KEY, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(psk_dial("/dev/1", "/ap/3", "hunter22")));
    }

    #[test]
    fn a_notice_or_browse_from_a_vpn_sheet_leaves_when_another_sheet_takes_its_place() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp { nm_rx: Some(rx), ..NetApp::default() };
        loaded(&mut app, &tx, "/conn/a");
        app.tell_from_sheet("a Properties", "The gateway is missing.");
        let sheet = app.vpn_opened;
        app.open_browse(Browse::Ovpn { field: "ca", sheet }, Theme::default().text);
        loaded(&mut app, &tx, "/conn/b");
        assert!(app.notices.is_empty());
        assert!(app.import.is_none(), "Browse left with a's sheet");
    }

    #[test]
    fn a_dialog_window_opens_at_the_text_size_of_the_last_event() {
        let mut ctx = test_ctx(folder::CLIENT);
        ctx.text_size = 150;
        let mut app = NetApp::default();
        app.open_hotspot("/dev/1");
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        let child = app.children(&ctx).into_iter().find(|c| c.id == HOTSPOT).unwrap();
        let u = reprisekit::theme::TextUnits::new(17, 11);
        assert_eq!(child.size, u.size(hotspot::CLIENT));
        assert_eq!(child.size, (556, 382));
    }

    #[test]
    fn create_hotspot_on_a_joined_radio_warns_in_a_taller_window() {
        let ctx = test_ctx(folder::CLIENT);
        let size = |app: &NetApp| {
            let child = app.children(&ctx).into_iter().find(|c| c.id == HOTSPOT);
            child.unwrap().size
        };
        let mut bare = NetApp::default();
        bare.open_hotspot("/dev/1");
        let mut app = NetApp::default();
        app.snapshot.devices.push(nm::Device {
            path: "/dev/1".into(),
            kind: nm::Kind::Wifi,
            wifi: Some(nm::Wifi { active_ssid: Some("Home".into()), ..nm::Wifi::default() }),
            ..nm::Device::default()
        });
        app.open_hotspot("/dev/1");
        let warned = app.hotspot.as_ref().unwrap().form.item("warning");
        assert!(warned.is_some(), "the dialog says it leaves Home");
        assert!(bare.hotspot.as_ref().unwrap().form.item("warning").is_none());
        assert!(size(&app).1 > size(&bare).1);
    }

    /// With the client the dialog asks for.
    fn login_at(look: reprisekit::interface::Interface, text: u32) -> (NetApp, Ctx, (i32, i32)) {
        let mut ctx = test_ctx(folder::CLIENT);
        ctx.theme = reprisekit::interfaces::theme_for(look).with_text_size(text);
        ctx.text_size = text;
        let mut app = NetApp { snapshot: radios(&["/dev/1"]), ..NetApp::default() };
        app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        app.chooser_outcome(chooser::Outcome::Connect {
            ap: "/ap/1".into(),
            ssid: "Lab".into(),
            security: nm::Security::Enterprise,
            needs_key: true,
        });
        let asked =
            (app.children(&ctx).into_iter()).find(|c| c.id == EAP).expect("the login dialog").size;
        (app, ctx, asked)
    }

    /// At 150% text, held to a 1280x720 work area (a 1920x1080 screen at scale 1.5).
    fn short_login(look: reprisekit::interface::Interface) -> (NetApp, Ctx, (i32, i32)) {
        use reprisekit::frame::{Chrome, FrameGeometry};
        let (mut app, mut ctx, asked) = login_at(look, 150);
        let m = &ctx.theme.metrics;
        let room = FrameGeometry::client_size_for_total(
            m,
            1280,
            720 - m.taskbar_height,
            false,
            Chrome::DIALOG,
        );
        assert!(asked.1 > room.1, "{look:?}: {asked:?} is taller than {room:?}");
        ctx.size = (asked.0, room.1);
        app.event(EAP, Event::Resized, &mut ctx);
        (app, ctx, room)
    }

    #[test]
    fn the_login_dialog_held_short_keeps_connect_and_cancel_inside() {
        use reprisekit::access::accesskit::Role;
        for look in [Interface::Classic, Interface::Glass] {
            let (mut app, ctx, room) = short_login(look);
            let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
            app.draw(EAP, &mut c, &ctx);
            let mut tree = Tree::window("", ctx.size);
            app.access(EAP, &mut tree, &ctx);
            for name in ["Connect", "Cancel"] {
                let bottom = (tree.nodes())
                    .filter(|(_, n)| matches!(n.role(), Role::Button | Role::DefaultButton))
                    .find(|(_, n)| n.label() == Some(name))
                    .and_then(|(_, n)| n.bounds())
                    .map(|b| b.y1 as i32);
                assert!(
                    bottom.is_some_and(|y| y <= room.1),
                    "{look:?}: {name} ends at {bottom:?}, inside {}",
                    room.1
                );
            }
        }
    }

    #[test]
    fn the_login_dialog_held_short_narrows_beside_its_bar_and_scrolls_only_down() {
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for text in [100, 125, 150] {
                let (mut app, mut ctx, asked) = login_at(look, text);
                ctx.size = (asked.0, asked.1 * 3 / 4);
                app.event(EAP, Event::Resized, &mut ctx);
                let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
                app.draw(EAP, &mut c, &ctx);
                let d = app.eap.as_ref().unwrap();
                let case = format!("{look:?} at {text}%");
                assert!(d.fit.bar(&d.form).is_some(), "{case}: the rows scroll down");
                assert_eq!(d.fit.hbar(&d.form), None, "{case}: and not across");
            }
        }
    }

    #[test]
    fn a_status_set_while_the_short_login_is_scrolled_up_scrolls_into_view() {
        for look in [Interface::Classic, Interface::Glass] {
            let (mut app, mut ctx, _) = short_login(look);
            app.eap.as_mut().unwrap().form.focus_id("password");
            for round in ["first", "second"] {
                to(&mut app, &mut ctx, EAP, Event::Focus(false));
                to(&mut app, &mut ctx, EAP, Event::Focus(true));
                typed_in(&mut app, &mut ctx, EAP, "x");
                login_ready(&mut app);
                let d = app.eap.as_mut().unwrap();
                d.fit.wheel(&mut d.form, -100);
                let case = format!("{look:?}, {round} Enter");
                assert_eq!(d.fit.offset().1, 0, "{case}: scrolled to the top");
                to(&mut app, &mut ctx, EAP, enter());
                let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
                app.draw(EAP, &mut c, &ctx);
                let d = app.eap.as_ref().unwrap();
                let status = d.form.item("status").unwrap();
                assert_eq!(
                    status.control,
                    reprisekit::controls::form::Control::Lines(vec![kit_tr!("keys-too-early")]),
                    "{case}: the status says why"
                );
                let r = d.form.units().rect(d.form.flowed(status));
                let clip = d.fit.clip(&d.form);
                assert_eq!(
                    clip.intersect(&r),
                    r,
                    "{case}: the status {r:?} lies inside the view {clip:?}"
                );
            }
        }
    }

    #[test]
    fn a_key_that_clears_the_status_leaves_the_short_login_where_it_was() {
        let status =
            |app: &NetApp| app.eap.as_ref().unwrap().form.lines("status").unwrap().to_vec();
        for look in [Interface::Classic, Interface::Glass] {
            let (mut app, mut ctx, _) = short_login(look);
            let d = app.eap.as_mut().unwrap();
            d.form.set_combo("method", 2);
            d.event(form::Event::Changed("method"));
            d.form.focus_id("pkey_pw");
            to(&mut app, &mut ctx, EAP, Event::Focus(true));
            typed_in(&mut app, &mut ctx, EAP, "x");
            login_ready(&mut app);
            to(&mut app, &mut ctx, EAP, enter());
            assert_eq!(status(&app), [kit_tr!("keys-too-early")], "{look:?}");
            let at = app.eap.as_ref().unwrap().fit.offset();
            assert!(at.1 > 0, "{look:?}: the status scrolled the view down");
            typed_in(&mut app, &mut ctx, EAP, "y");
            let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
            app.draw(EAP, &mut c, &ctx);
            assert!(status(&app).is_empty(), "{look:?}: a key clears it");
            let d = app.eap.as_ref().unwrap();
            assert_eq!(d.fit.offset(), at, "{look:?}: the view stays");
            let r = d.form.item("pkey_pw").unwrap();
            let r = d.form.units().rect(d.form.flowed(r));
            let clip = d.fit.clip(&d.form);
            assert_eq!(
                clip.intersect(&r),
                r,
                "{look:?}: the key password {r:?} lies inside the view {clip:?}"
            );
        }
    }

    fn radios(paths: &[&str]) -> nm::Snapshot {
        let radio = |p: &&str| nm::Device {
            path: p.to_string(),
            kind: nm::Kind::Wifi,
            wifi: Some(nm::Wifi::default()),
            managed: true,
            ..nm::Device::default()
        };
        nm::Snapshot {
            devices: paths.iter().map(radio).collect(),
            nm_running: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_wake_draws_what_it_changed_and_the_list_stays_where_it_was_scrolled() {
        let mut ctx = test_ctx((420, 200));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp { nm_rx: Some(rx), ..NetApp::default() };
        let mut s = radios(&["/dev/1"]);
        s.devices[0].iface = "lo".into();
        s.vpns = (0..40)
            .map(|i| nm::Vpn { conn_path: format!("/settings/{i}"), ..Default::default() })
            .collect();
        let mut drawn = |app: &mut NetApp, s: &nm::Snapshot| {
            tx.send(nm::NmMsg::Snapshot(s.clone())).unwrap();
            let all = app.event(repriseapp::MAIN, Event::Wake, &mut ctx).redraw_all;
            app.draw(repriseapp::MAIN, &mut Canvas::new(420, 200), &ctx);
            all
        };
        assert!(drawn(&mut app, &s));
        let mut held = test_ctx((420, 120));
        let (r, main) = (app.folder.layout(&held), repriseapp::MAIN);
        let list = app.folder.list.layout(r.1, &held).scrollbar.expect("the VPNs overflow");
        for (r, pane) in [(r.0, true), (list, false)] {
            let down = (r.right() - 5, r.bottom() - 5);
            repriseapp::hold_arrow_for_tests(&mut app, main, down, &mut held, |a| match pane {
                true => a.folder.pane.top as usize,
                false => a.folder.list.view.top,
            });
        }
        app.folder.list.view.top = 0;
        app.folder.list.view.selection.set_only(Some(0));
        app.folder.wheel(40, &test_ctx((420, 200)));
        let top = app.folder.list.view.top;
        assert!(top > 20);
        assert!(!drawn(&mut app, &s), "nothing in it changed");
        s.devices[0].wifi.as_mut().unwrap().strength = 40;
        assert!(drawn(&mut app, &s));
        assert_eq!(app.folder.list.view.top, top);

        app.waker = Some(repriseapp::waker());
        app.open_status("/dev/1");
        let rx = &app.speed.as_ref().expect("the counters are read").rx;
        let tick = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        let (again, rx) = std::sync::mpsc::channel();
        again.send(tick).unwrap();
        app.speed.as_mut().unwrap().rx = rx;
        let reply = app.wake();
        assert_eq!((reply.redraw_all, reply.redraw_wins), (false, vec![STATUS]));
    }

    #[test]
    fn create_a_hotspot_picked_again_replaces_an_untouched_dialog_and_brings_a_typed_one_forward() {
        let mut ctx = test_ctx(folder::CLIENT);
        let handoff = reprisebus::instance::Handoff { token: Some("t".into()), by_key: false };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app =
            NetApp { msgs: Some(rx), snapshot: radios(&["/dev/1", "/dev/2"]), ..NetApp::default() };
        let create = |app: &mut NetApp, ctx: &Ctx, radio: &str| {
            let out = folder::Outcome::CreateHotspot(radio.into());
            app.folder_outcome(out, ctx).raise
        };
        let dialog = |app: &NetApp| {
            let d = app.hotspot.as_ref().expect("the dialog");
            (d.device.clone(), d.form.edit_text("ssid").to_string())
        };
        assert_eq!(create(&mut app, &ctx, "/dev/1"), None);
        assert_eq!(create(&mut app, &ctx, "/dev/2"), Some(HOTSPOT));
        assert_eq!(dialog(&app).0, "/dev/2");

        app.hotspot.as_mut().unwrap().form.focus_id("ssid");
        app.event(HOTSPOT, ctrl_v(), &mut ctx);
        app.event(HOTSPOT, Event::Pasted("Lab".into()), &mut ctx);
        let typed = dialog(&app);
        assert_ne!(typed.1, hotspot::default_ssid(), "the name took the paste");
        assert_eq!(create(&mut app, &ctx, "/dev/1"), Some(HOTSPOT));
        assert_eq!(dialog(&app), typed);
        tx.send((reprisetray::Rows::clicked(&tray::TrayMsg::Hotspot), Some(handoff.clone())))
            .unwrap();
        assert_eq!(app.wake().activate, Some((HOTSPOT, handoff)));
        assert_eq!(dialog(&app), typed, "and so from the tray");
    }

    #[test]
    fn the_wireless_lists_links_open_the_hotspot_dialog_and_the_folder() {
        let (mut app, sent) = with_radios(&["/dev/1", "/dev/2"]);
        app.hidden = true;
        app.open_chooser("/dev/2");
        assert_eq!(sent.try_recv(), Ok(nm::Cmd::Scan("/dev/2".into())));
        app.chooser_outcome(chooser::Outcome::WifiOn);
        assert_eq!(sent.try_recv(), Ok(nm::Cmd::WifiRadio(true)));
        app.chooser_outcome(chooser::Outcome::CreateHotspot);
        assert_eq!(app.hotspot.as_ref().map(|d| d.device.as_str()), Some("/dev/2"));
        let reply = app.chooser_outcome(chooser::Outcome::Connections);
        assert_eq!((app.hidden, reply.raise), (false, None), "a hidden folder shows");
        assert!(app.chooser.is_none(), "in place of the list");
        app.open_chooser("/dev/2");
        let reply = app.chooser_outcome(chooser::Outcome::Connections);
        assert_eq!(reply.raise, Some(repriseapp::MAIN), "an open one comes forward");
    }

    #[test]
    fn status_and_the_chooser_picked_again_come_forward() {
        let ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp { snapshot: radios(&["/dev/1", "/dev/2"]), ..NetApp::default() };
        let mut pick = |out| app.folder_outcome(out, &ctx).raise;
        assert_eq!(pick(folder::Outcome::OpenStatus("/dev/1".into())), None);
        assert_eq!(pick(folder::Outcome::OpenStatus("/dev/1".into())), Some(STATUS));
        assert_eq!(pick(folder::Outcome::OpenStatus("/dev/2".into())), Some(STATUS));
        assert_eq!(pick(folder::Outcome::ViewWireless("/dev/1".into())), None);
        let device = app.status.as_ref().map(|s| s.device_path.clone());
        assert_eq!(device.as_deref(), Some("/dev/2"), "another device replaces it");
        app.chooser.as_mut().unwrap().connecting = Some("Neighbour".into());
        let mut pick = |out| app.folder_outcome(out, &ctx).raise;
        assert_eq!(pick(folder::Outcome::ViewWireless("/dev/1".into())), Some(CHOOSER));
        let connecting = app.chooser.as_ref().and_then(|c| c.connecting.clone());
        assert_eq!(connecting, Some("Neighbour".into()), "the chooser stays");
        let other = folder::Outcome::ViewWireless("/dev/2".into());
        assert_eq!(app.folder_outcome(other, &ctx).raise, Some(CHOOSER));
        let radio = app.chooser.as_ref().map(|c| c.device_path.clone());
        assert_eq!(radio.as_deref(), Some("/dev/2"), "another radio replaces it");
    }

    #[test]
    fn the_window_opens_at_the_text_size_of_the_last_event() {
        let mut ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp::default();
        assert_eq!(app.initial_size(&ctx), folder::CLIENT);
        ctx.text_size = 200;
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert_eq!(app.initial_size(&ctx), (2 * folder::CLIENT.0, 2 * folder::CLIENT.1));
    }

    #[test]
    fn a_raise_hands_its_token_to_the_window_it_opens_and_drops_it_with_none() {
        let handoff = reprisebus::instance::Handoff { token: Some("t".into()), by_key: false };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            msgs: Some(rx),
            hidden: true,
            snapshot: nm::Snapshot {
                devices: vec![nm::Device {
                    path: "/dev/1".into(),
                    kind: nm::Kind::Wired,
                    state: nm::State::Connected,
                    managed: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..NetApp::default()
        };
        let mut wake = |row| {
            tx.send((reprisetray::Rows::clicked(&row), Some(handoff.clone()))).unwrap();
            app.wake().activate
        };
        assert_eq!(wake(tray::TrayMsg::Status), Some((STATUS, handoff.clone())));
        assert_eq!(wake(tray::TrayMsg::Folder), Some((repriseapp::MAIN, handoff.clone())));
        assert_eq!(wake(tray::TrayMsg::Repair), None);
    }

    #[test]
    fn every_control_in_every_window_has_a_name() {
        let ctx = test_ctx(folder::CLIENT);
        let (mut app, _sent) = with_radios(&["/dev/1"]);
        scanned(&mut app, scanning(&[("/ap/1", "Lab"), ("/ap/2", "Cafe")]));
        app.open_chooser("/dev/1");
        app.open_status("/dev/1");
        app.open_hotspot("/dev/1");
        app.open_keys();
        app.open_import(ctx.forms().text);
        let mut found = Vec::new();
        let check = |app: &mut NetApp, found: &mut Vec<String>, opened: &[WinId]| {
            let children: Vec<WinId> = app.children(&ctx).into_iter().map(|c| c.id).collect();
            for want in opened {
                assert!(children.contains(want), "{want:?} is open");
            }
            for win in std::iter::once(repriseapp::MAIN).chain(children) {
                let mut tree = Tree::window("Network Connections", ctx.size);
                repriseapp::access_window(app, win, &mut tree, &ctx);
                assert!(tree.pushed() > 1, "{win:?} pushes its controls");
                found.extend(tree.unnamed().into_iter().map(|n| format!("{win:?}: {n}")));
            }
        };
        check(&mut app, &mut found, &[CHOOSER, STATUS, HOTSPOT, KEYS, IMPORT]);
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
        check(&mut app, &mut found, &[KEY]);
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
        check(&mut app, &mut found, &[EAP]);
        app.props = wifiprops::WifiProps::new("/dev/1", &lab_row());
        check(&mut app, &mut found, &[PROPS]);
        app.snapshot.devices.push(nm::Device { path: "/dev/9".into(), ..wired_on_dhcp() });
        app.open_status("/dev/9");
        app.status_outcome(status::Outcome::Details);
        check(&mut app, &mut found, &[STATUS_BOX]);
        app.status_outcome(status::Outcome::Properties);
        check(&mut app, &mut found, &[STATUS_BOX]);
        for i in [Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx(folder::CLIENT);
            ctx.theme = reprisekit::interfaces::theme_for(i);
            let mut tree = Tree::window("Network Connections", ctx.size);
            app.access(repriseapp::MAIN, &mut tree, &ctx);
            assert!(tree.pushed() > 1, "the {i:?} folder pushes its controls");
            found.extend(tree.unnamed().into_iter().map(|n| format!("{i:?} folder: {n}")));
        }
        let px = ctx.forms().fonts.size_px;
        let st = app.status.as_mut().expect("the status sheet");
        found.extend(st.sheet.unnamed(&ctx.text, px).into_iter().map(|n| format!("status {n}")));
        let ovpn = ovpn::from_data("Office", &[]);
        for mut vpn in [
            VpnWin::WireGuard(vpnsheet::WgSheet::new(&wg::Config::default(), None)),
            VpnWin::OpenVpn(vpnsheet::OvpnSheet::new("uuid-5", &ovpn)),
            VpnWin::Plugin(vpnsheet::PluginSheet::new("uuid-3", "Work", "vpnc", &[])),
        ] {
            let title = vpn.title();
            let unnamed = vpn.sheet_mut().unnamed(&ctx.text, px);
            found.extend(unnamed.into_iter().map(|n| format!("{title}: {n}")));
        }
        found.sort();
        found.dedup();
        assert_eq!(found, Vec::<String>::new());
    }
}
