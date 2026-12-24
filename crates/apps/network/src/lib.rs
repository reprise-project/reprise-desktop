//! Network Connections: one process with a tray icon following NetworkManager, the Network
//! Connections folder behind it and the windows they open. `--tray`, which the autostart entry
//! passes, starts with the folder hidden. While the tray icon is up, closing the folder hides it
//! and only Exit in the tray menu quits.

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

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use repriseapp::asks::{Answer, Asks};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::formscroll;
use repriseapp::keys::{
    form_clipboard, form_holds_back, form_input, has_password_field, sheet_input,
};
use repriseapp::listjob::Job;
use repriseapp::oneshot::{self, MsgBox};
use repriseapp::{
    App, Child, Ctx, DropForm, Event, FileDrop, PointerInput, ReaderForm, Reply, WinId,
};
use reprisebus::airplane::Mode;
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{self, DlgMode, Fields, FileDlg};
use reprisekit::controls::form;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::listview;
use reprisekit::controls::msgbox;
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::taskpane;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{TextUnits, Theme};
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
            page.set_enabled(propsheet::OK, !saving);
        }
    }

    fn saving(&self) -> bool {
        matches!(
            self.sheet().open().item(propsheet::OK).map(|i| &i.control),
            Some(form::Control::Button { enabled: false, .. })
        )
    }

    /// A WireGuard connection NetworkManager does not have yet.
    fn is_new(&self) -> bool {
        matches!(self, VpnWin::WireGuard(s) if s.conn_path.is_none())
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
    let cancel = sheet.open().index_of(propsheet::CANCEL);
    matches!(
        sheet.hit(x, y, &ctx.text, px),
        Some(propsheet::Hit::Control(h)) if Some(h.item) == cancel
    )
}

fn on_form_cancel(form: &form::Form, x: i32, y: i32, ctx: &Ctx) -> bool {
    let hit = form.hit(x, y, &ctx.text, form.units().px(ctx.base_px()));
    hit.is_some_and(|h| Some(h.item) == form.index_of("cancel"))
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
    fn form(&self) -> &form::Form {
        match self {
            StatusBox::Details(b) => &b.form,
            StatusBox::Ip4(p) => &p.form,
        }
    }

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
            StatusBox::Ip4(p) => p.client,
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
}

enum Notice {
    Tell(Over),
    /// Yes deletes this saved connection.
    Delete(String),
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
    msgs: Option<Receiver<reprisetray::Msg>>,
    nm_rx: Option<Receiver<nm::NmMsg>>,
    nm: Option<nm::NmHandle>,
    snapshot: nm::Snapshot,
    edges: tray::Edges,
    tray_state: Option<(reprisetray::Icon, String, bool, tray::MenuShape)>,
    folder: folder::Folder,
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
    speed: Option<speed::Ticker>,
    waker: Option<repriseapp::Waker>,
    vpn: Option<VpnWin>,
    /// The VPN sheets opened so far: the number of the one in `vpn`.
    vpn_opened: u64,
    vpn_opened_with: Option<VpnValues>,
    import: Option<FileDlg>,
    import_host: Host,
    /// The file being read ([`NetApp::import_file`]).
    importing: Option<(PathBuf, Job<ReadFile>)>,
    /// The file dialog is a Browse... for this field, not Import.
    browse_for: Option<Browse>,
    hotspot: Option<hotspot::HotspotDialog>,
    keys: Option<savedkeys::SavedKeys>,
    notices: Asks<Notice>,
    /// Loaded in `start`: `children` sizes the message box without a `Ctx`.
    dialog_text: Option<Rc<TextRenderer>>,
    /// `Ctx::forms` as of the last event, which `children` and `initial_size` size windows by.
    forms: Theme,
    /// The icon theme's "network-vpn" at the rows' art size; see `read_icons`.
    vpn_icon: Option<Canvas>,
    /// For the Forget and Remove questions and every OK box.
    warn_icon: Option<Canvas>,
    /// For the Delete question.
    question_icon: Option<Canvas>,
    /// The rows' icon edge and the scale; 0 before the first fetch.
    icons_at: (i32, i32),
    /// The rows changed: the folder's next draw fits its last column and shows the selection.
    refit: bool,
    /// As of the last draw; None outside the shell layout.
    shell_min_w: Option<i32>,
    hidden: bool,
    tray_only: bool,
}

impl NetApp {
    fn send(&self, cmd: nm::Cmd) {
        if let Some(h) = &self.nm {
            h.send(cmd);
        }
    }

