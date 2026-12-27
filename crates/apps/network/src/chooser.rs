use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use repriseapp::ctxmenu::{self, Popup, Step};
use repriseapp::{BTN_LEFT, BTN_RIGHT, Ctx, KeyInput};
use reprisebus::airplane::Mode;
use reprisekit::access::{self, ROOT, Tree};
use reprisekit::art::signalbars;
use reprisekit::classic::widgets::{BUTTON_H, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::taskpane::{self, Body, Section, TaskPane};
use reprisekit::controls::tilelist::{self, Press, TileList};
use reprisekit::look::Paint;
use reprisekit::pointer::{Click, DoubleClick};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::Align;
use reprisekit::textedit::keysym::{self, SPACE};
use reprisekit::theme::{Color, TextUnits};
use reprisekit::tr;

use crate::nm;
use crate::tray::signal_word;

pub const CLIENT: (i32, i32) = (600, 440);
pub const ROW_H: i32 = 52;

const PANE_W: i32 = 180;
const BODY_X: i32 = PANE_W + 12;
const HEAD_Y: i32 = 12;
const INTRO_Y: i32 = 34;
/// A narrower body wraps to more and moves the list down.
const INTRO_ROWS: i32 = 2;
const LIST_Y: i32 = 70;
const BTN_W: i32 = 88;
const BTN_Y: i32 = CLIENT.1 - 12 - BUTTON_H;
const BTN_X: i32 = CLIENT.0 - 12 - BTN_W;
const LIST_H: i32 = BTN_Y - 8 - LIST_Y;

/// `client` is at 100%.
const fn button_rect(client: (i32, i32)) -> Rect {
    Rect::new(client.0 - (CLIENT.0 - BTN_X), client.1 - (CLIENT.1 - BTN_Y), BTN_W, BUTTON_H)
}

const fn body_w(client: (i32, i32)) -> i32 {
    client.0 - BODY_X - 12
}

/// Keeps one row however short the client is.
const fn list_rect(client: (i32, i32), intro_rows: i32) -> Rect {
    let b = button_rect(client);
    let y = LIST_Y + (intro_rows - INTRO_ROWS) * LINE_H;
    let h = b.y - (BTN_Y - LIST_H) - (y - LIST_Y);
    let least = ROW_H + 4;
    Rect::new(BODY_X, y, b.x + BTN_W - BODY_X, if h > least { h } else { least })
}

const TEXT_X: i32 = 9;
const NAME_Y: i32 = 9;
const CAPTION_Y: i32 = 28;
const LOCK_W: i32 = 11;
const BARS_RIGHT: i32 = 8;
const STAR_W: i32 = 10;
const TAG_GAP: i32 = 8;

fn hidden_row() -> String {
    tr!("chooser-hidden-network")
}

const PADLOCK: [&str; 9] = [
    "..###..", ".#...#.", ".#...#.", "#######", "#######", "##...##", "##...##", "#######",
    "#######",
];
const STAR: [&str; 7] =
    ["...#...", "...#...", "#######", ".#####.", "..###..", ".##.##.", "##...##"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Connect {
        ap: String,
        ssid: nm::Ssid,
        security: nm::Security,
        needs_key: bool,
    },
    /// The last row: join a network that is in no scan.
    Hidden,
    Disconnect,
    /// Delete the saved profile of `ssid`: "Forget this network" in a row's menu.
    Forget(nm::Ssid),
    Properties(nm::Ssid),
    Rescan,
    CreateHotspot,
    WifiOn,
    /// Show the Network Connections folder.
    Connections,
    Close,
}

/// The longest a dropped network's row is kept with no scan ending.
const KEEP_MAX: Duration = Duration::from_secs(60);

/// One per SSID; `ap` is the strongest access point carrying it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetRow {
    pub ap: nm::AccessPoint,
    pub tag: String,
}

impl NetRow {
    /// Whether the button and the menu act on it. A WEP network joins only through a saved profile
    /// of its kind, since this applet builds none.
    pub fn joinable(&self) -> bool {
        let saved = |kinds: &[&str]| {
            (self.ap.profiles.first()).is_some_and(|p| kinds.contains(&p.key_mgmt.as_str()))
        };
        self.ap.active
            || match self.ap.security {
                nm::Security::Wep => saved(&["none", "ieee8021x"]),
                _ => true,
            }
    }
}

pub fn rows_for(w: &nm::Wifi, state: nm::State, connecting: &Option<nm::Ssid>) -> Vec<NetRow> {
    let mut rows: Vec<NetRow> = Vec::new();
    let mut by_ssid: HashMap<&nm::Ssid, usize> = HashMap::new();
    for ap in w.aps.iter().filter(|ap| !ap.ssid.is_empty()) {
        match by_ssid.get(&ap.ssid) {
            Some(&i) => {
                let row = &mut rows[i].ap;
                row.known |= ap.known;
                row.keyless |= ap.keyless;
                row.manual |= ap.manual;
                row.active |= ap.active;
                if ap.strength > row.strength {
                    row.path.clone_from(&ap.path);
                    row.strength = ap.strength;
                    row.security = ap.security;
                }
            }
            None => {
                by_ssid.insert(&ap.ssid, rows.len());
                rows.push(NetRow { ap: ap.clone(), tag: String::new() });
            }
        }
    }
    for row in &mut rows {
        row.tag = tag(row, state, connecting);
    }
    sort_rows(&mut rows);
    rows
}

/// By the bars drawn last, so a strength that wavers inside one bar moves no row.
fn sort_rows(rows: &mut [NetRow]) {
    rows.sort_by(|a, b| {
        let (a, b) = (&a.ap, &b.ap);
        b.active
            .cmp(&a.active)
            .then(b.known.cmp(&a.known))
            .then(signalbars::five(b.strength).cmp(&signalbars::five(a.strength)))
            .then(a.ssid.cmp(&b.ssid))
    });
}

/// The network being dialled wins over the one NetworkManager still calls active, which the device
/// is leaving. A connect started elsewhere (`nmcli`) dials the device's own access point.
fn tag(row: &NetRow, state: nm::State, connecting: &Option<nm::Ssid>) -> String {
    let dialled = match connecting {
        Some(ssid) => *ssid == row.ap.ssid,
        None => row.ap.active,
    };
    if state == nm::State::Connecting && dialled {
        return tr!("folder-connecting");
    }
    if row.ap.active {
        return tr!("folder-connected");
    }
    if row.ap.known && row.ap.manual {
        return tr!("chooser-manual");
    }
    if row.ap.known {
        return tr!("chooser-automatic");
    }
    String::new()
}

/// A WEP network that isn't [`NetRow::joinable`] needs a profile this applet cannot build, so it
/// sends the user to NetworkManager's own editor.
pub fn caption(sec: nm::Security, joinable: bool) -> String {
    match sec {
        nm::Security::Open => tr!("chooser-security-open"),
        nm::Security::Owe => tr!("chooser-security-owe"),
        nm::Security::Psk => tr!("chooser-security-wpa2"),
        nm::Security::Sae => tr!("chooser-security-wpa3"),
        nm::Security::Enterprise => tr!("chooser-security-enterprise"),
        nm::Security::Wep if joinable => tr!("chooser-security-wep-saved"),
        nm::Security::Wep => tr!("chooser-security-configure"),
    }
}

pub struct Chooser {
    pub device_path: String,
    /// The window's title.
    pub name: String,
    pub pane: TaskPane,
    pub rows: Vec<NetRow>,
    pub list: TileList,
    pub connecting: Option<nm::Ssid>,
    /// Saved networks whose last join failed on the key: Connect asks for a new one.
    pub refused: HashSet<nm::Ssid>,
    pub button: Form,
    intro: Form,
    pub units: TextUnits,
    /// At 100% ([`Chooser::fit`]).
    client: (i32, i32),
    /// At least [`INTRO_ROWS`], or 0 while the intro is left out.
    intro_rows: i32,
    pub popup: Option<Popup<RowAct>>,
    /// The pointer is over the list: a refresh keeps the rows in place, so a click lands on the
    /// network it was aimed at.
    held: bool,
    /// Of the button: the network can be up by the second press of a double click on Connect.
    clicks: DoubleClick<()>,
    /// None once it left the window and its row menu.
    pointer: Option<(i32, i32)>,
    /// The radio's `LastScan` at the last refresh. NetworkManager drops a network it has not
    /// heard from in a while, even with no scan since: its row stays until a scan ends.
    scan: Option<i64>,
    /// `scan` as the list opened or the radio came on: until it changes, no scan has ended since.
    scan_before: Option<i64>,
    /// Why there are no rows, empty while there are.
    blank: String,
    /// When each row NetworkManager dropped began to be kept ([`Chooser::kept`]).
    kept_since: HashMap<nm::Ssid, Instant>,
}

impl Chooser {
    pub fn new(d: &nm::Device, units: TextUnits) -> Chooser {
        let intro = tr!("chooser-intro");
        let mut c = Chooser {
            device_path: d.path.clone(),
            name: d.shell_name.clone(),
            pane: TaskPane { sections: pane_sections(d), ..Default::default() },
            rows: Vec::new(),
            list: TileList::new(ROW_H),
            connecting: None,
            refused: HashSet::new(),
            button: Form::new(vec![Item::new(
                "connect",
                Rect::new(BTN_X, BTN_Y, BTN_W, BUTTON_H),
                Control::Button { label: tr!("folder-connect"), enabled: false, default: true },
            )]),
            intro: Form::new(vec![Item::lines_at(
                "intro",
                BODY_X,
                INTRO_Y,
                body_w(CLIENT),
                &intro.lines().collect::<Vec<_>>(),
            )]),
            units,
            client: CLIENT,
            intro_rows: INTRO_ROWS,
            popup: None,
            held: false,
            clicks: DoubleClick::default(),
            pointer: None,
            scan: None,
            scan_before: None,
            blank: String::new(),
            kept_since: HashMap::new(),
        };
        c.refresh(d);
        c
    }

    pub fn refresh(&mut self, d: &nm::Device) {
        self.refresh_at(d, Instant::now());
    }

