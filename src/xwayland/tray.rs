//! The tray for icons of the old X11 kind (freedesktop System Tray, XEmbed), on the helper's
//! connection. Each icon is a window of its program in one window of ours that is never shown: what
//! it draws is copied for the taskbar. For a click our window goes under the click point and the
//! compositor presses there, so a program hears a pointer where its icon is seen and no keys.

use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use reprisebus::peer::AppIdentity;
use reprisekit::icon::{self, IconSource};
use reprisexdg::worker::Queue;
use smithay::{
    backend::input::{ButtonState, InputTime},
    input::pointer::{ButtonEvent, MotionEvent},
    reexports::calloop::channel::Sender,
    utils::{Point, SERIAL_COUNTER, Serial},
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    errors::ConnectionError,
    properties::WmClass,
    protocol::{
        Event,
        damage::{ConnectionExt as _, ReportLevel},
        randr::ConnectionExt as _,
        xinput::{self, ConnectionExt as _, Device, XIEventMask},
        xproto::{
            AtomEnum, CONFIGURE_NOTIFY_EVENT, ChangeWindowAttributesAux, ClientMessageEvent,
            ColormapAlloc, ConfigureNotifyEvent, ConfigureWindowAux, ConnectionExt as _,
            CreateWindowAux, EventMask, ImageFormat, PropMode, StackMode, VisualClass, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::helper::{Back, Req, client_pid};
use crate::compositor::State;
use crate::tray::{MAX_REGISTRATIONS, MAX_REGISTRATIONS_PER_APP};

/// A window with a side outside these gets [`SIDE`]: pystray docks one of 1 px and fills what it gets.
const SIDES: RangeInclusive<u16> = 16..=64;
const SIDE: u32 = 32;
/// The least side a clear margin is cut to: Wine draws 16 px in the middle of 20.
const MIN_PICTURE: usize = 16;

/// How long after an icon changed it is read. What changes in that time is read with it.
const SETTLE: Duration = Duration::from_millis(50);
/// How long the tray stays under a click: Wine works out what was hit by where the icon is then.
const STAYS: Duration = Duration::from_secs(1);

const REQUEST_DOCK: u32 = 0;
const XEMBED_EMBEDDED_NOTIFY: u32 = 0;
const XEMBED_MAPPED: u32 = 1;

/// An icon as its program shows it.
#[derive(Clone, Debug)]
pub struct Icon {
    pub window: u32,
    pub pid: u32,
    pub app: AppIdentity,
    pub class: Option<String>,
    pub title: Option<String>,
    /// None while the program hides it or drew nothing yet.
    pub picture: Option<IconSource>,
}

/// A click of `button`, one of linux/input-event-codes.h, on the icon of X window `window`.
#[derive(Clone, Copy, Debug)]
pub struct Click {
    pub window: u32,
    pub button: u32,
    /// In X pixels.
    pub at: (i32, i32),
}

struct Docked {
    /// Without what its window shows.
    icon: Icon,
    /// Its window's parent, at `left` in the tray's: Mono moves its icon to 0,0 of the parent.
    slot: u32,
    left: i16,
    size: (u16, u16),
    damage: u32,
    read_at: Option<Instant>,
    /// The pixel to click, in its window.
    spot: (i16, i16),
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        MANAGER,
        _NET_SYSTEM_TRAY_OPCODE,
        _NET_SYSTEM_TRAY_S0,
        _NET_SYSTEM_TRAY_VISUAL,
        _NET_WM_NAME,
        _XEMBED,
        _XEMBED_INFO,
    }
}

pub(super) struct Tray<'a> {
    conn: &'a RustConnection,
    window: u32,
    atoms: Atoms,
    back: Sender<Back>,
    /// Finds the pid and the app of an X window. On a thread of its own, as a program's root may
    /// lie on a mount that never answers, and a click waits for no request.
    asked: Queue<(u32, Arc<()>)>,
    icons: Vec<Docked>,
    /// When it goes to the corner of the primary output. Wine counts from there, and hides for good
    /// each icon that by its last place lies outside all outputs when they change.
    pub(super) back_at: Option<Instant>,
    /// Whether a press is on its way to the server.
    pressing: bool,
}

/// For the tray but while a click goes to it: X gives each to the top window there, shown or not.
fn under() -> ConfigureWindowAux {
    ConfigureWindowAux::new().stack_mode(StackMode::BELOW)
}

impl<'a> Tray<'a> {
    /// Makes `window`, an id of `conn`, the tray of the display. `found` takes [`Req::TrayDock`].
    pub(super) fn start(
        conn: &'a Arc<RustConnection>,
        root: u32,
        window: u32,
        back: Sender<Back>,
        found: mpsc::Sender<Req>,
    ) -> Result<Tray<'a>, Box<dyn std::error::Error>> {
        let atoms = Atoms::new(conn)?.reply()?;
        conn.damage_query_version(1, 1)?.reply()?;
        // From 2.1 on raw events also come while a program holds the pointer grab.
        conn.xinput_xi_query_version(2, 2)?.reply()?;
        let presses = xinput::EventMask {
            deviceid: Device::ALL_MASTER.into(),
            mask: vec![XIEventMask::RAW_BUTTON_PRESS],
        };
        conn.xinput_xi_select_events(root, &[presses])?;
        // A program draws an icon with clear parts only if the tray offers a visual with alpha.
        let visual = (conn.setup().roots[0].allowed_depths.iter())
            .filter(|d| d.depth == 32)
            .flat_map(|d| &d.visuals)
            .find(|v| v.class == VisualClass::TRUE_COLOR)
            .ok_or("no visual with alpha")?
            .visual_id;
        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?;
        let side = *SIDES.end();
        let width = side * MAX_REGISTRATIONS as u16;
        let aux = CreateWindowAux::new().border_pixel(0).colormap(colormap).override_redirect(1);
        let kind = WindowClass::INPUT_OUTPUT;
        conn.create_window(32, window, root, 0, 0, width, side, 0, kind, visual, &aux)?;
        conn.configure_window(window, &under())?;
        let (selection, offered) = (atoms._NET_SYSTEM_TRAY_S0, atoms._NET_SYSTEM_TRAY_VISUAL);
        conn.change_property32(PropMode::REPLACE, window, offered, AtomEnum::VISUALID, &[visual])?;
        conn.set_selection_owner(window, selection, CURRENT_TIME)?;
        // The program that started the server may have looked for a tray already.
        let told = [CURRENT_TIME, selection, window, 0, 0];
        let told = ClientMessageEvent::new(32, root, atoms.MANAGER, told);
        conn.send_event(false, root, EventMask::STRUCTURE_NOTIFY, told)?.check()?;
        let theirs = conn.clone();
        let asked = Queue::new("x11-tray-app", move |(window, _waits)| {
            // With an answer to wait for all the time, the reader of events falls behind a flood.
            std::thread::sleep(Duration::from_millis(2));
            let Some(pid) = client_pid(&theirs, window) else {
                return;
            };
            let _ = found.send(Req::TrayDock(Box::new(Icon {
                window,
                pid,
                app: crate::sandbox::x11_identity(pid, Path::new("/proc")),
                class: None,
                title: None,
                picture: None,
            })));
        });
        Ok(Tray {
            conn,
            window,
            atoms,
            back,
            asked,
            icons: Vec::new(),
            back_at: Some(Instant::now()),
            pressing: false,
        })
    }

    /// When to call [`Tray::do_due`]; None for nothing to do.
    pub(super) fn due(&self) -> Option<Instant> {
        self.icons.iter().filter_map(|i| i.read_at).chain(self.back_at).min()
    }

    pub(super) fn do_due(&mut self) -> Result<(), ConnectionError> {
        let now = Instant::now();
        if self.back_at.take_if(|at| *at <= now).is_some() {
            let root = self.conn.setup().roots[0].root;
            let outputs = self.conn.randr_get_monitors(root, true)?.reply();
            if let Some(o) = outputs.iter().flat_map(|o| &o.monitors).find(|o| o.primary) {
                let there = under().x(i32::from(o.x)).y(i32::from(o.y));
                self.conn.configure_window(self.window, &there)?;
                self.conn.flush()?;
            }
        }
        for i in 0..self.icons.len() {
            if self.icons[i].read_at.take_if(|at| *at <= now).is_some() {
                self.read(i)?;
            }
        }
        Ok(())
    }

    /// `waits` counts the event until its work is done.
    pub(super) fn heard(
        &mut self,
        event: Event,
        waits: Arc<()>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        match event {
            Event::ClientMessage(e)
                if e.type_ == self.atoms._NET_SYSTEM_TRAY_OPCODE && e.format == 32 =>
            {
                let [_, asks, window, ..] = e.data.as_data32();
                if asks == REQUEST_DOCK {
                    let _ = self.asked.send((window, waits));
                }
            }
            Event::DestroyNotify(e) => self.gone(e.window)?,
            Event::ReparentNotify(e) if self.icons.iter().all(|i| i.slot != e.parent) => {
                self.gone(e.window)?
            }
            Event::PropertyNotify(e) => self.changed(e.window),
            Event::DamageNotify(e) => self.changed(e.drawable),
            Event::XinputRawButtonPress(_) => self.taken()?,
            _ => {}
        }
        Ok(())
    }

    fn changed(&mut self, window: u32) {
        if let Some(icon) = self.icons.iter_mut().find(|i| i.icon.window == window) {
            icon.read_at.get_or_insert_with(|| Instant::now() + SETTLE);
        }
    }

    /// Takes the window of `icon`, whose app was found.
    pub(super) fn dock(&mut self, icon: Icon) -> Result<(), ConnectionError> {
        let window = icon.window;
        let theirs = self.icons.iter().filter(|i| match &icon.app {
            app @ AppIdentity::Sandboxed { .. } => i.icon.app == *app,
            _ => i.icon.pid == icon.pid,
        });
        if self.icons.len() >= MAX_REGISTRATIONS
            || theirs.count() >= MAX_REGISTRATIONS_PER_APP
            || self.icons.iter().any(|i| i.icon.window == window)
        {
            return Ok(());
        }
        let conn = self.conn;
        let damage = conn.generate_id().map_err(|_| ConnectionError::UnknownError)?;
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        conn.change_window_attributes(window, &events)?;
        // A row, since X cuts what lies under another icon out of a picture.
        let free = |left: &i16| self.icons.iter().all(|i| i.left != *left);
        let side = *SIDES.end();
        let left = (0..).map(|n| n * side as i16).find(free).unwrap_or(0);
        let slot = conn.generate_id().map_err(|_| ConnectionError::UnknownError)?;
        let kind = WindowClass::COPY_FROM_PARENT;
        let aux = CreateWindowAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
        conn.create_window(0, slot, self.window, left, 0, side, side, 0, kind, 0, &aux)?;
        conn.map_window(slot)?;
        // Refused for a window that went, or one with its parent's background.
        if conn.reparent_window(window, slot, 0, 0)?.check().is_err() {
            conn.destroy_window(slot)?;
            return conn.flush();
        }
        conn.damage_create(damage, window, ReportLevel::NON_EMPTY)?;
        let embedded = [CURRENT_TIME, XEMBED_EMBEDDED_NOTIFY, 0, slot, 0];
        let told = ClientMessageEvent::new(32, window, self.atoms._XEMBED, embedded);
        conn.send_event(false, window, EventMask::NO_EVENT, told)?;
        conn.map_window(self.window)?;
        let (size, spot) = ((0, 0), (0, 0));
        self.icons.push(Docked { icon, slot, left, size, damage, read_at: None, spot });
        self.read(self.icons.len() - 1)
    }

    fn gone(&mut self, window: u32) -> Result<(), ConnectionError> {
        let Some(i) = self.icons.iter().position(|i| i.icon.window == window) else {
            return Ok(());
        };
        // Gone with a destroyed window, when this answers with an error that nobody waits for.
        let docked = self.icons.remove(i);
        self.conn.damage_destroy(docked.damage)?;
        self.conn.destroy_window(docked.slot)?;
        let _ = self.back.send(Back::TrayIcon(Box::new(docked.icon)));
        self.conn.flush()
    }

    /// Reads icon `i` again and tells the compositor what changed of it.
    fn read(&mut self, i: usize) -> Result<(), ConnectionError> {
        let (conn, atoms) = (self.conn, &self.atoms);
        let docked = &mut self.icons[i];
        let window = docked.icon.window;
        let property =
            |name: u32, len| conn.get_property(false, window, name, AtomEnum::ANY, 0, len);
        let info = property(atoms._XEMBED_INFO, 2)?;
        let title = property(atoms._NET_WM_NAME, 256)?;
        let class = WmClass::get(conn, window)?;
        let geometry = conn.get_geometry(window)?;
        // One without the property is shown.
        let flags = info.reply().ok().and_then(|r| r.value32()?.nth(1));
        if flags.is_some_and(|f| f & XEMBED_MAPPED == 0) {
            conn.unmap_window(window)?;
            let _ = self.back.send(Back::TrayIcon(Box::new(docked.icon.clone())));
            return conn.flush();
        }
        conn.map_window(window)?;
        conn.damage_subtract(docked.damage, NONE, NONE)?;
        // A window gone by now answers with an error, and its event is on the way.
        let Ok(geometry) = geometry.reply() else {
            return Ok(());
        };
        let (w, h) = (geometry.width, geometry.height);
        if !SIDES.contains(&w) || !SIDES.contains(&h) {
            conn.configure_window(window, &ConfigureWindowAux::new().width(SIDE).height(SIDE))?;
            return conn.flush();
        }
        let image = conn.get_image(ImageFormat::Z_PIXMAP, window, 0, 0, w, h, u32::MAX)?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let title = title.reply().ok().map(|r| text(&r.value));
        let class = class.reply().ok().flatten().map(|c| text(c.class()));
        let Some((picture, spot)) =
            image.reply().ok().and_then(|r| picture(r.depth, (w.into(), h.into()), &r.data))
        else {
            return Ok(());
        };
        (docked.size, docked.spot) = ((w, h), spot);
        let now = Icon { class, title, picture: Some(picture), ..docked.icon.clone() };
        let _ = self.back.send(Back::TrayIcon(Box::new(now)));
        Ok(())
    }

    /// Puts the icon under the click, where the compositor then presses. In place of one hidden in
    /// the meantime our window takes the press, which nobody hears.
    pub(super) fn place(&mut self, click: Click) -> Result<(), Box<dyn std::error::Error>> {
        let Some(docked) = self.icons.iter().find(|i| i.icon.window == click.window) else {
            return Ok(());
        };
        let (left, spot) = (docked.left, docked.spot);
        let (x, y) = (click.at.0 as i16 - spot.0, click.at.1 as i16 - spot.1);
        let here = ConfigureWindowAux::new().x(i32::from(x - left)).y(i32::from(y));
        self.conn.configure_window(self.window, &here.stack_mode(StackMode::ABOVE))?;
        // Wine takes each icon to lie in the tray's left corner unless it is told.
        let told = ConfigureNotifyEvent {
            response_type: CONFIGURE_NOTIFY_EVENT,
            event: click.window,
            window: click.window,
            x,
            y,
            width: docked.size.0,
            height: docked.size.1,
            ..Default::default()
        };
        self.conn.send_event(false, click.window, EventMask::STRUCTURE_NOTIFY, told)?;
        self.conn.sync()?;
        self.back_at = Some(Instant::now() + STAYS);
        let _ = self.back.send(Back::TrayPlaced(click, (left + spot.0, spot.1)));
        Ok(())
    }

    /// A press goes to the server next, and the tray stays under it until then.
    pub(super) fn pressed(&mut self) {
        (self.pressing, self.back_at) = (true, None);
    }

    /// The server took a press. It gives the icon its event before it answers another request.
    fn taken(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if std::mem::take(&mut self.pressing) {
            self.back_at = Some(Instant::now() + STAYS);
            self.conn.configure_window(self.window, &under())?;
            self.conn.sync()?;
            let _ = self.back.send(Back::TrayPressed);
        }
        Ok(())
    }
}

