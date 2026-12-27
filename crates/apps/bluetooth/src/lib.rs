//! One process: the tray icon, the Devices sheet and the boxes raised from them. `--tray`, which
//! the autostart entry passes, starts with the sheet hidden. While the icon is up, closing the
//! sheet hides it.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("bluetooth");

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

mod addwiz;
mod battery;
mod bz;
mod devices;
mod icons;
mod pairdlg;
mod passkey;
mod props;
mod receive;
mod tray;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use repriseapp::asks::{Answer, Asks};
use repriseapp::ctxmenu::{self, Menu, Popup};
use repriseapp::formscroll;
use repriseapp::keys::{dialog_input, dialog_key, sheet_dialog_input, sheet_input};
use repriseapp::oneshot::{self, MsgBox, NoticeBox};
use repriseapp::{
    App, BTN_LEFT, BTN_RIGHT, Caption, Child, Ctx, DropForm, Event, PointerInput, Poster, Reader,
    Reply, WinId,
};
use reprisebus::airplane::Mode;
use reprisebus::instance::Handoff;
use reprisefs::program::{Asked, Confirm, Question, RunButton};
use reprisefs::props::Opening;
use reprisekit::access::Tree;

use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::{editmenu, form, propsheet, wizard};
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;

const WIZARD: WinId = WinId::named("wizard");
const PROPS: WinId = WinId::named("props");
const PAIR: WinId = WinId::named("pair");
const RUN: WinId = WinId::named("run");

const OFFER: WinId = WinId::named("offer");

/// Pairing requests kept behind the open box; one past them is answered Canceled.
const PAIRS_WAITING: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Received {
    path: PathBuf,
    open: Opening,
    question: Question,
}

/// Each with the device's path.
enum Ask {
    Remove(String),
    /// Leave the changes in the open sheet for the Properties of this device?
    Properties(String),
}

/// A received file that did not open: the error box's title and text.
type Unopened = (String, String);

struct BtApp {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<Receiver<reprisetray::Raised>>,
    bz_rx: Option<Receiver<bz::BzMsg>>,
    bz: Option<bz::BzHandle>,
    snapshot: bz::Snapshot,
    devices: devices::Devices,
    wizard: Option<addwiz::AddWizard>,
    props: Option<props::PropsSheet>,
    pair: Option<pairdlg::PairDialog>,
    pair_queue: VecDeque<bz::AgentRequest>,
    asking: Asks<Ask>,
    menu: Option<Popup<devices::Outcome>>,
    error: NoticeBox,
    unopened: (Poster<Unopened>, Receiver<Unopened>),
    offer: Option<(bz::Offer, MsgBox)>,
    offer_queue: VecDeque<bz::Offer>,
    /// Received files by their balloon's tag, for its Open and Show in Folder.
    received: HashMap<u32, PathBuf>,
    /// Run or Cancel before a received file opens in the program that runs it.
    run: Asks<Received>,
    /// The Run picks waiting for their launch tokens, oldest first.
    running: VecDeque<Received>,
    next_tag: u32,
    icons: icons::Icons,
    /// Devices with an unfinished Connect not yet shown connected; no second Connect goes out.
    connecting: HashSet<String>,
    /// Devices disconnected since their last Connect; a Connect failing for one shows no box.
    disconnected: HashSet<String>,
    /// A device per SetAlias or SetTrusted not yet answered; its sheet waits on them.
    setting: Vec<String>,
    battery: battery::Warner,
    /// Dialog renderer, loaded in `start`: a worker's answer has no `Ctx` to measure with.
    text: Option<Rc<TextRenderer>>,
    /// The last event's [`Ctx::forms`], which dialogs are built and sized with.
    forms: Theme,
    hidden: bool,
}

impl BtApp {
    fn new(hidden: bool) -> BtApp {
        BtApp {
            tray: None,
            msgs: None,
            bz_rx: None,
            bz: None,
            snapshot: bz::Snapshot::default(),
            devices: devices::Devices::new(
                repriseconf::current().bluetooth.battery_warning,
                repriseconf::current().bluetooth.receive_files,
            ),
            wizard: None,
            props: None,
            pair: None,
            pair_queue: VecDeque::new(),
            asking: Asks::default(),
            menu: None,
            error: NoticeBox::default(),
            unopened: Poster::channel(repriseapp::waker()),
            offer: None,
            offer_queue: VecDeque::new(),
            received: HashMap::new(),
            run: Asks::new(RUN),
            running: VecDeque::new(),
            next_tag: 0,
            icons: icons::Icons::new(),
            connecting: HashSet::new(),
            disconnected: HashSet::new(),
            setting: Vec::new(),
            battery: battery::Warner::default(),
            text: None,
            forms: Theme::default(),
            hidden,
        }
    }

    fn fonts(&mut self) {
        self.text = Some(repriseapp::start_text());
        self.forms = Theme::default();
    }

    fn text_forms(&self) -> (Rc<TextRenderer>, Theme) {
        let text = self.text.clone().expect("fonts are loaded in start");
        (text, self.forms.clone())
    }

    fn send(&self, cmd: bz::Cmd) {
        if let Some(h) = &self.bz {
            h.send(cmd);
        }
    }

    fn adapter(&self) -> Option<String> {
        self.snapshot.adapter.as_ref().map(|a| a.path.clone())
    }

    fn device(&self, path: &str) -> Option<&bz::Device> {
        self.snapshot.devices.iter().find(|d| d.path == path)
    }

    fn push_state(&self) {
        if let Some(t) = &self.tray {
            t.set_state(tray::shown(&self.snapshot));
        }
    }

    /// The key is read only while some device reports a battery, so a change applies to the next
    /// reading.
    fn warn_battery(&mut self) {
        if !self.snapshot.devices.iter().any(|d| d.battery.is_some()) {
            return;
        }
        let level = repriseconf::current().bluetooth.battery_warning;
        for w in self.battery.check(&self.snapshot, level) {
            if let Some(t) = &self.tray {
                t.notify_with_icon(&w.summary, &w.body, w.icon);
            }
        }
    }

    fn snapshot_in(&mut self, s: bz::Snapshot) {
        let was = std::mem::take(&mut self.snapshot);
        self.snapshot = bz::Snapshot { receiving: was.receiving, ..s };
        self.warn_battery();
        self.devices.refresh(&self.snapshot);
        let (text, forms) = self.text_forms();
        if let Some(w) = &mut self.wizard {
            w.refresh(&self.snapshot, &text, &forms);
        }
        // Properties closes once its device is gone or unpaired, or its adapter went away.
        let live = self.props.as_ref().and_then(|p| {
            self.snapshot.adapter.as_ref().and(self.device(&p.path)).filter(|d| d.paired).cloned()
        });
        match live {
            Some(d) => {
                if let Some(p) = &mut self.props {
                    p.refresh(&d);
                }
            }
            None => self.props = None,
        }
        let lost = self.snapshot.adapter.is_none();
        // Only a change counts: a snapshot from before the device came can land after its request.
        let ended = |w: &&bz::Device| self.device(&w.path).is_none_or(|d| d.paired && !w.paired);
        let ended: Vec<&str> = was.devices.iter().filter(ended).map(|w| w.path.as_str()).collect();
        self.withdraw_pairs(|r| lost || (r.done.is_none() && ended.contains(&r.device.as_str())));
        let devs = &self.snapshot.devices;
        self.asking.withdraw(|(Ask::Remove(p) | Ask::Properties(p))| {
            lost || !devs.iter().any(|d| d.path == *p)
        });
        self.connecting.retain(|p| devs.iter().any(|d| d.path == *p && !d.connected));
        self.disconnected.retain(|p| devs.iter().any(|d| d.path == *p));
        self.push_state();
    }

    fn agent(&mut self, req: bz::AgentRequest) {
        let (text, forms) = self.text_forms();
        let req = match &mut self.wizard {
            Some(w) => match w.agent(req, &text, &forms) {
                Ok(()) => return,
                Err(r) => r,
            },
            None => req,
        };
        // BlueZ never takes a shown code back: the next one for the device stands for it.
        let again =
            |r: &bz::AgentRequest| req.done.is_none() && r.done.is_none() && r.device == req.device;
        if let Some(d) = self.pair.as_ref().filter(|d| again(&d.req)) {
            if d.req.ask != req.ask {
                self.pair = None;
                self.pair_queue.push_front(req);
                self.next_pair();
            }
            return;
        }
        self.pair_queue.retain(|r| !again(r));
        if self.pair.is_none() {
            self.open_pair(req);
        } else if self.pair_queue.len() < PAIRS_WAITING {
            self.pair_queue.push_back(req);
        }
    }

    /// A Connect the user started from Devices counts as a pairing started here.
    fn open_pair(&mut self, req: bz::AgentRequest) {
        let address = {
            let last = req.device.rsplit('/').next().unwrap_or_default();
            last.strip_prefix("dev_").unwrap_or(last).replace('_', ":")
        };
        let name = match self.device(&req.device) {
            Some(d) if !d.address.is_empty() => bz::label(&d.alias, &d.address),
            Some(d) => bz::label(&d.alias, &address),
            None => address,
        };
        let started = self.connecting.contains(&req.device);
        let (text, forms) = self.text_forms();
        self.pair = Some(pairdlg::PairDialog::new(req, &name, started, &text, &forms));
    }

    /// Shows in the closed box's window, which gets no new focus: its consent wait starts now.
    fn next_pair(&mut self) -> Reply {
        while self.pair.is_none() {
            let Some(req) = self.pair_queue.pop_front() else {
                return Reply::redraw_all();
            };
            if req.done.as_ref().is_some_and(|d| d.is_closed()) {
                continue;
            }
            self.open_pair(req);
        }
        if let Some(d) = &mut self.pair {
            d.form.consent_focused(std::time::Instant::now());
        }
        Reply::redraw_all()
    }

    /// BlueZ waits on one request at a time, so every waiting one goes; a shown code stays.
    fn agent_cancel(&mut self) {
        let (text, forms) = self.text_forms();
        if let Some(w) = &mut self.wizard
            && w.agent_cancel(&text, &forms)
        {
            return;
        }
        self.withdraw_pairs(|r| r.done.is_some());
    }

    /// A request that waits for an answer gets Canceled as it is dropped.
    fn withdraw_pairs(&mut self, over: impl Fn(&bz::AgentRequest) -> bool) {
        self.pair_queue.retain(|r| !over(r));
        if self.pair.as_ref().is_some_and(|d| over(&d.req)) {
            self.pair = None;
            self.next_pair();
        }
    }

    fn connected(&mut self, device: String, error: Option<String>) {
        self.connecting.remove(&device);
        let Some(body) = error else {
            return;
        };
        let cmd = bz::Cmd::Connect(device.clone());
        if self.disconnected.contains(&device) {
            let title = bz::failure_title(&cmd);
            log::info!("{title} {device} after a Disconnect: {body}");
            return;
        }
        self.failed(&cmd, body);
    }

    /// Covers the window it is about: its device's sheet, the wizard's search, else the folder.
    fn failed(&mut self, cmd: &bz::Cmd, body: String) {
        let title = bz::failure_title(cmd);
        log::warn!("{title}: {body}");
        if let bz::Cmd::SetAlias { device, .. } | bz::Cmd::SetTrusted { device, .. } = cmd
            && let Some(p) = self.props.as_mut().filter(|p| &p.path == device)
        {
            p.leaving = false;
            p.refused(cmd);
        }
        if let bz::Cmd::SetPowered { .. } | bz::Cmd::SetDiscoverable { .. } = cmd {
            self.devices.refresh(&self.snapshot);
        }
        if let (bz::Cmd::StartDiscovery(_), Some(w)) = (cmd, self.wizard.as_mut()) {
            w.search_refused();
        }
        let sheet_of = |d: &String| self.props.as_ref().is_some_and(|p| &p.path == d);
        let over = match cmd {
            bz::Cmd::Connect(d)
            | bz::Cmd::Disconnect(d)
            | bz::Cmd::SetTrusted { device: d, .. }
            | bz::Cmd::SetAlias { device: d, .. }
                if sheet_of(d) =>
            {
                PROPS
            }
            bz::Cmd::StartDiscovery(_) if self.wizard.is_some() => WIZARD,
            _ => repriseapp::MAIN,
        };
        let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
        self.error.show_over(over, &title, body, icon);
    }

    fn withdraw_orphans(&mut self) {
        let (props, wizard) = (self.props.is_some(), self.wizard.is_some());
        self.error.withdraw(|w| (w == PROPS && !props) || (w == WIZARD && !wizard));
        self.asking.withdraw(|a| !props && matches!(a, Ask::Properties(_)));
    }