    fn refresh_at(&mut self, d: &nm::Device, now: Instant) {
        self.name.clone_from(&d.shell_name);
        if let Some(tasks) = self.pane.sections.first_mut() {
            tasks.body = Body::Links(task_links(d));
        }
        self.pane.settle_focus();
        if matches!(d.state, nm::State::Connected | nm::State::Failed) {
            self.connecting = None;
        }
        let mut rows = match &d.wifi {
            Some(w) => rows_for(w, d.state, &self.connecting),
            None => Vec::new(),
        };
        let scan = (d.wifi.as_ref()).map(|w| w.last_scan).filter(|&s| s >= 0);
        let on = !matches!(d.state, nm::State::Unmanaged | nm::State::Unavailable);
        let kept = match &d.wifi {
            Some(w) if on && d.hotspot.is_none() && scan.is_some() && scan == self.scan => {
                self.kept(w, &rows, d.state, now)
            }
            _ => Vec::new(),
        };
        self.kept_since.retain(|ssid, _| kept.iter().any(|r| r.ap.ssid == *ssid));
        if !kept.is_empty() {
            rows.extend(kept);
            sort_rows(&mut rows);
        }
        self.scan = scan;
        // NetworkManager stamps the very first scan as it starts.
        if !on || self.scan_before.is_none() {
            self.scan_before = scan;
        }
        self.blank = match rows.is_empty() {
            true => self.blank_line(d),
            false => String::new(),
        };
        if self.held {
            let was = |r: &NetRow| self.rows.iter().position(|o| o.ap.ssid == r.ap.ssid);
            rows.sort_by_key(|r| was(r).unwrap_or(usize::MAX));
        }
        self.set_rows(rows);
    }

    fn blank_line(&self, d: &nm::Device) -> String {
        match d.off() {
            Some(Mode::Off | Mode::On) => tr!("chooser-wifi-off"),
            Some(Mode::Killed) => tr!("nm-wifi-held"),
            None if !d.managed => tr!("status-disabled"),
            None if self.scan == self.scan_before => tr!("chooser-looking"),
            None => tr!("chooser-none-in-range"),
        }
    }

    /// The rows NetworkManager dropped, but those forgotten since or kept past [`KEEP_MAX`].
    fn kept(
        &mut self,
        w: &nm::Wifi,
        rows: &[NetRow],
        state: nm::State,
        now: Instant,
    ) -> Vec<NetRow> {
        let mut out = Vec::new();
        for row in self.rows.iter().filter(|o| !rows.iter().any(|r| r.ap.ssid == o.ap.ssid)) {
            let since = *self.kept_since.entry(row.ap.ssid.clone()).or_insert(now);
            let saved = w.saved.get(&row.ap.ssid);
            if now.duration_since(since) > KEEP_MAX || (row.ap.known && saved.is_none()) {
                continue;
            }
            let mut row = row.clone();
            row.ap = nm::AccessPoint { path: "/".into(), active: false, ..row.ap };
            if let Some(s) = saved {
                row.ap.known = true;
                row.ap.keyless = !s.has_key;
                row.ap.manual = s.manual;
                row.ap.profiles.clone_from(&s.profiles);
            }
            row.tag = tag(&row, state, &self.connecting);
            out.push(row);
        }
        out
    }

    /// The picked network stays picked wherever it moved.
    fn set_rows(&mut self, rows: Vec<NetRow>) {
        let ssid = self.selected().map(|r| r.ap.ssid.clone());
        let hidden = self.hidden_picked();
        self.rows = rows;
        // One entry past the networks: the hidden-network row.
        self.list.entries = (0..=self.rows.len()).map(tilelist::Entry::Row).collect();
        let pick = match ssid {
            Some(s) => self.rows.iter().position(|r| r.ap.ssid == s),
            None => hidden.then_some(self.rows.len()),
        };
        self.list.select_row(pick);
        self.list.clamp(self.list_r(), self.units);
        self.sync_button();
    }

    pub fn selected(&self) -> Option<&NetRow> {
        self.list.selected_row().and_then(|i| self.rows.get(i))
    }

    fn hidden_picked(&self) -> bool {
        self.list.selected_row() == Some(self.rows.len())
    }

    fn pane_layout(&self, ctx: &Ctx) -> taskpane::Layout {
        let (r, _) = self.layout(ctx);
        let px = ctx.theme.fonts.size_px;
        taskpane::layout(&self.pane, &ctx.text, px, r, &ctx.theme.controls())
    }

    pub fn layout(&self, ctx: &Ctx) -> (Rect, Rect) {
        let pane = Rect::new(0, 0, self.units.len(PANE_W), ctx.size.1);
        (pane, self.list_r())
    }

    fn list_r(&self) -> Rect {
        self.units.rect(list_rect(self.client, self.intro_rows))
    }

    /// A window the screen holds shorter or narrower than [`CLIENT`] grown gives up list rows and
    /// width, so Connect stays inside it.
    pub fn fit(&mut self, ctx: &Ctx) {
        let u = self.units;
        let client = (u.within(ctx.size.0).min(CLIENT.0), u.within(ctx.size.1).min(CLIENT.1));
        let px = ctx.theme.fonts.size_px;
        let width = u.rect(Rect::new(BODY_X, INTRO_Y, body_w(client), LINE_H)).width;
        let rows = (self.intro.note_rows("intro", &ctx.text, width, px))
            .map_or(INTRO_ROWS, |n| n as i32)
            .max(INTRO_ROWS);
        // On a small screen with large text a network's row is worth more than the intro.
        let clear = list_rect(client, rows).bottom() < button_rect(client).y;
        let rows = if clear { rows } else { 0 };
        if let Some(intro) = self.intro.item_mut("intro") {
            intro.rect = Rect::new(BODY_X, INTRO_Y, body_w(client), rows * LINE_H);
        }
        if (client, rows) == (self.client, self.intro_rows) {
            return;
        }
        (self.client, self.intro_rows) = (client, rows);
        if let Some(it) = self.button.item_mut("connect") {
            it.rect = button_rect(client);
        }
        self.list.clamp(self.list_r(), u);
    }

    fn page(&self) -> i32 {
        ((self.list_r().height - 4) / self.units.len(ROW_H)).max(1)
    }

    /// An open menu takes every press.
    pub fn press(&mut self, at: Click, button: u32, ctx: &Ctx) -> Outcome {
        let (x, y) = (at.x, at.y);
        self.pointer = Some((x, y));
        if let Some(p) = self.popup.as_mut() {
            let step = p.press(x, y, ctx);
            return self.popup_step(step);
        }
        if button == BTN_RIGHT {
            return self.press_menu(x, y, ctx);
        }
        if button != BTN_LEFT {
            return Outcome::None;
        }
        let (pane_r, list_r) = self.layout(ctx);
        if let Some(hit) = self.button.hit(x, y, &ctx.text, ctx.theme.fonts.size_px) {
            let twice = self.clicks.press((), at);
            // A form acts on the release, which this window has no handler for.
            return match self.button.items[hit.item].control {
                Control::Button { enabled: true, .. } if !twice => self.activate(),
                _ => Outcome::None,
            };
        }
        if list_r.contains(x, y) {
            let let_go = self.pane.focus.take().is_some();
            self.sync_button();
            return match self.press_list(at, list_r, &ctx.theme.controls()) {
                Outcome::None if let_go => Outcome::Redraw,
                out => out,
            };
        }
        if pane_r.contains(x, y) {
            let lay = self.pane_layout(ctx);
            let ev = self.pane.click(taskpane::hit(&lay, x, y), &lay);
            return pane_event(ev);
        }
        Outcome::None
    }

    fn press_list(&mut self, at: Click, list_r: Rect, cm: &ControlMetrics) -> Outcome {
        match self.list.press(list_r, at, cm) {
            Press::None => Outcome::None,
            Press::Redraw => Outcome::Redraw,
            Press::Row { changed, activate, .. } => {
                self.sync_button();
                let joined = self.selected().is_some_and(|r| r.ap.active);
                if activate && !joined {
                    self.activate()
                } else if changed {
                    Outcome::Redraw
                } else {
                    Outcome::None
                }
            }
        }
    }

    fn press_menu(&mut self, x: i32, y: i32, ctx: &Ctx) -> Outcome {
        let lay = tilelist::layout(&self.list, self.list_r(), &ctx.theme.controls());
        let Some(tilelist::Hit::Row(i)) = tilelist::hit(&self.list, &lay, x, y) else {
            return Outcome::None;
        };
        if i >= self.rows.len() {
            return Outcome::None;
        }
        self.list.select_row(Some(i));
        self.pane.focus = None;
        self.sync_button();
        self.open_menu(x, y, ctx, false);
        Outcome::Redraw
    }

    /// None for the keys [`Chooser::key`] handles.
    pub fn menu_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Outcome> {
        if let Some(p) = self.popup.as_mut() {
            let step = p.key(k, ctx);
            return Some(self.popup_step(step));
        }
        if !(k.sym == keysym::MENU || k.sym == keysym::F10 && k.mods.shift) {
            return None;
        }
        let i = self.list.selected_row().filter(|&i| i < self.rows.len())?;
        let lay = tilelist::layout(&self.list, self.list_r(), &ctx.theme.controls());
        let r = lay.slots.iter().find(|s| s.entry == i)?.rect.intersect(&lay.inner);
        let u = self.units;
        let y = (r.y + u.len(CAPTION_Y)).min(r.bottom() - 1);
        self.open_menu(r.x + u.len(TEXT_X), y, ctx, true);
        Some(Outcome::Redraw)
    }

    fn open_menu(&mut self, x: i32, y: i32, ctx: &Ctx, by_keyboard: bool) {
        let Some(row) = self.selected() else {
            return;
        };
        let rows = row_menu(row, self.activate() != Outcome::None);
        self.popup = Popup::open(rows, x, y, ctx, by_keyboard);
    }

    /// A verb that a refresh made wrong for the picked network only closes the menu. A closed menu
    /// holds the rows only while the pointer is over the list.
    fn popup_step(&mut self, step: Step<RowAct>) -> Outcome {
        if matches!(step, Step::Chosen(_) | Step::Closed) {
            let over = self.pointer.is_some_and(|(x, y)| self.list_r().contains(x, y));
            self.hold(over);
        }
        match step {
            Step::Chosen(act) => {
                self.popup = None;
                match act.zip(self.selected().map(|r| &r.ap)) {
                    Some((RowAct::Connect, ap)) if !ap.active => self.activate(),
                    Some((RowAct::Disconnect, ap)) if ap.active => Outcome::Disconnect,
                    Some((RowAct::Forget, ap)) if ap.known => Outcome::Forget(ap.ssid.clone()),
                    Some((RowAct::Properties, ap)) if ap.known => {
                        Outcome::Properties(ap.ssid.clone())
                    }
                    _ => Outcome::Redraw,
                }
            }
            Step::Closed => {
                self.popup = None;
                Outcome::Redraw
            }
            Step::Redraw => Outcome::Redraw,
            Step::None => Outcome::None,
        }
    }

    pub fn key(&mut self, k: &KeyInput, ctx: &Ctx) -> Outcome {
        match k.sym {
            keysym::ESCAPE => return Outcome::Close,
            keysym::F5 => return Outcome::Rescan,
            _ => {}
        }
        if let Some(out) = self.pane_key(k, ctx) {
            return out;
        }
        let cm = &ctx.theme.controls();
        match k.sym {
            keysym::UP | keysym::KP_UP => self.step(-1, cm),
            keysym::DOWN | keysym::KP_DOWN => self.step(1, cm),
            keysym::HOME | keysym::KP_HOME => self.step(i32::MIN / 2, cm),
            keysym::END | keysym::KP_END => self.step(i32::MAX / 2, cm),
            keysym::PAGE_UP => self.step(-self.page(), cm),
            keysym::PAGE_DOWN => self.step(self.page(), cm),
            keysym::RETURN | keysym::KP_ENTER => self.button_key(form::Key::Enter),
            SPACE => self.button_key(form::Key::Space),
            _ => Outcome::None,
        }
    }