    fn toggle(&mut self, path: &str) {
        match self.snapshot.devices.iter().find(|d| d.path == path) {
            Some(d) if d.managed => self.send(nm::Cmd::Disable(path.into())),
            Some(_) => self.send(nm::Cmd::Enable(path.into())),
            None => {}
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
        let iface = d.iface.clone();
        let was_open = self.status.is_some();
        self.close_status();
        self.status = Some(next);
        if let Some(w) = self.waker.clone() {
            self.speed = Some(speed::start(iface, move || w.wake()));
        }
        was_open.then_some(STATUS)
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
            .map(|d| chooser::Chooser::new(d, self.forms.text))?;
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

    fn push_state(&mut self) {
        let (icon, vpn) = tray::icon_for(&self.snapshot);
        let next = (
            tray::icon(icon, vpn, tray::limited(&self.snapshot)),
            tray::tooltip(&self.snapshot),
            self.snapshot.nm_running && !self.snapshot.devices.is_empty(),
            tray::menu_shape(&self.snapshot),
        );
        if self.tray_state.as_ref() == Some(&next) {
            return;
        }
        if let Some(t) = &self.tray {
            t.set_state(tray::shown(next.0.clone(), next.1.clone(), next.2, &next.3));
        }
        self.tray_state = Some(next);
    }

    /// Every snapshot goes through here, so a burst drained in one wake still shows each edge.
    fn announce(&mut self, s: &nm::Snapshot) {
        for b in self.edges.feed(s) {
            log::info!("{}", b.summary);
            if let Some(t) = &self.tray {
                t.notify_art(&b.summary, &b.body, b.tag, b.art.id());
            }
        }
    }

    /// The browser goes to the address NetworkManager checks with, and the network's portal
    /// redirects it. `token` is the balloon click's, so the browser window may take the focus.
    fn sign_in(&self, token: Option<String>) {
        let uri = if self.snapshot.check_uri.is_empty() {
            FALLBACK_CHECK_URI
        } else {
            &self.snapshot.check_uri
        };
        log::info!("opening the sign-in page through {uri}");
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(uri);
        reprisebus::instance::Handoff {
            token,
            by_key: false,
        }
        .apply(&mut cmd);
        match cmd.spawn() {
            // Reaped on a thread so it leaves no zombie behind.
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => log::warn!("xdg-open {uri}: {e}"),
        }
    }

    fn tell(&mut self, title: &str, text: &str) {
        self.tell_over(Over::Main, title, text);
    }

    fn tell_from_sheet(&mut self, title: &str, text: &str) {
        self.tell_over(Over::Vpn(self.vpn_opened), title, text);
    }

    fn tell_over(&mut self, over: Over, title: &str, text: &str) {
        self.raise_over(over, ok_box(title, text, self.warn_icon.clone()));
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
            Over::Props => self.props.as_ref().map(|_| PROPS),
            Over::Ip4 => matches!(self.status_box, Some(StatusBox::Ip4(_))).then_some(STATUS_BOX),
            Over::Chooser => self.chooser.as_ref().map(|_| CHOOSER),
        }
    }

    fn browse_over(&self) -> Option<WinId> {
        match self.browse_for {
            Some(Browse::Ovpn { sheet, .. }) => self.window_of(&Over::Vpn(sheet)),
            Some(Browse::Eap(_)) => self.eap.as_ref().map(|_| EAP),
            None => Some(repriseapp::MAIN),
        }
    }

    fn withdraw_orphans(&mut self) {
        let mut notices = std::mem::take(&mut self.notices);
        notices.withdraw(|n| match n {
            Notice::Tell(over) => self.window_of(over).is_none(),
            Notice::Forget { .. } => self.chooser.is_none(),
            Notice::RemoveKeys(_) => self.keys.is_none(),
            Notice::Delete(_) => false,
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

    fn ask_delete(&mut self, conn_path: &str) {
        let name = self
            .snapshot
            .vpns
            .iter()
            .find(|v| v.conn_path == conn_path)
            .map(|v| v.name.clone())
            .unwrap_or_default();
        let b = MsgBox::new(
            tr!("network-delete-title"),
            msgbox::Fields {
                text: tr!("network-delete-text", name = name.as_str()),
                icon: self.question_icon.clone(),
                buttons: vec![kit_tr!("yes"), kit_tr!("no")],
                default: 0,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        );
        self.notices.ask(b, Notice::Delete(conn_path.to_string()));
    }

    /// No is the default.
    fn ask_forget(&mut self, device: String, ssid: nm::Ssid) {
        let Some(row) =
            (self.chooser.as_ref()).and_then(|c| c.rows.iter().find(|r| r.ssid == ssid))
        else {
            return;
        };
        let name = match row.profiles.as_slice() {
            [one] => rules::network_name(&ssid.to_string(), &one.id),
            _ => ssid.to_string(),
        };
        let shared = if row.profiles.iter().any(|p| p.shared) {
            "yes"
        } else {
            "no"
        };
        let secret = match row.security {
            nm::Security::Enterprise => "password",
            nm::Security::Open | nm::Security::Owe => "none",
            nm::Security::Psk | nm::Security::Sae | nm::Security::Wep => "key",
        };
        let text = tr!(
            "chooser-forget-ask",
            name = name.as_str(),
            profiles = row.profiles.len().max(1),
            shared = shared,
            secret = secret
        );
        let b = MsgBox::new(
            tr!("chooser-forget-title"),
            msgbox::Fields {
                text,
                icon: self.warn_icon.clone(),
                buttons: vec![kit_tr!("yes"), kit_tr!("no")],
                default: 1,
                max_w: repriseapp::dialog_max_w(),
                ..Default::default()
            },
        );
        self.notices
            .ask_over(CHOOSER, b, Notice::Forget { device, ssid });
    }

    fn toggle_vpn(&mut self, key: u64) {
        let vpns = &self.snapshot.vpns;
        let Some(v) = vpns.iter().find(|v| tray::vpn_key(&v.conn_path) == key) else {
            return;
        };
        let cmd = if v.live() {
            nm::Cmd::VpnDown(v.conn_path.clone())
        } else {
            nm::Cmd::VpnUp(v.conn_path.clone())
        };
        self.send(cmd);
    }

    /// An open dialog that holds typed input stays. One that was open comes back as the window to
    /// raise, since it is already mapped.
    fn open_hotspot(&mut self, device: &str) -> Option<WinId> {
        if self
            .hotspot
            .as_ref()
            .is_some_and(hotspot::HotspotDialog::edited)
        {
            return Some(HOTSPOT);
        }
        let joined = (self.snapshot.devices.iter())
            .find(|d| d.path == device)
            .and_then(|d| d.wifi.as_ref()?.active_ssid.clone());
        let was_open = self.hotspot.is_some();
        self.hotspot = Some(hotspot::HotspotDialog::new(
            device,
            &hotspot::default_ssid(),
            joined.as_deref(),
        ));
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

    fn open_import(&mut self, u: TextUnits) {
        self.browse_for = None;
        self.import = Some(self.import_host.open_last(
            home_dir,
            Fields {
                title: tr!("network-import-title"),
                accept_label: tr!("network-open"),
                mode: DlgMode::Open,
                multiple: false,
                filters: vec![tr!("network-filter-vpn"), tr!("network-filter-all")],
            },
            u,
        ));
    }

    /// Opens where the field's file is.
    fn open_browse(&mut self, to: Browse, u: TextUnits) {
        let current = match to {
            Browse::Ovpn { field, .. } => match &self.vpn {
                Some(VpnWin::OpenVpn(s)) => s.path_of(field),
                _ => return,
            },
            Browse::Eap(field) => match &self.eap {
                Some(d) => d.path_of(field),
                None => return,
            },
        };
        let start = current.and_then(|p| p.parent().map(PathBuf::from));
        self.browse_for = Some(to);
        let fields = Fields {
            title: tr!("network-choose-file-title"),
            accept_label: tr!("network-open"),
            mode: DlgMode::Open,
            multiple: false,
            filters: vec![tr!("network-filter-keys"), tr!("network-filter-all")],
        };
        self.import = Some((self.import_host).open_at(start.as_deref(), home_dir, fields, u));
    }

    fn file_title(&self) -> String {
        if self.browse_for.is_some() {
            tr!("network-choose-file-title")
        } else {
            tr!("network-import-title")
        }
    }

    /// The interface names in use: those of the saved VPNs and the kernel's, whose bridges and
    /// tunnels are not in the snapshot.
    fn ifaces(&self) -> Vec<String> {
        let kernel = std::fs::read_dir("/sys/class/net").into_iter().flatten();
        let kernel = kernel
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned());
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
                let path = path.display().to_string();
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
                        path = path.display().to_string(),
                        why = e.to_string()
                    ),
                );
                return None;
            }
        };
        match import::plan(
            &path,
            std::str::from_utf8(&bytes).ok(),
            &import::installed_plugins(),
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

    fn snapshot_in(&mut self, s: nm::Snapshot) {
        log::debug!(
            "snapshot: {} devices, {} vpns, NetworkManager {}",
            s.devices.len(),
            s.vpns.len(),
            if s.nm_running { "up" } else { "down" }
        );
        self.snapshot = s;
        if let Some((device, ssid)) = self
            .eap
            .as_ref()
            .map(|d| (d.device.clone(), d.ssid.clone()))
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
        match self.chooser.as_ref().and_then(|c| {
            self.snapshot
                .devices
                .iter()
                .find(|d| d.path == c.device_path)
        }) {
            Some(d) => {
                let d = d.clone();
                if let Some(c) = &mut self.chooser {
                    c.refresh(&d);
                }
            }
            None => self.close_chooser(),
        }
        match self.status.as_ref().and_then(|s| {
            self.snapshot
                .devices
                .iter()
                .find(|d| d.path == s.device_path)
        }) {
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

    /// Quits only on the tray's Exit.
    fn wake(&mut self) -> Reply {
        while let Some((at, c)) = self.speed.as_ref().and_then(|t| t.rx.try_recv().ok()) {
            if let Some(s) = &mut self.status {
                s.counters(at, c);
            }
        }
        let (mut latest, mut raise) = (None, self.imported());
        while let Some(msg) = self.nm_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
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
                nm::NmMsg::WifiSaved {
                    conn_path,
                    why,
                    note,
                } => self.wifi_saved(&conn_path, why, note),
                nm::NmMsg::Ip4Saved { conn_path, why } => self.ip4_saved(&conn_path, why),
                nm::NmMsg::VpnSaved {
                    sheet,
                    name,
                    why,
                    note,
                } => self.vpn_saved(sheet, &name, why, note),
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
                nm::NmMsg::KeyRefused(ssid) => {
                    if let Some(c) = self
                        .chooser
                        .as_mut()
                        .filter(|c| c.connecting == Some(ssid.clone()))
                    {
                        c.connecting = None;
                    }
                    self.refused.insert(ssid);
                    self.sync_refused();
                }
                nm::NmMsg::Vpn(edit) => {
                    raise = raise.or(self.show_vpn(match edit {
                        nm::VpnEdit::WireGuard { conn_path, cfg } => {
                            VpnWin::WireGuard(vpnsheet::WgSheet::new(&cfg, Some(conn_path)))
                        }
                        nm::VpnEdit::Plugin {
                            conn_path,
                            name,
                            kind,
                            data,
                            held,
                        } if kind == "openvpn" => VpnWin::OpenVpn(vpnsheet::OvpnSheet::new(
                            &conn_path,
                            &ovpn::Config {
                                held,
                                ..ovpn::from_data(&name, &data)
                            },
                        )),
                        nm::VpnEdit::Plugin {
                            conn_path,
                            name,
                            kind,
                            data,
                            ..
                        } => VpnWin::Plugin(vpnsheet::PluginSheet::new(
                            &conn_path, &name, &kind, &data,
                        )),
                    }));
                    self.hidden = false;
                }
            }
        }
        match latest {
            Some(mut s) => {
                for d in &mut s.devices {
                    d.hotspot_clients = hotspot_clients(d);
                }
                self.snapshot_in(s);
            }
            None if self
                .snapshot
                .devices
                .iter()
                .any(|d| hotspot_clients(d) != d.hotspot_clients) =>
            {
                let mut s = self.snapshot.clone();
                for d in &mut s.devices {
                    d.hotspot_clients = hotspot_clients(d);
                }
                self.snapshot_in(s);
            }
            None => {}
        }
        let mut shown = None;
        let mut raised = false;
        while let Some(raw) = self.msgs.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let Some(msg) = tray::translate(raw, &tray::menu_shape(&self.snapshot)) else {
                continue;
            };
            raised = true;
            match msg {
                tray::TrayMsg::Exit => return self.quit(),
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
                tray::TrayMsg::Toggle => {
                    if let Some(p) = self.primary_path() {
                        self.toggle(&p);
                    }
                }
                tray::TrayMsg::Repair => {
                    if let Some(p) = self.primary_path() {
                        self.send(nm::Cmd::Repair(p));
                    }
                }
                tray::TrayMsg::Vpn(i) => self.toggle_vpn(i),
                tray::TrayMsg::Airplane => {
                    if let Some(on) = self.snapshot.airplane.and_then(Mode::flipped) {
                        self.send(nm::Cmd::Airplane(on));
                    }
                }
                tray::TrayMsg::AirplaneNote => {}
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
                    let token = self.tray.as_ref().and_then(|t| t.take_activation_token());
                    self.sign_in(token);
                }
            }
        }
        Reply {
            activate: reprisetray::handoff_for(self.tray.as_ref(), raised, shown),
            raise,
            ..Reply::redraw_all()
        }
    }

    fn quit(&mut self) -> Reply {
        if let Some(h) = &self.nm {
            h.quit();
        }
        Reply {
            quit: true,
            ..Reply::none()
        }
    }
    fn folder_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        if self.folder.follow_look(&self.snapshot, ctx) {
            self.refit = true;
        }
        if let Event::Pointer(p) = &ev {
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
                    return self.quit();
                }
                self.hidden = true;
                return Reply::redraw();
            }
            Event::Resized => {
                self.refit = true;
                return Reply::redraw();
            }
            Event::Key(k) => self.folder.key(&k, &self.snapshot, ctx),
            Event::Pointer(PointerInput::Press {
                x, y, button, time, ..
            }) => {
                let at = ctx.theme.metrics.click(x, y, time);
                self.folder.press(at, button, &self.snapshot, ctx)
            }
            Event::Pointer(PointerInput::Motion { x, y }) => self.folder.motion(x, y, ctx),
            Event::Pointer(PointerInput::Release { button, .. }) => {
                self.folder.release(button, ctx)
            }
            Event::Pointer(PointerInput::Leave) => self.folder.leave(ctx),
            Event::Pointer(PointerInput::Scroll { rows, .. }) => self.folder.wheel(rows, ctx),
            Event::Pointer(PointerInput::ScrollAcross { cols, .. }) => {
                self.folder.wheel_across(cols, ctx)
            }
            Event::Focus(on) => {
                self.folder.keyboard(on);
                folder::Outcome::Redraw
            }
            Event::Blink if self.folder.blinks() => folder::Outcome::Redraw,
            _ => return Reply::none(),
        };
        self.folder_outcome(out, ctx)
    }

    fn folder_outcome(&mut self, out: folder::Outcome, ctx: &Ctx) -> Reply {
        match out {
            folder::Outcome::None => Reply::none(),
            folder::Outcome::Redraw => Reply::redraw(),
            folder::Outcome::OpenStatus(p) => Reply {
                raise: self.open_status(&p),
                ..Reply::redraw_all()
            },
            folder::Outcome::ViewWireless(p) => Reply {
                raise: self.open_chooser(&p),
                ..Reply::redraw_all()
            },
            folder::Outcome::Toggle(p) => {
                self.toggle(&p);
                Reply::redraw()
            }
            folder::Outcome::Repair(p) => {
                self.send(nm::Cmd::Repair(p));
                Reply::redraw()
            }
            folder::Outcome::VpnUp(p) => {
                self.send(nm::Cmd::VpnUp(p));
                Reply::redraw()
            }
            folder::Outcome::VpnDown(p) => {
                self.send(nm::Cmd::VpnDown(p));
                Reply::redraw()
            }
            folder::Outcome::VpnProperties(p) => {
                self.send(nm::Cmd::LoadVpn(p));
                Reply::redraw()
            }
            folder::Outcome::VpnDelete(p) => {
                self.ask_delete(&p);
                Reply::redraw_all()
            }
            folder::Outcome::NewWireGuard => {
                let fresh = vpnsheet::WgSheet::fresh(&self.snapshot.vpns, &self.ifaces());
                Reply {
                    raise: self.show_vpn(VpnWin::WireGuard(fresh)),
                    ..Reply::redraw_all()
                }
            }
            folder::Outcome::Import => {
                self.open_import(ctx.forms().text);
                Reply::redraw_all()
            }
            folder::Outcome::CreateHotspot(p) => Reply {
                raise: self.open_hotspot(&p),
                ..Reply::redraw_all()
            },
            folder::Outcome::StopHotspot(p) => {
                self.send(nm::Cmd::StopHotspot(p));
                Reply::redraw()
            }
            folder::Outcome::SavedKeys => Reply {
                raise: self.open_keys(),
                ..Reply::redraw_all()
            },
            folder::Outcome::Spawn(argv) => Reply {
                spawn: vec![argv],
                ..Reply::none()
            },
            folder::Outcome::NotFound(typed) => {
                let text = repriseapp::navrow::panel::not_found(&typed);
                let nav = &mut self.folder.shell.nav;
                let b = ok_box(&tr!("network-title"), &text, nav.error_icon());
                nav.retype(&typed);
                self.raise_over(Over::Main, b.sounding(repriseapp::sound::Event::Error));
                Reply::redraw_all()
            }
            folder::Outcome::Refresh => {
                self.send(nm::Cmd::Refresh);
                Reply::none()
            }
            folder::Outcome::Rename(_) => Reply::redraw(),
            folder::Outcome::RenameProfile {
                device,
                conn_path,
                name,
            } => {
                self.send(nm::Cmd::RenameProfile {
                    device,
                    conn_path,
                    name,
                });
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
            let ev = match ev {
                Event::CloseRequest => propsheet::Event::Cancel,
                Event::Pasted(text) => w.sheet_mut().paste(text),
                ev => match sheet_input(w.sheet_mut(), &ev, ctx) {
                    Some(ev) => ev,
                    None => return Reply::none(),
                },
            };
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
                self.close_vpn();
                Reply::redraw_all()
            }
            vpnsheet::Outcome::Problem(text) => {
                let title = self.vpn.as_ref().map(VpnWin::title).unwrap_or_default();
                self.tell_from_sheet(&title, &text);
                Reply::redraw_all()
            }
            vpnsheet::Outcome::Save(cfg) => {
                let conn_path = match &self.vpn {
                    Some(VpnWin::WireGuard(s)) => s.conn_path.clone(),
                    _ => return Reply::none(),
                };
                let sheet = self.vpn_opened;
                self.save_vpn(nm::Cmd::SaveWireGuard {
                    sheet,
                    conn_path,
                    cfg,
                })
            }
            vpnsheet::Outcome::SavePlugin { name, data } => {
                let conn_path = match &self.vpn {
                    Some(VpnWin::Plugin(s)) => s.conn_path.clone(),
                    _ => return Reply::none(),
                };
                let sheet = self.vpn_opened;
                self.save_vpn(nm::Cmd::SavePluginVpn {
                    sheet,
                    conn_path,
                    name,
                    data,
                    secrets: vec![],
                })
            }
            vpnsheet::Outcome::SaveOpenVpn(cfg) => {
                let conn_path = match &self.vpn {
                    Some(VpnWin::OpenVpn(s)) => s.conn_path.clone(),
                    _ => return Reply::none(),
                };
                let sheet = self.vpn_opened;
                self.save_vpn(nm::Cmd::SavePluginVpn {
                    sheet,
                    conn_path,
                    name: cfg.name.clone(),
                    data: ovpn::to_data(&cfg),
                    secrets: ovpn::secrets(&cfg),
                })
            }
            vpnsheet::Outcome::Browse(field) => {
                let sheet = self.vpn_opened;
                self.open_browse(Browse::Ovpn { field, sheet }, ctx.forms().text);
                Reply::redraw_all()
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
        let out = {
            let Some(p) = self.props.as_mut() else {
                return Reply::none();
            };
            if p.saving() && !passes_saving(&ev, |x, y| on_form_cancel(&p.form, x, y, ctx)) {
                return Reply::none();
            }
            match ev {
                Event::CloseRequest => wifiprops::Outcome::Cancel,
                Event::Pasted(text) => {
                    let ev = p.form.paste(text);
                    p.event(ev)
                }
                ev => match form_input(&mut p.form, &ev, ctx) {
                    Some(ev) => p.event(ev),
                    None => return Reply::none(),
                },
            }
        };
        match out {
            wifiprops::Outcome::None => Reply::none(),
            wifiprops::Outcome::Redraw => Reply::redraw(),
            wifiprops::Outcome::Cancel => {
                self.props = None;
                Reply::redraw_all()
            }
            wifiprops::Outcome::Save {
                autoconnect,
                remember,
                key,
            } => {
                let Some(p) = self.props.as_mut() else {
                    return Reply::none();
                };
                p.set_saving(true);
                let cmd = nm::Cmd::SaveWifi {
                    device: p.device.clone(),
                    conn_path: p.conn_path.clone(),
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
        let ev = match ev {
            Event::CloseRequest => form::Event::Cancel,
            Event::Pasted(text) => b.form_mut().paste(text),
            ev => match form_input(b.form_mut(), &ev, ctx) {
                Some(ev) => ev,
                None => return Reply::none(),
            },
        };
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
                    self.status_box = None;
                    Reply::redraw_all()
                }
                ipprops::Outcome::Save(ip4) => {
                    p.set_saving(true);
                    let cmd = nm::Cmd::SaveIp4 {
                        device: p.device.clone(),
                        conn_path: p.conn_path.clone(),
                        ip4,
                    };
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
            PROPS => self
                .props
                .as_ref()
                .is_some_and(wifiprops::WifiProps::saving),
            STATUS_BOX => matches!(&self.status_box, Some(StatusBox::Ip4(p)) if p.saving()),
            _ => false,
        }
    }

    fn form_of(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            VPN => self.vpn.as_mut()?.sheet_mut().open_mut(),
            HOTSPOT => &mut self.hotspot.as_mut()?.form,
            KEY => &mut self.key.as_mut()?.form,
            EAP => &mut self.eap.as_mut()?.form,
            PROPS => &mut self.props.as_mut()?.form,
            STATUS_BOX => self.status_box.as_mut()?.form_mut(),
            _ => return None,
        };
        Some(DropForm { form, px: None })
    }

    /// Refused (`why`), the sheet stays with what was typed; a dismissed password prompt shows no
    /// box. An answer for a sheet closed before it came leaves a reopened one alone.
    fn ip4_saved(&mut self, conn_path: &str, why: Option<String>) {
        let Some(StatusBox::Ip4(p)) = self.status_box.as_mut() else {
            return;
        };
        if !p.saving() || p.conn_path != conn_path {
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
    fn wifi_saved(&mut self, conn_path: &str, why: Option<String>, note: Option<String>) {
        let Some(p) = self.props.as_mut() else {
            return;
        };
        if !p.saving() || p.conn_path != conn_path {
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
        let out = {
            let Some(d) = self.hotspot.as_mut() else {
                return Reply::none();
            };
            match ev {
                Event::CloseRequest => hotspot::Outcome::Cancel,
                Event::Pasted(text) => {
                    let ev = d.form.paste(text);
                    d.event(ev)
                }
                ev => match form_input(&mut d.form, &ev, ctx) {
                    Some(ev) => d.event(ev),
                    None => return Reply::none(),
                },
            }
        };
        match out {
            hotspot::Outcome::None => Reply::none(),
            hotspot::Outcome::Redraw => Reply::redraw(),
            hotspot::Outcome::Cancel => {
                self.hotspot = None;
                Reply::redraw_all()
            }
            hotspot::Outcome::Start {
                ssid,
                psk,
                wpa3,
                band,
            } => {
                if let Some(d) = self.hotspot.take() {
                    self.send(nm::Cmd::Hotspot {
                        device: d.device,
                        ssid,
                        psk,
                        wpa3,
                        band,
                    });
                }
                Reply::redraw_all()
            }
        }
    }

    fn keys_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.keys.as_mut() else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => savedkeys::Outcome::Close,
            ev => match form_input(&mut d.form, &ev, ctx) {
                Some(ev) => d.event(ev),
                None => return Reply::none(),
            },
        };
        match out {
            savedkeys::Outcome::None => Reply::none(),
            savedkeys::Outcome::Redraw => Reply::redraw(),
            savedkeys::Outcome::Remove(k) => {
                let b = MsgBox::new(
                    tr!("savedkeys-remove-title"),
                    msgbox::Fields {
                        text: savedkeys::ask(&k),
                        icon: self.warn_icon.clone(),
                        buttons: vec![kit_tr!("yes"), kit_tr!("no")],
                        default: 1,
                        max_w: repriseapp::dialog_max_w(),
                        ..Default::default()
                    },
                )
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
        let Some(d) = &mut self.import else {
            return Reply::none();
        };
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        let picked = match self.import_host.drive(d, &ev, &text, &forms, ctx) {
            Driven::Reply(r) => return *r,
            Driven::Cancelled => None,
            Driven::Picked(path) => Some(path),
        };
        self.picked(picked);
        Reply::redraw_all()
    }

    fn picked(&mut self, picked: Option<PathBuf>) {
        self.import = None;
        match (picked, self.browse_for.take()) {
            (Some(path), Some(Browse::Ovpn { field, sheet })) => {
                if let Some(VpnWin::OpenVpn(s)) = &mut self.vpn
                    && sheet == self.vpn_opened
                {
                    s.set_path(field, &path.to_string_lossy());
                }
            }
            (Some(path), Some(Browse::Eap(field))) => {
                if let Some(d) = &mut self.eap {
                    d.set_path(field, &path);
                }
            }
            (Some(path), None) => self.import_file(path),
            (None, _) => {}
        }
    }

    fn notice_event(&mut self, win: WinId, ev: Event) -> Reply {
        let Some(text) = &self.dialog_text else {
            return Reply::none();
        };
        match self.notices.event(win, &ev, text, &self.forms) {
            Answer::Closed(Notice::Delete(conn), Some(0)) => {
                self.send(nm::Cmd::DeleteVpn(conn));
                Reply::redraw_all()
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
                Event::Key(k) => c
                    .menu_key(&k, ctx)
                    .unwrap_or_else(|| c.key(&k, &ctx.theme.controls())),
                Event::Pointer(PointerInput::Press {
                    x, y, button, time, ..
                }) => c.press(ctx.theme.metrics.click(x, y, time), button, ctx),
                Event::Pointer(PointerInput::Motion { x, y }) => c.motion(x, y, ctx),
                Event::Pointer(PointerInput::Release { .. }) => c.release(ctx),
                Event::Pointer(PointerInput::Leave) => c.leave(ctx),
                Event::Pointer(PointerInput::Scroll { rows, .. }) => c.scroll(rows),
                _ => return Reply::none(),
            }
        };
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
                | chooser::Outcome::Connect {
                    needs_key: true,
                    ..
                }
        );
        let reply = match out {
            chooser::Outcome::None => Reply::none(),
            chooser::Outcome::Redraw => Reply::redraw(),
            chooser::Outcome::Close => {
                self.close_chooser();
                Reply::redraw_all()
            }
            chooser::Outcome::Rescan => {
                self.send(nm::Cmd::Rescan(device));
                Reply::redraw()
            }
            chooser::Outcome::Disconnect => {
                self.send(nm::Cmd::Disconnect(device));
                Reply::redraw()
            }
            chooser::Outcome::Forget(ssid) => {
                self.ask_forget(device, ssid);
                Reply::redraw_all()
            }
            chooser::Outcome::Properties(ssid) => {
                let c = self.chooser.as_ref();
                let row = c.and_then(|c| c.rows.iter().find(|r| r.ssid == ssid));
                self.props = row.and_then(|row| wifiprops::WifiProps::new(&device, row));
                Reply::redraw_all()
            }
            chooser::Outcome::Connect {
                ap,
                ssid,
                security: nm::Security::Enterprise,
                needs_key: true,
            } => {
                self.eap_agent = self.netagent_runs();
                let agent = self.asked_by_agent(&device, &ssid);
                let (shared, remembered) = self.shared_profile(&device, &ssid);
                let d = keydlg::eap::EapDialog::new(&device, &ssid, &ap).shared(shared, remembered);
                self.eap = Some(d.asked_by_agent(agent));
                Reply::redraw_all()
            }
            chooser::Outcome::Connect {
                ap,
                ssid,
                security,
                needs_key: true,
            } => {
                let (shared, remembered) = self.shared_profile(&device, &ssid);
                let c = self.chooser.as_ref();
                let row = c.and_then(|c| c.rows.iter().find(|r| r.ssid == ssid));
                let wep_kind = row
                    .and_then(|r| r.profiles.first())
                    .map_or(0, |p| p.wep_key_type);
                let d = keydlg::KeyDialog::new(&device, &ssid, &ap, security).wep_kind(wep_kind);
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
        let out = {
            let Some(k) = self.key.as_mut() else {
                return Reply::none();
            };
            match ev {
                Event::CloseRequest => keydlg::Outcome::Cancel,
                Event::Pasted(text) => {
                    let ev = k.form.paste(text);
                    k.event(ev)
                }
                ev => match form_input(&mut k.form, &ev, ctx) {
                    Some(ev) => k.event(ev),
                    None => return Reply::none(),
                },
            }
        };
        match out {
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
                let unsaved = key.is_some() && !k.remembered();
                self.dial(
                    k.device.clone(),
                    k.ap.clone(),
                    k.ssid(),
                    key,
                    k.hidden,
                    unsaved,
                );
                Reply::redraw_all()
            }
            keydlg::Outcome::Enterprise => {
                if let Some(k) = self.key.take() {
                    self.eap_agent = self.netagent_runs();
                    let agent = self.asked_by_agent(&k.device, &k.ssid());
                    let (shared, remembered) = self.shared_profile(&k.device, &k.ssid());
                    let mut d = keydlg::eap::EapDialog::new(&k.device, &k.ssid(), &k.ap)
                        .shared(shared, remembered)
                        .asked_by_agent(agent);
                    d.hidden = k.hidden;
                    self.eap = Some(d);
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
        let out = match &ev {
            Event::CloseRequest => keydlg::eap::Outcome::Cancel,
            Event::Pasted(text) => {
                let e = d.form.paste(text.clone());
                d.event(e)
            }
            ev => match form_input(&mut d.form, ev, ctx) {
                Some(e) => d.event(e),
                None => keydlg::eap::Outcome::None,
            },
        };
        let reply = match out {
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
                self.open_browse(Browse::Eap(field), ctx.forms().text);
                Reply::redraw_all()
            }
            keydlg::eap::Outcome::Cancel => {
                self.eap = None;
                Reply::redraw_all()
            }
            keydlg::eap::Outcome::Connect(login) => {
                let Some(d) = self.eap.take() else {
                    return Reply::redraw_all();
                };
                let key = nm::Key::Enterprise(login);
                self.dial(
                    d.device.clone(),
                    d.ap.clone(),
                    d.ssid.clone(),
                    Some(key),
                    d.hidden,
                    !d.remembered(),
                );
                Reply::redraw_all()
            }
        }
    }

    fn status_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = {
            let Some(s) = self.status.as_mut() else {
                return Reply::none();
            };
            match ev {
                Event::CloseRequest => status::Outcome::Close,
                ev => match sheet_input(&mut s.sheet, &ev, ctx) {
                    Some(ev) => s.event(ev),
                    None => return Reply::none(),
                },
            }
        };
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
                self.toggle(&device);
                Reply::redraw()
            }
            status::Outcome::Repair => {
                self.send(nm::Cmd::Repair(device));
                Reply::redraw()
            }
            status::Outcome::ViewWireless => Reply {
                raise: self.open_chooser(&device),
                ..Reply::redraw_all()
            },
            status::Outcome::Details | status::Outcome::Properties => {
                let d = self.snapshot.devices.iter().find(|d| d.path == device);
                self.status_box = match (out, d) {
                    (status::Outcome::Details, Some(d)) => {
                        Some(StatusBox::Details(details::Details::new(d)))
                    }
                    (_, Some(d)) => status::tcp_ip_profile(d).map(|(p, ip4)| {
                        StatusBox::Ip4(ipprops::IpProps::new(&device, &p.path, ip4))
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
        self.send(nm::Cmd::Connect {
            device,
            ap,
            ssid,
            key,
            hidden,
            unsaved,
        });
    }

    /// Runs on the first event with a [`Ctx`], which `Event::Wake` does not carry, and before each
    /// draw: the icons follow the text size and the scale.
    fn read_icons(&mut self, ctx: &mut Ctx) {
        self.follow_interface(&ctx.theme);
        self.folder.shell.nav.follow(&[folder::PLACE_ICON], ctx);
        let at = (listview::icon_px(ctx.theme.text), ctx.icons.scale());
        if self.icons_at == at {
            return;
        }
        let pane_px = taskpane::icon_px(ctx.theme.text);
        self.folder
            .wear_icons(pane_px, |name, px| ctx.icons.get(name, px));
        self.icons_at = at;
        self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
        self.question_icon = Some(ctx.box_icon(repriseapp::QUESTION_ICON));
        self.folder.icon_px = at.0;
        self.folder.icon_scale = at.1;
        self.vpn_icon = ctx.icons.get("network-vpn", folder::art_px(at.0));
        self.folder.refresh(&self.snapshot, self.vpn_icon.clone());
        self.refit = true;
    }

    /// A look change reaches the program only as a draw.
    fn follow_interface(&mut self, theme: &reprisekit::theme::Theme) {
        let i = reprisekit::interfaces::interface_of(theme);
        if self.folder.interface == i {
            return;
        }
        self.folder.interface = i;
        self.folder.refresh(&self.snapshot, self.vpn_icon.clone());
        if let Some(s) = &mut self.status
            && let Some(d) = (self.snapshot.devices.iter()).find(|d| d.path == s.device_path)
        {
            s.follow_interface(i, d);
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

    fn initial_size(&self) -> (i32, i32) {
        self.forms.text.size(folder::CLIENT)
    }

    fn children(&self) -> Vec<Child> {
        let u = self.forms.text;
        let mut out = Vec::new();
        if let Some(c) = &self.chooser {
            out.push(Child {
                id: CHOOSER,
                title: c.name.clone(),
                size: u.size(chooser::CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if let Some(k) = &self.key {
            out.push(Child {
                id: KEY,
                title: keydlg::KeyDialog::window_title(),
                size: u.size(k.client()),
                fixed: true,
                modal: true,
            });
        }
        if let Some(p) = &self.props {
            out.push(Child {
                id: PROPS,
                title: p.title(),
                size: u.size(p.client),
                fixed: true,
                modal: true,
            });
        }
        if self.eap.is_some() {
            out.push(Child {
                id: EAP,
                title: keydlg::eap::EapDialog::window_title(),
                size: u.size(keydlg::eap::CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if let Some(s) = &self.status {
            let title = self
                .snapshot
                .devices
                .iter()
                .find(|d| d.path == s.device_path)
                .map(status::Status::window_title)
                .unwrap_or_else(|| tr!("network-status-title"));
            out.push(Child {
                id: STATUS,
                title,
                size: u.size(status::CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if let Some(b) = &self.status_box {
            out.push(Child {
                id: STATUS_BOX,
                title: b.title(),
                size: u.size(b.client()),
                fixed: true,
                modal: true,
            });
        }
        if let Some(w) = &self.vpn {
            out.push(Child {
                id: VPN,
                title: w.title(),
                size: u.size(w.sheet().size),
                fixed: true,
                modal: false,
            });
        }
        if self.import.is_some() {
            out.push(Child {
                id: IMPORT,
                title: self.file_title(),
                size: self.import.as_ref().map_or(filedlg::CLIENT, |d| d.client()),
                fixed: false,
                modal: true,
            });
        }
        if let Some(h) = &self.hotspot {
            out.push(Child {
                id: HOTSPOT,
                title: hotspot::HotspotDialog::window_title(),
                size: u.size(h.client),
                fixed: true,
                modal: false,
            });
        }
        if let Some(d) = &self.keys {
            out.push(Child {
                id: KEYS,
                title: savedkeys::SavedKeys::window_title(),
                size: u.size(d.client),
                fixed: true,
                modal: false,
            });
        }
        if let Some(text) = &self.dialog_text {
            out.extend(self.notices.child(text, &self.forms));
        }
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        // The tray goes first: it takes the bus name, and a second instance exits here.
        match tray::start(waker.clone()).or_exit(self.tray_only) {
            Ok(Some((tray, msgs))) => {
                self.tray = Some(tray);
                self.msgs = Some(msgs);
            }
            Ok(None) => {}
            Err(code) => return repriseapp::Start::Exit(code),
        }
        self.waker = Some(waker.clone());
        let station_waker = waker.clone();
        stations::watch(move || station_waker.wake());
        let (rx, handle) = nm::watch(waker);
        self.nm_rx = Some(rx);
        self.nm = Some(handle);
        self.dialog_text = Some(repriseapp::start_text());
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dialog_text = Some(ctx.text.clone());
        self.forms = ctx.forms();
        if matches!(ev, Event::Wake) {
            let reply = self.wake();
            self.withdraw_orphans();
            return reply;
        }
        self.read_icons(ctx);
        self.import_host.icons.prime(&mut ctx.icons);
        let reply = match win {
            CHOOSER => self.chooser_event(ev, ctx),
            KEY => {
                let field = self.key.as_ref().and_then(|k| k.form.focused_edit());
                let clip = form_clipboard(field, &ev);
                self.key_event(ev, ctx).with_clipboard(clip)
            }
            PROPS => {
                let field = self.props.as_ref().and_then(|p| p.form.focused_edit());
                let clip = form_clipboard(field, &ev);
                self.props_event(ev, ctx).with_clipboard(clip)
            }
            EAP => {
                let field = self.eap.as_ref().and_then(|d| d.form.focused_edit());
                let clip = form_clipboard(field, &ev);
                self.eap_event(ev, ctx).with_clipboard(clip)
            }
            STATUS => self.status_event(ev, ctx),
            STATUS_BOX => {
                let field = self
                    .status_box
                    .as_ref()
                    .and_then(|b| b.form().focused_edit());
                let clip = form_clipboard(field, &ev);
                self.status_box_event(ev, ctx).with_clipboard(clip)
            }
            VPN => {
                let field = self
                    .vpn
                    .as_ref()
                    .and_then(|w| w.sheet().open().focused_edit());
                let clip = form_clipboard(field, &ev);
                self.vpn_event(ev, ctx).with_clipboard(clip)
            }
            HOTSPOT => {
                let field = self.hotspot.as_ref().and_then(|d| d.form.focused_edit());
                let clip = form_clipboard(field, &ev);
                self.hotspot_event(ev, ctx).with_clipboard(clip)
            }
            KEYS => self.keys_event(ev, ctx),
            IMPORT => self.import_event(ev, ctx),
            w if self.notices.owns(w) => self.notice_event(w, ev),
            _ => self.folder_event(ev, ctx),
        };
        self.withdraw_orphans();
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = Some(ctx.text.clone());
        self.follow_interface(&ctx.theme);
        let cs = &ctx.theme.colors;
        let forms = ctx.forms();
        let form_px = forms.fonts.size_px;
        match win {
            CHOOSER => {
                if let Some(ch) = &mut self.chooser {
                    ch.fit(ctx);
                    ch.draw(c, ctx);
                }
            }
            KEY => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(k) = &self.key {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        &k.form,
                        true,
                        form_px,
                    );
                }
            }
            PROPS => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(p) = &self.props {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        &p.form,
                        true,
                        form_px,
                    );
                }
            }
            EAP => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(d) = &mut self.eap {
                    follow_eap(d, ctx);
                    let paint = Paint {
                        s: 1,
                        ..forms.paint()
                    };
                    form::draw(c, &ctx.text, &paint, &d.form, true, form_px);
                    d.fit.draw(c, &paint, &d.form);
                }
            }
            STATUS => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(s) = &self.status {
                    propsheet::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        &s.sheet,
                        true,
                        form_px,
                    );
                }
            }
            STATUS_BOX => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(b) = &self.status_box {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        b.form(),
                        true,
                        form_px,
                    );
                }
            }
            VPN => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(w) = &self.vpn {
                    propsheet::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        w.sheet(),
                        true,
                        form_px,
                    );
                }
            }
            HOTSPOT => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(d) = &self.hotspot {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        &d.form,
                        true,
                        form_px,
                    );
                }
            }
            KEYS => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(d) = &self.keys {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        &d.form,
                        true,
                        form_px,
                    );
                }
            }
            IMPORT => {
                if let Some(d) = &self.import {
                    d.draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        Rect::new(0, 0, d.client().0, d.client().1),
                        form_px,
                    );
                }
            }
            w if self.notices.owns(w) => self.notices.draw(c, &forms, &ctx.text),
            // Only the folder's own draw has a `Ctx` that means its window, for its last column's
            // width and whether the selection is in view.
            _ => {
                if self.folder.follow_look(&self.snapshot, ctx) {
                    self.refit = true;
                }
                self.shell_min_w = folder::Folder::min_width(ctx);
                if std::mem::take(&mut self.refit) {
                    self.folder.fit_columns(ctx);
                    self.folder.follow(ctx);
                }
                self.folder.draw(c, ctx);
            }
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

    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        let form = match win {
            KEY => self.key.as_mut().map(|k| &mut k.form),
            EAP => self.eap.as_mut().map(|d| &mut d.form),
            _ => None,
        };
        form.is_some_and(|f| form_holds_back(f, ev))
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
            KEY | EAP | PROPS => self.chooser.as_ref().map(|_| CHOOSER),
            STATUS_BOX => self.status.as_ref().map(|_| STATUS),
            IMPORT => self.browse_over(),
            w => self.notices.parent(w),
        };
        Some(over.unwrap_or(repriseapp::MAIN))
    }

    /// Under the shell layout the folder keeps its nav row whole.
    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        match &self.import {
            Some(d) if win == IMPORT => Some(d.min_client()),
            _ if win == repriseapp::MAIN => self.shell_min_w.map(|w| (w, 1)),
            _ => None,
        }
    }

    /// Under the shell layout the nav row names the window.
    fn bare_caption(&self, win: WinId, theme: &reprisekit::theme::Theme) -> bool {
        win == repriseapp::MAIN && folder::Folder::bare_caption(theme)
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        let form_px = forms.fonts.size_px;
        match win {
            CHOOSER => {
                if let Some(ch) = &self.chooser {
                    ch.access(tree, ctx);
                }
            }
            KEY => {
                if let Some(k) = &self.key {
                    oneshot::access_form(&k.form, tree, &ctx.text, form_px);
                }
            }
            PROPS => {
                if let Some(p) = &self.props {
                    oneshot::access_form(&p.form, tree, &ctx.text, form_px);
                }
            }
            EAP => {
                if let Some(d) = &mut self.eap {
                    follow_eap(d, ctx);
                    let root = reprisekit::access::ROOT;
                    if let Some(f) = d.fit.access(&d.form, tree, root, &ctx.text, form_px) {
                        tree.set_focus(f);
                    }
                }
            }
            STATUS => {
                if let Some(s) = &self.status {
                    oneshot::access_sheet(&s.sheet, tree, &ctx.text, form_px);
                }
            }
            STATUS_BOX => {
                if let Some(b) = &self.status_box {
                    oneshot::access_form(b.form(), tree, &ctx.text, form_px);
                }
            }
            VPN => {
                if let Some(w) = &self.vpn {
                    oneshot::access_sheet(w.sheet(), tree, &ctx.text, form_px);
                }
            }
            HOTSPOT => {
                if let Some(d) = &self.hotspot {
                    oneshot::access_form(&d.form, tree, &ctx.text, form_px);
                }
            }
            KEYS => {
                if let Some(d) = &self.keys {
                    oneshot::access_form(&d.form, tree, &ctx.text, form_px);
                }
            }
            IMPORT => {
                if let Some(d) = &self.import {
                    let r = Rect::new(0, 0, d.client().0, d.client().1);
                    d.access(tree, r, &ctx.text, forms.fonts.size_px);
                }
            }
            w if self.notices.owns(w) => self.notices.access(tree, &ctx.text, &forms),
            _ => self.folder.access(tree, ctx),
        }
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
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
        self.form_of(win)
    }

    fn reader_form(&mut self, win: WinId) -> Option<ReaderForm<'_>> {
        self.form_of(win).map(ReaderForm::Form)
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        (win == IMPORT).then_some(FileDrop {
            dlg: self.import.as_mut()?,
            host: &mut self.import_host,
        })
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

fn ok_box(title: &str, text: &str, icon: Option<Canvas>) -> MsgBox {
    MsgBox::new(
        title,
        msgbox::Fields {
            text: text.into(),
            icon,
            buttons: vec![kit_tr!("ok")],
            default: 0,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        },
    )
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn hotspot_clients(d: &nm::Device) -> Option<usize> {
    d.hotspot.as_ref().and_then(|_| stations::count(&d.iface))
}

pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, |tray_only| NetApp {
        hidden: tray_only,
        tray_only,
        forms: repriseapp::start_forms(),
        ..NetApp::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::{Extended, KeyInput};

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
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(sym, true, false, None),
        })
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
            repriseapp::Waker::noop(),
        )
        .with_size(size)
    }

    #[test]
    fn the_key_field_pastes_and_copies_nothing() {
        let mut ctx = test_ctx(keydlg::CLIENT);
        let mut app = NetApp {
            key: Some(keydlg::KeyDialog::new(
                "/dev/1",
                &"Lab".into(),
                "/ap/7",
                nm::Security::Psk,
            )),
            ..NetApp::default()
        };
        app.key.as_mut().unwrap().form.focus_id("key");
        key_ready(&mut app);
        let ctrl = |ch: u8| {
            Event::Key(KeyInput {
                sym: u32::from(ch),
                utf8: None,
                mods: repriseapp::Mods {
                    ctrl: true,
                    ..Default::default()
                },
                edit: reprisekit::textedit::key_for(u32::from(ch), true, false, None),
            })
        };
        assert!(app.event(KEY, ctrl(b'v'), &mut ctx).paste);
        app.event(KEY, Event::Pasted("hunter22".into()), &mut ctx);
        app.event(KEY, ctrl(b'a'), &mut ctx);
        assert_eq!(app.event(KEY, ctrl(b'c'), &mut ctx).copy, None);
        assert_eq!(app.event(KEY, ctrl(b'x'), &mut ctx).copy, None);
    }

    #[test]
    fn the_rows_wear_art_at_the_text_size() {
        use repriseapp::Extended as _;
        let mut app = NetApp {
            snapshot: nm::Snapshot {
                devices: vec![nm::Device {
                    path: "/dev/1".into(),
                    kind: nm::Kind::Wired,
                    state: nm::State::Connected,
                    managed: true,
                    ..Default::default()
                }],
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
        Event::Key(KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: repriseapp::Mods::default(),
            edit: None,
        })
    }

    fn with_vpns(paths: &[&str]) -> (NetApp, async_channel::Receiver<nm::Cmd>) {
        let (nm, sent) = nm::NmHandle::channel();
        let mut app = NetApp {
            nm: Some(nm),
            ..NetApp::default()
        };
        for (i, p) in paths.iter().enumerate() {
            app.snapshot.vpns.push(nm::Vpn {
                conn_path: p.to_string(),
                name: format!("VPN {i}"),
                ..nm::Vpn::default()
            });
        }
        (app, sent)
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
        assert_ne!(second, first, "a fresh window");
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
        assert!(matches!(app.notices.up(), Some((_, Notice::Delete(p)))if p == "/conn/a"));
        let (_, win) = shown(&app).unwrap();
        app.event(win, Event::CloseRequest, &mut ctx);
        assert!(
            next_cmd(&sent).is_err(),
            "closing the question deletes nothing"
        );
        assert_eq!(shown(&app).map(|(t, _)| t).as_deref(), Some("unreadable"));
    }

    #[test]
    fn confirm_delete_wears_the_question_icon_and_a_notice_the_warning_icon() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, _sent) = with_vpns(&["/conn/a"]);
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        let (warning, question) = (Canvas::new(32, 32), Canvas::new(16, 16));
        app.warn_icon = Some(warning.clone());
        app.question_icon = Some(question.clone());
        app.ask_delete("/conn/a");
        app.tell("Import", "unreadable");
        let icon = |app: &NetApp| app.notices.up().and_then(|(b, _)| b.fields.icon.clone());
        assert_eq!(icon(&app), Some(question));
        let (_, win) = shown(&app).unwrap();
        app.event(win, Event::CloseRequest, &mut ctx);
        assert_eq!(shown(&app).unwrap().0, "unreadable");
        assert_eq!(icon(&app), Some(warning));
    }

    #[test]
    fn yes_on_confirm_delete_deletes_the_vpn_it_was_asked_about_with_a_notice_queued_behind() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (mut app, sent) = with_vpns(&["/conn/a", "/conn/b"]);
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.ask_delete("/conn/a");
        app.tell("Import", "unreadable");
        let (_, win) = shown(&app).unwrap();
        app.event(win, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(nm::Cmd::DeleteVpn("/conn/a".into())));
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
        assert_eq!(
            ca_of(&app),
            None,
            "the sheet that replaced it keeps its field"
        );

        let sheet = app.vpn_opened;
        app.open_browse(Browse::Ovpn { field: "ca", sheet }, u);
        assert_eq!(app.parent(IMPORT), Some(VPN), "Browse covers its sheet");
        app.picked(Some("/certs/b.crt".into()));
        assert_eq!(ca_of(&app), Some("/certs/b.crt".into()));
    }

    /// NetworkManager's answer to Properties on OpenVPN connection `conn`, read by a wake.
    fn loaded(app: &mut NetApp, tx: &std::sync::mpsc::Sender<nm::NmMsg>, conn: &str) -> Reply {
        let edit = nm::VpnEdit::Plugin {
            conn_path: conn.into(),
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
        app.snapshot.vpns.push(nm::Vpn {
            iface: "wg0".into(),
            ..nm::Vpn::default()
        });
        let import = |app: &mut NetApp, file| {
            app.import_file(file);
            let start = std::time::Instant::now();
            while app.importing.is_some() && start.elapsed() < std::time::Duration::from_secs(10) {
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
    fn a_rename_networkmanager_refuses_is_told_in_a_box_over_the_folder() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            nm_rx: Some(rx),
            ..NetApp::default()
        };
        tx.send(nm::NmMsg::RenameRefused {
            device: "/dev/1".into(),
            why: "Insufficient privileges.".into(),
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT));
        let (text, _) = shown(&app).expect("a box is up");
        assert_eq!(text, "Insufficient privileges.");
        let (b, _) = app.notices.up().unwrap();
        assert_eq!(b.title, "Could not rename Network Connections");
    }

    #[test]
    fn a_vpn_saved_with_its_secret_in_the_profile_says_so_in_a_box_named_for_it() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            nm_rx: Some(rx),
            ..NetApp::default()
        };
        tx.send(nm::NmMsg::VpnSaved {
            sheet: 1,
            name: "Office".into(),
            why: None,
            note: Some("In the keyfile.".into()),
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT));
        let (text, _) = shown(&app).expect("a box is up");
        assert_eq!(text, "In the keyfile.");
        let (b, _) = app.notices.up().unwrap();
        assert_eq!(b.title, "Office");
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
            let mut app = NetApp {
                nm: Some(nm),
                nm_rx: Some(rx),
                ..NetApp::default()
            };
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
        let mut app = NetApp {
            nm_rx: Some(rx),
            ..NetApp::default()
        };
        let title = |app: &NetApp| app.vpn.as_ref().map(VpnWin::title);
        loaded(&mut app, &tx, "/conn/office");
        assert_eq!(loaded(&mut app, &tx, "/conn/lab").raise, None);
        assert_eq!(title(&app).as_deref(), Some("lab Properties"));

        app.event(VPN, ctrl_v(), &mut ctx);
        app.event(VPN, Event::Pasted("2".into()), &mut ctx);
        let edited = title(&app);
        assert_ne!(
            edited.as_deref(),
            Some("lab Properties"),
            "the name took the paste"
        );
        let r = loaded(&mut app, &tx, "/conn/office");
        assert_eq!(r.raise, Some(VPN), "the edited sheet comes forward");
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
        let remember =
            |form: &reprisekit::controls::form::Form| match &form.item("remember").unwrap().control
            {
                reprisekit::controls::form::Control::Check {
                    checked, enabled, ..
                } => (*checked, *enabled),
                other => panic!("remember is {other:?}"),
            };
        // (mine, remembered by the profile, Remember checked, Remember live)
        for (mine, remembered, checked, live) in [
            (false, true, true, false),
            (false, false, false, false),
            (true, false, true, true),
        ] {
            let mut snapshot = radios(&["/dev/1"]);
            snapshot.devices[0].wifi = Some(nm::Wifi {
                saved: saved_lab(nm::SavedProfile {
                    mine,
                    remembered,
                    ..nm::SavedProfile::default()
                }),
                ..nm::Wifi::default()
            });
            let mut app = NetApp {
                snapshot,
                netagent: Some(true),
                ..NetApp::default()
            };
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
        let saved = nm::Saved {
            has_key: true,
            manual: false,
            profiles: vec![profile],
        };
        std::collections::HashMap::from([("Lab".into(), saved)])
    }

    /// An 802.1X profile, not the user's alone, whose password the agent asks for.
    fn asked_password() -> nm::SavedProfile {
        nm::SavedProfile {
            key_mgmt: "wpa-eap".into(),
            agent_login: nm::AgentLogin {
                password: true,
                key_password: false,
            },
            remembered: true,
            ..nm::SavedProfile::default()
        }
    }

    /// Whether the login's field `id` takes input.
    fn live(app: &NetApp, id: &str) -> bool {
        match &app.eap.as_ref().unwrap().form.item(id).unwrap().control {
            form::Control::Edit { enabled, .. } => *enabled,
            other => panic!("{id} is {other:?}"),
        }
    }

    #[test]
    fn a_login_greys_the_password_only_while_the_agent_runs_and_keeps_it() {
        let ctx = test_ctx(folder::CLIENT);
        let mut snapshot = radios(&["/dev/1"]);
        snapshot.devices[0].wifi = Some(nm::Wifi {
            saved: saved_lab(asked_password()),
            ..nm::Wifi::default()
        });
        for (runs, greyed) in [(true, true), (false, false)] {
            let mut app = NetApp {
                snapshot: snapshot.clone(),
                netagent: Some(runs),
                ..NetApp::default()
            };
            app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
            app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
            assert_eq!(!live(&app, "password"), greyed, "the agent runs: {runs}");
            assert!(live(&app, "user"));
        }
        let mut app = NetApp {
            snapshot: snapshot.clone(),
            netagent: Some(true),
            ..NetApp::default()
        };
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
        assert!(
            matches!(
                d.form.item("remember").unwrap().control,
                form::Control::Check { enabled: false, .. }
            ),
            "a kept row's profile is not the user's alone"
        );
        assert!(!live(&app, "password"));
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
                    path: "/settings/3".into(),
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
        let mut app = NetApp {
            nm: Some(nm),
            nm_rx: Some(rx),
            snapshot,
            ..NetApp::default()
        };
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        assert_eq!(
            sent.try_recv(),
            Ok(nm::Cmd::Scan("/dev/1".into())),
            "the chooser asks for a scan as it opens"
        );
        app.chooser_outcome(chooser::Outcome::Properties("k6ap".into()));
        let child = app.children().into_iter().find(|c| c.id == PROPS);
        assert_eq!(child.map(|c| c.title).as_deref(), Some("k6ap Properties"));
        assert_eq!(app.parent(PROPS), Some(CHOOSER));
        app.event(PROPS, enter(), &mut ctx);
        assert!(
            app.props.is_none(),
            "OK with nothing changed closes at once"
        );
        app.chooser_outcome(chooser::Outcome::Properties("k6ap".into()));
        let p = app.props.as_mut().unwrap();
        for id in ["key", "confirm"] {
            p.form.focus_id(id);
            for ch in "hunter22".chars() {
                let ev = p.form.key(reprisekit::controls::form::Key::Char(ch));
                p.event(ev);
            }
        }
        app.event(PROPS, enter(), &mut ctx);
        let save = || nm::Cmd::SaveWifi {
            device: "/dev/1".into(),
            conn_path: "/settings/3".into(),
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
            conn_path: "/settings/3".into(),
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
            conn_path: "/settings/3".into(),
            why: None,
            note: Some("In the keyfile.".into()),
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.props.is_none(), "saved closes the sheet");
        let (text, win) = shown(&app).expect("where the key went is told");
        assert_eq!(text, "In the keyfile.");
        assert_eq!(app.parent(win), Some(CHOOSER));
    }

    #[test]
    fn a_save_answered_after_its_sheet_closed_leaves_the_reopened_sheet_alone() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let mut snapshot = radios(&["/dev/1"]);
        let ap = |ssid: &str, path: &str| nm::AccessPoint {
            path: format!("/ap/{ssid}"),
            ssid: ssid.into(),
            security: nm::Security::Psk,
            known: true,
            profiles: vec![nm::SavedProfile {
                path: path.into(),
                id: ssid.into(),
                key_mgmt: "wpa-psk".into(),
                remembered: true,
                autoconnect: true,
                ..nm::SavedProfile::default()
            }],
            ..nm::AccessPoint::default()
        };
        snapshot.devices[0].wifi = Some(nm::Wifi {
            aps: vec![ap("home", "/settings/1"), ap("cafe", "/settings/2")],
            ..nm::Wifi::default()
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            nm: Some(nm),
            nm_rx: Some(rx),
            snapshot,
            ..NetApp::default()
        };
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        app.chooser_outcome(chooser::Outcome::Properties("home".into()));
        let p = app.props.as_mut().unwrap();
        p.form.focus_id("auto");
        let ev = p.form.key(reprisekit::controls::form::Key::Space);
        p.event(ev);
        app.event(PROPS, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_ok(), "the unchecked box is saved");
        app.event(PROPS, Event::CloseRequest, &mut ctx);
        let reply = |conn_path: &str, why: Option<&str>| nm::NmMsg::WifiSaved {
            conn_path: conn_path.into(),
            why: why.map(str::to_string),
            note: None,
        };
        for path in ["/settings/1", "/settings/2"] {
            let ssid = if path.ends_with('1') { "home" } else { "cafe" };
            app.chooser_outcome(chooser::Outcome::Properties(ssid.into()));
            tx.send(reply("/settings/1", None)).unwrap();
            tx.send(reply("/settings/1", Some("Not authorized.")))
                .unwrap();
            app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            assert_eq!(
                app.props.as_ref().map(|p| p.conn_path.as_str()),
                Some(path),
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
                path: "/settings/1".into(),
                id: "Wired connection 1".into(),
                transient: false,
                ip4: Some(nm::ProfileIp4::default()),
                generated: false,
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
            wifi: Some(nm::Wifi {
                active_ssid: Some("Home".into()),
                ..Default::default()
            }),
            profile: None,
            active_wifi: Some(nm::Profile {
                path: "/settings/4".into(),
                id: "Home".into(),
                ip4: Some(nm::ProfileIp4::default()),
                ..Default::default()
            }),
            ..wired_on_dhcp()
        };
        let mut app = NetApp {
            nm: Some(nm),
            snapshot: nm::Snapshot {
                devices: vec![radio],
                ..Default::default()
            },
            ..NetApp::default()
        };
        app.open_status("/dev/2");
        app.status_outcome(status::Outcome::Properties);
        let Some(StatusBox::Ip4(p)) = app.status_box.as_mut() else {
            panic!("the TCP/IP sheet");
        };
        p.form.focus_id("manual_dns");
        let ev = p.form.key(reprisekit::controls::form::Key::Space);
        p.event(ev);
        p.form.focus_id("dns1");
        for ch in "9.9.9.9".chars() {
            let ev = p.form.key(reprisekit::controls::form::Key::Char(ch));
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
            Ok(nm::Cmd::SaveIp4 {
                device: "/dev/2".into(),
                conn_path: "/settings/4".into(),
                ip4: want,
            })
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
            snapshot: nm::Snapshot {
                devices: vec![wired_on_dhcp()],
                ..Default::default()
            },
            ..NetApp::default()
        };
        app.open_status("/dev/1");
        app.status_outcome(status::Outcome::Details);
        let child = app.children().into_iter().find(|c| c.id == STATUS_BOX);
        assert_eq!(
            child.map(|c| (c.title, c.modal)),
            Some(("Network Connection Details".into(), true))
        );
        assert_eq!(app.parent(STATUS_BOX), Some(STATUS));
        app.event(STATUS_BOX, enter(), &mut ctx);
        assert!(app.status_box.is_none(), "Enter closes Details");

        app.status_outcome(status::Outcome::Properties);
        let child = app.children().into_iter().find(|c| c.id == STATUS_BOX);
        assert_eq!(
            child.map(|c| c.title).as_deref(),
            Some("Internet Protocol (TCP/IP) Properties")
        );
        app.event(STATUS_BOX, enter(), &mut ctx);
        assert!(app.status_box.is_none(), "OK with nothing changed closes");
        assert!(next_cmd(&sent).is_err(), "and saves nothing");

        app.status_outcome(status::Outcome::Properties);
        let Some(StatusBox::Ip4(p)) = app.status_box.as_mut() else {
            panic!("the TCP/IP sheet");
        };
        p.form.focus_id("manual_dns");
        let ev = p.form.key(reprisekit::controls::form::Key::Space);
        p.event(ev);
        p.form.focus_id("dns1");
        for ch in "9.9.9.9".chars() {
            let ev = p.form.key(reprisekit::controls::form::Key::Char(ch));
            p.event(ev);
        }
        app.event(STATUS_BOX, enter(), &mut ctx);
        let save = || nm::Cmd::SaveIp4 {
            device: "/dev/1".into(),
            conn_path: "/settings/1".into(),
            ip4: nm::ProfileIp4 {
                dns: vec!["9.9.9.9".into()],
                own_dns: true,
                ..nm::ProfileIp4::default()
            },
        };
        assert_eq!(next_cmd(&sent), Ok(save()));
        assert!(
            app.status_box.is_some(),
            "the sheet waits for NetworkManager"
        );
        typed_in(&mut app, &mut ctx, STATUS_BOX, "9");
        assert!(app.drop_form(STATUS_BOX).is_none());
        tx.send(nm::NmMsg::Ip4Saved {
            conn_path: "/settings/1".into(),
            why: Some("Not allowed.".into()),
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.status_box.is_some(), "a refusal keeps what was typed");
        let boxes = app
            .children()
            .into_iter()
            .filter(|c| app.notices.owns(c.id));
        assert_eq!(boxes.count(), 1, "under a box saying why");
        app.event(STATUS_BOX, enter(), &mut ctx);
        assert_eq!(next_cmd(&sent), Ok(save()), "typed while it waited: gone");
        tx.send(nm::NmMsg::Ip4Saved {
            conn_path: "/settings/1".into(),
            why: None,
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert!(app.status_box.is_none(), "saved closes the sheet");
        app.status_outcome(status::Outcome::Close);
        assert!(app.status.is_none());
    }

    #[test]
    fn closing_the_status_sheet_closes_its_box() {
        let mut app = NetApp {
            snapshot: nm::Snapshot {
                devices: vec![wired_on_dhcp()],
                ..Default::default()
            },
            ..NetApp::default()
        };
        app.open_status("/dev/1");
        app.status_outcome(status::Outcome::Properties);
        assert!(app.status_box.is_some());
        app.status_outcome(status::Outcome::Close);
        assert!(app.status_box.is_none());
    }

    #[test]
    fn the_status_boxes_are_pinned_in_every_interface_at_1_and_2() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let d = wired_on_dhcp();
        let boxes = [
            ("details", StatusBox::Details(details::Details::new(&d))),
            (
                "tcp/ip",
                StatusBox::Ip4(ipprops::IpProps::new(
                    "/dev/1",
                    "/settings/1",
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
            let mut app = NetApp {
                status_box: Some(b),
                ..NetApp::default()
            };
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                let theme = reprisekit::interfaces::theme_for(i);
                let mut ctx = test_ctx(size);
                ctx.text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig {
                    family: vec!["Tahoma".into()],
                    ..theme.fonts.clone()
                })
                .into();
                ctx.theme = theme;
                for d in [1, 2] {
                    let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                    ctx.at_scale(d, |ctx| app.draw(STATUS_BOX, &mut c, ctx));
                    got.push((
                        format!("{name} {} @{d}", i.as_str()),
                        reprisekit::pins::fnv(&c),
                    ));
                }
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/statusbox.txt");
        reprisekit::pins::check_file(&pins, &got);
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
            (
                "status-details.png",
                StatusBox::Details(details::Details::new(&d)),
            ),
            (
                "status-tcpip.png",
                StatusBox::Ip4(ipprops::IpProps::new("/dev/1", "/settings/1", &ip4)),
            ),
        ] {
            let size = b.client();
            let mut app = NetApp {
                status_box: Some(b),
                ..NetApp::default()
            };
            let ctx = test_ctx(size);
            let mut c = Canvas::new(size.0 as u32, size.1 as u32);
            app.draw(STATUS_BOX, &mut c, &ctx);
            reprisekit::raster::write_preview(&c, name);
        }
    }

    #[test]
    fn the_properties_sheet_is_pinned_in_every_interface_at_1_and_2() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let row = chooser::NetRow {
            ap: "/ap/1".into(),
            ssid: "Home".into(),
            strength: 70,
            security: nm::Security::Psk,
            known: true,
            keyless: false,
            manual: false,
            profiles: vec![nm::SavedProfile {
                id: "Home".into(),
                autoconnect: true,
                key_mgmt: "wpa-psk".into(),
                remembered: true,
                mine: true,
                ..nm::SavedProfile::default()
            }],
            active: false,
            tag: String::new(),
        };
        let mut app = NetApp {
            props: wifiprops::WifiProps::new("/dev/1", &row),
            ..NetApp::default()
        };
        let size = app.props.as_ref().unwrap().client;
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::interfaces::theme_for(i);
            let mut ctx = test_ctx(size);
            ctx.text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig {
                family: vec!["Tahoma".into()],
                ..theme.fonts.clone()
            })
            .into();
            ctx.theme = theme;
            for d in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                ctx.at_scale(d, |ctx| app.draw(PROPS, &mut c, ctx));
                got.push((format!("{} @{d}", i.as_str()), reprisekit::pins::fnv(&c)));
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/wifiprops.txt");
        reprisekit::pins::check_file(&pins, &got);
    }

    fn kept_keys() -> Vec<nm::KeptKey> {
        let key = |uuid: &str, name: Option<&str>, kind| nm::KeptKey {
            uuid: uuid.into(),
            name: name.map(Into::into),
            kind,
            shared: false,
            what: nm::KeptWhat::Key,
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
        let mut app = NetApp {
            nm: Some(nm),
            nm_rx: Some(rx),
            ..NetApp::default()
        };
        let r = app.folder_outcome(folder::Outcome::SavedKeys, &ctx);
        assert_eq!(r.raise, None, "a new window maps itself");
        assert_eq!(sent.try_recv(), Ok(nm::Cmd::LoadKeys));
        let child = app.children().into_iter().find(|c| c.id == KEYS);
        assert_eq!(
            child.map(|c| c.title).as_deref(),
            Some("Saved Network Keys")
        );
        let r = app.folder_outcome(folder::Outcome::SavedKeys, &ctx);
        assert_eq!(r.raise, Some(KEYS), "an open one comes forward");
        assert!(sent.try_recv().is_err(), "without reading again");

        tx.send(nm::NmMsg::Keys {
            list: Ok(nm::KeptList {
                keys: kept_keys(),
                partly_locked: false,
            }),
            why: None,
        })
        .unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        let d = app.keys.as_mut().unwrap();
        let Some(form::Control::ListBox { list, .. }) =
            d.form.item_mut("keys").map(|i| &mut i.control)
        else {
            panic!("the list");
        };
        assert_eq!(list.items, ["Home", "Office", "Removed connection"]);
        list.selected = Some(1);
        d.form.focus_id("keys");
        let ev = d.form.key(form::Key::Down);
        d.event(ev);
        d.form.focus_id("remove");
        app.event(KEYS, enter(), &mut ctx);
        assert!(sent.try_recv().is_err(), "Remove asks first");
        let (text, win) = shown(&app).unwrap();
        assert_eq!(
            text,
            "Remove the saved key of a connection that no longer exists?"
        );
        assert_eq!(app.parent(win), Some(KEYS));
        let b = app.notices.up_mut().unwrap();
        b.consent_focused(std::time::Instant::now() - form::CONSENT_ARM);
        let key = |alt| {
            Event::Key(KeyInput {
                sym: 'y' as u32,
                utf8: Some("y".into()),
                mods: repriseapp::Mods {
                    alt,
                    ..Default::default()
                },
                edit: Some(reprisekit::textedit::EditKey::Insert("y".into())),
            })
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
        use reprisekit::interface::Interface;
        let mut app = NetApp {
            keys: Some(savedkeys::SavedKeys::new()),
            ..NetApp::default()
        };
        let mut got = Vec::new();
        for (state, list) in [
            (
                "listed",
                Ok(nm::KeptList {
                    keys: kept_keys(),
                    partly_locked: false,
                }),
            ),
            ("locked", Err(nm::KeysWhy::Locked)),
        ] {
            let d = app.keys.as_mut().unwrap();
            d.show(list, None);
            if let Some(form::Control::ListBox { list, .. }) =
                d.form.item_mut("keys").map(|i| &mut i.control)
            {
                list.selected = (!list.items.is_empty()).then_some(0);
            }
            d.event(form::Event::Changed("keys"));
            let size = d.client;
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                let theme = reprisekit::interfaces::theme_for(i);
                let mut ctx = test_ctx(size);
                ctx.text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig {
                    family: vec!["Tahoma".into()],
                    ..theme.fonts.clone()
                })
                .into();
                ctx.theme = theme;
                for s in [1, 2] {
                    let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, s);
                    ctx.at_scale(s, |ctx| app.draw(KEYS, &mut c, ctx));
                    let name = format!("{state} {} @{s}", i.as_str());
                    got.push((name, reprisekit::pins::fnv(&c)));
                }
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/savedkeys.txt");
        reprisekit::pins::check_file(&pins, &got);
    }

    #[test]
    fn forget_asks_over_the_chooser_and_only_yes_forgets() {
        let mut ctx = test_ctx(folder::CLIENT);
        let (nm, sent) = nm::NmHandle::channel();
        let mut snapshot = radios(&["/dev/1"]);
        snapshot.devices[0].wifi = Some(nm::Wifi {
            aps: vec![nm::AccessPoint {
                path: "/ap/1".into(),
                ssid: "k6ap".into(),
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
        let mut app = NetApp {
            nm: Some(nm),
            snapshot,
            warn_icon: Some(Canvas::new(32, 32)),
            ..NetApp::default()
        };
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        let forget = || chooser::Outcome::Forget("k6ap".into());
        app.chooser_outcome(forget());
        let (text, win) = shown(&app).expect("Forget asks first");
        assert_eq!(
            text,
            "Forget k6ap (k6-ask)? Its saved key and settings are deleted."
        );
        let icon = app.notices.up().and_then(|(b, _)| b.fields.icon.as_ref());
        assert!(icon.is_some(), "the Forget box wears the warning icon");
        assert_eq!(app.parent(win), Some(CHOOSER));
        app.event(win, enter(), &mut ctx);
        assert!(next_cmd(&sent).is_err(), "Enter answers No");
        let row = &mut app.chooser.as_mut().unwrap().rows[0];
        row.security = nm::Security::Enterprise;
        app.chooser_outcome(forget());
        assert_eq!(
            shown(&app).unwrap().0,
            "Forget k6ap (k6-ask)? Its saved password and settings are deleted.",
            "an 802.1X network signs in with a password"
        );
        let win = shown(&app).unwrap().1;
        app.event(win, enter(), &mut ctx);
        let row = &mut app.chooser.as_mut().unwrap().rows[0];
        row.security = nm::Security::Psk;
        row.profiles[0].shared = true;
        row.profiles.push(nm::SavedProfile::default());
        app.chooser_outcome(forget());
        let (text, win) = shown(&app).unwrap();
        assert_eq!(
            text,
            "Forget k6ap? Its 2 saved profiles, with their keys and settings, are deleted for every \
             user of this computer."
        );
        let yes = Event::Key(KeyInput {
            sym: 'y' as u32,
            utf8: Some("y".into()),
            mods: repriseapp::Mods::default(),
            edit: Some(reprisekit::textedit::EditKey::Insert("y".into())),
        });
        app.event(win, yes, &mut ctx);
        assert_eq!(
            next_cmd(&sent),
            Ok(nm::Cmd::Forget {
                device: "/dev/1".into(),
                ssid: "k6ap".into()
            })
        );
    }

    #[test]
    fn a_box_raised_from_the_chooser_covers_it_and_leaves_with_it() {
        let mut ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp {
            snapshot: radios(&["/dev/1"]),
            ..NetApp::default()
        };
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        let connect = |security| chooser::Outcome::Connect {
            ap: "/ap/1".into(),
            ssid: "Lab".into(),
            security,
            needs_key: true,
        };
        app.chooser_outcome(connect(nm::Security::Psk));
        assert_eq!(
            app.parent(KEY),
            Some(CHOOSER),
            "the key prompt covers the chooser"
        );
        app.event(KEY, Event::CloseRequest, &mut ctx);
        app.chooser_outcome(connect(nm::Security::Enterprise));
        assert_eq!(
            app.parent(EAP),
            Some(CHOOSER),
            "the login dialog covers the chooser"
        );
        app.open_browse(Browse::Eap("ca"), ctx.theme.text);
        assert_eq!(
            app.parent(IMPORT),
            Some(EAP),
            "Browse covers the login dialog"
        );

        app.event(CHOOSER, Event::CloseRequest, &mut ctx);
        assert!(app.eap.is_none(), "the login dialog left with the chooser");
        assert!(app.import.is_none(), "Browse left with the login dialog");
    }

    fn with_radios(paths: &[&str]) -> (NetApp, async_channel::Receiver<nm::Cmd>) {
        let (nm, sent) = nm::NmHandle::channel();
        let app = NetApp {
            nm: Some(nm),
            snapshot: radios(paths),
            ..NetApp::default()
        };
        (app, sent)
    }

    fn needs_key(ap: &str, security: nm::Security) -> chooser::Outcome {
        chooser::Outcome::Connect {
            ap: ap.into(),
            ssid: "Lab".into(),
            security,
            needs_key: true,
        }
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
            let k = KeyInput {
                sym: c as u32,
                utf8: Some(c.into()),
                mods: Default::default(),
                edit: Some(reprisekit::textedit::EditKey::Insert(c.into())),
            };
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
        assert_eq!(
            d.form.edit_text("password"),
            "",
            "no password lands during the wait"
        );
        login_ready(&mut app);
        let d = app.eap.as_mut().unwrap();
        d.form.set_check("no_ca", true);
        d.event(form::Event::Changed("no_ca"));
        focus(&mut app, "user");
        typed_in(&mut app, &mut ctx, EAP, "alice");
        focus(&mut app, "password");
        typed_in(&mut app, &mut ctx, EAP, "ter22");
        to(&mut app, &mut ctx, EAP, enter());
        assert!(sent.try_recv().is_err(), "nothing dialled");
        let d = app.eap.as_ref().unwrap();
        assert_eq!(d.form.edit_text("password"), "");
        assert_eq!(
            d.form.edit_text("user"),
            "alice",
            "only the secrets are cleared"
        );
        let status = match d.form.item("status").map(|i| &i.control) {
            Some(reprisekit::controls::form::Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        };
        assert_eq!(status, [tr!("eap-retype")]);

        typed_in(&mut app, &mut ctx, EAP, "hunter22");
        to(&mut app, &mut ctx, EAP, enter());
        assert!(
            matches!(
                sent.try_recv(),
                Ok(nm::Cmd::Connect {
                    key: Some(nm::Key::Enterprise(_)),
                    ..
                })
            ),
            "the retyped login dials"
        );
    }

    /// Still waiting, and after an Enter that followed dropped keys.
    #[test]
    fn the_armed_login_pins_its_pixels_in_every_look() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for retyped in [false, true] {
                let theme = reprisekit::interfaces::theme_for(i);
                let mut ctx = test_ctx(keydlg::eap::CLIENT);
                ctx.text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig {
                    family: vec!["Tahoma".into()],
                    ..theme.fonts.clone()
                })
                .into();
                ctx.theme = theme;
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
                for d in [1, 2] {
                    let size = keydlg::eap::CLIENT;
                    let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                    ctx.at_scale(d, |ctx| app.draw(EAP, &mut c, ctx));
                    let key = format!("{} {state} @{d}", i.as_str());
                    got.push((key, reprisekit::pins::fnv(&c)));
                }
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/eapdlg.txt");
        reprisekit::pins::check_file(&pins, &got);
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
        assert!(sent.try_recv().is_err(), "nothing dialled");
        let k = app.key.as_ref().unwrap();
        assert_eq!(k.form.edit_text("key"), "");
        let status = match k.form.item("status").map(|i| &i.control) {
            Some(reprisekit::controls::form::Control::Lines(l)) => l.clone(),
            _ => panic!("the status is lines"),
        };
        assert_eq!(status, [tr!("key-retype")]);

        type_key(&mut app, &mut ctx, "hunter22");
        to_key(&mut app, &mut ctx, enter());
        assert_eq!(sent.try_recv(), Ok(psk_dial("/dev/1", "/ap/1", "hunter22")));
    }

    #[test]
    fn the_key_prompt_pins_its_pixels_in_every_look() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for state in ["waiting", "retyped", "short", "hidden"] {
                let theme = reprisekit::interfaces::theme_for(i);
                let mut ctx = test_ctx(keydlg::CLIENT);
                ctx.text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig {
                    family: vec!["Tahoma".into()],
                    ..theme.fonts.clone()
                })
                .into();
                ctx.theme = theme;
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
                for d in [1, 2] {
                    let size = app.key.as_ref().unwrap().client();
                    let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                    ctx.at_scale(d, |ctx| app.draw(KEY, &mut c, ctx));
                    let key = format!("{} {state} @{d}", i.as_str());
                    got.push((key, reprisekit::pins::fnv(&c)));
                }
            }
        }
        let pins = reprisekit::crate_dir!().join("tests/pins/keydlg.txt");
        reprisekit::pins::check_file(&pins, &got);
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
        assert!(app.key.is_none(), "the key prompt left with radio 1");
        assert!(next_cmd(&sent).is_err(), "nothing dialled");

        view(&mut app, "/dev/1");
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
        app.open_browse(Browse::Eap("ca"), ctx.theme.text);
        view(&mut app, "/dev/2");
        assert!(app.eap.is_none(), "the login dialog left with radio 1");
        assert!(app.import.is_none(), "Browse left with the login dialog");
        assert!(next_cmd(&sent).is_err(), "nothing dialled");

        app.chooser_outcome(needs_key("/ap/2", nm::Security::Psk));
        type_key(&mut app, &mut ctx, "radio2key");
        app.event(KEY, enter(), &mut ctx);
        assert_eq!(
            next_cmd(&sent),
            Ok(psk_dial("/dev/2", "/ap/2", "radio2key"))
        );
    }

    #[test]
    fn a_radios_chooser_is_titled_after_its_connection() {
        let ctx = test_ctx(folder::CLIENT);
        let mut snapshot = radios(&["/dev/1", "/dev/2"]);
        let kinds: Vec<_> = snapshot.devices.iter().map(|d| d.kind).collect();
        for (d, name) in snapshot.devices.iter_mut().zip(nm::shell_names(&kinds)) {
            d.shell_name = name;
        }
        let mut app = NetApp {
            snapshot,
            ..NetApp::default()
        };
        let title = |app: &NetApp| {
            app.children()
                .into_iter()
                .find(|c| c.id == CHOOSER)
                .map(|c| c.title)
        };
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/2".into()), &ctx);
        assert_eq!(
            title(&app).as_deref(),
            Some("Wireless Network Connection 2")
        );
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
        let typed = app
            .key
            .as_ref()
            .map(|k| k.form.edit_text("key").to_string());
        assert_eq!(
            typed.as_deref(),
            Some("hunter22"),
            "the prompt stays with its key"
        );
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

    fn scanned(app: &mut NetApp, s: nm::Snapshot) {
        let (tx, rx) = std::sync::mpsc::channel();
        app.nm_rx = Some(rx);
        tx.send(nm::NmMsg::Snapshot(s)).unwrap();
        app.event(repriseapp::MAIN, Event::Wake, &mut test_ctx(folder::CLIENT));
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
        assert!(next_cmd(&sent).is_err(), "nothing dialled");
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

        scanned(&mut app, nm::Snapshot::default());
        assert!(app.eap.is_none(), "the login dialog left with its radio");
        assert!(app.import.is_none(), "Browse left with the login dialog");
        assert!(next_cmd(&sent).is_err(), "nothing dialled");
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
        let kept = rows.iter().find(|r| r.ssid == "Lab".into()).unwrap();
        assert_eq!(kept.ap, "/");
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
        let mut app = NetApp {
            nm_rx: Some(rx),
            ..NetApp::default()
        };
        loaded(&mut app, &tx, "/conn/a");
        app.tell_from_sheet("a Properties", "The gateway is missing.");
        let sheet = app.vpn_opened;
        app.open_browse(Browse::Ovpn { field: "ca", sheet }, Theme::default().text);
        loaded(&mut app, &tx, "/conn/b");
        assert!(app.notices.is_empty(), "the notice left with a's sheet");
        assert!(app.import.is_none(), "Browse left with a's sheet");
    }

    #[test]
    fn a_dialog_window_opens_at_the_text_size_of_the_last_event() {
        let mut ctx = test_ctx(folder::CLIENT);
        ctx.text_size = 150;
        let mut app = NetApp::default();
        app.open_hotspot("/dev/1");
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        let child = app
            .children()
            .into_iter()
            .find(|c| c.id == HOTSPOT)
            .unwrap();
        let u = reprisekit::theme::TextUnits::new(17, 11);
        assert_eq!(child.size, u.size(hotspot::CLIENT));
        assert_eq!(child.size, (556, 331));
    }

    #[test]
    fn create_hotspot_on_a_joined_radio_warns_in_a_taller_window() {
        let size = |app: &NetApp| {
            let child = app.children().into_iter().find(|c| c.id == HOTSPOT);
            child.unwrap().size
        };
        let mut bare = NetApp::default();
        bare.open_hotspot("/dev/1");
        let mut app = NetApp::default();
        app.snapshot.devices.push(nm::Device {
            path: "/dev/1".into(),
            kind: nm::Kind::Wifi,
            wifi: Some(nm::Wifi {
                active_ssid: Some("Home".into()),
                ..nm::Wifi::default()
            }),
            ..nm::Device::default()
        });
        app.open_hotspot("/dev/1");
        let warned = app.hotspot.as_ref().unwrap().form.item("warning");
        assert!(warned.is_some(), "the dialog says it leaves Home");
        assert!(
            bare.hotspot
                .as_ref()
                .unwrap()
                .form
                .item("warning")
                .is_none()
        );
        assert!(size(&app).1 > size(&bare).1);
    }

    /// With the client the dialog asks for.
    fn login_at(look: reprisekit::interface::Interface, text: u32) -> (NetApp, Ctx, (i32, i32)) {
        let mut ctx = test_ctx(folder::CLIENT);
        ctx.theme = reprisekit::interfaces::theme_for(look).with_text_size(text);
        ctx.text_size = text;
        let mut app = NetApp {
            snapshot: radios(&["/dev/1"]),
            ..NetApp::default()
        };
        app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/1".into()), &ctx);
        app.chooser_outcome(chooser::Outcome::Connect {
            ap: "/ap/1".into(),
            ssid: "Lab".into(),
            security: nm::Security::Enterprise,
            needs_key: true,
        });
        let asked = (app.children().into_iter())
            .find(|c| c.id == EAP)
            .expect("the login dialog")
            .size;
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
        assert!(
            asked.1 > room.1,
            "{look:?}: {asked:?} is taller than {room:?}"
        );
        ctx.size = (asked.0, room.1);
        app.event(EAP, Event::Resized, &mut ctx);
        (app, ctx, room)
    }

    #[test]
    fn the_login_dialog_held_short_keeps_connect_and_cancel_inside() {
        use reprisekit::access::accesskit::Role;
        use reprisekit::interface::Interface;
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
        use reprisekit::interface::Interface;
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
        use reprisekit::interface::Interface;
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
                    reprisekit::controls::form::Control::Lines(vec![tr!("eap-retype")]),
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
        use reprisekit::interface::Interface;
        let status = |app: &NetApp| match &app
            .eap
            .as_ref()
            .unwrap()
            .form
            .item("status")
            .unwrap()
            .control
        {
            reprisekit::controls::form::Control::Lines(l) => l.clone(),
            _ => panic!("the status is lines"),
        };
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
            assert_eq!(status(&app), [tr!("eap-retype")], "{look:?}");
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
            ..Default::default()
        }
    }

    #[test]
    fn create_a_hotspot_picked_again_replaces_an_untouched_dialog_and_brings_a_typed_one_forward() {
        let mut ctx = test_ctx(folder::CLIENT);
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: false,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            snapshot: radios(&["/dev/1", "/dev/2"]),
            ..NetApp::default()
        };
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
        assert_eq!(dialog(&app).0, "/dev/2", "an untouched dialog is replaced");

        app.hotspot.as_mut().unwrap().form.focus_id("ssid");
        app.event(HOTSPOT, ctrl_v(), &mut ctx);
        app.event(HOTSPOT, Event::Pasted("Lab".into()), &mut ctx);
        let typed = dialog(&app);
        assert_ne!(typed.1, hotspot::default_ssid(), "the name took the paste");
        assert_eq!(create(&mut app, &ctx, "/dev/1"), Some(HOTSPOT));
        assert_eq!(dialog(&app), typed, "the typed dialog stays with its name");
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Hotspot))
            .unwrap();
        assert_eq!(app.wake().activate, Some((HOTSPOT, handoff)));
        assert_eq!(dialog(&app), typed, "and so from the tray");
    }

    #[test]
    fn status_and_the_chooser_picked_again_for_their_radio_come_forward_as_they_are() {
        let ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp {
            snapshot: radios(&["/dev/1", "/dev/2"]),
            ..NetApp::default()
        };
        let mut pick = |out| app.folder_outcome(out, &ctx).raise;
        assert_eq!(pick(folder::Outcome::OpenStatus("/dev/1".into())), None);
        assert_eq!(
            pick(folder::Outcome::OpenStatus("/dev/1".into())),
            Some(STATUS)
        );
        assert_eq!(pick(folder::Outcome::ViewWireless("/dev/1".into())), None);
        app.chooser.as_mut().unwrap().connecting = Some("Neighbour".into());
        let mut pick = |out| app.folder_outcome(out, &ctx).raise;
        assert_eq!(
            pick(folder::Outcome::ViewWireless("/dev/1".into())),
            Some(CHOOSER)
        );
        let connecting = app.chooser.as_ref().and_then(|c| c.connecting.clone());
        assert_eq!(connecting, Some("Neighbour".into()), "the chooser stays");
        app.folder_outcome(folder::Outcome::ViewWireless("/dev/2".into()), &ctx);
        let radio = app.chooser.as_ref().map(|c| c.device_path.clone());
        assert_eq!(
            radio.as_deref(),
            Some("/dev/2"),
            "another radio replaces it"
        );
    }

    #[test]
    fn a_status_sheet_moved_to_another_device_comes_forward() {
        let ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp {
            snapshot: radios(&["/dev/1", "/dev/2"]),
            ..NetApp::default()
        };
        let open = |device: &str| folder::Outcome::OpenStatus(device.into());
        assert_eq!(app.folder_outcome(open("/dev/1"), &ctx).raise, None);
        assert_eq!(app.folder_outcome(open("/dev/2"), &ctx).raise, Some(STATUS));
        let device = app.status.as_ref().map(|s| s.device_path.clone());
        assert_eq!(device.as_deref(), Some("/dev/2"));
    }

    #[test]
    fn a_chooser_moved_to_another_radio_comes_forward() {
        let ctx = test_ctx(folder::CLIENT);
        let mut app = NetApp {
            snapshot: radios(&["/dev/1", "/dev/2"]),
            ..NetApp::default()
        };
        let view = |radio: &str| folder::Outcome::ViewWireless(radio.into());
        assert_eq!(app.folder_outcome(view("/dev/1"), &ctx).raise, None);
        assert_eq!(
            app.folder_outcome(view("/dev/2"), &ctx).raise,
            Some(CHOOSER)
        );
    }

    #[test]
    fn the_window_opens_at_the_text_size_of_the_last_event() {
        let mut app = NetApp::default();
        assert_eq!(app.initial_size(), folder::CLIENT);
        let mut ctx = test_ctx(folder::CLIENT);
        ctx.text_size = 200;
        app.event(repriseapp::MAIN, Event::Wake, &mut ctx);
        assert_eq!(
            app.initial_size(),
            (2 * folder::CLIENT.0, 2 * folder::CLIENT.1)
        );
    }

    #[test]
    fn the_handoff_waits_for_the_wake_that_shows_the_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            hidden: true,
            ..NetApp::default()
        };
        assert_eq!(app.wake().activate, None);
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Folder))
            .unwrap();
        assert_eq!(app.wake().activate, Some((repriseapp::MAIN, handoff)));
    }

    #[test]
    fn a_raise_that_opens_status_hands_its_token_to_the_status_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: false,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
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
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Status))
            .unwrap();
        assert_eq!(app.wake().activate, Some((STATUS, handoff)));
    }

    #[test]
    fn a_raise_that_shows_nothing_drops_its_handoff() {
        let tray = reprisetray::TrayHandle::holding(reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: false,
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = NetApp {
            tray: Some(tray),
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
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::Repair))
            .unwrap();
        assert_eq!(app.wake().activate, None);
        assert_eq!(app.tray.as_ref().unwrap().take_handoff(), None);
    }

    #[test]
    fn every_control_in_every_window_has_a_name() {
        use reprisekit::interface::Interface;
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
            let children: Vec<WinId> = app.children().into_iter().map(|c| c.id).collect();
            for want in opened {
                assert!(children.contains(want), "{want:?} is open");
            }
            for win in std::iter::once(repriseapp::MAIN).chain(children) {
                let mut tree = Tree::window("Network Connections", ctx.size);
                app.access(win, &mut tree, &ctx);
                assert!(tree.pushed() > 1, "{win:?} pushes its controls");
                found.extend(tree.unnamed().into_iter().map(|n| format!("{win:?}: {n}")));
            }
        };
        check(
            &mut app,
            &mut found,
            &[CHOOSER, STATUS, HOTSPOT, KEYS, IMPORT],
        );
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Psk));
        check(&mut app, &mut found, &[KEY]);
        app.chooser_outcome(needs_key("/ap/1", nm::Security::Enterprise));
        check(&mut app, &mut found, &[EAP]);
        let saved = nm::SavedProfile {
            path: "/settings/Lab".into(),
            id: "Lab".into(),
            key_mgmt: "wpa-psk".into(),
            ..nm::SavedProfile::default()
        };
        let row = chooser::NetRow {
            ap: "/ap/1".into(),
            ssid: "Lab".into(),
            strength: 70,
            security: nm::Security::Psk,
            known: true,
            keyless: false,
            manual: false,
            profiles: vec![saved],
            active: false,
            tag: String::new(),
        };
        app.props = wifiprops::WifiProps::new("/dev/1", &row);
        check(&mut app, &mut found, &[PROPS]);
        app.snapshot.devices.push(nm::Device {
            path: "/dev/9".into(),
            ..wired_on_dhcp()
        });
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
            found.extend(
                tree.unnamed()
                    .into_iter()
                    .map(|n| format!("{i:?} folder: {n}")),
            );
        }
        let px = ctx.forms().fonts.size_px;
        let st = app.status.as_mut().expect("the status sheet");
        found.extend(
            st.sheet
                .unnamed(&ctx.text, px)
                .into_iter()
                .map(|n| format!("status {n}")),
        );
        let ovpn = ovpn::from_data("Office", &[]);
        for mut vpn in [
            VpnWin::WireGuard(vpnsheet::WgSheet::new(&wg::Config::default(), None)),
            VpnWin::OpenVpn(vpnsheet::OvpnSheet::new("/Settings/5", &ovpn)),
            VpnWin::Plugin(vpnsheet::PluginSheet::new(
                "/Settings/3",
                "Work",
                "vpnc",
                &[],
            )),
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