    fn wake(&mut self) -> Reply {
        let mut latest = None;
        let mut any = false;
        while let Some(msg) = self.bz_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            any = true;
            match msg {
                bz::BzMsg::Snapshot(s) => latest = Some(s),
                bz::BzMsg::Failed { cmd, body } => self.failed(&cmd, body),
                // A snapshot before the answer may be from a read before it.
                bz::BzMsg::Ran(cmd) => {
                    if let Some(s) = latest.take() {
                        self.snapshot_in(s);
                    }
                    self.ran(&cmd)
                }
                bz::BzMsg::Connected { device, error } => self.connected(device, error),
                bz::BzMsg::Paired { device, connect_error } => {
                    let (text, forms) = self.text_forms();
                    if let Some(w) = &mut self.wizard {
                        w.paired(&device, connect_error, &text, &forms);
                    }
                }
                bz::BzMsg::PairFailed { device, reason } => {
                    let (text, forms) = self.text_forms();
                    if let Some(w) = &mut self.wizard {
                        w.pair_failed(&device, reason, &text, &forms);
                    }
                }
                // The request's device may be in this same burst; the box names it by alias.
                bz::BzMsg::Agent(req) => {
                    if let Some(s) = latest.take() {
                        self.snapshot_in(s);
                    }
                    self.agent(req)
                }
                bz::BzMsg::AgentCancel => self.agent_cancel(),
                bz::BzMsg::Obex(present) => {
                    self.devices.set_obex(present);
                    if present && repriseconf::current().bluetooth.receive_files {
                        self.send(bz::Cmd::Receive { on: true, asked: false });
                    }
                }
                bz::BzMsg::ReceiveRefused(why) => self.devices.set_refused(why),
                bz::BzMsg::Receiving(list) => {
                    self.snapshot.receiving = list;
                    self.push_state();
                }
                bz::BzMsg::LeftBehind(count) => {
                    if let Some(t) = &self.tray {
                        let body = tr!("left-behind-body", count = count);
                        t.notify(&tr!("not-received-summary"), &body);
                    }
                }
                bz::BzMsg::Offer(o) => self.offer_in(o),
                bz::BzMsg::OfferGone(transfer) => self.offer_gone(&transfer),
                bz::BzMsg::Received { path, sender } => {
                    let said = receive::received(&path, sender.as_deref());
                    self.file_received(path, said);
                }
                bz::BzMsg::Kept { path, why } => {
                    let said = receive::kept(&path, &why);
                    self.file_received(path, said);
                }
                bz::BzMsg::NotReceived { name, sender } => {
                    let (summary, body) = receive::not_received(&name, &sender);
                    if let Some(t) = &self.tray {
                        t.notify(&summary, &body);
                    }
                }
            }
        }
        if let Some(s) = latest {
            self.snapshot_in(s);
        }
        while let Ok((title, text)) = self.unopened.1.try_recv() {
            any = true;
            self.not_run(&title, text);
        }
        let mut activate = None;
        while let Some((raw, handoff)) = self.msgs.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let Some(msg) = tray::translate(raw, &self.snapshot) else {
                continue;
            };
            any = true;
            let mut shown = None;
            match msg {
                tray::TrayMsg::StopReceiving(t) => self.send(bz::Cmd::StopReceiving(t)),
                tray::TrayMsg::Show => {
                    self.send(bz::Cmd::FindObex);
                    self.hidden = false;
                    shown = Some(repriseapp::MAIN);
                }
                tray::TrayMsg::Add => {
                    self.open_wizard();
                    shown = Some(WIZARD);
                }
                tray::TrayMsg::Device(path) => {
                    self.open_props(&path);
                    shown = Some(PROPS);
                }
                tray::TrayMsg::Balloon(tag, i) => {
                    if let Some(path) = self.received.get(&tag).cloned() {
                        let open = if i == receive::OPEN {
                            let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
                            let globs = reprisefs::apps::mime_globs();
                            let config = repriseconf::current();
                            let how = Confirm::on_open(config.confirm_scripts);
                            receive::open(&path, &globs, &apps, &config.terminal, how)
                        } else {
                            receive::Open::Now(reprisefs::props::shown_in_folder(&path))
                        };
                        match open {
                            receive::Open::Now(open) => {
                                self.open_received(open, handoff.clone().unwrap_or_default());
                            }
                            receive::Open::Ask(open) => {
                                self.ask_run(&path, open);
                                shown = self.run.win();
                            }
                        }
                    }
                }
                tray::TrayMsg::Airplane => {
                    if let Some(on) = self.snapshot.airplane.and_then(Mode::flipped) {
                        self.send(bz::Cmd::Airplane(on));
                    }
                }
                tray::TrayMsg::TogglePower => {
                    if let Some(a) = &self.snapshot.adapter {
                        self.send(bz::Cmd::SetPowered { adapter: a.path.clone(), on: !a.powered });
                    }
                }
            }
            activate = shown.zip(handoff).or(activate);
        }
        if !any {
            return Reply::none();
        }
        Reply { activate, ..Reply::redraw_all() }
    }

    /// An offer still open is declined, and the sender of a file on its way hears that it stopped.
    fn leave(&mut self) {
        self.offer = None;
        self.offer_queue.clear();
        if let Some(h) = &self.bz {
            h.quit();
        }
    }

    /// Hides the sheet if the tray icon can bring it back, else quits.
    fn close_main(&mut self) -> Reply {
        if self.tray.is_none() {
            self.leave();
            return Reply::quit();
        }
        self.hidden = true;
        Reply::redraw()
    }

    fn open_wizard(&mut self) {
        if self.wizard.is_none() {
            let (text, forms) = self.text_forms();
            self.wizard = Some(addwiz::AddWizard::new(&text, &forms));
        }
    }

    /// The same device's open sheet stays, its edits intact.
    fn open_props(&mut self, path: &str) {
        if self.props.as_ref().is_some_and(|p| p.path == path) {
            return;
        }
        if let Some(p) = self.props.as_ref().filter(|p| p.dirty()) {
            let b = MsgBox::discard_changes(tr!("app-title"), &p.name());
            return self.asking.ask(b, Ask::Properties(path.into()));
        }
        let Some(d) = self.device(path) else {
            return;
        };
        let next = props::PropsSheet::new(d, self.icons.get(d.kind).clone());
        self.props = Some(next);
        self.sync_props_busy();
    }

    fn toggle(&mut self, path: &str) -> Reply {
        let Some(connected) = self.device(path).map(|d| d.connected) else {
            return Reply::redraw();
        };
        if connected {
            self.disconnected.insert(path.into());
            self.send(bz::Cmd::Disconnect(path.into()));
        } else if self.connecting.insert(path.into()) {
            self.disconnected.remove(path);
            self.send(bz::Cmd::Connect(path.into()));
        }
        Reply::redraw()
    }

    /// Writes what differs from `was`, as a person can edit config.toml meanwhile. False when a box
    /// says that it did not take an option, which stays to apply.
    fn apply_options(&mut self, was: devices::Options, now: devices::Options) -> bool {
        let (mut saved, mut unsaved) = (now, None);
        if now.battery_warning != was.battery_warning
            && let Err(e) = repriseconf::save_bt_battery_warning(now.battery_warning)
        {
            (saved.battery_warning, unsaved) = (was.battery_warning, Some(e));
        }
        if now.receive != was.receive {
            match repriseconf::save_bt_receive_files(now.receive) {
                Ok(()) => self.send(bz::Cmd::Receive { on: now.receive, asked: true }),
                Err(e) => (saved.receive, unsaved) = (was.receive, Some(e)),
            }
        }
        self.apply_radio(now);
        let Some(why) = unsaved else {
            return true;
        };
        self.devices.unsaved(saved);
        let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
        self.error.show(&tr!("app-title"), why, icon);
        false
    }

    fn apply_radio(&self, o: devices::Options) {
        let Some(a) = &self.snapshot.adapter else {
            return;
        };
        if o.powered != a.powered {
            self.send(bz::Cmd::SetPowered { adapter: a.path.clone(), on: o.powered });
        }
        if o.discoverable != a.discoverable {
            self.send(bz::Cmd::SetDiscoverable { adapter: a.path.clone(), on: o.discoverable });
        }
    }

    fn apply_change(&mut self, path: &str, c: props::Change) {
        if let Some(alias) = c.alias {
            self.send(bz::Cmd::SetAlias { device: path.into(), alias });
            self.setting.push(path.into());
        }
        if let Some(on) = c.trusted {
            self.send(bz::Cmd::SetTrusted { device: path.into(), on });
            self.setting.push(path.into());
        }
        self.sync_props_busy();
    }

    fn ran(&mut self, cmd: &bz::Cmd) {
        if let bz::Cmd::SetAlias { device, .. } | bz::Cmd::SetTrusted { device, .. } = cmd
            && let Some(i) = self.setting.iter().position(|d| d == device)
        {
            self.setting.remove(i);
            if self.props.as_ref().is_some_and(|p| p.leaving && !self.setting.contains(&p.path)) {
                self.props = None;
            }
            self.sync_props_busy();
        }
    }

    fn sync_props_busy(&mut self) {
        if let Some(p) = &mut self.props {
            p.set_busy(self.setting.contains(&p.path));
        }
    }

    fn ask_remove(&mut self, path: String) -> Reply {
        let alias = self.device(&path).map_or_else(|| path.clone(), bz::Device::said);
        let b = MsgBox::ask(
            tr!("remove-title"),
            tr!("remove-text", alias = alias.as_str()),
            Some(repriseapp::box_icon(repriseapp::QUESTION_ICON)),
        )
        .yes_no(0);
        self.asking.ask(b, Ask::Remove(path));
        Reply::redraw_all()
    }

    fn devices_list_event(&mut self, ev: &Event, ctx: &Ctx) -> Option<devices::Outcome> {
        let (metrics, cm) = (&ctx.theme.metrics, &ctx.theme.controls());
        let on_devices = self.devices.sheet.tabs.open == devices::TAB_DEVICES;
        let list = self.devices.list_rect();
        let on_list = |x: i32, y: i32| {
            let px = ctx.form_units().px(ctx.base_px());
            on_devices
                && list.contains(x, y)
                && self.devices.sheet.reaches_page(x, y, &ctx.text, px)
        };
        match ev {
            Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, time, .. }) => {
                if on_list(*x, *y) {
                    let at = metrics.click(*x, *y, *time);
                    return Some(self.devices.list_press(at, cm));
                }
                self.devices.list_focus = false;
                None
            }
            Event::Pointer(PointerInput::Press { x, y, button: BTN_RIGHT, .. })
                if on_list(*x, *y) =>
            {
                Some(match self.devices.list_pick(*x, *y, cm) {
                    true => self.open_row_menu((*x, *y), ctx, false),
                    false => devices::Outcome::None,
                })
            }
            Event::Pointer(PointerInput::Motion { y, .. }) => {
                self.devices.list.drag(list, *y, cm).then_some(devices::Outcome::Redraw)
            }
            Event::Tick if self.devices.list.tick(Instant::now(), list, cm.text) => {
                Some(devices::Outcome::Redraw)
            }
            Event::Pointer(PointerInput::Scroll { x, y, rows }) if on_list(*x, *y) => {
                let live = self.devices.blank_text().is_none();
                Some(if live && self.devices.list.scroll(*rows, list, cm.text) {
                    devices::Outcome::Redraw
                } else {
                    devices::Outcome::None
                })
            }
            Event::Key(k) if on_devices => {
                if !self.devices.list_focus {
                    return None;
                }
                if k.is_delete() {
                    return Some(self.devices.delete_key());
                }
                if k.is_enter() && k.mods.alt {
                    return Some(self.devices.alt_enter());
                }
                if editmenu::opens(k.sym, k.mods.shift) {
                    let at = self.devices.list.menu_anchor(list, cm);
                    return Some(self.open_row_menu(at, ctx, true));
                }
                match dialog_key(k)? {
                    form::Key::Tab { .. } => {
                        self.devices.list_focus = false;
                        None
                    }
                    key => self.devices.list_key(&key, cm),
                }
            }
            _ => None,
        }
    }

    fn open_row_menu(
        &mut self,
        (x, y): (i32, i32),
        ctx: &Ctx,
        by_keyboard: bool,
    ) -> devices::Outcome {
        self.menu = Popup::open(self.devices.row_menu(), x, y, ctx, by_keyboard);
        devices::Outcome::Redraw
    }

    fn devices_list_light(&mut self, ev: &Event, ctx: &Ctx) -> bool {
        let cm = ctx.theme.controls();
        let rect = self.devices.list_rect();
        let list = &mut self.devices.list;
        let px = ctx.form_units().px(ctx.base_px());
        let on_devices = self.devices.sheet.tabs.open == devices::TAB_DEVICES;
        let changed = match ev {
            Event::Pointer(PointerInput::Motion { x, y })
                if on_devices && self.devices.sheet.reaches_page(*x, *y, &ctx.text, px) =>
            {
                list.hover(rect, *x, *y, &cm)
            }
            Event::Pointer(PointerInput::Motion { .. }) => list.unhover(),
            Event::Pointer(PointerInput::Leave) => list.leave(),
            Event::Pointer(PointerInput::Release { button: BTN_LEFT, .. }) => list.release(),
            _ => false,
        };
        changed && ctx.styled()
    }

    fn main_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let lit = self.devices_list_light(&ev, ctx);
        let mut reply = self.main_event_inner(ev, ctx);
        reply.redraw |= lit;
        reply.tick |= self.devices.list.bar.ticking();
        reply
    }

    fn main_event_inner(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        match ctxmenu::event(&mut self.menu, &ev, ctx) {
            Menu::Passed => {}
            Menu::Taken(reply) => return *reply,
            Menu::Closed => return Reply::redraw(),
            Menu::Chosen(out) => return self.outcome(out),
        }
        let out = match ev {
            Event::CloseRequest => self.devices.event(propsheet::Event::Cancel),
            Event::Blink => {
                self.devices.sheet.open_mut().blink(ctx.caret_on);
                return Reply::redraw();
            }
            ev => match self.devices_list_event(&ev, ctx) {
                Some(out) => out,
                None => {
                    let ev = sheet_input(&mut self.devices.sheet, &ev, ctx);
                    self.devices.fit_list();
                    match ev {
                        Some(e) => self.devices.event(e),
                        None => return Reply::none(),
                    }
                }
            },
        };
        self.outcome(out)
    }

    fn outcome(&mut self, out: devices::Outcome) -> Reply {
        match out {
            devices::Outcome::None => Reply::none(),
            devices::Outcome::Redraw => Reply::redraw(),
            devices::Outcome::Add => {
                self.open_wizard();
                Reply::redraw_all()
            }
            devices::Outcome::Remove(p) => self.ask_remove(p),
            devices::Outcome::Toggle(p) => self.toggle(&p),
            devices::Outcome::Properties(p) => {
                self.open_props(&p);
                Reply::redraw_all()
            }
            devices::Outcome::Apply(was, now) => match self.apply_options(was, now) {
                true => Reply::redraw(),
                false => Reply::redraw_all(),
            },
            devices::Outcome::ApplyAndClose(was, now) => match self.apply_options(was, now) {
                true => self.close_main(),
                false => Reply::redraw_all(),
            },
            devices::Outcome::Close => self.close_main(),
        }
    }

    fn wizard_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let lit = self.wizard.as_mut().is_some_and(|w| {
            let searching = w.step == addwiz::Step::Search;
            let changed = match &ev {
                Event::Pointer(PointerInput::Motion { x, y }) if searching && w.on_list(*x, *y) => {
                    let r = w.list_rect();
                    w.list.hover(r, *x, *y, &ctx.theme.controls())
                }
                Event::Pointer(PointerInput::Motion { .. }) => w.list.unhover(),
                Event::Pointer(PointerInput::Leave) => w.list.leave(),
                Event::Pointer(PointerInput::Release { button: BTN_LEFT, .. }) => w.list.release(),
                _ => false,
            };
            changed && ctx.styled()
        });
        let mut reply = self.wizard_event_inner(ev, ctx);
        reply.redraw |= lit;
        reply.tick |= self.wizard.as_ref().is_some_and(|w| w.list.bar.ticking());
        reply
    }

    fn wizard_event_inner(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(page) = self.wizard.as_mut().map(|w| &mut w.page) else {
            return Reply::none();
        };
        formscroll::follow(&mut page.fit, &mut page.form, ctx);
        if let Some(r) = formscroll::bar_input(&mut page.fit, &mut page.form, &ev) {
            return r;
        }
        let before = formscroll::focus(&page.form);
        let reply = self.wizard_input(ev.clone(), ctx);
        let Some(page) = self.wizard.as_mut().map(|w| &mut w.page) else {
            return reply;
        };
        formscroll::follow(&mut page.fit, &mut page.form, ctx);
        formscroll::after_input(&mut page.fit, &mut page.form, &ev, before, reply)
    }

    fn wizard_input(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let (text, forms) = self.text_forms();
        let Some(w) = self.wizard.as_mut() else {
            return Reply::none();
        };
        let searching = w.step == addwiz::Step::Search;
        let list = w.list_rect();
        let out = match ev {
            Event::Pointer(PointerInput::Press { x, y, button: BTN_LEFT, time, .. })
                if searching && w.on_list(x, y) =>
            {
                let at = ctx.theme.metrics.click(x, y, time);
                w.list_press(at, &text, &forms, &ctx.theme.controls())
            }
            Event::Pointer(PointerInput::Motion { y, .. })
                if w.list.drag(list, y, &ctx.theme.controls()) =>
            {
                return Reply::redraw();
            }
            Event::Tick if w.list.tick(Instant::now(), list, ctx.theme.text) => {
                return Reply::redraw();
            }
            Event::Pointer(PointerInput::Scroll { x, y, rows })
                if searching && (w.on_list(x, y) || !w.page.fit.scrolls(&w.page.form)) =>
            {
                return Reply::redraw_if(w.list.scroll(rows, list, ctx.theme.text));
            }
            ev => {
                if let Event::Key(k) = &ev
                    && dialog_key(k).is_some_and(|key| w.list_key(&key, &ctx.theme.controls()))
                {
                    return Reply::redraw();
                }
                let e = dialog_input(&mut w.page.form, &ev, ctx);
                w.event(e, &text, &forms)
            }
        };
        let adapter = self.adapter();
        let stop = |app: &BtApp| {
            if let Some(a) = &adapter {
                app.send(bz::Cmd::StopDiscovery(a.clone()));
            }
        };
        let start = |app: &BtApp| {
            if let Some(a) = &adapter {
                app.send(bz::Cmd::StartDiscovery(a.clone()));
            }
        };
        match out {
            addwiz::Outcome::None => Reply::none(),
            addwiz::Outcome::Redraw => Reply::redraw(),
            addwiz::Outcome::StartDiscovery => {
                start(self);
                Reply::redraw()
            }
            addwiz::Outcome::StopDiscovery => {
                stop(self);
                Reply::redraw()
            }
            addwiz::Outcome::SearchAgain => {
                stop(self);
                start(self);
                Reply::redraw()
            }
            addwiz::Outcome::Pair(p) => {
                stop(self);
                self.send(bz::Cmd::Pair(p));
                Reply::redraw()
            }
            addwiz::Outcome::Cancel { discovery, pairing } => {
                if discovery {
                    stop(self);
                }
                if let Some(p) = pairing {
                    self.send(bz::Cmd::CancelPair(p));
                }
                self.wizard = None;
                Reply::redraw_all()
            }
            addwiz::Outcome::Close => {
                self.wizard = None;
                Reply::redraw_all()
            }
        }
    }

    fn props_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        let path = p.path.clone();
        let e = sheet_dialog_input(&mut p.sheet, &ev, ctx);
        match p.event(e) {
            props::Outcome::None => Reply::none(),
            props::Outcome::Redraw => Reply::redraw(),
            props::Outcome::Toggle => self.toggle(&path),
            props::Outcome::Apply(c) => {
                self.apply_change(&path, c);
                Reply::redraw_all()
            }
            props::Outcome::ApplyAndClose(c) => {
                self.apply_change(&path, c);
                self.close_props()
            }
            props::Outcome::Close => self.close_props(),
        }
    }

    /// With a change still out, closes once BlueZ answered them all, or stays if one fails.
    fn close_props(&mut self) -> Reply {
        match &mut self.props {
            Some(p) if self.setting.contains(&p.path) => {
                p.leaving = true;
                Reply::redraw()
            }
            _ => {
                self.props = None;
                Reply::redraw_all()
            }
        }
    }

    fn pair_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(d) = self.pair.as_mut() else {
            return Reply::none();
        };
        let e = dialog_input(&mut d.form, &ev, ctx);
        let out = d.event(e);
        self.pair_outcome(out)
    }

    /// The agent refuses every service an untrusted device connects until the user connects it.
    fn pair_outcome(&mut self, out: pairdlg::Outcome) -> Reply {
        match out {
            pairdlg::Outcome::None => Reply::none(),
            pairdlg::Outcome::Redraw => Reply::redraw(),
            pairdlg::Outcome::Answered(a) => {
                if let Some(d) = self.pair.take()
                    && d.trusts()
                    && matches!(a, bz::Answer::Accept | bz::Answer::Pin(_) | bz::Answer::Passkey(_))
                {
                    self.send(bz::Cmd::SetTrusted { device: d.req.device, on: true });
                }
                self.next_pair()
            }
            pairdlg::Outcome::Done => {
                self.pair = None;
                self.next_pair()
            }
            // CancelPairing aborts an LE pairing; a BR/EDR one the device started outlives it
            // until the link ends.
            pairdlg::Outcome::Refused => {
                if let Some(d) = self.pair.take() {
                    self.send(bz::Cmd::CancelPair(d.req.device.clone()));
                    self.send(bz::Cmd::EndLink(d.req.device));
                }
                self.next_pair()
            }
        }
    }

    fn question_event(&mut self, win: WinId, ev: Event) -> Reply {
        let (text, forms) = self.text_forms();
        match self.asking.event(win, &ev, &text, &forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(Ask::Remove(path), Some(0)) => {
                if let Some(adapter) = self.adapter() {
                    if self.props.as_ref().is_some_and(|p| p.path == path) {
                        self.props = None;
                    }
                    self.send(bz::Cmd::Remove { adapter, device: path });
                }
                Reply::redraw_all()
            }
            Answer::Closed(Ask::Properties(path), Some(0)) => {
                self.props = None;
                self.open_props(&path);
                Reply::redraw_all()
            }
            Answer::Closed(..) => Reply::redraw_all(),
        }
    }

    fn offer_in(&mut self, o: bz::Offer) {
        if self.offer.is_some() {
            self.offer_queue.push_back(o);
        } else {
            self.open_offer(o);
        }
    }

    /// The prompt starts on Decline and is a consent box, as a request the user did not start is.
    fn open_offer(&mut self, o: bz::Offer) {
        let b = MsgBox::ask(
            tr!("offer-title"),
            receive::prompt(&o),
            Some(repriseapp::box_icon(repriseapp::QUESTION_ICON)),
        )
        .buttons(receive::buttons(), 1)
        .consent();
        self.offer = Some((o, b));
    }

    /// The consent wait starts now, as in [`BtApp::next_pair`].
    fn next_offer(&mut self) {
        while self.offer.is_none() {
            let Some(o) = self.offer_queue.pop_front() else {
                return;
            };
            if o.done.as_ref().is_none_or(|d| d.is_closed()) {
                continue;
            }
            self.open_offer(o);
        }
        if let Some((_, b)) = &mut self.offer {
            b.consent_focused(std::time::Instant::now());
        }
    }

    /// obexd gave up on `transfer`'s offer, or it was answered: its prompt closes, declining.
    fn offer_gone(&mut self, transfer: &str) {
        self.offer_queue.retain(|o| o.transfer != transfer);
        if self.offer.as_ref().is_some_and(|(o, _)| o.transfer == transfer) {
            self.offer = None;
            self.next_offer();
        }
    }

    fn offer_event(&mut self, ev: Event) -> Reply {
        let (text, forms) = self.text_forms();
        let Some((o, b)) = &mut self.offer else {
            return Reply::none();
        };
        match b.event(&ev, &text, &forms) {
            oneshot::Outcome::None => Reply::none(),
            oneshot::Outcome::Redraw => Reply::redraw(),
            oneshot::Outcome::Closed(button) => {
                o.answer(button == Some(receive::ACCEPT));
                self.offer = None;
                self.next_offer();
                Reply::redraw_all()
            }
        }
    }

    fn file_received(&mut self, path: PathBuf, (summary, body): (String, String)) {
        let tag = self.next_tag;
        self.next_tag = self.next_tag.wrapping_add(1);
        let buttons = receive::balloon_buttons(&path);
        self.received.insert(tag, path);
        if let Some(t) = &self.tray {
            let buttons: Vec<&str> = buttons.iter().map(String::as_str).collect();
            t.notify_buttons(&summary, &body, tag, &buttons);
        }
    }

    /// Cancel is the default.
    fn ask_run(&mut self, path: &std::path::Path, open: Opening) {
        let question = Question::new(path, Asked::Typed);
        let buttons = RunButton::labels(&question.asked.buttons(Default::default()));
        let last = buttons.len() - 1;
        let b = MsgBox::warn(
            reprisefs::program::ask_title(),
            question.text(path),
            Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
        )
        .buttons(buttons, last);
        let path = path.to_path_buf();
        self.run.ask(b, Received { path, open, question });
    }

    fn run_event(&mut self, win: WinId, ev: Event) -> Reply {
        let (text, forms) = self.text_forms();
        match self.run.event(win, &ev, &text, &forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(received, Some(0)) => {
                self.running.push_back(received);
                Reply { handoffs: 1, ..Reply::redraw_all() }
            }
            Answer::Closed(_, _) => Reply::redraw_all(),
        }
    }

    /// Runs the file only while it is still the one its box showed.
    fn run_received(&mut self, handoff: Handoff) -> Reply {
        let Some(received) = self.running.pop_front() else {
            return Reply::none();
        };
        if let Err(e) = received.question.answered().holds(&received.path) {
            log::warn!("run {}: {e}", received.path.display());
            let name = received.path.file_name().unwrap_or_default();
            let name = name.to_string_lossy();
            let text = reprisefs::program::run_failed_text(&name, &e);
            self.not_run(&reprisefs::program::ask_title(), text);
            return Reply::redraw_all();
        }
        self.open_received(received.open, handoff);
        Reply::none()
    }

    fn open_received(&self, open: Opening, handoff: Handoff) {
        let unopened = self.unopened.0.clone();
        repriseapp::spawn_opening(open, handoff, move |title, text| {
            unopened.post((title, text));
        });
    }

    fn not_run(&mut self, title: &str, text: String) {
        let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
        self.error.show(title, text, icon);
    }
}