    /// `None` for the list's keys, of which a held link takes none.
    fn pane_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Outcome> {
        let ev = match self.pane.tab_key(k.sym, k.mods.shift) {
            true => taskpane::Event::Redraw,
            false if self.pane.focus.is_some() => {
                self.pane.key(k.sym).unwrap_or(taskpane::Event::None)
            }
            false => return None,
        };
        if ev == taskpane::Event::Redraw {
            let lay = self.pane_layout(ctx);
            self.pane.reveal(&lay);
        }
        self.sync_button();
        Some(pane_event(ev))
    }

    fn button_key(&mut self, key: form::Key) -> Outcome {
        match self.button.key(key) {
            form::Event::Pressed(_) | form::Event::Default => self.activate(),
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    fn step(&mut self, step: i32, cm: &ControlMetrics) -> Outcome {
        if self.list.step(step, self.list_r(), cm) {
            self.sync_button();
            Outcome::Redraw
        } else {
            Outcome::None
        }
    }

    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> Outcome {
        self.pointer = Some((x, y));
        if let Some(p) = self.popup.as_mut() {
            return if p.motion(x, y, ctx) { Outcome::Redraw } else { Outcome::None };
        }
        let (cm, (pane_r, list_r)) = (ctx.theme.controls(), self.layout(ctx));
        let task = self.pane.motion(pane_r, (x, y), &ctx.text, ctx.theme.fonts.size_px, &cm);
        let sorted = self.hold(list_r.contains(x, y));
        let lit = self.list.hover(list_r, x, y, &cm) && ctx.styled();
        if self.list.drag(list_r, y, &cm) || lit || sorted || task {
            Outcome::Redraw
        } else {
            Outcome::None
        }
    }

    pub fn release(&mut self, ctx: &Ctx) -> Outcome {
        let task = self.pane.release();
        if (self.list.release() && ctx.styled()) || task { Outcome::Redraw } else { Outcome::None }
    }

    /// True when letting go moved the rows.
    fn hold(&mut self, over: bool) -> bool {
        let was = std::mem::replace(&mut self.held, over);
        if over || !was {
            return false;
        }
        let mut rows = self.rows.clone();
        sort_rows(&mut rows);
        let moved = rows != self.rows;
        self.set_rows(rows);
        moved
    }

    /// A sheet or box opened over the window, which the pointer is on now: the rows sort again.
    pub fn let_go(&mut self) -> bool {
        self.hold(false)
    }

    /// A row menu, opened over the list, keeps the rows held.
    pub fn leave(&mut self, ctx: &Ctx) -> Outcome {
        self.pointer = None;
        let sorted = self.popup.is_none() && self.hold(false);
        let lit = (self.list.leave() && ctx.styled()) | self.pane.leave();
        if sorted || lit { Outcome::Redraw } else { Outcome::None }
    }

    pub fn ticking(&self) -> bool {
        self.list.bar.ticking() || self.pane.bar.ticking()
    }

    pub fn tick(&mut self, ctx: &Ctx) -> Outcome {
        let (now, lay) = (Instant::now(), self.pane_layout(ctx));
        let list = self.list.tick(now, self.list_r(), self.units);
        if self.pane.tick(now, &lay) || list { Outcome::Redraw } else { Outcome::None }
    }

    pub fn scroll(&mut self, rows: i32) -> Outcome {
        if self.list.scroll(rows, self.list_r(), self.units) {
            Outcome::Redraw
        } else {
            Outcome::None
        }
    }

    fn activate(&self) -> Outcome {
        if self.hidden_picked() {
            return Outcome::Hidden;
        }
        let Some(row) = self.selected() else {
            return Outcome::None;
        };
        if row.ap.active {
            return Outcome::Disconnect;
        }
        if !row.joinable() {
            return Outcome::None;
        }
        // A profile whose key a secret agent keeps joins as it is: the agent asks. A WEP row joins
        // only as its saved profile is.
        let keyed =
            !matches!(row.ap.security, nm::Security::Open | nm::Security::Owe | nm::Security::Wep);
        Outcome::Connect {
            ap: row.ap.path.clone(),
            ssid: row.ap.ssid.clone(),
            security: row.ap.security,
            needs_key: keyed
                && !row.ap.keyless
                && (!row.ap.known || self.refused.contains(&row.ap.ssid)),
        }
    }

    fn sync_button(&mut self) {
        let row = self.selected();
        let live = self.hidden_picked() || row.is_some_and(NetRow::joinable);
        let word = if row.is_some_and(|r| r.ap.active) {
            tr!("folder-disconnect")
        } else {
            tr!("folder-connect")
        };
        self.button.set_text("connect", &word);
        self.button.set_enabled("connect", live);
        let keyed = live && self.pane.focus.is_none();
        self.button.set_focus(keyed.then_some(0));
    }

    pub fn draw(&self, c: &mut Canvas, ctx: &Ctx) {
        let cs = &ctx.theme.colors;
        let px = ctx.theme.fonts.size_px;
        let (pane_r, list_r) = self.layout(ctx);
        c.fill_rect(c.bounds(), cs.window);
        let pl = self.pane_layout(ctx);
        let paint = ctx.theme.paint();
        taskpane::draw(c, &ctx.text, &paint, &self.pane, &pl, px);
        taskpane::draw_gap(
            c,
            &paint,
            &pl,
            Rect::new(pane_r.right(), pane_r.y, list_r.x - pane_r.right(), pane_r.height),
        );
        let u = self.units;
        ctx.text.draw(
            c,
            u.rect(Rect::new(BODY_X, HEAD_Y, body_w(self.client), LINE_H)),
            &tr!("chooser-heading"),
            true,
            cs.window_text,
            Align::Left,
            px,
        );
        if self.intro_rows > 0 {
            form::draw(c, &ctx.text, &paint, &self.intro, false, px);
        }
        let lay = tilelist::layout(&self.list, list_r, &ctx.theme.controls());
        let paint = ctx.theme.paint();
        tilelist::draw(c, &ctx.text, &paint, &self.list, &lay, px, |c, r, i, sel| {
            match self.rows.get(i) {
                Some(row) => draw_row(c, ctx, &paint, r, row, sel),
                None => draw_hidden_row(c, ctx, &paint, r, sel),
            }
        });
        if !self.blank.is_empty() {
            let under = lay.slots.last().map_or(lay.inner.y, |s| s.rect.bottom());
            tilelist::draw_message(c, &ctx.text, &paint, &lay, under, &self.blank, px);
        }
        form::draw(c, &ctx.text, &ctx.theme.paint(), &self.button, false, px);
        if let Some(p) = &self.popup {
            p.draw(c, ctx);
        }
    }
}

impl Chooser {
    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let px = ctx.theme.fonts.size_px;
        let (_, list_r) = self.layout(ctx);
        let pane = taskpane::access(&self.pane, &self.pane_layout(ctx), tree, ROOT);
        let u = self.units;
        let head = access::heading(
            u.rect(Rect::new(BODY_X, HEAD_Y, body_w(self.client), LINE_H)),
            &tr!("chooser-heading"),
        );
        tree.push(ROOT, "heading", head);
        if self.intro_rows > 0 {
            self.intro.access(tree, ROOT, &ctx.text, px);
        }
        let lay = tilelist::layout(&self.list, list_r, &ctx.theme.controls());
        let row = tilelist::access(
            &self.list,
            &lay,
            |i| {
                let Some(r) = self.rows.get(i) else {
                    return (hidden_row(), String::new());
                };
                let security = caption(r.ap.security, r.joinable());
                let signal = signal_word(r.ap.strength);
                let about = match r.tag.as_str() {
                    "" => tr!("chooser-row-about", security = security, signal = signal),
                    tag => tr!(
                        "chooser-row-about-tagged",
                        security = security,
                        signal = signal,
                        tag = tag
                    ),
                };
                (r.ap.ssid.shown(), about)
            },
            tree,
            ROOT,
            "networks",
            &tr!("chooser-list"),
        );
        if !self.blank.is_empty() {
            tree.push(ROOT, "blank", access::live_text(list_r, &self.blank));
        }
        self.button.access(tree, ROOT, &ctx.text, px);
        let popup = self.popup.as_ref().map(|p| p.access(tree, ROOT));
        tree.set_focus(popup.or(pane).unwrap_or(row));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAct {
    Connect,
    Disconnect,
    Forget,
    Properties,
}

fn row_menu(row: &NetRow, live: bool) -> Vec<(MenuItem, Option<RowAct>)> {
    let (word, act) = match row.ap.active {
        true => (tr!("folder-disconnect"), RowAct::Disconnect),
        false => (tr!("folder-connect"), RowAct::Connect),
    };
    vec![
        (ctxmenu::item(&word, live), live.then_some(act)),
        (MenuItem::Separator, None),
        (
            ctxmenu::item(&tr!("chooser-forget"), row.ap.known),
            row.ap.known.then_some(RowAct::Forget),
        ),
        (
            ctxmenu::item(&tr!("folder-properties"), row.ap.known),
            row.ap.known.then_some(RowAct::Properties),
        ),
    ]
}

/// The two lines grow by the theme's text; the bars, the padlock and the star by whole multiples
/// ([`TextUnits::small`]).
pub fn draw_row(c: &mut Canvas, ctx: &Ctx, p: &Paint, r: Rect, row: &NetRow, selected: bool) {
    let px = ctx.theme.fonts.size_px;
    let u = ctx.theme.text;
    let k = u.small();
    let (name_y, caption_y, line_h) = (r.y + u.len(NAME_Y), r.y + u.len(CAPTION_Y), u.len(LINE_H));
    let lift = (line_h - k * LINE_H) / 2;
    let greyed = !row.joinable();
    let ink = tilelist::draw_ground(c, p, r, selected, greyed);
    let bars_x = r.right() - k * (BARS_RIGHT + signalbars::WIDTH);
    signalbars::draw_grown(
        c,
        bars_x,
        r.y + (r.height - k * signalbars::HEIGHT) / 2,
        signalbars::five(row.ap.strength),
        !greyed,
        k,
    );
    // The bars take their own column: the lines left of them end a tag gap short.
    let text_end = bars_x - k * TAG_GAP;
    let name_x = r.x + TEXT_X;
    let name = row.ap.ssid.shown();
    let w = ctx.text.measure(&row.tag, false, px);
    let tag_x = text_end - w;
    let beside_tag = tag_x - k * (STAR_W + TAG_GAP) - name_x;
    // A tag that would cut the name to less than half the row is left out.
    let tagged =
        !row.tag.is_empty() && beside_tag >= ctx.text.measure(&name, true, px).min(r.width / 2);
    if tagged {
        ctx.text.draw_tall(
            c,
            ctx.text.line_box(Rect::new(tag_x, name_y, w, line_h), false, px),
            r,
            &row.tag,
            false,
            ink,
            Align::Left,
            px,
        );
        sprite(c, tag_x - k * STAR_W, name_y + lift + k * 3, &STAR, ink, k);
    }
    let name_w = if tagged { beside_tag } else { (text_end - name_x).max(0) };
    let name = ctx.text.ellipsize(&name, name_w, true, px);
    let name_r = ctx.text.line_box(Rect::new(name_x, name_y, name_w, line_h), true, px);
    (ctx.text).draw_tall(c, name_r, r, &name, true, ink, Align::Left, px);
    let lock = row.ap.security != nm::Security::Open;
    if lock {
        sprite(c, r.x + TEXT_X, caption_y + lift + k * 2, &PADLOCK, ink, k);
    }
    let cap_x = r.x + TEXT_X + if lock { k * LOCK_W } else { 0 };
    let cap_w = (text_end - cap_x).max(0);
    let cap = caption(row.ap.security, row.joinable());
    ctx.text.draw_tall(
        c,
        ctx.text.line_box(Rect::new(cap_x, caption_y, cap_w, line_h), false, px),
        r,
        &ctx.text.ellipsize(&cap, cap_w, false, px),
        false,
        ink,
        Align::Left,
        px,
    );
}

fn draw_hidden_row(c: &mut Canvas, ctx: &Ctx, p: &Paint, r: Rect, selected: bool) {
    let u = ctx.theme.text;
    let ink = tilelist::draw_ground(c, p, r, selected, false);
    let px = ctx.theme.fonts.size_px;
    let line = Rect::new(r.x + TEXT_X, r.y + u.len(NAME_Y), r.width, u.len(LINE_H));
    ctx.text.draw_tall(
        c,
        ctx.text.line_box(line, false, px),
        r,
        &hidden_row(),
        false,
        ink,
        Align::Left,
        px,
    );
}

fn sprite(c: &mut Canvas, x: i32, y: i32, map: &[&str], ink: Color, k: i32) {
    for (dy, row) in map.iter().enumerate() {
        for (dx, ch) in row.chars().enumerate() {
            if ch == '#' {
                c.fill_rect(Rect::new(x + k * dx as i32, y + k * dy as i32, k, k), ink);
            }
        }
    }
}

fn pane_event(ev: taskpane::Event) -> Outcome {
    match ev {
        taskpane::Event::Row(0, 0) => Outcome::Rescan,
        taskpane::Event::Row(0, 1) => Outcome::CreateHotspot,
        taskpane::Event::Row(0, _) => Outcome::WifiOn,
        taskpane::Event::Row(..) => Outcome::Connections,
        taskpane::Event::None => Outcome::None,
        _ => Outcome::Redraw,
    }
}

fn task_links(d: &nm::Device) -> Vec<taskpane::Row> {
    let hotspot = taskpane::Row {
        enabled: d.managed && d.hotspot.is_none(),
        ..taskpane::Row::new(tr!("folder-task-hotspot"), None)
    };
    let mut links = vec![taskpane::Row::new(tr!("chooser-refresh"), None), hotspot];
    if matches!(d.off(), Some(Mode::Off | Mode::On)) {
        links.push(taskpane::Row::new(tr!("chooser-turn-on"), None));
    }
    links
}

fn pane_sections(d: &nm::Device) -> Vec<Section> {
    let learn = taskpane::Row { enabled: false, ..taskpane::Row::new(tr!("chooser-learn"), None) };
    vec![
        Section::links(tr!("folder-tasks"), task_links(d)),
        Section::links(
            tr!("chooser-related"),
            vec![learn, taskpane::Row::new(tr!("chooser-advanced"), None)],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::access::accesskit::Role;
    use reprisekit::interface::Interface;

    fn one(x: i32, y: i32) -> Click {
        Click { x, y, time: 0, double_ms: 0 }
    }

    /// A press that completes a double click after a press on the same row.
    fn two(x: i32, y: i32) -> Click {
        Click { x, y, time: 1, double_ms: 500 }
    }

    fn ctx() -> Ctx {
        crate::tests::test_ctx(CLIENT)
    }

    fn ap(path: &str, ssid: &str, strength: u8, security: nm::Security) -> nm::AccessPoint {
        nm::AccessPoint {
            path: path.into(),
            ssid: ssid.into(),
            strength,
            security,
            ..nm::AccessPoint::default()
        }
    }

    fn profile(key_mgmt: &str) -> nm::SavedProfile {
        nm::SavedProfile { key_mgmt: key_mgmt.into(), ..Default::default() }
    }

    fn wep_profile() -> nm::SavedProfile {
        profile("none")
    }

    fn wifi() -> nm::Wifi {
        nm::Wifi {
            active_ssid: Some("Home".into()),
            strength: 70,
            aps: vec![
                ap("/ap/1", "Cafe", 90, nm::Security::Open),
                nm::AccessPoint {
                    known: true,
                    active: true,
                    ..ap("/ap/2", "Home", 40, nm::Security::Psk)
                },
                nm::AccessPoint { known: true, ..ap("/ap/3", "Home", 70, nm::Security::Psk) },
                nm::AccessPoint {
                    known: true,
                    profiles: vec![wep_profile()],
                    ..ap("/ap/4", "Work", 10, nm::Security::Wep)
                },
                ap("/ap/5", "Neighbour", 50, nm::Security::Psk),
            ],
            last_scan: 1000,
            off: None,
            saved: [
                ("Home".into(), nm::Saved::default()),
                ("Work".into(), nm::Saved { profiles: vec![wep_profile()], ..Default::default() }),
            ]
            .into(),
        }
    }

    fn device() -> nm::Device {
        nm::Device {
            path: "/dev/2".into(),
            iface: "wlan0".into(),
            kind: nm::Kind::Wifi,
            shell_name: "Wireless Network Connection".into(),
            state: nm::State::Connected,
            managed: true,
            carrier: true,
            wifi: Some(wifi()),
            ..Default::default()
        }
    }

    fn chooser() -> Chooser {
        Chooser::new(&device(), TextUnits::ONE)
    }

    fn ssids(c: &Chooser) -> Vec<String> {
        c.rows.iter().map(|r| r.ap.ssid.to_string()).collect()
    }

    fn slot_point(ctx: &Ctx, c: &Chooser, n: usize) -> (i32, i32) {
        let (_, list_r) = c.layout(ctx);
        let inner = list_r.inset(2);
        let row_h = c.units.len(ROW_H);
        (inner.x + 40, inner.y + n as i32 * row_h + row_h / 2)
    }

    fn key(sym: u32) -> KeyInput {
        KeyInput { sym, utf8: None, mods: repriseapp::Mods::default(), edit: None }
    }

    #[test]
    fn rows_dedup_and_sort() {
        let rows = rows_for(&wifi(), nm::State::Connected, &None);
        assert_eq!(
            rows.iter().map(|r| r.ap.ssid.to_string()).collect::<Vec<_>>(),
            ["Home", "Work", "Cafe", "Neighbour"],
            "the live network, then the saved one, then by strength"
        );
        let home = &rows[0];
        assert_eq!(home.ap.path, "/ap/3");
        assert_eq!(home.ap.strength, 70);
        assert!(home.ap.active && home.ap.known);
        assert_eq!(
            rows.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
            ["Connected", "Automatic", "", ""]
        );
        let mut w = wifi();
        w.aps.push(ap("/ap/6", "", 99, nm::Security::Psk));
        assert_eq!(rows_for(&w, nm::State::Connected, &None).len(), 4);
    }

    #[test]
    fn a_saved_network_that_joins_only_when_picked_is_tagged_manual() {
        let mut w = wifi();
        w.aps[3].manual = true;
        let rows = rows_for(&w, nm::State::Connected, &None);
        assert_eq!(
            rows.iter().map(|r| r.tag.as_str()).collect::<Vec<_>>(),
            ["Connected", "Manual", "", ""]
        );
    }

    #[test]
    fn a_right_press_opens_the_row_s_menu_which_forgets_only_a_saved_network() {
        let ctx = ctx();
        let mut c = chooser();
        let (x, y) = slot_point(&ctx, &c, 1);
        assert_eq!(c.press(one(x, y), BTN_RIGHT, &ctx), Outcome::Redraw);
        assert_eq!(c.selected().map(|r| r.ap.ssid.to_string()).as_deref(), Some("Work"));
        assert!(c.popup.is_some());
        assert_eq!(c.menu_key(&key(keysym::ESCAPE), &ctx), Some(Outcome::Redraw));
        assert!(c.popup.is_none(), "Escape closes the menu");
        assert_eq!(c.menu_key(&key(keysym::MENU), &ctx), Some(Outcome::Redraw));
        assert!(c.popup.is_some(), "the Menu key opens it");
        assert!(
            matches!(
                c.menu_key(&key(keysym::RETURN), &ctx),
                Some(Outcome::Connect { ssid, .. }) if ssid == "Work".into()
            ),
            "the first live row is lit"
        );
        assert!(c.popup.is_none(), "choosing closes the menu");
        c.menu_key(&key(keysym::MENU), &ctx);
        c.menu_key(&key(keysym::DOWN), &ctx);
        assert_eq!(c.menu_key(&key(keysym::RETURN), &ctx), Some(Outcome::Forget("Work".into())));
        c.menu_key(&key(keysym::MENU), &ctx);
        c.menu_key(&key(keysym::DOWN), &ctx);
        c.menu_key(&key(keysym::DOWN), &ctx);
        assert_eq!(
            c.menu_key(&key(keysym::RETURN), &ctx),
            Some(Outcome::Properties("Work".into()))
        );
        let props = row_menu(&c.rows[2], true).swap_remove(3);
        assert_eq!(props.1, None, "a network never saved has no Properties");
        let forget = |row: &NetRow| row_menu(row, true).swap_remove(2);
        let cafe = forget(&c.rows[2]);
        assert!(matches!(cafe.0, MenuItem::Entry { enabled: false, .. }));
        assert_eq!(cafe.1, None, "a network never saved has nothing to forget");
    }

    #[test]
    fn two_non_utf8_ssids_keep_their_own_rows() {
        let latin1 = |last: u8| nm::AccessPoint {
            ssid: nm::Ssid(vec![b'C', b'a', b'f', last]),
            ..ap("/ap/x", "", 50, nm::Security::Psk)
        };
        let w = nm::Wifi { aps: vec![latin1(0xE9), latin1(0xE8)], ..nm::Wifi::default() };
        let rows = rows_for(&w, nm::State::Disconnected, &None);
        assert_eq!(
            rows.iter().map(|r| r.ap.ssid.0.clone()).collect::<Vec<_>>(),
            [b"Caf\xe8".to_vec(), b"Caf\xe9".to_vec()]
        );
    }

    #[test]
    fn a_network_dropped_with_no_scan_since_keeps_its_row_until_a_scan_ends() {
        let mut c = chooser();
        let mut d = left();
        c.refresh(&d);
        assert_eq!(ssids(&c), ["Home", "Work", "Cafe", "Neighbour"]);
        let home = &c.rows[0];
        assert!(!home.ap.active);
        assert_eq!(home.ap.path, "/", "a join lets NetworkManager pick the access point");
        assert_eq!(home.tag, "Automatic");
        d.wifi.as_mut().unwrap().last_scan = 2000;
        c.refresh(&d);
        assert_eq!(ssids(&c), ["Work", "Neighbour"], "a scan ended without them");
    }

    /// A radio that hears nothing.
    fn deaf(state: nm::State, last_scan: i64, off: Option<Mode>) -> nm::Device {
        let wifi = Some(nm::Wifi { last_scan, off, ..nm::Wifi::default() });
        nm::Device { state, wifi, ..device() }
    }

    #[test]
    fn an_empty_list_says_why() {
        use nm::State::{Disconnected, Unavailable};
        let looking = "Looking for networks...";
        let none = "No networks in range";
        let off = "Wi-Fi is off. Turn it on under Network Tasks.";
        let held = "A switch on this computer holds Wi-Fi off. Turn it on there.";
        let mut c = Chooser::new(&deaf(Disconnected, -1, None), TextUnits::ONE);
        assert_eq!(c.blank, looking);
        for (state, scan, why, says, tasks) in [
            (Disconnected, 1000, None, looking, 2), // the first scan began
            (Disconnected, 2000, None, none, 2),
            (Unavailable, 2000, Some(Mode::Off), off, 3),
            (Unavailable, 2000, Some(Mode::Killed), held, 2),
            (Disconnected, 2000, None, looking, 2),
            (Disconnected, 3000, None, none, 2),
        ] {
            let d = deaf(state, scan, why);
            c.refresh(&d);
            assert_eq!(c.blank, says, "{state:?} {scan} {why:?}");
            assert_eq!(task_links(&d).len(), tasks, "{why:?}");
        }
        assert_eq!(pane_event(taskpane::Event::Row(0, 2)), Outcome::WifiOn);
        let mut tree = Tree::window("chooser", CLIENT);
        c.access(&mut tree, &ctx());
        assert!(tree.find(Role::Label, none).is_some());
        c.refresh(&nm::Device { managed: false, ..deaf(nm::State::Unmanaged, 3000, None) });
        assert_eq!(c.blank, "Disabled");
        c.refresh(&device());
        assert_eq!(c.blank, "");
    }

    /// The device after Disconnect with Home and Cafe dropped and no scan since.
    fn left() -> nm::Device {
        let mut d = device();
        d.state = nm::State::Disconnected;
        let w = d.wifi.as_mut().unwrap();
        w.active_ssid = None;
        w.aps.retain(|a| a.ssid != "Home".into() && a.ssid != "Cafe".into());
        d
    }

    #[test]
    fn a_kept_row_goes_after_a_minute_without_a_scan() {
        let mut c = chooser();
        let t = Instant::now();
        c.refresh_at(&left(), t);
        assert_eq!(ssids(&c), ["Home", "Work", "Cafe", "Neighbour"]);
        c.refresh_at(&left(), t + KEEP_MAX);
        assert_eq!(ssids(&c).len(), 4);
        c.refresh_at(&left(), t + KEEP_MAX + Duration::from_secs(1));
        assert_eq!(ssids(&c), ["Work", "Neighbour"]);
    }

    #[test]
    fn a_kept_row_of_a_network_forgotten_since_goes() {
        let mut c = chooser();
        let mut d = left();
        d.wifi.as_mut().unwrap().saved.remove(&"Home".into());
        c.refresh(&d);
        assert_eq!(ssids(&c), ["Work", "Cafe", "Neighbour"]);
    }

    #[test]
    fn no_row_is_kept_for_a_hotspot_or_a_radio_with_no_scan_stamp() {
        let hotspot: fn(&mut nm::Device) = |d| d.hotspot = Some("/settings/9".into());
        let unstamped: fn(&mut nm::Device) = |d| d.wifi.as_mut().unwrap().last_scan = -1;
        for change in [hotspot, unstamped] {
            let mut d = device();
            change(&mut d);
            let mut c = Chooser::new(&d, TextUnits::ONE);
            let mut l = left();
            change(&mut l);
            c.refresh(&l);
            assert_eq!(ssids(&c), ["Work", "Neighbour"]);
        }
    }

    #[test]
    fn a_radio_gone_off_keeps_no_rows() {
        let mut c = chooser();
        let mut d = device();
        d.state = nm::State::Unavailable;
        d.wifi.as_mut().unwrap().aps.clear();
        c.refresh(&d);
        assert!(c.rows.is_empty());
    }

    #[test]
    fn a_wep_network_says_whether_its_key_is_saved() {
        assert_eq!(caption(nm::Security::Wep, false), "This network requires configuration");
        assert_eq!(caption(nm::Security::Wep, true), "Security-enabled wireless network (WEP)");
        assert_eq!(
            caption(nm::Security::Owe, false),
            "Security-enabled wireless network (Enhanced Open)"
        );
    }

    fn wep_wifi() -> nm::Wifi {
        nm::Wifi {
            aps: vec![
                nm::AccessPoint {
                    known: true,
                    profiles: vec![wep_profile()],
                    ..ap("/ap/4", "Work", 60, nm::Security::Wep)
                },
                ap("/ap/8", "Attic", 50, nm::Security::Wep),
                nm::AccessPoint {
                    known: true,
                    profiles: vec![profile("wpa-psk")],
                    ..ap("/ap/9", "Lab", 40, nm::Security::Wep)
                },
            ],
            ..nm::Wifi::default()
        }
    }

    fn button_live(c: &Chooser) -> bool {
        c.button.enabled("connect").unwrap()
    }

    #[test]
    fn a_wep_network_joins_only_through_a_saved_wep_profile() {
        let ctx = ctx();
        let d = nm::Device { wifi: Some(wep_wifi()), ..device() };
        let mut c = Chooser::new(&d, TextUnits::ONE);
        assert_eq!(ssids(&c), ["Work", "Lab", "Attic"]);
        let (x, y) = slot_point(&ctx, &c, 0);
        c.press(one(x, y), BTN_LEFT, &ctx);
        assert!(button_live(&c), "a saved WEP network's Connect is live");
        c.refused.insert("Work".into());
        let join = Outcome::Connect {
            ap: "/ap/4".into(),
            ssid: "Work".into(),
            security: nm::Security::Wep,
            needs_key: false,
        };
        assert_eq!(c.press(two(x, y), BTN_LEFT, &ctx), join, "no key is asked, a refused one too");
        for (slot, why) in [(1, "with a WPA2 profile"), (2, "with no profile")] {
            let (x, y) = slot_point(&ctx, &c, slot);
            c.press(one(x, y), BTN_LEFT, &ctx);
            assert!(!button_live(&c), "a WEP network {why} has Connect greyed");
            assert_eq!(c.press(two(x, y), BTN_LEFT, &ctx), Outcome::None, "{why}");
        }
    }

    #[test]
    fn a_joined_wep_network_with_no_profile_here_disconnects() {
        let ctx = ctx();
        let mut w = wep_wifi();
        w.aps[1].active = true;
        let d = nm::Device { wifi: Some(w), ..device() };
        let mut c = Chooser::new(&d, TextUnits::ONE);
        let attic = c.rows.iter().position(|r| r.ap.ssid == "Attic".into());
        c.list.select_row(attic);
        c.sync_button();
        assert!(button_live(&c));
        let btn = c.button.item("connect").unwrap().rect;
        assert_eq!(c.press(one(btn.x + 4, btn.y + 4), BTN_LEFT, &ctx), Outcome::Disconnect);
    }

    #[test]
    fn the_wep_rows_are_pinned_at_1_and_2() {
        let (mut ctx, _) = themed(reprisekit::interface::Interface::Classic, 100, "Tahoma");
        let rows = rows_for(&wep_wifi(), nm::State::Disconnected, &None);
        let r = Rect::new(0, 0, 392, ROW_H);
        let mut got = Vec::new();
        for (ssid, saved) in [("Work", "saved"), ("Attic", "unsaved")] {
            let row = rows.iter().find(|r| r.ap.ssid == ssid.into()).unwrap();
            for d in [1, 2] {
                let mut canvas = Canvas::with_scale(r.width as u32, r.height as u32, d);
                ctx.at_scale(d, |ctx| {
                    let paint = ctx.theme.paint();
                    draw_row(&mut canvas, ctx, &paint, r, row, false);
                });
                got.push((format!("{saved} @{d}"), reprisekit::pins::fnv(&canvas)));
            }
        }
        assert_ne!(got[0].1, got[2].1, "the unsaved row greys");
        reprisekit::check_pins!("chooser_wep", &got);
    }

    #[test]
    fn a_join_asks_for_a_key_only_when_none_can_be_used() {
        use nm::Security::{Enterprise, Owe, Psk, Sae};
        let saved = |a| nm::AccessPoint { known: true, ..a };
        let new = |security| ap("/ap/7", "Lab", 60, security);
        for (what, ap, refused, asks) in [
            ("enhanced open", new(Owe), false, false),
            ("a new WPA3 one", new(Sae), false, true),
            ("a new 802.1X one", new(Enterprise), false, true),
            ("a saved 802.1X one", saved(new(Enterprise)), false, false),
            ("a saved one", saved(new(Psk)), false, false),
            ("a saved one whose key was refused", saved(new(Psk)), true, true),
            // The key is in another desktop's wallet; one typed here would go into the profile.
            (
                "one whose key an agent keeps",
                nm::AccessPoint { keyless: true, ..saved(new(Psk)) },
                true,
                false,
            ),
        ] {
            let security = ap.security;
            let mut d = nm::Device { state: nm::State::Disconnected, ..device() };
            d.wifi = Some(nm::Wifi { aps: vec![ap], ..nm::Wifi::default() });
            let mut c = Chooser::new(&d, TextUnits::ONE);
            if refused {
                c.refused.insert("Lab".into());
            }
            c.list.select_row(Some(0));
            c.sync_button();
            assert!(button_live(&c), "{what}");
            let (ap, ssid) = ("/ap/7".into(), "Lab".into());
            assert_eq!(
                c.activate(),
                Outcome::Connect { ap, ssid, security, needs_key: asks },
                "{what}"
            );
        }
    }

    #[test]
    fn connecting_tag_follows_state() {
        let dialling = Some("Neighbour".into());
        let rows = rows_for(&wifi(), nm::State::Connecting, &dialling);
        let row = |s: &str| {
            rows.iter()
                .find(|r| r.ap.ssid == s.into())
                .unwrap_or_else(|| panic!("no {s}"))
                .tag
                .clone()
        };
        assert_eq!(row("Neighbour"), "Connecting");
        assert_eq!(row("Home"), "Connected");
        let rows = rows_for(&wifi(), nm::State::Connected, &dialling);
        assert_eq!(rows.iter().find(|r| r.ap.ssid == "Neighbour".into()).unwrap().tag, "");
        let mut c = chooser();
        c.connecting = Some("Neighbour".into());
        c.refresh(&nm::Device { state: nm::State::Connecting, ..device() });
        assert_eq!(c.connecting, Some("Neighbour".into()));
        c.refresh(&device());
        assert_eq!(c.connecting, None);
        let failed = nm::Device { state: nm::State::Failed, ..device() };
        c.connecting = Some("Neighbour".into());
        c.refresh(&failed);
        assert_eq!(c.connecting, None);
    }

    #[test]
    fn a_network_another_program_dials_reads_connecting() {
        let rows = rows_for(&wifi(), nm::State::Connecting, &None);
        let home = rows.iter().find(|r| r.ap.ssid == "Home".into()).unwrap();
        assert_eq!(home.tag, "Connecting");
    }

    #[test]
    fn the_pane_the_list_and_the_button_fit_the_client() {
        let ctx = ctx();
        let c = chooser();
        let (pane_r, list_r) = c.layout(&ctx);
        assert!(pane_r.right() <= list_r.x && pane_r.bottom() <= CLIENT.1);
        let btn = c.button.item("connect").unwrap().rect;
        assert!(btn.right() <= CLIENT.0 && btn.bottom() <= CLIENT.1);
        assert!(btn.y > list_r.bottom());
        assert_eq!(list_r.right(), btn.right());
        assert_eq!(c.page(), 6);
    }

    #[test]
    fn at_200_percent_the_window_and_its_rows_grow() {
        let u = TextUnits::new(22, 11);
        let mut ctx = crate::tests::test_ctx(u.size(CLIENT));
        ctx.text_size = 200;
        ctx.theme = reprisekit::theme::Theme::default().with_text_size(200);
        assert_eq!(ctx.theme.text, u);
        let mut c = Chooser::new(&device(), u);
        let (pane_r, list_r) = c.layout(&ctx);
        assert_eq!(pane_r.width, 2 * PANE_W);
        assert_eq!(list_r, u.rect(list_rect(CLIENT, INTRO_ROWS)));
        assert_eq!(c.page(), (list_r.height - 4) / (2 * ROW_H));
        let mut canvas = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        c.draw(&mut canvas, &ctx);
        let btn = c.button.units().rect(c.button.item("connect").unwrap().rect);
        assert!(btn.right() <= ctx.size.0 && btn.bottom() <= ctx.size.1);
        assert!(btn.y > list_r.bottom());
        let (x, y) = slot_point(&ctx, &c, 2);
        c.press(one(x, y), BTN_LEFT, &ctx);
        assert_eq!(c.list.selected_row(), Some(2));
    }

    #[test]
    fn a_window_cut_short_keeps_connect_inside() {
        let theme = reprisekit::theme::Theme::default().with_text_size(125);
        let u = theme.text;
        let full = u.size(CLIENT);
        let mut ctx = crate::tests::test_ctx((full.0, 453));
        ctx.text_size = 125;
        ctx.theme = theme;
        assert!(full.1 > ctx.size.1, "the window asked for {full:?}");
        let mut c = Chooser::new(&device(), u);
        let tall = c.page();
        let mut canvas = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
        c.fit(&ctx);
        c.draw(&mut canvas, &ctx);
        let (_, list_r) = c.layout(&ctx);
        let btn = c.button.rect("connect").unwrap();
        assert!(btn.bottom() <= ctx.size.1, "{btn:?} shows in {:?}", ctx.size);
        assert!(btn.y > list_r.bottom(), "{btn:?} clears the list at {list_r:?}");
        assert_eq!(list_r.right(), btn.right());
        assert!(c.page() < tall, "the list gives up rows");
        ctx.size = full;
        c.fit(&ctx);
        assert_eq!(c.page(), tall);
    }

    #[test]
    fn a_window_cut_narrow_wraps_the_intro_above_the_list_or_leaves_it_out() {
        let sizes = [((944, 420), true), ((632, 380), false), ((624, 330), false)];
        for family in ["Tahoma", "DejaVu Sans"] {
            for (i, (size, shown)) in [Interface::Classic, Interface::Blue, Interface::Glass]
                .into_iter()
                .flat_map(|i| sizes.map(|s| (i, s)))
            {
                let (mut ctx, mut c) = themed(i, 200, family);
                if !ctx.text.has_face(family) {
                    reprisekit::pins::skipped(&format!("no {family} installed"));
                    continue;
                }
                ctx.size = size;
                c.fit(&ctx);
                let mut canvas = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
                c.draw(&mut canvas, &ctx);
                let at = format!("{family}, {}, {size:?}", i.name());
                let btn = c.button.rect("connect").unwrap();
                let (_, list_r) = c.layout(&ctx);
                assert!(btn.y > list_r.bottom(), "{at}: Connect clears the list");
                assert_eq!(c.intro_rows > 0, shown, "{at}: the intro");
                if !shown {
                    continue;
                }
                let px = ctx.theme.fonts.size_px;
                let over = c.intro.overflows(&ctx.text, px);
                assert_eq!(over, Vec::new(), "{at}: the intro fits the body it got");
                let intro = c.intro.rect("intro").unwrap();
                assert!(
                    intro.right() <= ctx.size.0,
                    "{at}: the intro {intro:?} ends inside {:?}",
                    ctx.size
                );
                let rows = c.intro.note_rows("intro", &ctx.text, intro.width, px).unwrap();
                let bottom = intro.y + rows as i32 * ctx.theme.text.len(LINE_H);
                assert!(
                    bottom <= list_r.y,
                    "{at}: the list at {list_r:?} starts under the intro's {rows} lines"
                );
            }
        }
    }

    fn drawn_row(ctx: &Ctx, row: &NetRow, width: i32) -> Canvas {
        let r = Rect::new(0, 0, width, ctx.theme.text.len(ROW_H));
        let mut canvas = Canvas::new(r.width as u32, r.height as u32);
        draw_row(&mut canvas, ctx, &ctx.theme.paint(), r, row, false);
        canvas
    }

    #[test]
    fn the_security_line_ends_short_of_the_signal_bars() {
        reprisekit::pins::fonts();
        let (ctx, _) = themed(reprisekit::interface::Interface::Glass, 200, "Tahoma");
        let base = chooser().rows[0].clone();
        let row = |security| {
            let ap = nm::AccessPoint { security, ..base.ap.clone() };
            NetRow { ap, tag: String::new() }
        };
        let u = ctx.theme.text;
        let width = u.len(240);
        let column = width - u.small() * (BARS_RIGHT + signalbars::WIDTH + TAG_GAP);
        let secured = drawn_row(&ctx, &row(nm::Security::Psk), width);
        let open = drawn_row(&ctx, &row(nm::Security::Open), width);
        for y in u.len(CAPTION_Y)..u.len(CAPTION_Y + LINE_H) {
            for x in column..width {
                assert_eq!(
                    secured.get(x, y),
                    open.get(x, y),
                    "the bars' column at ({x}, {y}) holds no caption"
                );
            }
        }
    }

    #[test]
    fn a_tag_that_leaves_the_name_less_than_half_the_row_is_not_drawn() {
        reprisekit::pins::fonts();
        let (ctx, _) = themed(reprisekit::interface::Interface::Glass, 200, "Tahoma");
        let base = chooser().rows[0].ap.clone();
        let row = |name: &str, tag: &str| {
            let ap = nm::AccessPoint { ssid: name.into(), ..base.clone() };
            NetRow { ap, tag: tag.into() }
        };
        // 190 px is the row of a window on a 640x480 screen.
        for (name, width, shown) in [
            ("Coffee House Guests", 480, true),
            ("Coffee House Guests", 300, false),
            ("ab", 300, true),
            ("Coffee House Guests", 190, false),
        ] {
            let [with, without] =
                ["Connected", ""].map(|tag| drawn_row(&ctx, &row(name, tag), width));
            assert_eq!(with != without, shown, "{name} in {width} px");
        }
    }

    fn themed(i: reprisekit::interface::Interface, pct: u32, family: &str) -> (Ctx, Chooser) {
        let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
        let (size, c) = (theme.text.size(CLIENT), Chooser::new(&device(), theme.text));
        let mut ctx = crate::tests::themed(theme, size, family);
        ctx.text_size = pct;
        (ctx, c)
    }

    #[test]
    fn the_intro_wraps_above_the_list_in_every_face_and_text_size() {
        for family in ["Tahoma", "DejaVu Sans"] {
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                for pct in [100, 125, 150] {
                    let (ctx, c) = themed(i, pct, family);
                    if !ctx.text.has_face(family) {
                        reprisekit::pins::skipped(&format!("no {family} installed"));
                        continue;
                    }
                    let mut canvas = Canvas::new(ctx.size.0 as u32, ctx.size.1 as u32);
                    let ((), cuts) = reprisekit::pins::clipped_ink(|| c.draw(&mut canvas, &ctx));
                    let at = format!("{family}, {}, {pct}%", i.name());
                    let beside: Vec<_> = cuts.into_iter().filter(|c| c.cols > 0).collect();
                    assert_eq!(beside, Vec::new(), "{at}: no line is cut at its right edge");
                    let over = c.intro.overflows(&ctx.text, ctx.theme.fonts.size_px);
                    assert_eq!(over, Vec::new(), "{at}: the intro keeps its two rows");
                }
            }
        }
    }

    #[test]
    fn every_line_keeps_its_descenders_at_every_text_size_and_scale() {
        reprisekit::pins::fonts();
        let mut cut = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150] {
                let (mut ctx, c) = themed(i, pct, "Tahoma");
                for d in [1, 2] {
                    let mut canvas = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, d);
                    let ((), cuts) = reprisekit::pins::clipped_ink(|| {
                        ctx.at_scale(d, |ctx| c.draw(&mut canvas, ctx))
                    });
                    cut.extend(
                        cuts.into_iter()
                            .filter(|c| c.rows > 0)
                            .map(|c| format!("{} {pct}% @{d}: {:?} {}", i.name(), c.text, c.rows)),
                    );
                }
            }
        }
        assert_eq!(cut, Vec::<String>::new(), "(interface, size, scale: line, ink rows cut)");
    }

    #[test]
    fn the_chooser_is_pinned_in_every_interface_at_1_and_2() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 150, 200] {
                let (mut ctx, mut c) = themed(i, pct, "Tahoma");
                c.list.select_row(Some(2));
                c.sync_button();
                for d in [1, 2] {
                    let mut canvas = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, d);
                    ctx.at_scale(d, |ctx| c.draw(&mut canvas, ctx));
                    let hash = reprisekit::pins::fnv(&canvas);
                    got.push((format!("{} {pct}% @{d}", i.name()), hash));
                }
            }
        }
        reprisekit::check_pins!("chooser", &got);
    }

    #[test]
    fn the_reason_of_an_empty_list_is_pinned_in_every_interface_at_1_and_2() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let (mut ctx, mut c) = themed(i, 100, "Tahoma");
            c.refresh(&deaf(nm::State::Unavailable, 1000, Some(Mode::Off)));
            for d in [1, 2] {
                let mut canvas = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, d);
                ctx.at_scale(d, |ctx| c.draw(&mut canvas, ctx));
                got.push((format!("{} @{d}", i.name()), reprisekit::pins::fnv(&canvas)));
            }
        }
        reprisekit::check_pins!("chooser_blank", &got);
    }

    #[test]
    fn accented_capitals_keep_their_ink_in_the_network_rows() {
        let mut d = device();
        let wifi = d.wifi.as_mut().unwrap();
        for (a, ssid) in wifi.aps.iter_mut().zip(["Ünnepi", "Őszi Ária", "Őszi Ária", "Éva"])
        {
            a.ssid = ssid.into();
        }
        wifi.active_ssid = Some("Őszi Ária".into());
        let looks = [Interface::Classic, Interface::Blue, Interface::Glass]
            .map(|i| (i, reprisekit::interfaces::theme_for(i)));
        let got = reprisekit::pins::keeps_tall_ink(&looks, |theme, s| {
            let size = theme.text.size(CLIENT);
            let mut ctx = crate::tests::themed(theme.clone(), size, "Tahoma");
            let mut c = Chooser::new(&d, theme.text);
            c.list.select_row(Some(1));
            let mut canvas = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, s);
            ctx.at_scale(s, |ctx| c.draw(&mut canvas, ctx));
            canvas
        });
        reprisekit::check_pins!("chooser_accents", &got);
    }

    #[test]
    fn a_row_picks_itself_and_the_button_connects() {
        let mut ctx = ctx();
        let mut c = chooser();
        let label = |c: &Chooser| match &c.button.item("connect").unwrap().control {
            Control::Button { label, enabled, .. } => (label.clone(), *enabled),
            other => panic!("{other:?}"),
        };
        assert_eq!(label(&c), ("&Connect".into(), false), "nothing picked yet");
        let (x, y) = slot_point(&ctx, &c, 0);
        assert_eq!(c.press(one(x, y), BTN_LEFT, &ctx), Outcome::Redraw);
        assert_eq!(c.list.selected_row(), Some(0));
        assert_eq!(label(&c), ("&Disconnect".into(), true));
        assert_eq!(c.press(two(x, y), BTN_LEFT, &ctx), Outcome::None, "a double click stays on");
        let btn = c.button.item("connect").unwrap().rect;
        assert_eq!(c.press(one(btn.x + 4, btn.y + 4), BTN_LEFT, &ctx), Outcome::Disconnect);
        let (x, y) = slot_point(&ctx, &c, 3);
        c.press(one(x, y), BTN_LEFT, &ctx);
        assert_eq!(c.press(two(x, y), BTN_LEFT, &ctx), {
            Outcome::Connect {
                ap: "/ap/5".into(),
                ssid: "Neighbour".into(),
                security: nm::Security::Psk,
                needs_key: true,
            }
        });
        let (x, y) = slot_point(&ctx, &c, 2);
        c.press(one(x, y), BTN_LEFT, &ctx);
        assert_eq!(label(&c), ("&Connect".into(), true));
        assert_eq!(
            c.press(one(btn.x + 4, btn.y + 4), BTN_LEFT, &ctx),
            Outcome::Connect {
                ap: "/ap/1".into(),
                ssid: "Cafe".into(),
                security: nm::Security::Open,
                needs_key: false,
            },
            "an open network needs no key"
        );
        assert_eq!(c.press(two(btn.x + 4, btn.y + 4), BTN_LEFT, &ctx), Outcome::None);
        let (x, y) = slot_point(&ctx, &c, 1);
        assert_eq!(c.press(one(x, y), BTN_LEFT, &ctx), Outcome::Redraw);
        assert_eq!(label(&c), ("&Connect".into(), true));
        assert_eq!(
            c.press(one(btn.x + 4, btn.y + 4), BTN_LEFT, &ctx),
            Outcome::Connect {
                ap: "/ap/4".into(),
                ssid: "Work".into(),
                security: nm::Security::Wep,
                needs_key: false,
            },
            "a saved WEP network joins through its profile"
        );
        let (x, y) = slot_point(&ctx, &c, 5);
        assert_eq!(c.press(one(x, y), BTN_LEFT, &ctx), Outcome::None);
        assert_eq!(c.list.selected_row(), Some(1));
        let pane = |c: &Chooser, ctx: &Ctx| {
            let (r, _) = c.layout(ctx);
            let px = ctx.theme.fonts.size_px;
            taskpane::layout(&c.pane, &ctx.text, px, r, &ctx.theme.controls())
        };
        let lay = pane(&c, &ctx);
        let row = lay.sections[0].links[0].row;
        assert_eq!(c.motion(row.x + 2, row.y + 2, &ctx), Outcome::Redraw, "the link lights");
        assert_eq!(c.leave(&ctx), Outcome::Redraw);
        let click = |c: &mut Chooser, section: usize, link: usize| {
            let r = lay.sections[section].links[link].row;
            c.press(one(r.x + 2, r.y + 2), BTN_LEFT, &ctx)
        };
        assert_eq!(click(&mut c, 0, 0), Outcome::Rescan);
        assert_eq!(click(&mut c, 0, 1), Outcome::CreateHotspot);
        assert_eq!(click(&mut c, 1, 0), Outcome::None, "Learn has no help to open");
        assert_eq!(click(&mut c, 1, 1), Outcome::Connections);
        c.refresh(&nm::Device { hotspot: Some("Desk".into()), ..device() });
        assert_eq!(click(&mut c, 0, 1), Outcome::None, "one hotspot at a time");

        ctx.size.1 = 150;
        let sb = pane(&c, &ctx).scrollbar.expect("the tasks do not fit");
        c.press(one(sb.x + 2, sb.y + sb.width + 4), BTN_LEFT, &ctx);
        c.motion(0, 900, &ctx);
        let end = c.pane.top;
        assert!(end > 0);
        c.release(&ctx);
        c.motion(0, 0, &ctx);
        assert_eq!(c.pane.top, end, "let go");
    }

    #[test]
    fn keys_walk_the_list_and_work_the_button() {
        let ctx = ctx();
        let mut c = chooser();
        assert_eq!(c.key(&key(keysym::DOWN), &ctx), Outcome::Redraw);
        assert_eq!(c.list.selected_row(), Some(0), "the first key picks the first row");
        assert_eq!(c.key(&key(keysym::DOWN), &ctx), Outcome::Redraw);
        assert_eq!(c.list.selected_row(), Some(1));
        assert_eq!(c.key(&key(keysym::END), &ctx), Outcome::Redraw);
        assert_eq!(c.list.selected_row(), Some(4), "the hidden-network row");
        assert_eq!(c.key(&key(keysym::DOWN), &ctx), Outcome::None, "already last");
        assert_eq!(c.key(&key(keysym::RETURN), &ctx), Outcome::Hidden);
        assert_eq!(c.key(&key(keysym::HOME), &ctx), Outcome::Redraw);
        assert_eq!(c.list.selected_row(), Some(0));
        assert_eq!(c.key(&key(keysym::RETURN), &ctx), Outcome::Disconnect);
        assert_eq!(c.key(&key(SPACE), &ctx), Outcome::Disconnect);
        assert_eq!(c.key(&key(keysym::ESCAPE), &ctx), Outcome::Close);
        assert_eq!(c.key(&key(keysym::DELETE), &ctx), Outcome::None);
    }

    #[test]
    fn the_scrollbar_follows_the_rows() {
        use reprisekit::classic::widgets::scrollbar_parts;

        let mut c = chooser();
        let ctx = ctx();
        let (_, list_r) = c.layout(&ctx);
        assert!(
            tilelist::layout(&c.list, list_r, &ctx.theme.look.controls_at_100())
                .scrollbar
                .is_none(),
            "four rows and the hidden-network row fit"
        );
        assert_eq!(c.scroll(1), Outcome::None);
        let mut w = wifi();
        for i in 0..6 {
            w.aps.push(ap(&format!("/ap/x{i}"), &format!("Net {i}"), 30, nm::Security::Open));
        }
        c.refresh(&nm::Device { wifi: Some(w), ..device() });
        assert_eq!(c.rows.len(), 10);
        assert_eq!(c.list.entries.len(), 11);
        let sb = tilelist::layout(&c.list, list_r, &ctx.theme.look.controls_at_100())
            .scrollbar
            .expect("a bar");
        assert_eq!(c.scroll(3), Outcome::Redraw);
        assert_eq!(c.list.top, 3);
        assert_eq!(c.scroll(9), Outcome::Redraw);
        assert_eq!(c.list.top, 5, "the last row stays in the box");
        assert_eq!(c.scroll(1), Outcome::None);
        assert_eq!(c.scroll(-99), Outcome::Redraw);
        assert_eq!(c.list.top, 0);
        assert_eq!(c.press(one(sb.x + 2, sb.bottom() - 3), BTN_LEFT, &ctx), Outcome::Redraw);
        assert_eq!(c.list.top, 1);
        assert_eq!(c.press(one(sb.x + 2, sb.y + 2), BTN_LEFT, &ctx), Outcome::Redraw);
        assert_eq!(c.list.top, 0);
        let parts = scrollbar_parts(
            sb,
            1,
            c.list.top,
            c.page() as usize,
            c.list.entries.len(),
            false,
            ctx.theme.look.controls_at_100().thumb_min,
        );
        let thumb = parts.thumb.expect("a thumb");
        assert_eq!(c.press(one(thumb.x + 2, thumb.y + 3), BTN_LEFT, &ctx), Outcome::None);
        assert_eq!(c.list.top, 0, "a press on the thumb does not page");
        assert_eq!(c.motion(thumb.x + 2, parts.track.bottom(), &ctx), Outcome::Redraw);
        assert_eq!(c.list.top, 5);
        assert_eq!(c.motion(thumb.x + 2, parts.track.y + 3, &ctx), Outcome::Redraw);
        assert_eq!(c.list.top, 0);
        c.release(&ctx);
        assert_eq!(c.motion(thumb.x + 2, parts.track.bottom(), &ctx), Outcome::None);
        assert_eq!(c.list.top, 0, "released: motion no longer scrolls");
        for _ in 0..7 {
            c.key(&key(keysym::DOWN), &ctx);
        }
        assert_eq!(c.list.selected_row(), Some(6));
        assert_eq!(c.list.top, 1);
    }

    #[test]
    fn the_last_row_opens_the_hidden_network_dialog() {
        let ctx = ctx();
        let mut c = chooser();
        let (x, y) = slot_point(&ctx, &c, 4);
        assert_eq!(c.press(one(x, y), BTN_LEFT, &ctx), Outcome::Redraw);
        assert!(c.hidden_picked());
        assert!(button_live(&c));
        assert_eq!(c.press(two(x, y), BTN_LEFT, &ctx), Outcome::Hidden);
        let mut w = wifi();
        w.aps.push(ap("/ap/9", "Annex", 20, nm::Security::Open));
        c.refresh(&nm::Device { wifi: Some(w), ..device() });
        assert_eq!(
            c.list.selected_row(),
            Some(5),
            "the pick stays on the last row as the list grows"
        );
        c.refresh(&nm::Device { wifi: None, ..device() });
        assert_eq!(c.list.entries.len(), 1, "a radio with no scan still offers it");
        assert_eq!(c.list.selected_row(), Some(0));
    }

    #[test]
    fn rows_sort_by_their_bars_and_stay_put_under_the_pointer() {
        let ctx = ctx();
        let mut w = wifi();
        w.aps[0].strength = 81;
        w.aps[4].strength = 99;
        let rows = rows_for(&w, nm::State::Connected, &None);
        let names: Vec<String> = rows.iter().map(|r| r.ap.ssid.to_string()).collect();
        assert_eq!(names[2..], ["Cafe", "Neighbour"], "five bars each: by name");

        let mut c = chooser();
        let (x, y) = slot_point(&ctx, &c, 0);
        c.motion(x, y, &ctx);
        c.press(one(x, y), BTN_RIGHT, &ctx);
        assert!(c.popup.is_some());
        c.leave(&ctx);
        c.menu_key(&key(keysym::ESCAPE), &ctx);
        c.motion(x, y, &ctx);
        c.press(one(x, y), BTN_LEFT, &ctx);
        assert_eq!(c.selected().unwrap().ap.ssid, "Home".into());
        let mut left = wifi();
        for ap in &mut left.aps {
            ap.active = false;
        }
        left.aps[2].strength = 5;
        left.aps[3].security = nm::Security::Psk;
        left.aps[3].strength = 60;
        let left = nm::Device { state: nm::State::Disconnected, wifi: Some(left), ..device() };
        c.refresh(&left);
        assert_eq!(ssids(&c), ["Home", "Work", "Cafe", "Neighbour"]);
        assert!(
            matches!(c.press(two(x, y), BTN_LEFT, &ctx), Outcome::Connect { ssid, .. } if ssid == "Home".into())
        );
        assert_eq!(c.leave(&ctx), Outcome::Redraw);
        assert_eq!(ssids(&c), ["Work", "Home", "Cafe", "Neighbour"]);
        assert_eq!(c.selected().unwrap().ap.ssid, "Home".into());
    }

    #[test]
    fn a_double_click_across_a_refresh_that_drops_a_row_joins_nothing() {
        let ctx = ctx();
        let mut c = chooser();
        assert_eq!(ssids(&c), ["Home", "Work", "Cafe", "Neighbour"]);
        let (x, y) = slot_point(&ctx, &c, 2);
        c.motion(x, y, &ctx);
        c.press(one(x, y), BTN_LEFT, &ctx);
        assert_eq!(c.selected().unwrap().ap.ssid, "Cafe".into());
        let mut gone = wifi();
        gone.aps.remove(0);
        gone.last_scan += 1;
        c.refresh(&nm::Device { wifi: Some(gone), ..device() });
        assert_eq!(ssids(&c), ["Home", "Work", "Neighbour"]);
        assert!(
            !matches!(c.press(two(x, y), BTN_LEFT, &ctx), Outcome::Connect { .. }),
            "Neighbour moved under the pointer: the second press only picks it"
        );
    }

    #[test]
    fn a_sheet_over_the_chooser_or_a_menu_closed_off_the_list_lets_the_rows_sort() {
        let ctx = ctx();
        let left = || {
            let mut w = wifi();
            for ap in &mut w.aps {
                ap.active = false;
            }
            w.aps[2].strength = 5;
            w.aps[3].strength = 60;
            nm::Device { state: nm::State::Disconnected, wifi: Some(w), ..device() }
        };
        let mut c = chooser();
        let (x, y) = slot_point(&ctx, &c, 0);
        c.motion(x, y, &ctx);
        c.refresh(&left());
        assert_eq!(ssids(&c)[..2], ["Home", "Work"], "held");
        assert!(c.let_go(), "a sheet opened over the chooser");
        assert_eq!(ssids(&c)[..2], ["Work", "Home"]);

        let mut c = chooser();
        c.motion(x, y, &ctx);
        c.press(one(x, y), BTN_RIGHT, &ctx);
        c.leave(&ctx);
        c.refresh(&left());
        assert_eq!(ssids(&c)[..2], ["Home", "Work"], "held under the row menu");
        let (_, list_r) = c.layout(&ctx);
        c.press(one(list_r.x - 20, list_r.y), BTN_LEFT, &ctx);
        assert!(c.popup.is_none());
        assert_eq!(ssids(&c)[..2], ["Work", "Home"], "the menu closed off the list");

        for keys in [&[keysym::ESCAPE][..], &[keysym::DOWN, keysym::RETURN]] {
            let mut c = chooser();
            c.motion(x, y, &ctx);
            c.press(one(x, y), BTN_RIGHT, &ctx);
            c.leave(&ctx);
            c.refresh(&left());
            for &k in keys {
                c.menu_key(&key(k), &ctx);
            }
            assert!(c.popup.is_none());
            assert_eq!(
                ssids(&c)[..2],
                ["Work", "Home"],
                "the menu closed by {keys:?} with the pointer off the window"
            );
        }

        let mut c = chooser();
        c.motion(x, y, &ctx);
        c.press(one(x, y), BTN_RIGHT, &ctx);
        c.refresh(&left());
        c.menu_key(&key(keysym::ESCAPE), &ctx);
        assert_eq!(
            ssids(&c)[..2],
            ["Home", "Work"],
            "the menu closed by Escape with the pointer still on the list"
        );
    }

    #[test]
    fn refresh_keeps_the_selection_by_ssid() {
        let mut c = chooser();
        c.list.select_row(Some(3));
        c.sync_button();
        assert_eq!(c.selected().unwrap().ap.ssid, "Neighbour".into());
        let mut w = wifi();
        w.aps[0].strength = 70;
        w.aps[4].strength = 99;
        c.refresh(&nm::Device { wifi: Some(w), ..device() });
        assert_eq!(ssids(&c), ["Home", "Work", "Neighbour", "Cafe"]);
        assert_eq!(c.list.selected_row(), Some(2));
        let mut w = wifi();
        w.aps.remove(4);
        w.last_scan += 1;
        c.refresh(&nm::Device { wifi: Some(w), ..device() });
        assert_eq!(c.list.selected_row(), None);
        assert!(!button_live(&c));
        c.refresh(&nm::Device { wifi: None, ..device() });
        assert!(c.rows.is_empty());
        assert_eq!(c.device_path, "/dev/2");
    }

    #[test]
    fn a_menu_verb_that_no_longer_fits_the_network_only_closes_the_menu() {
        let ctx = ctx();
        let mut w = wifi();
        w.aps[1].active = false;
        let idle = nm::Device { state: nm::State::Disconnected, wifi: Some(w), ..device() };
        for (opened, now) in [(&idle, &device()), (&device(), &idle)] {
            let mut c = Chooser::new(opened, TextUnits::ONE);
            c.list.select_row(Some(0));
            c.menu_key(&key(keysym::MENU), &ctx);
            c.refresh(now);
            assert_eq!(c.menu_key(&key(keysym::RETURN), &ctx), Some(Outcome::Redraw));
            assert!(c.popup.is_none());
        }
    }

    #[test]
    fn f5_scans_and_tab_or_f6_trades_the_keyboard_with_the_links() {
        let ctx = ctx();
        let focused = |c: &Chooser| {
            let mut tree = Tree::window("chooser", CLIENT);
            c.access(&mut tree, &ctx);
            tree.get(tree.focus()).expect("a focused node").role()
        };
        let mut c = chooser();
        assert_eq!(c.key(&key(keysym::F5), &ctx), Outcome::Rescan);
        for swap in [keysym::TAB, keysym::F6] {
            c.key(&key(keysym::HOME), &ctx);
            c.key(&key(swap), &ctx);
            c.key(&key(keysym::DOWN), &ctx);
            assert_eq!(focused(&c), Role::Link);
            assert_eq!(c.button.focus(), None, "one focus mark at a time");
            assert_eq!(c.key(&key(keysym::RETURN), &ctx), Outcome::Rescan);
            assert_eq!(c.key(&key(keysym::END), &ctx), Outcome::None);
            assert_eq!(c.list.selected_row(), Some(0), "the links keep the list's keys");
            let (x, y) = slot_point(&ctx, &c, 0);
            assert_eq!(
                c.press(one(x, y), BTN_LEFT, &ctx),
                Outcome::Redraw,
                "a press takes it back"
            );
            assert_eq!(focused(&c), Role::ListBoxOption);
            assert_eq!(c.key(&key(keysym::DOWN), &ctx), Outcome::Redraw);
            assert_eq!(c.list.selected_row(), Some(1));
        }
    }

    #[test]
    fn a_reader_hears_the_security_the_signal_and_the_tag_of_a_network() {
        let mut tree = Tree::window("chooser", CLIENT);
        let mut d = device();
        d.wifi.as_mut().unwrap().aps[0].ssid = "Ca\u{202e}fe".into();
        Chooser::new(&d, TextUnits::ONE).access(&mut tree, &ctx());
        let about = |name: &str| {
            let row = tree.find(Role::ListBoxOption, name).and_then(|id| tree.get(id));
            row.and_then(|n| n.description()).map(str::to_owned)
        };
        let home = "Security-enabled wireless network (WPA2), signal strength Very Good, Connected";
        assert_eq!(about("Home").as_deref(), Some(home));
        let cafe = "Unsecured wireless network, signal strength Excellent";
        assert_eq!(about("Cafe").as_deref(), Some(cafe));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_chooser() {
        let mut ctx = ctx();
        ctx.theme.access_keys = true;
        let mut c = chooser();
        c.list.select_row(Some(2));
        c.sync_button();
        let mut canvas = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        c.draw(&mut canvas, &ctx);
        reprisekit::raster::write_preview(&canvas, "wireless-chooser.png");
    }
}