/// From the pixels of a window: without the clear margin that all sides share, and with the visible
/// pixel next to its middle, since Wine cuts the clear ones out. None for one that shows nothing.
fn picture(depth: u8, (w, h): (usize, usize), data: &[u8]) -> Option<(IconSource, (i16, i16))> {
    let format = if depth == 32 { icon::DRM_FORMAT_ARGB8888 } else { icon::DRM_FORMAT_XRGB8888 };
    let whole = icon::convert(data, w, h, 4 * w, format)?.pixels;
    let seen = || (0..w * h).filter(|&i| whole[i] != 0).map(|i| (i % w, i / w));
    let off =
        |(x, y): (usize, usize)| (2 * x + 1).abs_diff(w).pow(2) + (2 * y + 1).abs_diff(h).pow(2);
    let spot = seen().min_by_key(|&p| off(p))?;
    let clear = seen().map(|(x, y)| x.min(y).min(w - 1 - x).min(h - 1 - y)).min()?;
    let margin = clear.min(w.min(h).saturating_sub(MIN_PICTURE) / 2);
    let (width, height) = (w - 2 * margin, h - 2 * margin);
    let pixels = (margin..margin + height)
        .flat_map(|y| &whole[y * w + margin..][..width])
        .copied()
        .collect();
    let picture = IconSource { width: width as u32, height: height as u32, pixels };
    Some((picture, (spot.0 as i16, spot.1 as i16)))
}