impl App for BtApp {
    fn title(&self) -> String {
        tr!("app-title")
    }

    fn app_id(&self) -> String {
        "reprise.bluetooth".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(self.devices.sheet.size)
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let u = ctx.form_units();
        let mut out = Vec::new();
        if self.wizard.is_some() {
            out.push(Child::sheet(WIZARD, tr!("wizard-title"), u.size(wizard::CLIENT)));
        }
        if let Some(p) = &self.props {
            out.push(Child::sheet(PROPS, p.window_title(), u.size(p.sheet.size)));
        }
        if self.pair.is_some() {
            out.push(Child::modal(PAIR, tr!("pair-title"), u.size(pairdlg::CLIENT)));
        }
        out.extend(self.asking.child(ctx));
        out.extend(self.run.child(ctx));
        out.extend(self.error.child(ctx));
        if let Some((_, b)) = &self.offer {
            out.push(b.child(OFFER, &ctx.text, &ctx.forms()));
        }
        out
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.fonts();
        // The tray takes the `reprise.bluetooth` bus name; a second instance raises it and exits.
        match tray::start(waker.clone()).or_exit(self.hidden) {
            Ok(up) => (self.tray, self.msgs) = up.unzip(),
            Err(code) => return repriseapp::Start::Exit(code),
        }
        let (rx, handle) = bz::watch(waker);
        self.bz_rx = Some(rx);
        self.bz = Some(handle);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.text = Some(ctx.text.clone());
        self.forms = ctx.forms();
        if matches!(ev, Event::Wake) {
            let reply = self.wake();
            self.withdraw_orphans();
            return reply;
        }
        if let Event::Handoff(handoff) = ev {
            return self.run_received(handoff);
        }
        let reply = match win {
            WIZARD => self.wizard_event(ev, ctx),
            PROPS => self.props_event(ev, ctx),
            PAIR => self.pair_event(ev, ctx),
            w if self.asking.owns(w) => self.question_event(w, ev),
            w if self.run.owns(w) => self.run_event(w, ev),
            w if self.error.owns(w) => self.error.event(w, &ev, &ctx.text, &self.forms),
            OFFER => self.offer_event(ev),
            _ => self.main_event(ev, ctx),
        };
        self.withdraw_orphans();
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        match win {
            WIZARD => {
                if let Some(w) = &mut self.wizard {
                    formscroll::follow(&mut w.page.fit, &mut w.page.form, ctx);
                    w.follow_interface(reprisekit::interfaces::interface_of(&ctx.theme));
                    w.draw(c, ctx, &self.icons);
                }
            }
            PROPS => {
                if let Some(p) = &self.props {
                    oneshot::draw_sheet(c, &p.sheet, ctx);
                }
            }
            PAIR => repriseapp::draw_form_of(self, win, c, ctx),
            w if self.asking.owns(w) => self.asking.draw(c, &forms, &ctx.text),
            w if self.run.owns(w) => self.run.draw(c, &forms, &ctx.text),
            w if self.error.owns(w) => self.error.draw(c, &forms, &ctx.text),
            OFFER => {
                if let Some((_, b)) = &self.offer {
                    b.draw(c, &forms, &ctx.text);
                }
            }
            _ => self.devices.draw(c, ctx, &self.icons),
        }
    }
}

impl repriseapp::Extended for BtApp {
    fn fixed(&self) -> bool {
        true
    }

    fn caption(&self, win: WinId) -> Caption {
        match win {
            PAIR | OFFER => Caption::Device,
            _ => Caption::Window,
        }
    }

    fn emergency(&mut self) {
        self.leave();
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == repriseapp::MAIN && self.menu.is_some() {
            return Some(Box::new(&mut self.menu));
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        Some(self.error.parent(win).unwrap_or(repriseapp::MAIN))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        match win {
            WIZARD => {
                if let Some(w) = &mut self.wizard {
                    formscroll::follow(&mut w.page.fit, &mut w.page.form, ctx);
                    w.access(tree, ctx);
                }
            }
            PROPS => {
                if let Some(p) = &self.props {
                    oneshot::access_sheet(&p.sheet, tree, &ctx.text, forms.fonts.size_px);
                }
            }
            PAIR => repriseapp::access_form_of(self, win, tree, ctx),
            w if self.asking.owns(w) => self.asking.access(tree, &ctx.text, &forms),
            w if self.run.owns(w) => self.run.access(tree, &ctx.text, &forms),
            w if self.error.owns(w) => self.error.access(tree, &ctx.text, &forms),
            OFFER => {
                if let Some((_, b)) = &self.offer {
                    b.access(tree, &ctx.text, &forms);
                }
            }
            _ => {
                self.devices.access(tree, ctx);
                if let Some(m) = &self.menu {
                    let menu = m.access(tree, reprisekit::access::ROOT);
                    tree.set_focus(menu);
                }
            }
        }
    }

    fn reader(&mut self, win: WinId, act: Reader, ctx: &Ctx) -> bool {
        if let Reader::Reveal { at: (x, y), row, view: false, .. } = act {
            let cm = ctx.theme.controls();
            match (win, self.wizard.as_mut()) {
                (WIZARD, Some(w)) if w.step == addwiz::Step::Search && w.on_list(x, y) => {
                    let rect = w.list_rect();
                    return w.list.reveal(row, rect, &cm);
                }
                (repriseapp::MAIN, _) if self.devices.sheet.tabs.open == devices::TAB_DEVICES => {
                    let rect = self.devices.list_rect();
                    return rect.contains(x, y) && self.devices.list.reveal(row, rect, &cm);
                }
                _ => {}
            }
        }
        match (win, self.wizard.as_mut()) {
            (WIZARD, Some(w)) => {
                formscroll::reader(Some(&mut w.page.fit), &mut w.page.form, act, ctx)
            }
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            WIZARD => &mut self.wizard.as_mut()?.page.form,
            PROPS => self.props.as_mut()?.sheet.open_mut(),
            PAIR => &mut self.pair.as_mut()?.form,
            _ => return None,
        };
        Some(DropForm { form, px: None })
    }
}

/// A one-letter insert is the typed `Key::Char`.
fn typed(key: &form::Key) -> Option<form::Key> {
    match key {
        form::Key::Edit(e) => form::flat_key(e),
        k => Some(k.clone()),
    }
}

pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, BtApp::new);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bz::{Adapter, Ask, Device, Kind};
    use repriseapp::{Extended, KeyInput, MAIN, Mods};
    use reprisebus::testsession::TestDir as _;
    use reprisekit::controls::tilelist;
    use reprisekit::textedit::{EditKey, keysym};
    use reprisekit::theme::FontConfig;

    fn app() -> BtApp {
        let mut a = BtApp::new(false);
        a.fonts();
        a
    }

    fn cans(connected: bool) -> Device {
        Device {
            path: "/a/cans".into(),
            alias: "Cans".into(),
            kind: Kind::Headphones,
            paired: true,
            connected,
            ..Device::default()
        }
    }

    fn snap(adapter: bool) -> bz::Snapshot {
        bz::Snapshot {
            adapter: adapter.then(|| Adapter {
                path: "/a".into(),
                powered: true,
                ..Adapter::default()
            }),
            devices: vec![cans(false)],
            ..bz::Snapshot::default()
        }
    }

    #[test]
    fn every_control_in_the_folder_and_on_every_properties_page_has_a_name() {
        let ctx = test_ctx();
        let mut a = app();
        a.snapshot_in(snap(true));
        let mut found = Vec::new();
        let mut tree = Tree::window("Bluetooth", ctx.size);
        a.access(repriseapp::MAIN, &mut tree, &ctx);
        found.extend(tree.unnamed().into_iter().map(|n| format!("folder: {n}")));
        a.open_props("/a/cans");
        let px = ctx.forms().fonts.size_px;
        let p = a.props.as_mut().expect("the sheet");
        found.extend(p.sheet.unnamed(&ctx.text, px));
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn adapter_loss_closes_props_and_the_pairing_box_and_fails_the_wizard() {
        let mut a = app();
        a.snapshot_in(snap(true));
        a.open_props("/a/cans");
        a.open_wizard();
        let (text, forms) = a.text_forms();
        let w = a.wizard.as_mut().unwrap();
        w.page.form.set_check("ready", true);
        w.event(form::Event::Changed("ready"), &text, &forms);
        assert_eq!(w.event(form::Event::Default, &text, &forms), addwiz::Outcome::StartDiscovery);
        let (req, wait) = bz::AgentRequest::waiting("/a/other", Ask::Authorize);
        a.agent(req);
        assert!(a.pair.is_some());
        a.snapshot_in(bz::Snapshot::default());
        assert!(a.props.is_none());
        assert!(a.pair.is_none());
        assert!(
            wait.try_recv().is_err() && wait.is_closed(),
            "the box's request is answered Canceled"
        );
        assert_eq!(
            a.wizard.as_ref().and_then(|w| w.reason()),
            Some("The Bluetooth adapter was removed.")
        );
    }

    #[test]
    fn a_removed_device_closes_its_properties_and_its_remove_question() {
        let mut a = app();
        let mut s = snap(true);
        s.devices[0].alias = "Ca\u{202e}ns".into();
        a.snapshot_in(s.clone());
        a.open_props("/a/cans");
        a.ask_remove("/a/cans".into());
        let asked = a.asking.up().map(|(b, _)| b.fields.text.lines().next().unwrap_or_default());
        assert_eq!(asked, Some("Are you sure you want to remove Cans?"));
        assert_eq!(a.props.as_ref().map(|p| p.window_title()).as_deref(), Some("Cans Properties"));
        s.devices.clear();
        a.snapshot_in(s);
        assert!(a.props.is_none() && a.asking.is_empty());
    }

    #[test]
    fn the_properties_sheet_takes_drops_on_its_open_page() {
        let mut a = app();
        a.snapshot_in(snap(true));
        assert!(a.drop_form(PROPS).is_none());
        a.open_props("/a/cans");
        let d = a.drop_form(PROPS).expect("the open sheet's page");
        assert!(d.form.item(props::NAME).is_some());
        assert!(a.drop_form(MAIN).is_none());
    }

    #[test]
    fn agent_requests_route_to_the_wizard_or_the_dialog() {
        let mut a = app();
        a.snapshot_in(snap(true));
        let (req, w1) = bz::AgentRequest::waiting("/a/cans", Ask::Authorize);
        a.agent(req);
        assert!(a.pair.is_some(), "no wizard: the dialog opens");
        let (req, _w2) = bz::AgentRequest::waiting("/a/other", Ask::Confirm(1));
        a.agent(req);
        assert!(!w1.is_closed(), "the open box keeps its request");
        let shown = |a: &BtApp| a.pair.as_ref().map(|d| d.req.ask.clone());
        assert_eq!(shown(&a), Some(Ask::Authorize));
        a.pair_outcome(pairdlg::Outcome::Done);
        assert!(w1.is_closed(), "closed unanswered");
        assert_eq!(shown(&a), Some(Ask::Confirm(1)), "the queued one opens next");
        let now = std::time::Instant::now();
        let f = &a.pair.as_ref().unwrap().form;
        assert!(!f.consent_press(now), "in the same window, it waits again");
        assert!(f.consent_press(now + form::CONSENT_ARM));
    }

    #[test]
    fn the_box_names_the_device_by_address_and_alias_whose_line_break_adds_no_line() {
        let mut a = app();
        let mut s = snap(true);
        s.devices[0].address = "AA:BB:CC:DD:EE:FF".into();
        s.devices[0].alias = "Cans\n999999\u{202e}".into();
        a.snapshot_in(s);
        let (req, _wait) = bz::AgentRequest::waiting("/a/cans", Ask::Authorize);
        a.agent(req);
        let f = &a.pair.as_ref().unwrap().form;
        let lines = f.lines("sentence").unwrap();
        assert!(lines[0].starts_with("Cans 999999 (AA:BB:CC:DD:EE:FF)"), "{lines:?}");
    }

    #[test]
    fn bluez_cancel_closes_a_waiting_prompt_only() {
        let mut a = app();
        a.snapshot_in(snap(true));
        a.agent(bz::AgentRequest::shown("/a/cans", Ask::ShowPasskey(123456)));
        a.agent_cancel();
        assert!(a.pair.is_some(), "a shown code stays up");
        let (req, wait) = bz::AgentRequest::waiting("/a/cans", Ask::Authorize);
        a.agent(req);
        a.agent_cancel();
        assert!(wait.is_closed(), "the queued request is dropped");
        a.pair_outcome(pairdlg::Outcome::Done);
        assert!(a.pair.is_none(), "nothing left to show");
        let (req, _wait) = bz::AgentRequest::waiting("/a/cans", Ask::Authorize);
        a.agent(req);
        a.agent_cancel();
        assert!(a.pair.is_none());
    }

    #[test]
    fn a_device_has_one_shown_code_which_goes_with_its_pairing() {
        let mut a = app();
        let strangers = |paired: bool, paths: &[&str]| bz::Snapshot {
            devices: paths
                .iter()
                .map(|p| Device { path: (*p).into(), paired, ..Device::default() })
                .collect(),
            ..snap(true)
        };
        let code = |device: &str, n| bz::AgentRequest::shown(device, Ask::ShowPasskey(n));
        let open = |a: &BtApp| a.pair.as_ref().map(|d| (d.req.device.clone(), d.req.ask.clone()));
        let shows = |device: &str, n| Some((device.to_owned(), Ask::ShowPasskey(n)));

        a.agent(code("/a/pad", 1));
        a.pair.as_mut().unwrap().form.focus_id(form::CANCEL);
        a.agent(code("/a/pad", 1));
        let f = &a.pair.as_ref().unwrap().form;
        assert_eq!(f.focus(), f.index_of(form::CANCEL), "the open box stays");
        a.agent(code("/a/pad", 2));
        assert_eq!((open(&a), a.pair_queue.len()), (shows("/a/pad", 2), 0));
        let now = std::time::Instant::now();
        let f = &a.pair.as_ref().unwrap().form;
        assert!(!f.consent_press(now), "in the same window, it waits again");
        assert!(f.consent_press(now + form::CONSENT_ARM));

        a.agent(code("/a/pen", 3));
        a.agent(code("/a/pen", 4));
        assert_eq!(a.pair_queue.len(), 1);
        a.snapshot_in(strangers(false, &[]));
        assert_eq!(open(&a), shows("/a/pad", 2), "read before the devices came");
        a.snapshot_in(strangers(false, &["/a/pad", "/a/pen"]));
        assert_eq!(open(&a), shows("/a/pad", 2));
        a.snapshot_in(strangers(true, &["/a/pad", "/a/pen"]));
        assert!(a.pair.is_none() && a.pair_queue.is_empty(), "paired");

        a.agent(code("/a/pad", 5));
        a.snapshot_in(strangers(true, &["/a/pad", "/a/pen"]));
        assert_eq!(open(&a), shows("/a/pad", 5), "a paired device that pairs again");
        a.agent(code("/a/pen", 6));
        a.snapshot_in(strangers(true, &["/a/pen"]));
        assert_eq!(open(&a), shows("/a/pen", 6), "the first device is gone");
    }

    #[test]
    fn a_crowd_of_devices_leaves_a_few_requests_waiting() {
        let mut a = app();
        let ask = |a: &mut BtApp, n: usize| {
            let (req, wait) = bz::AgentRequest::waiting(&format!("/a/{n}"), Ask::Authorize);
            a.agent(req);
            wait
        };
        let waits: Vec<_> = (0..PAIRS_WAITING + 2).map(|n| ask(&mut a, n)).collect();
        let closed: Vec<bool> = waits.iter().map(|w| w.is_closed()).collect();
        assert_eq!(closed, [false, false, false, false, false, true]);
    }

    #[test]
    fn refusing_an_unsolicited_shown_code_cancels_it_then_ends_the_link() {
        for ask in [Ask::ShowPasskey(123_456), Ask::ShowPin("0000".into())] {
            let (mut a, rx) = wired();
            a.agent(bz::AgentRequest::shown("/a/cans", ask.clone()));
            let out = a.pair.as_ref().unwrap().close();
            a.pair_outcome(out);
            assert!(a.pair.is_none());
            let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
            assert_eq!(
                sent,
                [bz::Cmd::CancelPair("/a/cans".into()), bz::Cmd::EndLink("/a/cans".into())],
                "{ask:?}"
            );
        }
    }

    #[test]
    fn closing_a_shown_code_started_here_keeps_the_link() {
        let (mut a, rx) = wired();
        a.connecting.insert("/a/cans".into());
        a.agent(bz::AgentRequest::shown("/a/cans", Ask::ShowPasskey(123_456)));
        let out = a.pair.as_ref().unwrap().close();
        a.pair_outcome(out);
        assert!(a.pair.is_none());
        let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    fn the_pairing_box_holds_back_a_paste_until_its_wait_passes() {
        let mut a = app();
        a.snapshot_in(snap(true));
        let (req, _wait) = bz::AgentRequest::waiting("/a/cans", Ask::PinCode);
        a.agent(req);
        let paste = Event::Pasted("1234".into());
        assert!(!a.holds_back(PAIR, &Event::Focus(true)), "getting the keyboard starts the wait");
        assert!(a.holds_back(PAIR, &paste));
        assert!(!a.holds_back(MAIN, &paste));
    }

    fn wired() -> (BtApp, async_channel::Receiver<bz::Cmd>) {
        let mut a = app();
        let (h, rx) = bz::BzHandle::detached();
        a.bz = Some(h);
        a.snapshot_in(snap(true));
        (a, rx)
    }

    fn connects(rx: &async_channel::Receiver<bz::Cmd>) -> usize {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|c| matches!(c, bz::Cmd::Connect(_)))
            .count()
    }

    #[test]
    fn a_pending_connect_is_sent_once_until_it_finishes() {
        let (mut a, rx) = wired();
        a.toggle("/a/cans");
        a.toggle("/a/cans");
        assert_eq!(connects(&rx), 1, "the second waits on the first");
        a.connected("/a/cans".into(), None);
        assert!(!a.error.is_shown());
        a.toggle("/a/cans");
        assert_eq!(connects(&rx), 1, "finished, so the next one is sent");
    }

    #[test]
    fn a_connect_failing_after_a_disconnect_shows_no_box() {
        let mut a = app();
        a.snapshot_in(snap(true));
        a.toggle("/a/cans");
        let mut s = snap(true);
        s.devices = vec![cans(true)];
        a.snapshot_in(s);
        a.toggle("/a/cans");
        a.connected("/a/cans".into(), Some("canceled".into()));
        assert!(!a.error.is_shown(), "the user asked to disconnect it");

        let mut a = app();
        a.snapshot_in(snap(true));
        a.toggle("/a/cans");
        a.connected("/a/cans".into(), Some("timed out".into()));
        assert_eq!(a.error.shown().map(|b| b.title.as_str()), Some("Could not connect"));
    }

    #[test]
    fn a_failure_box_wears_the_error_icon() {
        let mut a = app();
        a.event(MAIN, Event::Focus(true), &mut test_ctx());
        let error = reprisekit::art::standin::draw(&["dialog-error"], 32, 1);
        a.snapshot_in(snap(true));
        a.toggle("/a/cans");
        a.connected("/a/cans".into(), Some("timed out".into()));
        assert_eq!(a.error.shown().and_then(|b| b.fields.icon.clone()), Some(error));
    }

    fn ran(cmd: bz::Cmd) -> bz::BzMsg {
        bz::BzMsg::Ran(cmd)
    }

    fn bus_says(a: &mut BtApp, msgs: impl IntoIterator<Item = bz::BzMsg>) {
        let (tx, rx) = std::sync::mpsc::channel();
        for m in msgs {
            tx.send(m).unwrap();
        }
        a.bz_rx = Some(rx);
        a.event(MAIN, Event::Wake, &mut test_ctx());
    }

    #[test]
    fn a_failure_covers_the_sheet_or_wizard_it_is_about_and_leaves_with_it() {
        let mut a = app();
        a.snapshot_in(snap(true));
        a.open_props("/a/cans");
        a.open_wizard();
        let (text, forms) = a.text_forms();
        let w = a.wizard.as_mut().unwrap();
        w.page.form.set_check("ready", true);
        w.event(form::Event::Changed("ready"), &text, &forms);
        w.event(form::Event::Default, &text, &forms);
        let failed = |cmd| bz::BzMsg::Failed { cmd, body: "Not ready".into() };
        let alias = bz::Cmd::SetAlias { device: "/a/cans".into(), alias: "Mine".into() };
        let power = bz::Cmd::SetPowered { adapter: "/a".into(), on: true };
        let search = || bz::Cmd::StartDiscovery("/a".into());
        bus_says(&mut a, [failed(alias), failed(search()), failed(power)]);
        a.connected("/a/cans".into(), Some("timed out".into()));
        let over = |a: &BtApp| a.parent(a.error.win()?);
        assert_eq!(over(&a), Some(PROPS), "a change from the sheet covers it");
        a.error.close();
        assert_eq!(over(&a), Some(WIZARD), "the search covers the wizard");
        let status = a.wizard.as_ref().map(|w| w.status());
        assert_eq!(status.as_deref(), Some("No devices were found."), "no search runs");
        a.error.close();
        assert_eq!(over(&a), Some(MAIN), "the adapter's covers the folder");
        a.error.close();
        assert_eq!(over(&a), Some(PROPS), "a connect covers its device's sheet");

        let mut ctx = test_ctx();
        a.event(PROPS, Event::CloseRequest, &mut ctx);
        assert!(!a.error.is_shown());
        bus_says(&mut a, [failed(search())]);
        a.event(WIZARD, Event::CloseRequest, &mut ctx);
        assert!(!a.error.is_shown());
    }

    fn rename_to_mine(a: &mut BtApp, ctx: &mut Ctx) -> bz::Cmd {
        let sheet = &mut a.props.as_mut().unwrap().sheet;
        sheet.open_mut().focus_id(props::NAME);
        sheet.key(form::Key::Edit(EditKey::SelectAll), None);
        sheet.key(form::Key::Edit(EditKey::Paste), None);
        a.event(PROPS, Event::Pasted("Mine".into()), ctx);
        bz::Cmd::SetAlias { device: "/a/cans".into(), alias: "Mine".into() }
    }

    #[test]
    fn a_sheet_with_changes_asks_before_another_device_s_takes_its_place() {
        let mut a = app();
        let mut s = snap(true);
        s.devices.push(Device { path: "/a/mouse".into(), alias: "Mouse".into(), ..cans(false) });
        a.snapshot_in(s);
        let mut ctx = test_ctx();
        a.open_props("/a/mouse");
        a.open_props("/a/cans");
        assert_eq!(props_title(&a).as_deref(), Some("Cans Properties"));
        rename_to_mine(&mut a, &mut ctx);
        for (answer, title) in [
            (key(keysym::RETURN, false), "Cans Properties"),
            (key(u32::from(b'd'), true), "Mouse Properties"),
        ] {
            a.open_props("/a/mouse");
            assert_eq!(props_title(&a).as_deref(), Some("Cans Properties"));
            let win = a.asking.win().expect("a question is up");
            a.event(win, answer, &mut ctx);
            assert_eq!(props_title(&a).as_deref(), Some(title));
            assert!(a.asking.is_empty());
        }
    }

    fn sheet_button_enabled(a: &BtApp, id: &str) -> bool {
        a.props.as_ref().unwrap().sheet.open().enabled(id).unwrap()
    }

    #[test]
    fn ok_on_a_rename_greys_the_sheet_until_bluez_answers_and_then_closes_it() {
        let (mut a, rx) = wired();
        let mut ctx = test_ctx();
        a.open_props("/a/cans");
        let alias = rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(rx.try_recv().ok(), Some(alias.clone()));
        assert!(a.props.is_some());
        assert!(!sheet_button_enabled(&a, form::OK));
        assert!(!sheet_button_enabled(&a, propsheet::APPLY));

        bus_says(&mut a, [ran(alias)]);
        assert!(a.props.is_none());
    }

    #[test]
    fn ok_on_a_rename_bluez_refuses_keeps_the_sheet_and_its_edit_under_the_error() {
        let (mut a, _rx) = wired();
        let mut ctx = test_ctx();
        a.open_props("/a/cans");
        let alias = rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(keysym::RETURN, false), &mut ctx);
        let failed = bz::BzMsg::Failed { cmd: alias.clone(), body: "I/O error: timed out".into() };
        bus_says(&mut a, [failed, ran(alias)]);

        let p = a.props.as_ref().expect("the sheet stays");
        assert_eq!(p.sheet.open().edit_text(props::NAME), "Mine");
        assert_eq!(p.window_title(), "Cans Properties");
        assert_eq!(a.error.win().and_then(|w| a.parent(w)), Some(PROPS));
        assert!(sheet_button_enabled(&a, propsheet::APPLY), "the rename can be sent again");
        assert!(sheet_button_enabled(&a, form::OK));
    }

    #[test]
    fn cancel_or_the_close_box_while_a_rename_waits_closes_the_sheet_once_bluez_answers() {
        for close in [key(keysym::ESCAPE, false), Event::CloseRequest] {
            let (mut a, _rx) = wired();
            let mut ctx = test_ctx();
            a.open_props("/a/cans");
            let alias = rename_to_mine(&mut a, &mut ctx);
            a.event(PROPS, key(u32::from(b'a'), true), &mut ctx);
            a.event(PROPS, close, &mut ctx);
            assert!(a.props.is_some(), "the sheet waits for BlueZ");

            bus_says(&mut a, [ran(alias)]);
            assert!(a.props.is_none());

            a.open_props("/a/cans");
            a.event(PROPS, key(keysym::RETURN, false), &mut ctx);
            assert!(a.props.is_none(), "OK with nothing to apply closes at once");
        }
    }

    #[test]
    fn an_applied_rename_greys_apply_and_ok_until_bluez_answers_it() {
        let (mut a, rx) = wired();
        let mut ctx = test_ctx();
        a.open_props("/a/cans");
        let alias = rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(u32::from(b'a'), true), &mut ctx);
        assert_eq!(rx.try_recv().ok(), Some(alias.clone()));
        assert!(!sheet_button_enabled(&a, form::OK));
        assert!(!sheet_button_enabled(&a, propsheet::APPLY));
        let p = a.props.as_mut().unwrap();
        assert_eq!(p.event(propsheet::Event::Ok), props::Outcome::None);

        bus_says(&mut a, [ran(alias)]);
        assert!(sheet_button_enabled(&a, form::OK));
        assert!(!sheet_button_enabled(&a, propsheet::APPLY), "nothing left to apply");
        repriseapp::check_bar_room_for_tests(&mut a, PROPS, &mut ctx);
    }

    fn props_title(a: &BtApp) -> Option<String> {
        let ctx = test_ctx();
        a.children(&ctx).into_iter().find(|c| c.id == PROPS).map(|c| c.title)
    }

    fn cans_as(alias: &str, trusted: bool, battery: u8) -> bz::BzMsg {
        let mut s = snap(true);
        s.devices[0].alias = alias.into();
        s.devices[0].trusted = trusted;
        s.devices[0].battery = Some(battery);
        bz::BzMsg::Snapshot(s)
    }

    #[test]
    fn a_sent_rename_titles_the_sheet_only_once_bluez_reports_the_new_name() {
        let (mut a, _rx) = wired();
        let mut ctx = test_ctx();
        a.open_props("/a/cans");
        let alias = rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(props_title(&a).as_deref(), Some("Cans Properties"));

        let (mut a, _rx) = wired();
        a.open_props("/a/cans");
        rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(u32::from(b'a'), true), &mut ctx);
        assert_eq!(props_title(&a).as_deref(), Some("Cans Properties"));
        bus_says(&mut a, [ran(alias)]);
        assert_eq!(props_title(&a).as_deref(), Some("Cans Properties"));
        bus_says(&mut a, [cans_as("Mine", false, 80)]);
        assert_eq!(props_title(&a).as_deref(), Some("Mine Properties"));

        bus_says(&mut a, [cans_as("Other", false, 80)]);
        assert_eq!(props_title(&a).as_deref(), Some("Other Properties"));
        let p = a.props.as_ref().unwrap();
        assert_eq!(p.sheet.open().edit_text(props::NAME), "Other");
    }

    #[test]
    fn a_snapshot_read_before_bluez_answered_keeps_the_sent_name_and_trust() {
        let (mut a, rx) = wired();
        let mut ctx = test_ctx();
        a.open_props("/a/cans");
        let alias = rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(u32::from(b'm'), true), &mut ctx);
        a.event(PROPS, key(u32::from(b'a'), true), &mut ctx);
        let trust = bz::Cmd::SetTrusted { device: "/a/cans".into(), on: true };
        let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(sent, [alias.clone(), trust.clone()]);

        bus_says(&mut a, [cans_as("Cans", false, 70), ran(alias), ran(trust)]);
        let page = a.props.as_ref().unwrap().sheet.open();
        assert_eq!(page.edit_text(props::NAME), "Mine");
        assert_eq!(page.checked(props::AUTO), Some(true));
        assert!(!sheet_button_enabled(&a, propsheet::APPLY));

        bus_says(&mut a, [cans_as("Other", false, 70)]);
        let page = a.props.as_ref().unwrap().sheet.open();
        assert_eq!(page.edit_text(props::NAME), "Other", "a later change shows");
        assert_eq!(page.checked(props::AUTO), Some(false));
    }

    #[test]
    fn a_snapshot_while_a_change_waits_keeps_it_for_a_failure() {
        let (mut a, rx) = wired();
        let mut ctx = test_ctx();
        a.open_props("/a/cans");
        let alias = rename_to_mine(&mut a, &mut ctx);
        a.event(PROPS, key(u32::from(b'm'), true), &mut ctx);
        a.event(PROPS, key(u32::from(b'a'), true), &mut ctx);
        let trust = bz::Cmd::SetTrusted { device: "/a/cans".into(), on: true };
        let sent: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(sent, [alias.clone(), trust.clone()]);

        bus_says(&mut a, [cans_as("Cans", false, 70)]);
        let page = a.props.as_ref().unwrap().sheet.open();
        assert_eq!(page.edit_text(props::NAME), "Mine");
        assert_eq!(page.checked(props::AUTO), Some(true));

        let failed = |cmd: &bz::Cmd| bz::BzMsg::Failed {
            cmd: cmd.clone(),
            body: "I/O error: timed out".into(),
        };
        bus_says(&mut a, [failed(&alias), ran(alias), failed(&trust), ran(trust)]);
        let page = a.props.as_ref().unwrap().sheet.open();
        assert_eq!(page.edit_text(props::NAME), "Mine");
        assert_eq!(page.checked(props::AUTO), Some(true));
        assert!(sheet_button_enabled(&a, propsheet::APPLY), "the change can be sent again");
    }

    #[test]
    fn delete_with_ctrl_or_alt_held_asks_nothing() {
        let mut a = app();
        a.snapshot_in(snap(true));
        a.devices.list.select_row(Some(0));
        let mut ctx = test_ctx();
        a.event(repriseapp::MAIN, key(keysym::DELETE, false), &mut ctx);
        assert!(a.asking.is_empty(), "a button has the keyboard");
        a.devices.list_focus = true;
        for (ctrl, alt) in [(true, true), (true, false), (false, true)] {
            for shift in [false, true] {
                let k = Event::Key(KeyInput {
                    sym: keysym::DELETE,
                    utf8: None,
                    mods: Mods { ctrl, shift, alt },
                    edit: None,
                });
                a.event(repriseapp::MAIN, k, &mut ctx);
                assert!(a.asking.is_empty(), "{ctrl} {shift} {alt}");
            }
        }
        a.event(repriseapp::MAIN, key(keysym::DELETE, false), &mut ctx);
        assert!(!a.asking.is_empty());
    }

    #[test]
    fn enter_on_a_device_connects_it_and_alt_enter_opens_its_properties() {
        let (mut a, rx) = wired();
        a.devices.list.select_row(Some(0));
        a.devices.list_focus = true;
        let mut ctx = test_ctx();
        a.event(repriseapp::MAIN, key(keysym::RETURN, false), &mut ctx);
        assert_eq!((connects(&rx), props_title(&a)), (1, None));
        a.event(repriseapp::MAIN, key(keysym::RETURN, true), &mut ctx);
        assert_eq!((connects(&rx), props_title(&a).as_deref()), (0, Some("Cans Properties")));
    }

    #[test]
    fn a_device_s_menu_connects_it_and_opens_its_properties() {
        let (mut a, rx) = wired();
        let mut ctx = test_ctx();
        let lay = tilelist::layout(&a.devices.list, a.devices.list_rect(), &ctx.theme.controls());
        let row = lay.slots.last().unwrap().rect;
        let mods = Mods::default();
        let press =
            PointerInput::Press { x: row.x + 9, y: row.y + 9, button: BTN_RIGHT, time: 0, mods };
        a.event(repriseapp::MAIN, Event::Pointer(press), &mut ctx);
        assert!(a.menu.is_some());
        a.event(repriseapp::MAIN, key(keysym::DOWN, false), &mut ctx);
        a.event(repriseapp::MAIN, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(connects(&rx), 1);

        a.event(repriseapp::MAIN, key(keysym::MENU, false), &mut ctx);
        a.event(repriseapp::MAIN, key(keysym::END, false), &mut ctx);
        a.event(repriseapp::MAIN, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(props_title(&a).as_deref(), Some("Cans Properties"), "the last row");
    }

    /// `trust` ticks the trust box first when there is one.
    fn accept(a: &mut BtApp, trust: bool) {
        let d = a.pair.as_mut().unwrap();
        for (id, on) in [(passkey::YES, true), (passkey::NO, false)] {
            if let Some(form::Control::Radio { checked, .. }) = d.form.control_mut(id) {
                *checked = on;
            }
        }
        if trust {
            d.form.set_check("trust", true);
        }
        let out = d.event(form::Event::Default);
        assert_eq!(out, pairdlg::Outcome::Answered(bz::Answer::Accept));
        a.pair_outcome(out);
    }

    #[test]
    fn an_accepted_pairing_trusts_the_device_only_when_started_here_or_ticked() {
        let (mut a, rx) = wired();
        let trusted = |rx: &async_channel::Receiver<bz::Cmd>| {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter(|c| {
                    matches!(c, bz::Cmd::SetTrusted { device, on: true } if device == "/a/cans")
                })
                .count()
        };
        let confirm = |a: &mut BtApp| {
            let (req, wait) = bz::AgentRequest::waiting("/a/cans", Ask::Confirm(7));
            a.agent(req);
            wait
        };
        let _wait = confirm(&mut a);
        accept(&mut a, false);
        assert!(a.pair.is_none());
        assert_eq!(trusted(&rx), 0, "nobody here started it: paired, not trusted");

        let _wait = confirm(&mut a);
        accept(&mut a, true);
        assert_eq!(trusted(&rx), 1, "the trust box ticked");

        let _wait = confirm(&mut a);
        let out = a.pair.as_mut().unwrap().event(form::Event::Cancel);
        a.pair_outcome(out);
        assert_eq!(trusted(&rx), 0, "refused: not trusted");

        a.toggle("/a/cans");
        let _wait = confirm(&mut a);
        accept(&mut a, false);
        assert_eq!(trusted(&rx), 1, "a Connect from Devices started it");
    }

    #[test]
    fn the_devices_lists_arrow_goes_cold_after_press_release_and_leave() {
        use reprisekit::pointer::Interaction;
        let mut a = app();
        let mut ctx = test_ctx();
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
        let mut s = snap(true);
        s.devices = (0..20)
            .map(|i| Device {
                path: format!("/a/d{i}"),
                alias: format!("Device {i}"),
                ..cans(false)
            })
            .collect();
        a.snapshot_in(s);
        let cm = ctx.theme.controls();
        let sb = tilelist::layout(&a.devices.list, devices::LIST, &cm)
            .scrollbar
            .expect("20 devices overflow the list");
        let (x, y) = (sb.x + 8, sb.y + 2);
        let ptr = |e| Event::Pointer(e);
        assert!(a.main_event(ptr(PointerInput::Motion { x, y }), &mut ctx).redraw);
        assert!(matches!(a.devices.list.bar_lit(), Some((_, Interaction::Hot))));
        let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods: Mods::default() };
        a.main_event(ptr(press), &mut ctx);
        a.main_event(ptr(PointerInput::Motion { x: 1, y: 1 }), &mut ctx);
        assert!(a.devices.list.bar.holding(), "off the list with the button down");
        a.main_event(ptr(PointerInput::Motion { x, y }), &mut ctx);
        assert!(matches!(a.devices.list.bar_lit(), Some((_, Interaction::Pressed))));
        let release = PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() };
        assert!(a.main_event(ptr(release), &mut ctx).redraw, "held to hot");
        let (ox, oy) = (devices::LIST.x + 20, devices::LIST.y + 20);
        assert!(a.main_event(ptr(PointerInput::Motion { x: ox, y: oy }), &mut ctx).redraw);
        assert_eq!(a.devices.list.bar_lit(), None, "moved off the bar");
        a.main_event(ptr(PointerInput::Motion { x, y }), &mut ctx);
        assert!(a.main_event(ptr(PointerInput::Leave), &mut ctx).redraw);
        assert_eq!(a.devices.list.bar_lit(), None, "left the window");
        let down = (x, sb.bottom() - 3);
        let main = repriseapp::MAIN;
        repriseapp::hold_arrow_for_tests(&mut a, main, down, &mut ctx, |a| a.devices.list.top);
        let last = Reader::Reveal { at: (ox, oy), row: 19, node: Default::default(), view: false };
        assert!(a.reader(main, last, &ctx));
    }

    #[test]
    fn the_wizards_list_arrow_goes_cold_after_press_release_and_leave() {
        let mut a = app();
        let mut ctx = test_ctx();
        ctx.size = wizard::CLIENT;
        ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
        a.snapshot_in(snap(true));
        a.open_wizard();
        let w = a.wizard.as_mut().unwrap();
        w.step = addwiz::Step::Search;
        w.list = tilelist::TileList::rows(30, 40);
        let cm = ctx.theme.controls();
        let sb = tilelist::layout(&w.list, addwiz::LIST, &cm)
            .scrollbar
            .expect("30 rows overflow the list");
        let (x, y) = (sb.x + 8, sb.y + 2);
        let ptr = |e| Event::Pointer(e);
        let lit = |a: &BtApp| a.wizard.as_ref().unwrap().list.bar_lit();
        assert!(a.wizard_event(ptr(PointerInput::Motion { x, y }), &ctx).redraw);
        assert!(lit(&a).is_some());
        let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods: Mods::default() };
        a.wizard_event(ptr(press), &ctx);
        a.wizard_event(ptr(PointerInput::Motion { x: 1, y: 1 }), &ctx);
        assert!(a.wizard.as_ref().unwrap().list.bar.holding(), "off the list with the button down");
        a.wizard_event(ptr(PointerInput::Motion { x, y }), &ctx);
        let release = PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() };
        assert!(a.wizard_event(ptr(release), &ctx).redraw);
        assert!(a.wizard_event(ptr(PointerInput::Leave), &ctx).redraw);
        assert_eq!(lit(&a), None);
        let (down, top) = ((x, sb.bottom() - 3), |a: &BtApp| a.wizard.as_ref().unwrap().list.top);
        repriseapp::hold_arrow_for_tests(&mut a, WIZARD, down, &mut ctx, top);
        let at = (addwiz::LIST.x + 20, addwiz::LIST.y + 20);
        let last = Reader::Reveal { at, row: 29, node: Default::default(), view: false };
        assert!(a.reader(WIZARD, last, &ctx));
    }

    #[test]
    fn the_name_field_copies_and_cuts() {
        let mut ctx = test_ctx();
        let mut a = app();
        a.snapshot_in(snap(true));
        a.open_props("/a/cans");
        let page = a.props.as_mut().unwrap().sheet.open_mut();
        page.focus_id("name");
        page.key(form::Key::Edit(EditKey::SelectAll));
        let ctrl = |ch: u8| Event::Key(KeyInput::pressed(u32::from(ch), None, Mods::CTRL));
        let name = |a: &BtApp| {
            let p = a.props.as_ref().unwrap();
            p.sheet.open().edit_text("name").to_string()
        };
        a.event(PROPS, ctrl(b'c'), &mut ctx);
        let copy = repriseapp::keys::take_clipboard_for_tests().copy;
        assert_eq!(copy.as_deref(), Some("Cans"));
        assert_eq!(name(&a), "Cans", "a copy leaves the field");
        a.event(PROPS, ctrl(b'x'), &mut ctx);
        let cut = repriseapp::keys::take_clipboard_for_tests().copy;
        assert_eq!(cut.as_deref(), Some("Cans"));
        assert_eq!(name(&a), "", "a cut empties the field");
    }

    #[test]
    fn the_devices_list_scrolls_and_clips_with_a_short_page() {
        let mut a = app();
        let mut ctx = test_ctx();
        let mut s = snap(true);
        s.devices = (0..20)
            .map(|i| Device {
                path: format!("/a/d{i}"),
                alias: format!("Device {i}"),
                ..cans(false)
            })
            .collect();
        a.snapshot_in(s);
        ctx.size = (devices::CLIENT.0, 150);
        a.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        let px = ctx.theme.fonts.size_px;
        let bar = a.devices.sheet.layout(&ctx.text, px).bar.expect("the page scrolls");
        let wheel = PointerInput::Scroll { x: bar.x + 2, y: bar.y + bar.height / 2, rows: 3 };
        a.event(MAIN, Event::Pointer(wheel), &mut ctx);
        let (_, dy) = a.devices.sheet.page_offset();
        assert!(dy < 0);
        assert_eq!(a.devices.list_rect().y, devices::LIST.y + dy);
        let clip = a.devices.sheet.page_clip(&ctx.text, px).unwrap();
        assert!(a.devices.list_rect().y < clip.y);

        let draw = |a: &mut BtApp| {
            let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
            a.draw(MAIN, &mut c, &ctx);
            c
        };
        let first = draw(&mut a);
        let list = a.devices.list_rect();
        a.devices.list.scroll(2, list, reprisekit::theme::TextUnits::ONE);
        let scrolled = draw(&mut a);
        let outside = |x: i32, y: i32| !clip.contains(x, y);
        let (w, h) = (ctx.size.0, ctx.size.1);
        let pts = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        assert!(
            pts.clone()
                .filter(|&(x, y)| outside(x, y))
                .all(|(x, y)| first.get(x, y) == scrolled.get(x, y)),
            "nothing of the list draws outside the page"
        );
        assert!(
            pts.filter(|&(x, y)| clip.contains(x, y))
                .any(|(x, y)| first.get(x, y) != scrolled.get(x, y)),
            "the list draws inside it"
        );
        repriseapp::check_bar_room_for_tests(&mut a, MAIN, &mut ctx);
    }

    #[test]
    fn at_200_percent_in_a_short_client_the_list_gives_up_height_and_the_buttons_stay_on_the_page()
    {
        let mut a = app();
        let mut ctx = test_ctx();
        ctx.text_size = 200;
        ctx.theme = Theme::default().with_text_size(200);
        let u = ctx.theme.text;
        let full = u.size(devices::CLIENT);
        ctx.size = (full.0, full.1 - 222);
        let mut s = snap(true);
        s.devices = (0..2)
            .map(|i| Device {
                path: format!("/a/d{i}"),
                alias: format!("Device {i}"),
                ..cans(false)
            })
            .collect();
        a.snapshot_in(s);
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        a.draw(MAIN, &mut c, &ctx);
        a.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        let px = ctx.forms().fonts.size_px;
        let lay = a.devices.sheet.layout(&ctx.text, px);
        assert_eq!(lay.page.bottom(), ctx.size.1 - u.len(36), "the page is cut short");
        assert_eq!(lay.bar, None, "the Devices page does not scroll");
        let page = &a.devices.sheet.pages[devices::TAB_DEVICES];
        for id in [devices::ADD, devices::REMOVE, devices::CONNECT, devices::PROPS] {
            let r = page.rect(id).unwrap();
            assert!(r.bottom() <= lay.page.bottom() - 2, "{id} {r:?} on {:?}", lay.page);
        }
        let list = a.devices.list_rect();
        assert!(list.y > lay.page.y && list.bottom() < page.rect(devices::ADD).unwrap().y);
        assert_eq!(a.devices.list.top, 0, "the list shows from its first row");
        ctx.size = full;
        a.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        assert_eq!(
            a.devices.list_rect(),
            a.devices.sheet.on_page(devices::LIST),
            "a whole client gives it back"
        );
    }

    #[test]
    fn at_200_percent_the_device_tiles_grow_with_the_page() {
        let mut a = app();
        let mut ctx = test_ctx();
        ctx.text_size = 200;
        ctx.theme = Theme::default().with_text_size(200);
        let u = ctx.theme.text;
        ctx.size = u.size(devices::CLIENT);
        let mut s = snap(true);
        s.devices = (0..2)
            .map(|i| Device {
                path: format!("/a/d{i}"),
                alias: format!("Device {i}"),
                ..cans(false)
            })
            .collect();
        a.snapshot_in(s);
        a.event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
        let mut c = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        a.draw(MAIN, &mut c, &ctx);
        let list = a.devices.list_rect();
        assert_eq!(list.width, u.rect(devices::LIST).width);
        let cm = ctx.theme.controls();
        let lay = tilelist::layout(&a.devices.list, list, &cm);
        let last = lay.slots.last().expect("a tile");
        assert_eq!(last.rect.height, u.len(tilelist::TILE_H));
        // The tile's icon is the 32 px one doubled, 8 px in and centred down the row.
        let small = a.icons.get(a.devices.rows[1].kind);
        let (x0, y0) = (last.rect.x + 8, last.rect.y + (last.rect.height - 64) / 2);
        for y in 0..small.height as i32 {
            for x in 0..small.width as i32 {
                let px = small.get(x, y);
                if px >> 24 == 0xff {
                    assert_eq!(c.get(x0 + 2 * x + 1, y0 + 2 * y + 1), px, "({x}, {y})");
                }
            }
        }
        let (x, y) = (last.rect.x + 60, last.rect.bottom() - 4);
        let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods: Mods::default() };
        a.main_event(Event::Pointer(press), &mut ctx);
        assert_eq!(a.devices.list.selected, Some(last.entry));
    }

    pub(crate) fn test_ctx() -> Ctx {
        Ctx::new(
            Theme::default(),
            TextRenderer::load(&FontConfig::default()).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::waker(),
        )
        .with_size(devices::CLIENT)
    }

    fn offer(transfer: &str) -> (bz::Offer, async_channel::Receiver<bool>) {
        let (done, wait) = async_channel::bounded(1);
        let o = bz::Offer {
            transfer: transfer.into(),
            sender: "Pixel (AA:BB:CC:DD:EE:01)".into(),
            name: "holiday.jpg".into(),
            size: Some(1000),
            done: Some(done),
        };
        (o, wait)
    }

    fn key(sym: u32, alt: bool) -> Event {
        Event::Key(KeyInput {
            sym,
            utf8: None,
            mods: Mods { alt, ..Default::default() },
            edit: alt.then(|| EditKey::Insert(char::from_u32(sym).unwrap_or('?').to_string())),
        })
    }

    #[test]
    fn the_pairing_box_and_the_file_offer_are_the_device_prompts() {
        let ctx = test_ctx();
        let mut a = app();
        a.snapshot_in(snap(true));
        a.open_props("/a/cans");
        a.open_wizard();
        a.agent(bz::AgentRequest::shown("/a/other", Ask::Authorize));
        let (o, _wait) = offer("/t/0");
        a.offer_in(o);
        let prompts: Vec<_> = (a.children(&ctx).into_iter())
            .filter(|c| a.caption(c.id) == Caption::Device)
            .map(|c| c.title)
            .collect();
        assert_eq!(prompts, ["Bluetooth Pairing Request", "Bluetooth File Transfer"]);
        assert_eq!(a.caption(MAIN), Caption::Window, "the devices window stacks as usual");
    }

    #[test]
    fn the_run_question_starts_on_cancel_and_run_opens_only_the_file_it_showed() {
        let dir = std::env::temp_dir().join(format!("reprise-bt-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.file("setup.exe", "MZ");
        let ran = dir.join("ran");
        let mut ctx = test_ctx();
        let mut a = app();
        let open = Opening { argv: vec!["touch".into(), ran.clone().into()], app: None, dir: None };
        let handoff = || Event::Handoff(Handoff::default());
        let gone = Opening { argv: vec!["/nonexistent/viewer".into()], ..open.clone() };
        a.running.push_back(Received {
            path: path.clone(),
            question: Question::new(&path, Asked::Typed),
            open: gone,
        });
        a.event(repriseapp::MAIN, handoff(), &mut ctx);
        reprisebus::testbus::until("the box says that it did not start", || {
            a.event(repriseapp::MAIN, Event::Wake, &mut ctx);
            a.error.shown().is_some_and(|b| b.fields.text.contains("Cannot run viewer"))
        });
        a.error = NoticeBox::default();

        let pick_run = |a: &mut BtApp, ctx: &mut Ctx| {
            a.ask_run(&path, open.clone());
            let win = a.run.win().expect("its window");
            a.event(win, key(u32::from('r'), true), ctx)
        };
        a.ask_run(&path, open.clone());
        let (b, _) = a.run.up().expect("the question is up");
        assert_eq!(b.title, "Open File");
        assert_eq!(b.fields.buttons, ["&Run", "Cancel"]);
        assert_eq!(b.fields.default, 1, "Cancel is the default");
        assert!(b.fields.text.contains("\"setup.exe\" is a program"));
        let win = a.run.win().expect("its window");
        assert!(a.children(&ctx).iter().any(|c| c.id == win));
        let reply = a.event(win, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(reply.handoffs, 0, "Enter cancels");
        assert!(a.run.is_empty());

        let reply = pick_run(&mut a, &mut ctx);
        assert_eq!(reply.handoffs, 1, "Alt+R asks for a token");
        assert!(a.run.is_empty());
        // Past the change time's granularity.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, "MZ swapped").unwrap();
        a.event(repriseapp::MAIN, handoff(), &mut ctx);
        let refused = a.error.shown().expect("the box says so");
        assert!(refused.fields.text.contains("setup.exe"));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!ran.exists(), "a file swapped under the box does not start");

        pick_run(&mut a, &mut ctx);
        a.event(repriseapp::MAIN, handoff(), &mut ctx);
        let end = std::time::Instant::now() + reprisebus::testbus::CEILING;
        while !ran.exists() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(ran.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_offer_prompt_starts_on_decline_and_accept_answers_yes() {
        let ctx = test_ctx();
        let mut a = app();
        let (o, wait) = offer("/t/0");
        a.offer_in(o);
        assert!(a.children(&ctx).iter().any(|c| c.id == OFFER));
        armed_offer(&mut a);
        a.offer_event(key(keysym::RETURN, false));
        assert_eq!(wait.try_recv(), Ok(false));
        assert!(a.offer.is_none());
        let (o, wait) = offer("/t/1");
        a.offer_in(o);
        armed_offer(&mut a);
        a.offer_event(key(u32::from('a'), true));
        assert_eq!(wait.try_recv(), Ok(true));
    }

    #[test]
    fn the_offer_box_gives_a_screen_reader_its_own_buttons() {
        let ctx = test_ctx();
        let mut a = app();
        let (o, _wait) = offer("/t/0");
        a.offer_in(o);
        let mut tree = Tree::window(&tr!("offer-title"), (300, 150));
        a.access(OFFER, &mut tree, &ctx);
        for button in ["Accept", "Decline"] {
            let named = tree.nodes().any(|(_, n)| n.label() == Some(button));
            assert!(named, "{button}");
        }
    }

    fn armed_offer(a: &mut BtApp) {
        let (_, b) = a.offer.as_mut().expect("an offer box");
        b.consent_focused(std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM);
    }

    fn bare(ch: char) -> Event {
        Event::Key(KeyInput {
            sym: u32::from(ch),
            utf8: None,
            mods: Default::default(),
            edit: Some(EditKey::Insert(ch.to_string())),
        })
    }

    #[test]
    fn a_bare_letter_or_an_early_key_leaves_the_offer_box_open() {
        let mut a = app();
        let (o, wait) = offer("/t/0");
        a.offer_in(o);
        a.offer_event(Event::Focus(true));
        a.offer_event(key(u32::from('a'), true));
        assert!(a.offer.is_some(), "Alt+A right after the box took the keyboard");
        armed_offer(&mut a);
        a.offer_event(bare('a'));
        assert!(a.offer.is_some(), "a bare a");
        assert!(wait.try_recv().is_err(), "unanswered");
    }

    #[test]
    fn a_queued_offer_waits_again_in_the_same_window() {
        let mut a = app();
        let (first, w1) = offer("/t/0");
        let (second, w2) = offer("/t/1");
        a.offer_in(first);
        a.offer_in(second);
        armed_offer(&mut a);
        a.offer_event(key(u32::from('d'), true));
        assert_eq!(w1.try_recv(), Ok(false));
        a.offer_event(key(u32::from('a'), true));
        assert!(w2.try_recv().is_err(), "the second ignores Alt+A at once");
        let Event::Key(k) = key(u32::from('a'), true) else { unreachable!() };
        a.offer_event(Event::KeyUp(k));
        armed_offer(&mut a);
        a.offer_event(key(u32::from('a'), true));
        assert_eq!(w2.try_recv(), Ok(true), "and takes it after the wait");
    }

    #[test]
    fn a_second_offer_waits_and_a_given_up_one_closes() {
        let mut a = app();
        let (first, _w1) = offer("/t/0");
        let (second, w2) = offer("/t/1");
        a.offer_in(first);
        a.offer_in(second);
        assert_eq!(a.offer_queue.len(), 1);
        a.offer_gone("/t/0");
        assert_eq!(a.offer.as_ref().map(|(o, _)| o.transfer.as_str()), Some("/t/1"));
        a.offer_gone("/t/1");
        assert!(a.offer.is_none());
        assert!(w2.try_recv().is_err(), "closed unanswered declines");
    }

    #[test]
    fn a_received_file_keeps_its_path_for_the_balloon_buttons() {
        let mut a = app();
        a.tray = Some(reprisetray::TrayHandle::recording().0);
        let (tx, bz) = std::sync::mpsc::channel();
        a.bz_rx = Some(bz);
        let path = |name: &str| PathBuf::from("/nowhere").join(name);
        tx.send(bz::BzMsg::Received { path: path("a.jpg"), sender: None }).unwrap();
        tx.send(bz::BzMsg::Kept { path: path("b.jpg"), why: "The drive is full.".into() }).unwrap();
        a.wake();
        assert_eq!(a.received, HashMap::from([(0, path("a.jpg")), (1, path("b.jpg"))]));
        assert_eq!(
            tray::translate(reprisetray::Msg::BalloonButton(0, 1), &a.snapshot),
            Some(tray::TrayMsg::Balloon(0, 1))
        );
    }

    #[test]
    fn a_file_on_its_way_shows_in_the_tray_and_its_row_stops_it() {
        let (mut a, rx) = wired();
        let (clicks, msgs) = std::sync::mpsc::channel();
        a.msgs = Some(msgs);
        let (tray, sent) = reprisetray::TrayHandle::recording();
        a.tray = Some(tray);
        let (tx, bz) = std::sync::mpsc::channel();
        a.bz_rx = Some(bz);
        let on_its_way = |name: &str, size| bz::Transfer {
            path: format!("/{name}"),
            name: name.into(),
            size,
            got: 40,
        };
        let list = vec![on_its_way("holiday.mp4", Some(100)), on_its_way("notes", None)];
        tx.send(bz::BzMsg::Receiving(list)).unwrap();
        tx.send(bz::BzMsg::Snapshot(snap(true))).unwrap();
        a.wake();
        let shown = sent.shown().unwrap();
        let rows: Vec<&str> = shown.nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            rows[..5],
            [
                "Receiving holiday.mp4, 40%",
                "Stop receiving",
                "",
                "Receiving notes",
                "Stop receiving"
            ]
        );
        let tip = "\nReceiving holiday.mp4, 40%\nReceiving notes";
        assert!(shown.tip.ends_with(tip), "{}", shown.tip);
        let stop = tray::TrayMsg::StopReceiving("/notes".into());
        clicks.send((reprisetray::Rows::clicked(&stop), None)).unwrap();
        a.wake();
        let sent = std::iter::from_fn(|| rx.try_recv().ok()).last();
        assert_eq!(sent, Some(bz::Cmd::StopReceiving("/notes".into())));
    }

    #[test]
    fn a_program_that_is_ended_declines_the_open_offer_and_stops_its_transfers() {
        let (mut a, rx) = wired();
        let (done, answer) = async_channel::bounded(1);
        a.offer_queue.push_back(bz::Offer {
            transfer: "/t".into(),
            sender: "Pixel".into(),
            name: "holiday.mp4".into(),
            size: None,
            done: Some(done),
        });
        repriseapp::Extended::emergency(&mut a);
        assert!(answer.is_closed());
        let sent = std::iter::from_fn(|| rx.try_recv().ok()).last();
        assert_eq!(sent, Some(bz::Cmd::Quit));
    }

    #[test]
    fn an_option_config_toml_does_not_take_is_told_and_stays_to_apply() {
        let dir = std::env::temp_dir().join(format!("reprise-bt-config-{}", std::process::id()));
        let config = dir.file("config.toml", "[bluetooth");
        let (mut a, rx) = wired();
        a.devices.set_obex(true);
        let page = &mut a.devices.sheet.pages[devices::TAB_OPTIONS];
        page.set_check("receive_files", true);
        let changed = form::Event::Changed("receive_files");
        a.devices.event(propsheet::Event::Page(devices::TAB_OPTIONS, changed));
        reprisefs::configfile::set_path(Some(config));
        let ok = a.devices.event(propsheet::Event::Ok);
        let reply = a.outcome(ok);
        reprisefs::configfile::set_path(None);
        assert!(!reply.quit && !a.hidden);
        assert!(a.error.is_shown());
        assert!(matches!(
            a.devices.event(propsheet::Event::Ok),
            devices::Outcome::ApplyAndClose(..)
        ));
        let sent = std::iter::from_fn(|| rx.try_recv().ok());
        assert_eq!(sent.filter(|c| matches!(c, bz::Cmd::Receive { .. })).count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apply_writes_only_the_options_changed_in_the_window() {
        let dir = std::env::temp_dir().join(format!("reprise-bt-apply-{}", std::process::id()));
        let config = dir.file("config.toml", "[bluetooth]\nreceive_files = true\n");
        let (mut a, rx) = wired();
        let page = &mut a.devices.sheet.pages[devices::TAB_OPTIONS];
        page.spin_mut("battery_warning").unwrap().set(40);
        let changed = form::Event::Changed("battery_warning");
        a.devices.event(propsheet::Event::Page(devices::TAB_OPTIONS, changed));
        let mut off = snap(true);
        off.adapter.as_mut().unwrap().powered = false;
        a.snapshot_in(off);
        assert_eq!(a.devices.sheet.pages[devices::TAB_OPTIONS].checked("power"), Some(false));
        reprisefs::configfile::set_path(Some(config.clone()));
        let apply = a.devices.event(propsheet::Event::Apply);
        a.outcome(apply);
        reprisefs::configfile::set_path(None);
        let text = std::fs::read_to_string(config).unwrap();
        assert_eq!(text, "[bluetooth]\nreceive_files = true\nbattery_warning = 40\n");
        assert_eq!(std::iter::from_fn(|| rx.try_recv().ok()).next(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_switch_that_bluez_refuses_goes_back_to_what_is() {
        for id in ["power", "discoverable"] {
            let (mut a, rx) = wired();
            let page = &mut a.devices.sheet.pages[devices::TAB_OPTIONS];
            let was = page.checked(id).unwrap();
            page.set_check(id, !was);
            let changed = form::Event::Changed(id);
            a.devices.event(propsheet::Event::Page(devices::TAB_OPTIONS, changed));
            let apply = a.devices.event(propsheet::Event::Apply);
            a.outcome(apply);
            let cmd = rx.try_recv().unwrap();
            let refused = bz::BzMsg::Failed { cmd: cmd.clone(), body: "Busy.".into() };
            bus_says(&mut a, [refused, ran(cmd)]);
            let page = &a.devices.sheet.pages[devices::TAB_OPTIONS];
            assert_eq!(page.checked(id), Some(was), "{id}");
            assert!(a.devices.blank_text().is_none(), "{id}: the list shows the devices");
        }
    }

    #[test]
    fn closing_the_window_drops_the_options_that_were_not_applied() {
        let (mut a, _rx) = wired();
        let page = &mut a.devices.sheet.pages[devices::TAB_OPTIONS];
        let was = page.checked("power");
        page.set_check("power", was != Some(true));
        let changed = form::Event::Changed("power");
        let tab = devices::TAB_OPTIONS;
        a.devices.event(propsheet::Event::Page(tab, changed));
        a.event(repriseapp::MAIN, Event::CloseRequest, &mut test_ctx());
        let page = &a.devices.sheet.pages[devices::TAB_OPTIONS];
        assert_eq!(page.checked("power"), was);
    }

    #[test]
    fn a_tray_row_hands_its_token_to_the_window_it_opens_and_drops_it_with_none() {
        let mut a = app();
        a.snapshot_in(snap(true));
        let handoff = Handoff { token: Some("t".into()), by_key: false };
        let (tx, rx) = std::sync::mpsc::channel();
        a.msgs = Some(rx);
        let mut wake = |row| {
            tx.send((reprisetray::Rows::clicked(&row), Some(handoff.clone()))).unwrap();
            a.wake().activate
        };
        assert_eq!(wake(tray::TrayMsg::Add), Some((WIZARD, handoff.clone())));
        assert_eq!(wake(tray::TrayMsg::TogglePower), None);
    }
}