impl State {
    /// A click on the tray item of X window `window` at layout point `at`.
    pub(crate) fn x11_icon_clicked(&mut self, window: u32, button: u32, at: (i32, i32)) {
        let scale = self.x11_scale() as i32;
        let at = (at.0 * scale, at.1 * scale);
        self.xwayland.send(Req::TrayClick(Click { window, button, at }));
    }

    /// The pixel `spot` of the tray's window, one of the icon, lies under `click`: the pointer goes
    /// into it where it is, and presses.
    pub(super) fn x11_icon_placed(&mut self, click: Click, spot: (i16, i16)) {
        let pointer = self.pointer();
        let Some(surface) = self.xwayland.tray_surface.clone() else {
            return;
        };
        if self.desktop_locked() {
            return;
        }
        let (location, scale) = (self.pointer_location(), self.x11_scale());
        let inside = |v: i16| (f64::from(v) + 0.5) / scale;
        let origin = location - Point::from((inside(spot.0), inside(spot.1)));
        let (serial, time) = (SERIAL_COUNTER.next_serial(), InputTime::now());
        // A right press acts while it is held, which keeps the pointer on the taskbar.
        pointer.unset_grab(self, serial, time);
        let motion = MotionEvent { location, serial, time };
        pointer.motion(self, Some((surface.into(), origin)), &motion);
        // First, as the helper hears the server take the press.
        self.xwayland.send(Req::TrayPressed);
        let press = self.x11_button(click.button, ButtonState::Pressed);
        // A program that holds the server's answer back has the pointer until then.
        crate::timers::once(&self.handle, STAYS, move |state: &mut State| {
            if state.pointer().has_grab(press) {
                state.x11_icon_pressed();
            }
        });
    }

    /// The server took the press, or [`STAYS`] or the person's next press ends the wait for that.
    /// Before, it would handle the pointer's way out first and press on the root window.
    pub(crate) fn x11_icon_pressed(&mut self) {
        if let Some(start) = self.pointer().grab_start_data()
            && let Some((on, _)) = start.focus
            && on.surface().is_some_and(|s| self.xwayland.tray_surface.as_ref() == Some(s))
        {
            self.x11_button(start.button, ButtonState::Released);
            self.repoint_here();
        }
    }

    pub(super) fn x11_button(&mut self, button: u32, state: ButtonState) -> Serial {
        let (serial, time) = (SERIAL_COUNTER.next_serial(), InputTime::now());
        let pointer = self.pointer();
        pointer.button(self, &ButtonEvent { button, state, serial, time });
        pointer.frame(self);
        serial
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::harness::{
        Harness,
        x11::{X11Client, await_x, x_atom, x_once},
    };
    use crate::input::{BTN_LEFT, BTN_RIGHT};
    use crate::tray::{ClickKind, TrayCommand, TrayItem};

    fn item(state: &State, xid: u32) -> Option<&TrayItem> {
        state.tray.as_ref().unwrap().item(&format!("x11:{xid:#x}"))
    }

    fn ask(h: &mut Harness, x: &X11Client, xid: u32) {
        x_once(h, x, |c| {
            let selection = x_atom(c, "_NET_SYSTEM_TRAY_S0");
            let tray = c.get_selection_owner(selection).unwrap().reply().unwrap().owner;
            let opcode = x_atom(c, "_NET_SYSTEM_TRAY_OPCODE");
            let ask = ClientMessageEvent::new(32, tray, opcode, [0, REQUEST_DOCK, xid, 0, 0]);
            c.send_event(false, tray, EventMask::NO_EVENT, ask).unwrap().check().unwrap();
        });
    }

    /// A white icon of `x`, once the taskbar has it.
    pub(crate) fn dock(h: &mut Harness, x: &X11Client, side: u16) -> u32 {
        let xid = Harness::create_x11_override(x, (0, 0), (side, side), None);
        ask(h, x, xid);
        h.until("the icon shows", |s| item(s, xid).is_some());
        h.until("the tray has its surface", |s| s.xwayland.tray_surface.is_some());
        xid
    }

    /// An icon of `x` as one of process `pid`, once the taskbar has it.
    fn dock_of(h: &mut Harness, x: &X11Client, pid: u32) -> u32 {
        let window = Harness::create_x11_override(x, (0, 0), (20, 20), None);
        x.conn().sync().unwrap();
        let app = AppIdentity::Host { desktop_id: None };
        let icon = Icon { window, pid, app, class: None, title: None, picture: None };
        h.state.xwayland.send(Req::TrayDock(Box::new(icon)));
        h.until("the icon shows", |s| item(s, window).is_some());
        window
    }

    fn click(h: &mut Harness, icon: u32, kind: ClickKind) {
        let id = format!("x11:{icon:#x}");
        let click = TrayCommand::Click { id, x: 450, y: 470, kind, token: None, by_key: false };
        crate::tray::send(&mut h.state, click);
    }

    pub(crate) fn retitle(h: &mut Harness, x: &X11Client, xid: u32, title: &str) {
        x_once(h, x, |c| {
            let (name, text) = (x_atom(c, "_NET_WM_NAME"), x_atom(c, "UTF8_STRING"));
            c.change_property8(PropMode::REPLACE, xid, name, text, title.as_bytes()).unwrap();
            c.flush().unwrap();
        });
        h.until("the title is read", |s| item(s, xid).is_some_and(|i| i.title == title));
    }

    /// The window that hears the next press, its X button and where on the root, and the last place
    /// that an icon heard before.
    fn press(h: &mut Harness, x: &X11Client) -> (u32, u8, [(i16, i16); 2]) {
        x_once(h, x, |c| {
            let told = std::cell::Cell::new((0, 0));
            await_x(c, |e| match e {
                Event::ConfigureNotify(e) => {
                    told.set((e.x, e.y));
                    None
                }
                Event::ButtonPress(e) => {
                    Some((e.event, e.detail, [(e.root_x, e.root_y), told.get()]))
                }
                _ => None,
            })
        })
    }

    #[test]
    fn a_click_reaches_its_icon_alone() {
        for scale in [1, 2] {
            let mut h = Harness::with_toml("[display]\nxwayland_native_scale = true\n");
            let out = h.output("TEST-1", 640 * scale, 480 * scale);
            h.rescale(&out, f64::from(scale));
            let _tray = crate::tray::headless(&mut h.state);
            let x = h.connect_x11();
            // Its X window reaches under the taskbar.
            let below = h.map_x11(&x, "below", 400 * scale, 400 * scale);
            h.state.move_to(below, 100, 100);
            // Of no process: a click lets one open windows in front, in every test.
            let [first, second] = [0; 2].map(|_| dock_of(&mut h, &x, u32::MAX));
            h.until("the tray has its surface", |s| s.xwayland.tray_surface.is_some());
            let drawn = item(&h.state, first).unwrap().icon.pixmaps.clone();
            let below = h.x11_id(below);
            x_once(&mut h, &x, |c| {
                // As Mono does with its icon.
                let corner = ConfigureWindowAux::new().x(0).y(0);
                c.configure_window(second, &corner).unwrap().check().unwrap();
                let events = EventMask::BUTTON_PRESS | EventMask::STRUCTURE_NOTIFY;
                let events = ChangeWindowAttributesAux::new().event_mask(events);
                for window in [below, first, second] {
                    c.change_window_attributes(window, &events).unwrap().check().unwrap();
                }
            });
            h.pointer_to(450.0, 470.0);
            for (icon, button, kind, heard) in [
                (first, BTN_LEFT, ClickKind::Activate, 1),
                (second, BTN_LEFT, ClickKind::Activate, 1),
                (second, BTN_RIGHT, ClickKind::ContextMenu, 3),
            ] {
                h.button(button, true);
                click(&mut h, icon, kind);
                let at = (450 * scale as i16, 470 * scale as i16);
                let want = (icon, heard, [at, (at.0 - 9, at.1 - 9)]);
                assert_eq!(press(&mut h, &x), want, "scale {scale}");
                h.until("the pointer is free", |s| !s.pointer().is_grabbed());
                h.button(button, false);
            }
            retitle(&mut h, &x, first, "after the clicks");
            assert!(item(&h.state, first).unwrap().icon.pixmaps == drawn, "scale {scale}");
        }
    }

    #[test]
    fn a_left_click_first_tells_the_icons_program_that_show_desktop_minimized_its_windows() {
        use crate::mapfocus::tests::{reap, sleep_as};
        let dir = crate::harness::scratch_dir("icon-tells");
        let (wine, java) = (sleep_as(&dir, "wine-preloader"), sleep_as(&dir, "java"));
        let left = ClickKind::Activate;
        for (what, draws, other, kind, desktop, hears) in [
            ("its own", java(), None, left, 0, true),
            ("a right click", java(), None, ClickKind::ContextMenu, 0, false),
            ("its own on another desktop", java(), None, left, 1, false),
            ("another program's", java(), Some(wine()), left, 0, false),
            ("one in Wine", wine(), Some(wine()), left, 0, true),
            ("one outside Wine", wine(), Some(java()), left, 0, false),
        ] {
            let mut h = Harness::new();
            h.output("TEST-1", 640, 480);
            let _tray = crate::tray::headless(&mut h.state);
            let x = h.connect_x11();
            let window = h.map_x11(&x, "app", 200, 100);
            let runs = other.as_ref().unwrap_or(&draws).id();
            h.state.win_mut(window).unwrap().x11_pid = Some(runs as i32);
            let (xid, icon) = (h.x11_id(window), dock_of(&mut h, &x, draws.id()));
            x_once(&mut h, &x, |c| {
                for (window, events) in
                    [(xid, EventMask::PROPERTY_CHANGE), (icon, EventMask::BUTTON_PRESS)]
                {
                    let events = ChangeWindowAttributesAux::new().event_mask(events);
                    c.change_window_attributes(window, &events).unwrap().check().unwrap();
                }
            });
            h.state.run_action(&crate::config::Action::ShowDesktop, 0);
            h.state.switch_desktop(desktop);
            click(&mut h, icon, kind);
            let state = x.atom("WM_STATE");
            let heard = x_once(&mut h, &x, |c| {
                let told = std::cell::Cell::new(false);
                await_x(c, |e| match e {
                    Event::PropertyNotify(e) if e.atom == state => {
                        told.set(true);
                        None
                    }
                    Event::ButtonPress(_) => Some(told.get()),
                    _ => None,
                })
            });
            assert_eq!(heard, hears, "{what}");
            other.into_iter().chain([draws]).for_each(reap);
        }
    }

    #[test]
    fn no_click_goes_under_the_lock() {
        for locked in [false, true] {
            let mut h = Harness::new();
            h.output("TEST-1", 640, 480);
            let _tray = crate::tray::headless(&mut h.state);
            let x = h.connect_x11();
            let window = dock(&mut h, &x, 20);
            if locked {
                crate::lockview::lock(&mut h.state);
            }
            let click = Click { window, button: BTN_LEFT, at: (300, 470) };
            h.state.x11_icon_placed(click, (9, 9));
            let focus = h.state.pointer().current_focus();
            let focus = focus.and_then(|f| f.surface().cloned());
            assert_eq!(focus == h.state.xwayland.tray_surface, !locked);
        }
    }

    #[test]
    fn an_icon_comes_and_goes_as_its_program_says() {
        let mut h = Harness::new();
        h.output("TEST-1", 640, 480);
        let _tray = crate::tray::headless(&mut h.state);
        let x = h.connect_x11();
        let icons: Vec<u32> =
            (0..MAX_REGISTRATIONS_PER_APP).map(|_| dock(&mut h, &x, 20)).collect();
        let refused = Harness::create_x11_override(&x, (0, 0), (20, 20), None);
        ask(&mut h, &x, refused);
        retitle(&mut h, &x, icons[1], "Two new messages");
        assert!(item(&h.state, refused).is_none(), "one past the limit of a program");
        // Two, as the refused one may be looked up only now.
        for icon in [icons[0], icons[2]] {
            x_once(&mut h, &x, |c| c.destroy_window(icon).unwrap().check().unwrap());
            h.until("a destroyed icon goes", |s| item(s, icon).is_none());
        }
        let odd = Harness::create_x11_override(&x, (0, 0), (20, 20), None);
        x_once(&mut h, &x, |c| {
            let parents = ChangeWindowAttributesAux::new().background_pixmap(1u32);
            c.change_window_attributes(odd, &parents).unwrap().check().unwrap();
        });
        ask(&mut h, &x, odd);
        let small = dock(&mut h, &x, 1);
        assert!(item(&h.state, odd).is_none(), "the server refuses to move it");
        assert_eq!(item(&h.state, small).unwrap().icon.pixmaps[0].width, SIDE);
        for shown in [false, true] {
            x.set_property(icons[1], "_XEMBED_INFO", &[0, shown.into()]);
            x.conn().flush().unwrap();
            h.until("the icon hides and shows", |s| item(s, icons[1]).is_some() == shown);
        }
        assert!(h.state.windows.is_empty(), "the tray makes no window");

        x.conn().kill_client(x.wm_window()).unwrap();
        x.conn().flush().unwrap();
        h.until("the server takes its icons along", |s| item(s, icons[1]).is_none());
    }

    #[test]
    fn a_window_with_the_number_of_one_given_away_opens() {
        for docked in [true, false] {
            let mut h = Harness::new();
            h.output("TEST-1", 640, 480);
            let _tray = crate::tray::headless(&mut h.state);
            let x = h.connect_x11();
            let given = Harness::create_x11_override(&x, (0, 0), (20, 20), None);
            // As this one shows, the window manager has heard of the first.
            let taker = h.map_x11(&x, "taker", 100, 100);
            if docked {
                ask(&mut h, &x, given);
                h.until("the icon shows", |s| item(s, given).is_some());
            } else {
                let taker = h.x11_id(taker);
                x_once(&mut h, &x, |c| {
                    c.reparent_window(given, taker, 0, 0).unwrap().check().unwrap()
                });
            }
            // The server gives the numbers of a program that ended to the next one, whose first
            // requests come at once.
            x_once(&mut h, &x, |c| {
                let (root, class) = (c.setup().roots[0].root, WindowClass::INPUT_OUTPUT);
                let aux = CreateWindowAux::new().background_pixel(0);
                c.destroy_window(given).unwrap();
                c.create_window(0, given, root, 0, 0, 200, 100, 0, class, 0, &aux).unwrap();
                let (name, text) = (AtomEnum::WM_NAME, AtomEnum::STRING);
                c.change_property8(PropMode::REPLACE, given, name, text, b"later").unwrap();
                c.sync().unwrap();
            });
            let window = h.show_x11(&x, given);
            assert_eq!(h.state.win(window).unwrap().title(), "later", "docked: {docked}");
        }
    }

    #[test]
    fn requests_past_the_most_that_wait_are_dropped_unread() {
        let mut h = Harness::new();
        h.output("TEST-1", 640, 480);
        let _tray = crate::tray::headless(&mut h.state);
        let x = h.connect_x11();
        let shown = dock(&mut h, &x, 20);
        let [late @ .., last] =
            [0; 7].map(|_| Harness::create_x11_override(&x, (0, 0), (20, 20), None));
        x_once(&mut h, &x, |c| {
            let selection = x_atom(c, "_NET_SYSTEM_TRAY_S0");
            let tray = c.get_selection_owner(selection).unwrap().reply().unwrap().owner;
            let opcode = x_atom(c, "_NET_SYSTEM_TRAY_OPCODE");
            for window in late.iter().flat_map(|&w| [shown; 500].into_iter().chain([w])) {
                let ask =
                    ClientMessageEvent::new(32, tray, opcode, [0, REQUEST_DOCK, window, 0, 0]);
                c.send_event(false, tray, EventMask::NO_EVENT, ask).unwrap();
            }
            c.sync().unwrap();
        });
        for _ in 0..2000 {
            if item(&h.state, last).is_none() {
                ask(&mut h, &x, last);
            }
        }
        assert!(item(&h.state, last).is_some(), "there is room again");
        assert!(late.iter().any(|&w| item(&h.state, w).is_none()), "500 came before each");
    }

    #[test]
    fn a_picture_is_what_shows_of_the_window() {
        /// A `side` wide window of `depth`, clear but for `seen` at these places.
        fn window(
            side: usize,
            depth: u8,
            seen: [u8; 4],
            at: &[(usize, usize)],
        ) -> Option<(IconSource, (i16, i16))> {
            let mut data = vec![0; side * side * 4];
            for (x, y) in at {
                data[(y * side + x) * 4..][..4].copy_from_slice(&seen);
            }
            picture(depth, (side, side), &data)
        }
        let red = [0, 0, 255, 255];
        for (what, side, at, size, spot) in [
            ("16 px in the middle of 20", 20, &[(2, 2), (17, 17), (10, 9)][..], 16, (10, 9)),
            ("one side is used", 20, &[(0, 10), (3, 9)], 20, (3, 9)),
            ("a small dot keeps 16 px", 24, &[(12, 12)], 16, (12, 12)),
        ] {
            let (picture, pixel) = window(side, 32, red, at).expect(what);
            assert_eq!((picture.width, picture.height, pixel), (size, size, spot), "{what}");
            assert!(picture.pixels.contains(&0xFFFF_0000), "{what}");
        }
        assert!(window(20, 32, red, &[]).is_none(), "nothing is drawn yet");
        let (opaque, _) = window(16, 24, [1, 2, 3, 0], &[(0, 0)]).unwrap();
        assert_eq!(opaque.pixels[..2], [0xFF03_0201, 0xFF00_0000], "24 bits have no alpha");
    }
}
