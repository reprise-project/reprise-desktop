//! The scale X11 programs draw at. Off (`[display] xwayland_native_scale = false`) it is 1 and X11
//! coordinates are layout coordinates. On, Xwayland's client scale is the largest whole output
//! scale: Smithay's window manager, seat and outputs then map every X11 position and size through
//! it, the X screen is in device pixels, and `Xft.dpi` in `RESOURCE_MANAGER` and XSETTINGS
//! (`xsettings`) tell toolkits to draw that much larger. X has one screen, so a lower-scale
//! output shows X11 programs scaled down, as it does everything Reprise draws at the next whole
//! scale. X11 programs size their cursor from `XCURSOR_SIZE`, which Wayland programs share, so
//! Xwayland's cursor is drawn at its buffer size in layout pixels ([`cursor_scale`]), as with the
//! key off.

use std::sync::Mutex;

use smithay::{
    input::pointer::CursorImageStatus,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{Client, Resource as _, protocol::wl_surface::WlSurface},
    },
    wayland::compositor::with_states,
    xwayland::XWaylandClientData,
};

use crate::compositor::State;
use crate::mutex::lock;
use crate::window::{Kind, WindowId};

/// `Xft.dpi` at scale 1.
pub(super) const BASE_DPI: u32 = 96;

/// How long programs have to answer the X sizes a scale change kept before `State::cut_kept`.
const KEPT_ANSWER: std::time::Duration = std::time::Duration::from_secs(1);

/// The client scale for Xwayland: the largest of the outputs' whole scales (`whole`) when `on`.
pub(super) fn wanted(on: bool, whole: impl IntoIterator<Item = i32>) -> f64 {
    if !on {
        return 1.0;
    }
    f64::from(whole.into_iter().max().unwrap_or(1).max(1))
}

/// The whole scale X11 programs are told for client scale `scale`; None at 1, which writes nothing
/// at startup. A server told a scale before is told 1 ([`State::sync_x11_dpi`]).
pub(super) fn told(scale: f64) -> Option<u32> {
    (scale != 1.0).then(|| scale.round() as u32)
}

/// `Xft.dpi` at whole scale `scale`.
pub(super) fn xft_dpi(scale: u32) -> u32 {
    BASE_DPI.saturating_mul(scale)
}

/// An `Xft.dpi` resource value in 1024ths of a dpi, as XSETTINGS carry it; None unless it is a
/// number from 1 to 4096.
pub(super) fn dpi_in_1024ths(value: &str) -> Option<i32> {
    let dpi: f64 = value.trim().parse().ok()?;
    (1.0..=4096.0)
        .contains(&dpi)
        .then(|| (dpi * 1024.0).round() as i32)
}

/// `RESOURCE_MANAGER`'s text `resources` with its `Xft.dpi` line set to `value`, or dropped for
/// None, and the value the line had.
pub(super) fn with_xft_dpi(resources: &str, value: Option<&str>) -> (String, Option<String>) {
    let mut had = None;
    let mut out = String::new();
    for l in resources.lines() {
        match l.split_once(':') {
            Some((key, v)) if key.trim() == "Xft.dpi" => had = Some(v.trim().to_owned()),
            _ => out.extend([l, "\n"]),
        }
    }
    if let Some(value) = value {
        out.push_str(&format!("Xft.dpi:\t{value}\n"));
    }
    (out, had)
}

/// Xwayland's client scale when it last set a surface as its cursor. Smithay maps the hotspot
/// and the surface size through the scale of that moment, so a later change must not regrow them.
struct CursorScale(Mutex<f64>);

/// Keeps Xwayland's client scale on `image` when it is Xwayland's cursor surface; call it each
/// time a client sets its cursor.
pub(crate) fn hold_cursor_scale(image: &CursorImageStatus) {
    let CursorImageStatus::Surface(surface) = image else {
        return;
    };
    let Some(scale) = (surface.client()).and_then(|c| {
        (c.get_data::<XWaylandClientData>()).map(|d| d.compositor_state.client_scale())
    }) else {
        return;
    };
    with_states(surface, |s| {
        let held = s
            .data_map
            .get_or_insert_threadsafe(|| CursorScale(Mutex::new(scale)));
        *lock(&held.0) = scale;
    });
}

/// How much larger than its client-scaled size cursor `surface` is drawn: the scale
/// [`hold_cursor_scale`] kept for Xwayland's cursor, else 1.
pub(crate) fn cursor_scale(surface: &WlSurface) -> f64 {
    with_states(surface, |s| {
        (s.data_map.get::<CursorScale>()).map(|c| *lock(&c.0))
    })
    .unwrap_or(1.0)
}

/// Sets `client`'s scale to `scale`; the scale it had when that changed it.
fn set_client_scale(client: &Client, scale: f64) -> Option<f64> {
    let data = client.get_data::<XWaylandClientData>()?;
    let old = data.compositor_state.client_scale();
    if old == scale {
        return None;
    }
    data.compositor_state.set_client_scale(scale);
    Some(old)
}

impl State {
    /// [`wanted`] for the outputs in the layout and the config.
    pub(crate) fn x11_scale(&self) -> f64 {
        wanted(
            self.config.xwayland_native_scale,
            (self.scene.outputs().iter()).map(|o| o.current_scale().integer_scale()),
        )
    }

    /// Xwayland's `client`, spawned and not yet past any global: it starts at [`State::x11_scale`].
    pub(super) fn start_x11_scale(&mut self, client: &Client) {
        set_client_scale(client, self.x11_scale());
        self.xwayland.client = Some(client.clone());
    }

    /// Brings a running Xwayland to [`State::x11_scale`]: outputs are resent in client pixels,
    /// managed windows keep their X size (fitted ones get their layout size once the new XSETTINGS
    /// are out) and their layout place, and open menus keep their X position. Republishes the
    /// session's `QT_FONT_DPI` when the scale X11 programs are told crosses 1.
    pub(crate) fn sync_x11_scale(&mut self) {
        let scale = self.x11_scale();
        if self.env.set_x11_scaled(told(scale).is_some()) {
            crate::spawn::export_session_env(&self.env);
        }
        let Some(client) = self.xwayland.client.clone() else {
            return;
        };
        let mut fitted = Vec::new();
        if let Some(old) = set_client_scale(&client, scale) {
            log::info!("X11 programs draw at scale {scale}");
            for o in self.scene.outputs() {
                o.change_current_state(None, None, None, None);
            }
            let at = |v: i32| (f64::from(v) * old / scale).round() as i32;
            let held: Vec<_> = (self.windows.iter())
                .filter(|w| self.layout_holds(w.id))
                .map(|w| w.id)
                .collect();
            for w in &mut self.windows {
                let Kind::X11(x) = &w.kind else {
                    continue;
                };
                if w.override_redirect {
                    continue;
                }
                let x = x.clone();
                let mut rect = x.last_configure();
                // A window a state or arrangement holds keeps its layout size.
                if held.contains(&w.id) {
                    fitted.push((x, rect));
                    continue;
                }
                // Whole, as a toolkit following XSETTINGS scales whatever X size it has; a
                // program drawing it as it is gets cut to its room after `KEPT_ANSWER`.
                rect.size = (at(rect.size.w).max(1), at(rect.size.h).max(1)).into();
                // A layout pass before the program answers must not fit the window to it.
                w.x11_kept = Some((rect.size.w, rect.size.h));
                (w.x11_unkept).get_or_insert((w.unshaded_frame(), (w.client_w, w.client_h)));
                if let Err(e) = x.configure(rect) {
                    log::debug!("x11 configure at a new scale: {e}");
                }
            }
            self.wait_for_kept();
            let menus: Vec<_> = (self.windows.iter_mut())
                .filter(|w| w.mapped && w.override_redirect && w.x11().is_some())
                .map(|w| {
                    (w.x, w.y) = (at(w.x), at(w.y));
                    w.id
                })
                .collect();
            for w in menus {
                self.redraw_changed(|s| s.relayout(w));
            }
        }
        self.sync_x11_dpi();
        // GTK takes a size sent before the new XSETTINGS at its old scale, and one equal to its X
        // size as no change: the layout size goes out after them, as a change of X size.
        for (x, rect) in fitted {
            if let Err(e) = x.configure(rect) {
                log::debug!("x11 configure at a new scale: {e}");
            }
        }
    }

    /// Sends `w` the client size its X program asked for. A commit at the X size a scale change
    /// kept ([`crate::window::Window::x11_kept`]) that crosses the ask is still no size of its
    /// own, so the kept size outlasts the ask.
    pub(super) fn x11_asks(&mut self, w: WindowId, (cw, ch): (i32, i32)) {
        let kept = self.win(w).and_then(|x| x.x11_kept);
        self.request_size_kept(w, cw, ch);
        if let Some(win) = self.win_mut(w) {
            win.x11_kept = kept;
        }
    }

    /// Restarts the wait for programs to answer the X sizes a scale change kept.
    fn wait_for_kept(&mut self) {
        if let Some(t) = self.xwayland.kept_wait.take() {
            self.handle.remove(t);
        }
        // A test ends the wait itself, so a slow run cannot cut a window before it answers.
        if cfg!(test) {
            return;
        }
        let timer = Timer::from_duration(KEPT_ANSWER);
        let token = self.handle.insert_source(timer, |_, _, s| {
            s.xwayland.kept_wait = None;
            s.redraw_changed(State::cut_kept);
            TimeoutAction::Drop
        });
        match token {
            Ok(t) => self.xwayland.kept_wait = Some(t),
            Err(e) => log::warn!("x11 scale: no timer for kept sizes: {e}"),
        }
    }

    /// Tells the running server's programs [`told`] through `Xft.dpi` and XSETTINGS when it
    /// changed. Back at scale 1 XSETTINGS still say 1, as GTK keeps a scale once its setting goes.
    pub(super) fn sync_x11_dpi(&mut self) {
        let told = told(self.x11_scale());
        let Some(wm) = &mut self.xwayland.wm else {
            return;
        };
        if told != self.xwayland.told {
            if let Some(helper) = &self.xwayland.helper {
                helper.send(super::helper::Req::Dpi(told.map(xft_dpi)));
            }
            super::xsettings::publish(wm, told.unwrap_or(1), super::xsettings::BASE_UNSCALED);
            self.xwayland.told = told;
        }
    }

    /// The helper put back the resources' own `Xft.dpi` value `dpi`: at scale 1 XSETTINGS carry
    /// it too, as GTK reads them before the resources.
    pub(super) fn x11_user_dpi(&mut self, dpi: &str) {
        let Some(unscaled) = dpi_in_1024ths(dpi) else {
            return;
        };
        if let Some(wm) = &mut self.xwayland.wm
            && self.xwayland.told.is_none()
        {
            super::xsettings::publish(wm, 1, unscaled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use smithay::{
        backend::input::InputTime,
        output::Scale,
        utils::{Logical, Point, Rectangle, Size},
    };
    use x11rb::{
        connection::Connection as _,
        properties::WmSizeHints,
        protocol::{
            Event,
            xproto::{
                AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _,
                CreateWindowAux, EventMask, PropMode, WindowClass,
            },
        },
        rust_connection::RustConnection,
        wrapper::ConnectionExt as _,
    };

    use crate::harness::{Harness, x11::X11Client};

    /// A harness with one 2048x1536 output at scale 2 (1024x768 in the layout) and
    /// `xwayland_native_scale` set to `on`.
    fn at_scale_2(on: bool) -> Harness {
        let toml = format!("[display]\nxwayland_native_scale = {on}\n");
        let mut h = Harness::with_config(crate::config::Config::parse(&toml).unwrap());
        let out = h.output("TEST-1", 2048, 1536);
        out.change_current_state(None, None, Some(Scale::Integer(2)), None);
        h.state.update_layout();
        h
    }

    /// `ask`'s answer from the X server once it is `want`, turning the loop between asks; the last
    /// answer after [`crate::harness::CEILING`].
    fn x_answer<T: PartialEq + Send>(
        h: &mut Harness,
        x: &X11Client,
        want: &T,
        ask: impl Fn(&RustConnection) -> T + Sync,
    ) -> T {
        let end = std::time::Instant::now() + crate::harness::CEILING;
        loop {
            let got = x_once(h, x, &ask);
            if &got == want || std::time::Instant::now() >= end {
                return got;
            }
            h.run_for(20);
        }
    }

    /// `ask`'s answer from the X server, turning the loop while it waits.
    fn x_once<T: Send>(
        h: &mut Harness,
        x: &X11Client,
        ask: impl Fn(&RustConnection) -> T + Sync,
    ) -> T {
        std::thread::scope(|s| {
            let asking = s.spawn(|| ask(x.conn()));
            while !asking.is_finished() {
                h.run_for(5);
            }
            asking.join().expect("the X reply")
        })
    }

    /// The X window under Reprise window `w`.
    fn xid(h: &Harness, w: WindowId) -> u32 {
        (h.state.win(w))
            .and_then(|w| w.x11())
            .map(|x| x.window_id())
            .expect("an X11 window")
    }

    /// Where X puts window `xid` on its root, and its size, in X pixels.
    fn x_rect(conn: &RustConnection, root: u32, xid: u32) -> (i32, i32, i32, i32) {
        let at = (conn.translate_coordinates(xid, root, 0, 0).unwrap())
            .reply()
            .unwrap();
        let geo = conn.get_geometry(xid).unwrap().reply().unwrap();
        (
            at.dst_x.into(),
            at.dst_y.into(),
            geo.width.into(),
            geo.height.into(),
        )
    }

    fn x_pointer(conn: &RustConnection, root: u32) -> (i32, i32) {
        let p = conn.query_pointer(root).unwrap().reply().unwrap();
        (p.root_x.into(), p.root_y.into())
    }

    fn resources(conn: &RustConnection, root: u32) -> String {
        let r = (conn.get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            1 << 16,
        ))
        .unwrap()
        .reply()
        .unwrap();
        String::from_utf8(r.value).unwrap()
    }

    /// An XSETTINGS value; a colour is kept as its four channels.
    #[derive(Debug, PartialEq)]
    enum XValue {
        Int(i32),
        Str(String),
        Color([u16; 4]),
    }

    /// The serial and every setting (name, last-change serial, value) the `_XSETTINGS_S0` owner
    /// publishes. Panics on a byte order other than this machine's, non-zero padding or trailing
    /// bytes.
    fn xsettings_all(conn: &RustConnection) -> (u32, Vec<(String, u32, XValue)>) {
        let atom = |name: &[u8]| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
        let owner = (conn.get_selection_owner(atom(b"_XSETTINGS_S0")).unwrap())
            .reply()
            .unwrap()
            .owner;
        assert_ne!(owner, x11rb::NONE, "a window owns _XSETTINGS_S0");
        let settings = atom(b"_XSETTINGS_SETTINGS");
        let b = (conn.get_property(false, owner, settings, settings, 0, 1 << 12))
            .unwrap()
            .reply()
            .unwrap()
            .value;
        let word = |at: usize| u32::from_ne_bytes(b[at..at + 4].try_into().unwrap());
        let half = |at: usize| u16::from_ne_bytes([b[at], b[at + 1]]);
        assert_eq!(b[..4], [u8::from(cfg!(target_endian = "big")), 0, 0, 0]);
        let (serial, n) = (word(4), word(8));
        let (mut at, mut out) = (12, Vec::new());
        for _ in 0..n {
            let len = usize::from(half(at + 2));
            let name = String::from_utf8(b[at + 4..at + 4 + len].to_vec()).unwrap();
            let end = (at + 4 + len).next_multiple_of(4);
            assert!(b[at + 4 + len..end].iter().all(|&p| p == 0), "zero padding");
            let (value, next) = match b[at] {
                0 => (XValue::Int(word(end + 4).cast_signed()), end + 8),
                1 => {
                    let len = word(end + 4) as usize;
                    let text = String::from_utf8(b[end + 8..end + 8 + len].to_vec()).unwrap();
                    (XValue::Str(text), (end + 8 + len).next_multiple_of(4))
                }
                2 => {
                    let c = [half(end + 4), half(end + 6), half(end + 8), half(end + 10)];
                    (XValue::Color(c), end + 12)
                }
                k => panic!("setting type {k}"),
            };
            out.push((name, word(end), value));
            at = next;
        }
        assert_eq!(at, b.len(), "nothing after the last setting");
        (serial, out)
    }

    /// The serial and the scale settings (name, last-change serial, integer) the `_XSETTINGS_S0`
    /// owner publishes, sorted by name; the look's settings are left out.
    fn xsettings(conn: &RustConnection) -> (u32, Vec<(String, u32, i32)>) {
        let scale = super::super::xsettings::settings(1, 0).map(|(name, _)| name);
        let (serial, all) = xsettings_all(conn);
        let mut out: Vec<_> = (all.into_iter())
            .filter(|(name, _, _)| scale.contains(&name.as_str()))
            .map(|(name, at, v)| match v {
                XValue::Int(i) => (name, at, i),
                v => panic!("{name} is {v:?}, not an integer"),
            })
            .collect();
        out.sort();
        (serial, out)
    }

    /// The string setting `name` the `_XSETTINGS_S0` owner publishes, if any.
    fn xsetting_text(conn: &RustConnection, name: &str) -> Option<String> {
        let (_, all) = xsettings_all(conn);
        all.into_iter().find_map(|(n, _, v)| match v {
            XValue::Str(s) if n == name => Some(s),
            _ => None,
        })
    }

    /// [`xsettings`] when scale `scale` was published at `serial`.
    fn published(serial: u32, scale: u32) -> (u32, Vec<(String, u32, i32)>) {
        let unscaled = super::super::xsettings::BASE_UNSCALED;
        let settings = super::super::xsettings::settings(scale, unscaled);
        let settings = settings.map(|(name, v)| (name.to_owned(), serial, v));
        (serial, settings.into())
    }

    /// An override-redirect window of `x` at (`at`) sized `size` in X pixels, as a menu opens,
    /// and the Reprise window that shows for it.
    fn x_menu(h: &mut Harness, x: &X11Client, at: (i16, i16), size: (u16, u16)) -> WindowId {
        let conn = x.conn();
        let id = conn.generate_id().unwrap();
        let aux = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(conn.setup().roots[0].white_pixel);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            id,
            x.root(),
            at.0,
            at.1,
            size.0,
            size.1,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &aux,
        )
        .unwrap();
        conn.map_window(id).unwrap();
        conn.flush().unwrap();
        let shown = |s: &State| {
            s.windows
                .iter()
                .find(|w| w.mapped && w.x11().is_some_and(|x| x.window_id() == id))
                .map(|w| w.id)
        };
        h.until("the X11 menu shows", |s| shown(s).is_some());
        shown(&h.state).unwrap()
    }

    #[test]
    fn at_scale_2_an_x11_window_takes_twice_its_layout_rect_in_x_pixels() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.sharp", 400, 300);
        h.x11_settle(w);
        let win = h.state.win(w).unwrap();
        assert_eq!(
            win.client_size(),
            (200, 150),
            "400x300 X pixels in the layout"
        );
        let (cx, cy) = win.client_origin();
        let frame = win.frame_rect();
        assert!(
            frame.x <= cx && frame.y <= cy && frame.width > 200 && frame.height > 150,
            "the frame {frame:?} is drawn around the client at ({cx}, {cy}) in layout units"
        );
        let id = xid(&h, w);
        let want = (2 * cx, 2 * cy, 400, 300);
        let got = x_answer(&mut h, &x, &want, |c| x_rect(c, x.root(), id));
        assert_eq!(got, want, "X places the window at twice its layout origin");

        h.pointer_to(f64::from(cx + 50), f64::from(cy + 25));
        let want = (2 * cx + 100, 2 * cy + 50);
        let got = x_answer(&mut h, &x, &want, |c| x_pointer(c, x.root()));
        assert_eq!(got, want, "the pointer reaches X at twice its layout point");

        let got = x_answer(&mut h, &x, &"Xft.dpi:\t192\n".to_string(), |c| {
            resources(c, x.root())
        });
        assert_eq!(got, "Xft.dpi:\t192\n", "toolkits are told 96 dpi per scale");
        let got = x_answer(&mut h, &x, &published(2, 2), xsettings);
        assert_eq!(got, published(2, 2), "XSETTINGS says scale 2 at 192 dpi");
    }

    /// `x` grabs the pointer on X window `xid`, confined to it when `confine` is set.
    fn x_grab(h: &mut Harness, x: &X11Client, xid: u32, confine: bool) {
        use x11rb::protocol::xproto::{EventMask, GrabMode, GrabStatus};
        let confine_to = if confine { xid } else { x11rb::NONE };
        let got = x_answer(h, x, &GrabStatus::SUCCESS, |c| {
            let mask = EventMask::POINTER_MOTION;
            let (mode, time) = (GrabMode::ASYNC, x11rb::CURRENT_TIME);
            (c.grab_pointer(false, xid, mask, mode, mode, confine_to, x11rb::NONE, time))
                .unwrap()
                .reply()
                .unwrap()
                .status
        });
        assert_eq!(got, GrabStatus::SUCCESS);
    }

    /// The cursor position hint of the pointer lock on `surface`, once it has one.
    fn lock_hint(s: &State, surface: &WlSurface) -> Option<Point<f64, Logical>> {
        use smithay::wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint};
        let pointer = s.seat.get_pointer()?;
        with_pointer_constraint(surface, &pointer, |c| match c.as_deref() {
            Some(PointerConstraint::Locked(l)) => l.cursor_position_hint(),
            _ => None,
        })
    }

    #[test]
    fn at_scale_2_an_x11_grab_confines_the_pointer_to_the_windows_layout_rect() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.confined", 400, 300);
        h.x11_settle(w);
        let id = xid(&h, w);
        // A grab under a hidden cursor locks the pointer instead.
        define_cursor(&x, id, (6, 4));
        let (cx, cy) = h.state.win(w).unwrap().client_origin();
        h.pointer_to(f64::from(cx + 50), f64::from(cy + 25));
        h.until("Xwayland sets its cursor", |s| x11_cursor(s).is_some());
        x_grab(&mut h, &x, id, true);
        let main = h.state.win(w).unwrap().wl_surface().clone();
        h.until("Xwayland confines the pointer", |s| {
            s.pointers.constrained.as_ref() == Some(&main)
        });

        for push in [(1000.0, 0.0), (0.0, 1000.0)] {
            let push = Point::from(push);
            h.state.pointer_moved(push, (push, push), InputTime::now());
        }
        let at = h.state.pointer_location();
        let (right, bottom) = (f64::from(cx + 200), f64::from(cy + 150));
        assert!(
            at.x < right && at.x > right - 1.0 && at.y < bottom && at.y > bottom - 1.0,
            "held in the window's 200x150 layout rect at ({cx}, {cy}): {at:?}"
        );
    }

    /// Maps an X11 window under the pointer at (50, 25) in it that hides its cursor and warps the
    /// pointer to (300, 100) X pixels, so Xwayland locks the pointer with a hint; the window's
    /// surface and client origin.
    fn x11_lock(h: &mut Harness, x: &X11Client) -> (WlSurface, (i32, i32)) {
        use x11rb::protocol::xfixes::ConnectionExt as _;
        let w = h.map_x11(x, "test.locked", 400, 300);
        h.x11_settle(w);
        let id = xid(h, w);
        define_cursor(x, id, (6, 4));
        let (cx, cy) = h.state.win(w).unwrap().client_origin();
        h.pointer_to(f64::from(cx + 50), f64::from(cy + 25));
        h.until("Xwayland sets its cursor", |s| x11_cursor(s).is_some());
        let conn = x.conn();
        conn.xfixes_query_version(5, 0).unwrap().reply().unwrap();
        conn.xfixes_hide_cursor(id).unwrap();
        conn.warp_pointer(x11rb::NONE, id, 0, 0, 0, 0, 300, 100)
            .unwrap();
        conn.flush().unwrap();
        let main = h.state.win(w).unwrap().wl_surface().clone();
        h.until("Xwayland locks the pointer with a hint", |s| {
            s.pointers.constrained.as_ref() == Some(&main) && lock_hint(s, &main).is_some()
        });
        (main, (cx, cy))
    }

    #[test]
    fn at_scale_2_an_x11_pointer_lock_releases_at_its_hint_in_layout_pixels() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let (main, (cx, cy)) = x11_lock(&mut h, &x);
        assert_eq!(
            lock_hint(&h.state, &main),
            Some(Point::from((150.0, 50.0))),
            "X's (300, 100) in the window is (150, 50) in the layout"
        );

        let push = Point::from((40.0, 40.0));
        h.state.pointer_moved(push, (push, push), InputTime::now());
        let held = Point::from((f64::from(cx + 50), f64::from(cy + 25)));
        assert_eq!(
            h.state.pointer_location(),
            held,
            "the lock holds the pointer"
        );
        // Xwayland moves the pointer it draws by the motion, 80x80 X pixels, and hints there.
        let moved = Some(Point::from((190.0, 90.0)));
        h.until("Xwayland hints where the motion took its pointer", |s| {
            lock_hint(s, &main) == moved
        });

        h.state.drop_window_focus();
        h.run_for(20);
        h.state.refresh_constraint();
        assert_eq!(
            h.state.pointers.constrained, None,
            "the window lost the keys"
        );
        assert_eq!(
            h.state.pointer_location(),
            Point::from((f64::from(cx + 190), f64::from(cy + 90))),
            "released where X last put the pointer"
        );
    }

    #[test]
    fn an_x11_pointer_lock_released_by_the_overview_puts_the_pointer_at_its_hint() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let (main, (cx, cy)) = x11_lock(&mut h, &x);
        assert_eq!(lock_hint(&h.state, &main), Some(Point::from((150.0, 50.0))));

        h.state.open_overview();
        h.run_for(20);
        h.state.refresh_constraint();
        assert_eq!(
            h.state.pointers.constrained, None,
            "free under the overview"
        );
        assert_eq!(
            h.state.pointer_location(),
            Point::from((f64::from(cx + 150), f64::from(cy + 50))),
            "released at the hint, (150, 50) in the window"
        );
    }

    #[test]
    fn an_x11_pointer_lock_released_after_its_window_moved_puts_the_pointer_at_its_hint() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let (main, old) = x11_lock(&mut h, &x);
        let w = h.state.window_for_surface(&main).unwrap();
        h.state.move_to(w, 300, 200);
        h.x11_settle(w);
        let (cx, cy) = h.state.win(w).unwrap().client_origin();
        assert_ne!((cx, cy), old, "the window moved");

        h.state.open_overview();
        h.run_for(20);
        h.state.refresh_constraint();
        assert_eq!(
            h.state.pointers.constrained, None,
            "free under the overview"
        );
        assert_eq!(
            h.state.pointer_location(),
            Point::from((f64::from(cx + 150), f64::from(cy + 50))),
            "released at the hint in the window where it is now"
        );
    }

    #[test]
    fn at_scale_2_an_x11_window_past_16384_layout_pixels_stays_at_xs_last_position() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.far", 400, 300);
        h.x11_settle(w);
        h.state.move_to(w, 20_000, 100);
        let (cx, cy) = h.state.win(w).unwrap().client_origin();
        assert!(cx > 16_384, "the window's layout origin {cx}");
        let id = xid(&h, w);
        let want = (i32::from(i16::MAX), 2 * cy);
        let got = x_answer(&mut h, &x, &want, |c| {
            let (x, y, _, _) = x_rect(c, x.root(), id);
            (x, y)
        });
        assert_eq!(
            got, want,
            "X's origin saturates at 32767 instead of wrapping"
        );
    }

    #[test]
    fn at_scale_2_an_x11_menu_shows_at_half_its_x_position() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let menu = x_menu(&mut h, &x, (300, 200), (120, 80));
        let win = h.state.win(menu).unwrap();
        assert!(win.override_redirect);
        assert_eq!((win.x, win.y), (150, 100), "the menu's layout place");
        assert_eq!(win.client_size(), (60, 40), "the menu's layout size");
    }

    /// X window `xid`'s size in X pixels once the window manager's XSETTINGS serial is `serial`,
    /// so every configure sent before that publish has reached the server.
    fn x_size_at_serial(h: &mut Harness, x: &X11Client, xid: u32, serial: u32) -> (i32, i32) {
        let got = x_answer(h, x, &serial, |c| xsettings(c).0);
        assert_eq!(got, serial, "XSETTINGS serial");
        x_once(h, x, |c| {
            let (_, _, w, h) = x_rect(c, x.root(), xid);
            (w, h)
        })
    }

    /// Program `x` resizes its X window `xid` to `size` X pixels itself, as a toolkit does when
    /// XSETTINGS give it a new scale, and Reprise window `w` takes the size. `at` is an origin the
    /// program sends along.
    fn x_resize_self(
        h: &mut Harness,
        x: &X11Client,
        w: WindowId,
        xid: u32,
        size: (i32, i32),
        at: Option<(i32, i32)>,
    ) {
        let mut aux = ConfigureWindowAux::new()
            .width(u32::try_from(size.0).unwrap())
            .height(u32::try_from(size.1).unwrap());
        if let Some((ax, ay)) = at {
            aux = aux.x(ax).y(ay);
        }
        x.conn().configure_window(xid, &aux).unwrap();
        x.conn().flush().unwrap();
        let got = x_answer(h, x, &size, |c| {
            let (_, _, w, h) = x_rect(c, x.root(), xid);
            (w, h)
        });
        assert_eq!(got, size, "the X size the program asked for");
        drawn(h, w);
    }

    /// Ends the wait for kept X sizes, as `KEPT_ANSWER` running out does outside tests.
    fn end_kept_wait(h: &mut Harness) {
        h.state.redraw_changed(State::cut_kept);
    }

    /// Answers Xwayland's last frame, so it draws the size it was given, and waits for it.
    fn drawn(h: &mut Harness, w: WindowId) {
        let out = h.state.scene.outputs()[0].clone();
        h.show_frames();
        crate::backend::send_frame_callbacks(&mut h.state, &out);
        h.x11_settle(w);
    }

    #[test]
    fn an_output_scale_change_keeps_an_x11_windows_x_size() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.rescaled", 400, 300);
        h.x11_settle(w);
        let out = h.state.scene.outputs()[0].clone();
        out.change_current_state(None, None, Some(Scale::Integer(1)), None);
        h.state.update_layout();
        let id = xid(&h, w);
        assert_eq!(
            x_size_at_serial(&mut h, &x, id, 3),
            (400, 300),
            "the window keeps its 400x300 X pixels"
        );
        let got = x_answer(&mut h, &x, &String::new(), |c| resources(c, x.root()));
        assert_eq!(got, "", "Xft.dpi goes back to unset");
        let got = x_answer(&mut h, &x, &published(3, 1), xsettings);
        assert_eq!(got, published(3, 1), "XSETTINGS say scale 1 at 96 dpi");
    }

    #[test]
    fn a_program_that_follows_xsettings_keeps_its_layout_size_when_native_scale_turns_on() {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.follows", 400, 300);
        h.x11_settle(w);
        h.state.config.xwayland_native_scale = true;
        h.state.sync_x11_scale();
        let id = xid(&h, w);
        let (xw, xh) = x_size_at_serial(&mut h, &x, id, 2);
        x_resize_self(&mut h, &x, w, id, (2 * xw, 2 * xh), None);
        assert_eq!(
            h.state.win(w).unwrap().client_size(),
            (400, 300),
            "a program doubling its X size at scale 2 stays 400x300 in the layout"
        );
    }

    #[test]
    fn a_program_that_follows_xsettings_keeps_its_layout_rect_when_native_scale_turns_off() {
        for sends_origin in [None, Some((10, 10))] {
            let mut h = at_scale_2(true);
            let Some(x) = h.connect_x11() else {
                return;
            };
            let w = h.map_x11(&x, "test.follows", 400, 300);
            h.x11_settle(w);
            // Twice its layout size would pass the output's right and bottom edges here.
            h.state.move_to(w, 700, 500);
            h.x11_settle(w);
            let origin = h.state.win(w).unwrap().client_origin();
            let mut off = h.state.config.clone();
            off.xwayland_native_scale = false;
            crate::configwatch::reload(&mut h.state, off);
            let got = x_answer(&mut h, &x, &published(3, 1), xsettings);
            assert_eq!(got, published(3, 1), "XSETTINGS tell the program scale 1");
            let id = xid(&h, w);
            let (xw, xh) = x_size_at_serial(&mut h, &x, id, 3);
            x_resize_self(&mut h, &x, w, id, (xw / 2, xh / 2), sends_origin);
            let win = h.state.win(w).unwrap();
            assert_eq!(
                win.client_size(),
                (200, 150),
                "a program halving its X size at scale 1 stays 200x150 in the layout"
            );
            assert_eq!(
                win.client_origin(),
                origin,
                "the window stays at {origin:?} (origin sent: {sends_origin:?})"
            );
            let want = (origin.0, origin.1, 200, 150);
            let got = x_answer(&mut h, &x, &want, |c| x_rect(c, x.root(), id));
            assert_eq!(got, want, "X has it at its layout origin at scale 1");
        }
    }

    #[test]
    fn a_window_keeping_its_x_size_grows_no_larger_than_the_outputs() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.ignores", 1800, 1400);
        h.x11_settle(w);
        let (cw, ch) = h.state.win(w).unwrap().client_size();
        assert!(
            2 * cw > 1024 && 2 * ch > 768,
            "{cw}x{ch} doubled passes 1024x768"
        );
        let snapped = h.map_x11(&x, "test.snapped", 400, 300);
        h.x11_settle(snapped);
        let out = h.state.scene.outputs()[0].clone();
        let area = h.state.usable_area(Some(&out));
        let half = crate::raster::Rect::new(area.x, area.y, area.width / 2, area.height);
        h.state.snap_to_zone(snapped, half);
        drawn(&mut h, snapped);
        let (snapped_frame, snapped_size) = {
            let win = h.state.win(snapped).unwrap();
            (win.unshaded_frame(), win.client_size())
        };
        h.state.config.xwayland_native_scale = false;
        h.state.sync_x11_scale();
        let id = xid(&h, w);
        assert_eq!(
            x_size_at_serial(&mut h, &x, id, 3),
            (2 * cw, 2 * ch),
            "the window keeps its X size until it draws it"
        );
        let snapped_id = xid(&h, snapped);
        let got = x_answer(&mut h, &x, &snapped_size, |c| {
            let (_, _, w, h) = x_rect(c, x.root(), snapped_id);
            (w, h)
        });
        assert_eq!(
            got, snapped_size,
            "the snapped window takes its {snapped_size:?} layout size in X pixels"
        );
        drawn(&mut h, w);
        h.until("the window draws its X size at scale 1", |s| {
            s.win(w).unwrap().client_size() != (cw, ch)
        });
        assert!(
            h.state.win(w).unwrap().at_x11_kept(),
            "the window waits at its kept size"
        );
        end_kept_wait(&mut h);
        assert!(
            h.state.win(w).unwrap().x11_kept.is_none(),
            "the wait is over"
        );
        drawn(&mut h, w);
        let win = h.state.win(w).unwrap();
        let (f, size) = (win.unshaded_frame(), win.client_size());
        assert!(
            f.x >= 0 && f.y >= 0 && f.x + f.width <= 1024 && f.y + f.height <= 768,
            "the frame {f:?} lies inside the 1024x768 output"
        );
        let got = x_answer(&mut h, &x, &size, |c| {
            let (_, _, w, h) = x_rect(c, x.root(), id);
            (w, h)
        });
        assert_eq!(got, size, "X has the cut size {size:?} at scale 1");
        drawn(&mut h, snapped);
        assert_eq!(
            h.state.win(snapped).unwrap().unshaded_frame(),
            snapped_frame,
            "the snapped window keeps its half of the output"
        );
    }

    /// Program `x` watches its X window `xid` and the XSETTINGS, as a toolkit does, and drops the
    /// events it has had so far. Returns the window's X size.
    fn x_watch(h: &mut Harness, x: &X11Client, xid: u32) -> (i32, i32) {
        x_once(h, x, |c| {
            let atom = |name: &[u8]| c.intern_atom(false, name).unwrap().reply().unwrap().atom;
            let owner = (c.get_selection_owner(atom(b"_XSETTINGS_S0")).unwrap())
                .reply()
                .unwrap()
                .owner;
            let watch = |w, mask| {
                let aux = ChangeWindowAttributesAux::new().event_mask(mask);
                c.change_window_attributes(w, &aux).unwrap();
            };
            watch(owner, EventMask::PROPERTY_CHANGE);
            watch(xid, EventMask::STRUCTURE_NOTIFY);
            let (_, _, w, h) = x_rect(c, x.root(), xid);
            while c.poll_for_event().unwrap().is_some() {}
            (w, h)
        })
    }

    /// Program `x` sets its X window `xid`'s minimum size to `min` X pixels.
    fn x_min_size(x: &X11Client, xid: u32, min: (i32, i32)) {
        let mut hints = WmSizeHints::new();
        hints.min_size = Some(min);
        (hints.set(x.conn(), xid, AtomEnum::WM_NORMAL_HINTS)).unwrap();
        x.conn().flush().unwrap();
    }

    /// An X window as GTK keeps it: its scale, the X size of the last ConfigureNotify that
    /// changed that size, and its size in its own units, which it lays its content out to. A
    /// ConfigureNotify with the X size it already has leaves its units as they are.
    struct Toolkit {
        xid: u32,
        scale: i32,
        x_size: (i32, i32),
        units: (i32, i32),
        /// Its minimum size in its own units, which it sets in X pixels at each scale.
        min: Option<(i32, i32)>,
    }

    impl Toolkit {
        /// Window `xid`, watched through [`x_watch`], of `x_size` X pixels at `scale`.
        fn new(xid: u32, scale: i32, x_size: (i32, i32), min: Option<(i32, i32)>) -> Self {
            let units = (x_size.0 / scale, x_size.1 / scale);
            Self {
                xid,
                scale,
                x_size,
                units,
                min,
            }
        }

        fn configured(&mut self, x_size: (i32, i32)) {
            if x_size != self.x_size {
                self.x_size = x_size;
                let units = |v: i32| (v + self.scale - 1) / self.scale;
                self.units = (units(x_size.0), units(x_size.1));
            }
        }
    }

    /// Program `x` follows the next XSETTINGS change to scale `to` for its windows as GTK does:
    /// each ConfigureNotify before it counts at the window's old scale; at the change each window
    /// takes scale `to`, sets its minimum size and asks for its units at that scale. Returns once
    /// each window had a ConfigureNotify sent after the server took its ask and the model's X size
    /// is the one X reports. That configure may be one of Reprise's own crossing the ask, so
    /// callers check the sizes that result, not that Reprise answered.
    fn follow_xsettings(h: &mut Harness, x: &X11Client, windows: &mut [&mut Toolkit], to: i32) {
        let end = std::time::Instant::now() + crate::harness::CEILING;
        let settings = x_once(h, x, |c| {
            (c.intern_atom(false, b"_XSETTINGS_SETTINGS").unwrap())
                .reply()
                .unwrap()
                .atom
        });
        let px = |v: i32| u32::try_from(v).unwrap();
        let mut asked: Vec<Option<u16>> = vec![None; windows.len()];
        let mut answered = vec![false; windows.len()];
        let ids: Vec<u32> = windows.iter().map(|t| t.xid).collect();
        loop {
            assert!(
                std::time::Instant::now() < end,
                "XSETTINGS change and answers within the ceiling"
            );
            h.run_for(20);
            // Events the server sent before a reply arrive before it, so the drain after these
            // replies brings the model up to the sizes they report.
            let (sizes, events) = x_once(h, x, |c| {
                let size = |&xid: &u32| {
                    let (_, _, w, h) = x_rect(c, x.root(), xid);
                    (w, h)
                };
                let sizes: Vec<(i32, i32)> = ids.iter().map(size).collect();
                let events = std::iter::from_fn(|| c.poll_for_event().unwrap());
                (sizes, events.collect::<Vec<_>>())
            });
            for ev in events {
                match ev {
                    Event::ConfigureNotify(n) => {
                        for (i, t) in windows.iter_mut().enumerate() {
                            if n.window == t.xid {
                                t.configured((i32::from(n.width), i32::from(n.height)));
                                // Sequence numbers wrap at 16 bits.
                                answered[i] |=
                                    asked[i].is_some_and(|a| n.sequence.wrapping_sub(a) < 0x8000);
                            }
                        }
                    }
                    Event::PropertyNotify(n) if n.atom == settings && asked[0].is_none() => {
                        for (i, t) in windows.iter_mut().enumerate() {
                            t.scale = to;
                            if let Some((mw, mh)) = t.min {
                                x_min_size(x, t.xid, (mw * to, mh * to));
                            }
                            let aux = ConfigureWindowAux::new()
                                .width(px(t.units.0 * to))
                                .height(px(t.units.1 * to));
                            let ask = x.conn().configure_window(t.xid, &aux).unwrap();
                            asked[i] = Some(ask.sequence_number() as u16);
                        }
                        x.conn().flush().unwrap();
                    }
                    _ => {}
                }
            }
            let caught_up = windows.iter().zip(&sizes).all(|(t, s)| t.x_size == *s);
            if caught_up && !answered.contains(&false) {
                return;
            }
        }
    }

    /// Turns native scale `on` through a config reload, as the settings sheet does.
    fn native_scale(h: &mut Harness, on: bool) {
        let mut config = h.state.config.clone();
        config.xwayland_native_scale = on;
        crate::configwatch::reload(&mut h.state, config);
    }

    /// Snaps `w` to the left half of the first output's work area and waits for it to draw.
    fn snap_left(h: &mut Harness, w: WindowId) {
        let out = h.state.scene.outputs()[0].clone();
        let area = h.state.usable_area(Some(&out));
        let half = crate::raster::Rect::new(area.x, area.y, area.width / 2, area.height);
        h.state.snap_to_zone(w, half);
        drawn(h, w);
    }

    #[test]
    fn a_wide_and_a_snapped_window_keep_their_layout_size_while_native_scale_turns_on_and_off() {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.follows", 600, 400);
        h.x11_settle(w);
        let size = h.state.win(w).unwrap().client_size();
        assert_eq!(
            size,
            (600, 400),
            "the window's layout size at native scale off"
        );
        let snapped = h.map_x11(&x, "test.snapped", 400, 300);
        h.x11_settle(snapped);
        snap_left(&mut h, snapped);
        let (snapped_frame, snapped_size) = {
            let win = h.state.win(snapped).unwrap();
            (win.unshaded_frame(), win.client_size())
        };
        let (id, snapped_id) = (xid(&h, w), xid(&h, snapped));
        let mut wide = Toolkit::new(id, 1, x_watch(&mut h, &x, id), None);
        let mut held = Toolkit::new(snapped_id, 1, x_watch(&mut h, &x, snapped_id), None);
        for on in [true, false] {
            native_scale(&mut h, on);
            let to = if on { 2 } else { 1 };
            follow_xsettings(&mut h, &x, &mut [&mut wide, &mut held], to);
            drawn(&mut h, w);
            drawn(&mut h, snapped);
            assert_eq!(
                (wide.units, h.state.win(w).unwrap().client_size()),
                (size, size),
                "a program following XSETTINGS lays out and stays 600x400 (native scale {on})"
            );
            assert_eq!(
                held.units, snapped_size,
                "the snapped window lays out its {snapped_size:?} layout size (native scale {on})"
            );
            let win = h.state.win(snapped).unwrap();
            assert_eq!(
                (win.unshaded_frame(), win.client_size()),
                (snapped_frame, snapped_size),
                "the snapped window keeps its half of the output (native scale {on})"
            );
            for (xid, layout) in [(id, size), (snapped_id, snapped_size)] {
                let want = (layout.0 * to, layout.1 * to);
                let got = x_answer(&mut h, &x, &want, |c| {
                    let (_, _, w, h) = x_rect(c, x.root(), xid);
                    (w, h)
                });
                assert_eq!(got, want, "X has the {layout:?} layout size at scale {to}");
            }
        }
    }

    #[test]
    fn a_snapped_window_wider_than_the_output_lays_out_its_layout_size_across_native_scale_switches()
     {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let min = (1300, 600);
        let w = h.map_x11(&x, "test.wide", min.0, min.1);
        let id = xid(&h, w);
        x_min_size(&x, id, min);
        h.until("the window takes its minimum size", |s| {
            s.win(w).unwrap().size_limits().min == min
        });
        snap_left(&mut h, w);
        let (frame, size) = {
            let win = h.state.win(w).unwrap();
            (win.unshaded_frame(), win.client_size())
        };
        assert_eq!(
            (frame.x, size.0),
            (0, min.0),
            "the snap keeps the window at its minimum width at the output's left edge"
        );
        let mut t = Toolkit::new(id, 1, x_watch(&mut h, &x, id), Some(min));
        for on in [true, false, true, false] {
            native_scale(&mut h, on);
            let to = if on { 2 } else { 1 };
            follow_xsettings(&mut h, &x, &mut [&mut t], to);
            drawn(&mut h, w);
            assert_eq!(
                t.units, size,
                "the program lays out its {size:?} layout size (native scale {on})"
            );
            let want = (size.0 * to, size.1 * to);
            let got = x_answer(&mut h, &x, &want, |c| {
                let (_, _, w, h) = x_rect(c, x.root(), id);
                (w, h)
            });
            assert_eq!(got, want, "X has the layout size at scale {to}");
            let win = h.state.win(w).unwrap();
            assert_eq!(
                (win.unshaded_frame(), win.client_size()),
                (frame, size),
                "the window keeps its place and size (native scale {on})"
            );
        }
    }

    /// Free window `w` of layout size `size` at `at` draws the X size a switch of native scale to
    /// `on` kept, as GTK does before it reads the new XSETTINGS, and stays at `at` uncut.
    fn draws_kept_size(h: &mut Harness, w: WindowId, size: (i32, i32), at: (i32, i32), on: bool) {
        let kept = match on {
            true => (size.0 / 2, size.1 / 2),
            false => (size.0 * 2, size.1 * 2),
        };
        drawn(h, w);
        h.until("the window draws its kept X size", |s| {
            s.win(w).unwrap().client_size() == kept
        });
        let f = h.state.win(w).unwrap().unshaded_frame();
        assert_eq!(
            (f.x, f.y),
            at,
            "the window stays at {at:?} at its kept size {kept:?}"
        );
    }

    #[test]
    fn a_commit_at_the_kept_size_after_the_programs_own_ask_holds_the_window_in_place() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.kept", 400, 300);
        h.state.move_to(t.id, 500, 400);
        h.roundtrip(&mut c);
        let frame = h.state.win(t.id).unwrap().unshaded_frame();
        // As a switch of native scale off leaves a window: its X size twice its layout size, which
        // passes the output's right and bottom edges here.
        let kept = (800, 600);
        let win = h.state.win_mut(t.id).unwrap();
        win.x11_kept = Some(kept);
        win.x11_unkept = Some((frame, (400, 300)));
        // The ask is taken before the commit at the kept size, which then carries its ack.
        c.side.shells[t.shell].paused = true;
        h.state.x11_asks(t.id, (400, 300));
        h.roundtrip(&mut c);
        h.resize_self(&mut c, t, kept.0, kept.1);
        let at = h.state.win(t.id).unwrap().unshaded_frame();
        assert_eq!(
            (at.x, at.y),
            (frame.x, frame.y),
            "the window holds its place at the kept size its ask crossed"
        );
        h.resize_self(&mut c, t, 400, 300);
        assert_eq!(
            h.state.win(t.id).unwrap().unshaded_frame(),
            frame,
            "the answer to its ask puts the window back as it was"
        );
    }

    #[test]
    fn an_x11_programs_ask_before_it_draws_the_kept_size_holds_the_window_in_place() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.kept", 1200, 800);
        h.x11_settle(w);
        // Its X size kept at scale 1 passes the output's right and bottom edges.
        h.state.move_to(w, 32, 40);
        h.x11_settle(w);
        let frame = h.state.win(w).unwrap().unshaded_frame();
        let id = xid(&h, w);
        native_scale(&mut h, false);
        h.run_for(200);
        // The ask reaches Reprise in the turn that sends the frame callback Xwayland commits the
        // kept size on, so that commit usually comes after Reprise answered the ask. Xwayland may
        // also apply the answer first and never draw the kept size; `x11_asks`' own test covers
        // that order's restore.
        let ask = ConfigureWindowAux::new().width(600).height(400);
        x.conn().configure_window(id, &ask).unwrap();
        x.conn().get_input_focus().unwrap().reply().unwrap();
        let out = h.state.scene.outputs()[0].clone();
        let end = std::time::Instant::now() + crate::harness::CEILING;
        let mut sizes = Vec::new();
        while sizes.last() != Some(&(600, 400)) {
            assert!(
                std::time::Instant::now() < end,
                "the window draws its answer within the ceiling (drew {sizes:?})"
            );
            h.show_frames();
            crate::backend::send_frame_callbacks(&mut h.state, &out);
            h.state.dh.flush_clients().unwrap();
            h.dispatch();
            let win = h.state.win(w).unwrap();
            let (at, size) = (win.unshaded_frame(), win.client_size());
            sizes.push(size);
            sizes.dedup();
            assert_eq!(
                (at.x, at.y),
                (frame.x, frame.y),
                "the window holds its place at {size:?} after the ask"
            );
            if size == (1200, 800) {
                assert!(
                    win.at_x11_kept(),
                    "the commit at the kept size after the ask is still the kept size"
                );
            }
        }
        assert_eq!(
            h.state.win(w).unwrap().unshaded_frame(),
            frame,
            "the answer to its ask puts the window back as it was"
        );
    }

    #[test]
    fn a_free_window_keeps_its_place_and_size_across_native_scale_switches() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.follows", 1200, 800);
        h.x11_settle(w);
        // Twice its layout size would pass the output's right and bottom edges.
        h.state.move_to(w, 32, 40);
        h.x11_settle(w);
        let (frame, size) = {
            let win = h.state.win(w).unwrap();
            (win.unshaded_frame(), win.client_size())
        };
        let id = xid(&h, w);
        let mut t = Toolkit::new(id, 2, x_watch(&mut h, &x, id), None);
        for on in [false, true, false, true] {
            native_scale(&mut h, on);
            draws_kept_size(&mut h, w, size, (frame.x, frame.y), on);
            follow_xsettings(&mut h, &x, &mut [&mut t], if on { 2 } else { 1 });
            drawn(&mut h, w);
            let win = h.state.win(w).unwrap();
            assert_eq!(
                (win.unshaded_frame(), win.client_size()),
                (frame, size),
                "the window keeps its place and size (native scale {on})"
            );
        }
    }

    #[test]
    fn a_free_window_wider_than_the_output_stays_at_its_left_edge_across_native_scale_switches() {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let min = (1300, 600);
        let w = h.map_x11(&x, "test.wide", min.0, min.1);
        let id = xid(&h, w);
        x_min_size(&x, id, min);
        h.until("the window takes its minimum size", |s| {
            s.win(w).unwrap().size_limits().min == min
        });
        h.state.move_to(w, 0, 40);
        h.x11_settle(w);
        let (frame, size) = {
            let win = h.state.win(w).unwrap();
            (win.unshaded_frame(), win.client_size())
        };
        assert_eq!(
            (frame.x, size.0),
            (0, min.0),
            "the window lies at the output's left edge at its minimum width"
        );
        let mut t = Toolkit::new(id, 1, x_watch(&mut h, &x, id), Some(min));
        for on in [true, false, true, false] {
            native_scale(&mut h, on);
            draws_kept_size(&mut h, w, size, (frame.x, frame.y), on);
            follow_xsettings(&mut h, &x, &mut [&mut t], if on { 2 } else { 1 });
            drawn(&mut h, w);
            let win = h.state.win(w).unwrap();
            assert_eq!(
                (win.unshaded_frame(), win.client_size()),
                (frame, size),
                "the window keeps its place and size (native scale {on})"
            );
        }
    }

    #[test]
    fn a_maximized_x11_window_fills_its_output_after_native_scale_turns_on() {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.maximized", 400, 300);
        h.x11_settle(w);
        h.state.set_maximized(w, true);
        drawn(&mut h, w);
        let filled = h.state.win(w).unwrap().client_size();
        h.state.config.xwayland_native_scale = true;
        h.state.sync_x11_scale();
        let id = xid(&h, w);
        let fills = (2 * filled.0, 2 * filled.1);
        let got = x_answer(&mut h, &x, &fills, |c| {
            let (_, _, w, h) = x_rect(c, x.root(), id);
            (w, h)
        });
        assert_eq!(
            got, fills,
            "the maximized window takes twice its {filled:?} layout size in X pixels"
        );
        let notify = ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY);
        x.conn().change_window_attributes(id, &notify).unwrap();
        let aux = ConfigureWindowAux::new()
            .width(u32::try_from(2 * fills.0).unwrap())
            .height(u32::try_from(2 * fills.1).unwrap());
        x.conn().configure_window(id, &aux).unwrap();
        x.conn().flush().unwrap();
        let told = x_answer(&mut h, &x, &Some(fills), |c| {
            let mut last = None;
            while let Some(ev) = c.poll_for_event().unwrap() {
                if let Event::ConfigureNotify(n) = ev
                    && n.window == id
                {
                    last = Some((i32::from(n.width), i32::from(n.height)));
                }
            }
            last
        });
        assert_eq!(
            told,
            Some(fills),
            "a program doubling the maximized window's X size is told it stays {fills:?}"
        );
        let got = x_once(&mut h, &x, |c| {
            let (_, _, w, h) = x_rect(c, x.root(), id);
            (w, h)
        });
        assert_eq!(got, fills, "the maximized window stays {fills:?} X pixels");
    }

    #[test]
    fn a_larger_output_scale_publishes_new_xsettings_under_the_next_serial_at_once() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let got = x_answer(&mut h, &x, &published(2, 2), xsettings);
        assert_eq!(got, published(2, 2));
        let out = h.state.scene.outputs()[0].clone();
        out.change_current_state(None, None, Some(Scale::Integer(3)), None);
        h.state.update_layout();
        // The loop is not turned here: the update reaches the X server without another request.
        let end = std::time::Instant::now() + crate::harness::CEILING;
        let got = loop {
            let got = xsettings(x.conn());
            if got == published(3, 3) || std::time::Instant::now() >= end {
                break got;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(
            got,
            published(3, 3),
            "scale 3 at 288 dpi under the next serial"
        );
    }

    #[test]
    fn an_output_scale_change_moves_an_open_x11_menu_to_its_x_position() {
        let mut h = at_scale_2(true);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let menu = x_menu(&mut h, &x, (300, 200), (120, 80));
        let out = h.state.scene.outputs()[0].clone();
        out.change_current_state(None, None, Some(Scale::Integer(1)), None);
        h.state.update_layout();
        let win = h.state.win(menu).unwrap();
        assert_eq!(
            (win.x, win.y),
            (300, 200),
            "the menu's layout place at scale 1"
        );
    }

    #[test]
    fn turning_native_scale_off_puts_back_the_resources_own_xft_dpi() {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let own = "Xft.dpi:\t120\nXcursor.size:\t24\n";
        x.conn()
            .change_property8(
                PropMode::REPLACE,
                x.root(),
                AtomEnum::RESOURCE_MANAGER,
                AtomEnum::STRING,
                own.as_bytes(),
            )
            .unwrap();
        x.conn().get_input_focus().unwrap().reply().unwrap();
        let native = |h: &mut Harness, on: bool| {
            h.state.config.xwayland_native_scale = on;
            h.state.sync_x11_scale();
        };

        native(&mut h, true);
        let want = "Xcursor.size:\t24\nXft.dpi:\t192\n".to_string();
        let got = x_answer(&mut h, &x, &want, |c| resources(c, x.root()));
        assert_eq!(got, want, "Xft.dpi is 192 at scale 2");

        native(&mut h, false);
        let want = "Xcursor.size:\t24\nXft.dpi:\t120\n".to_string();
        let got = x_answer(&mut h, &x, &want, |c| resources(c, x.root()));
        assert_eq!(got, want, "the resources' own Xft.dpi of 120 is back");
        let values = |c: &RustConnection| {
            let (_, settings) = xsettings(c);
            settings
                .into_iter()
                .map(|(n, _, v)| (n, v))
                .collect::<Vec<_>>()
        };
        let settings = super::super::xsettings::settings(1, 120 * 1024);
        let want: Vec<_> = settings.map(|(n, v)| (n.to_owned(), v)).into();
        let got = x_answer(&mut h, &x, &want, values);
        assert_eq!(got, want, "XSETTINGS say scale 1 at the resources' 120 dpi");
    }

    #[test]
    fn with_native_scale_off_x11_coordinates_stay_layout_coordinates() {
        let mut h = at_scale_2(false);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let w = h.map_x11(&x, "test.plain", 400, 300);
        h.x11_settle(w);
        let win = h.state.win(w).unwrap();
        assert_eq!(win.client_size(), (400, 300));
        let (cx, cy) = win.client_origin();
        let id = xid(&h, w);
        let want = (cx, cy, 400, 300);
        let got = x_answer(&mut h, &x, &want, |c| x_rect(c, x.root(), id));
        assert_eq!(got, want);

        h.pointer_to(f64::from(cx + 50), f64::from(cy + 25));
        let want = (cx + 50, cy + 25);
        assert_eq!(
            x_answer(&mut h, &x, &want, |c| x_pointer(c, x.root())),
            want
        );

        let menu = x_menu(&mut h, &x, (300, 200), (120, 80));
        let win = h.state.win(menu).unwrap();
        assert_eq!((win.x, win.y), (300, 200));
        assert_eq!(win.client_size(), (120, 80));
        assert!(
            !resources(x.conn(), x.root()).contains("Xft.dpi"),
            "the resources are left alone"
        );
        assert_eq!(
            xsettings(x.conn()),
            (1, vec![]),
            "XSETTINGS carry only the look"
        );
    }

    #[test]
    fn x11_programs_are_told_the_gtk_theme_and_follow_a_switch_to_dark() {
        let cfg = crate::config::Config::parse("[toolkits]\ngtk_theme = \"auto\"\n").unwrap();
        let mut h = Harness::with_config(cfg);
        h.output("TEST-1", 1024, 768);
        h.state.update_layout();
        let Some(x) = h.connect_x11() else {
            return;
        };
        let theme = |c: &RustConnection| xsetting_text(c, "Net/ThemeName");
        let light = Some("Adwaita".to_string());
        assert_eq!(x_answer(&mut h, &x, &light, theme), light);
        let mut dark = h.state.config.clone();
        dark.dark = true;
        crate::configwatch::reload(&mut h.state, dark);
        let dark = Some("Adwaita-dark".to_string());
        assert_eq!(
            x_answer(&mut h, &x, &dark, theme),
            dark,
            "dark mode reaches running X11 programs"
        );
    }

    /// Sets a 16x16 cursor with its hotspot at `hot` on X window `xid`.
    fn define_cursor(x: &X11Client, xid: u32, hot: (u16, u16)) {
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, CreateGCAux, Rectangle};
        let conn = x.conn();
        let bits = conn.generate_id().unwrap();
        conn.create_pixmap(1, bits, x.root(), 16, 16).unwrap();
        let gc = conn.generate_id().unwrap();
        conn.create_gc(gc, bits, &CreateGCAux::new().foreground(1))
            .unwrap();
        let all = Rectangle {
            x: 0,
            y: 0,
            width: 16,
            height: 16,
        };
        conn.poly_fill_rectangle(bits, gc, &[all]).unwrap();
        let cursor = conn.generate_id().unwrap();
        conn.create_cursor(
            cursor, bits, bits, 0, 0, 0, 0xffff, 0xffff, 0xffff, hot.0, hot.1,
        )
        .unwrap();
        conn.change_window_attributes(xid, &ChangeWindowAttributesAux::new().cursor(cursor))
            .unwrap();
        conn.flush().unwrap();
    }

    /// The buffer size of the cursor Xwayland set, once it has one.
    fn x11_cursor(s: &State) -> Option<Size<i32, Logical>> {
        use smithay::backend::renderer::utils::RendererSurfaceStateUserData;
        let CursorImageStatus::Surface(c) = &s.cursor else {
            return None;
        };
        c.client()?.get_data::<XWaylandClientData>()?;
        with_states(c, |d| {
            let r = d.data_map.get::<RendererSurfaceStateUserData>()?;
            r.lock().unwrap().buffer_size()
        })
    }

    /// The cursor's drawn rects and hotspot in device pixels on a scale 2 output.
    fn cursor_at_2(
        h: &mut Harness,
        renderer: &mut smithay::backend::renderer::gles::GlesRenderer,
    ) -> (
        Vec<Rectangle<i32, smithay::utils::Physical>>,
        Point<i32, smithay::utils::Physical>,
    ) {
        use smithay::backend::renderer::element::Element as _;
        let s = &mut h.state;
        let parts = crate::render::Parts {
            scene: &s.scene,
            cursor: &s.cursor,
            cursors: &mut s.cursors,
            pointer: Default::default(),
            scanout: false,
        };
        let at_2 = smithay::utils::Scale::from(2.0);
        let (elements, hotspot) = crate::render::cursor_image(renderer, parts, at_2);
        (elements.iter().map(|e| e.geometry(at_2)).collect(), hotspot)
    }

    #[test]
    fn an_x11_cursor_takes_its_buffer_size_and_odd_hotspot_in_layout_pixels_at_either_client_scale()
    {
        for on in [false, true] {
            let Ok(mut renderer) = reprisefx::headless::renderer() else {
                reprisekit::pins::skipped("no renderer");
                return;
            };
            let mut h = at_scale_2(on);
            let Some(x) = h.connect_x11() else {
                return;
            };
            let w = h.map_x11(&x, "test.pointer", 400, 300);
            h.x11_settle(w);
            define_cursor(&x, xid(&h, w), (11, 11));
            let (cx, cy) = h.state.win(w).unwrap().client_origin();
            h.pointer_to(f64::from(cx + 50), f64::from(cy + 25));
            h.until("Xwayland sets its cursor", |s| x11_cursor(s).is_some());
            let size = x11_cursor(&h.state).unwrap();
            assert_eq!((size.w, size.h), (16, 16), "native scale {on}");

            let expected = (
                vec![Rectangle::new((0, 0).into(), (32, 32).into())],
                Point::from((22, 22)),
            );
            assert_eq!(
                cursor_at_2(&mut h, &mut renderer),
                expected,
                "native scale {on}: 16x16 cursor pixels take 32x32 device pixels at scale 2, the \
                 hotspot (11, 11) is at (22, 22)"
            );

            h.state.config.xwayland_native_scale = !on;
            h.state.sync_x11_scale();
            assert_eq!(
                cursor_at_2(&mut h, &mut renderer),
                expected,
                "native scale turned {}: the cursor set before keeps its size and hotspot",
                !on
            );
        }
    }

    #[test]
    fn x11_programs_take_the_largest_whole_scale_only_when_turned_on() {
        assert_eq!(wanted(false, [2, 3]), 1.0);
        assert_eq!(wanted(true, [1, 2]), 2.0);
        assert_eq!(wanted(true, [3, 1, 2]), 3.0);
        assert_eq!(wanted(true, []), 1.0, "no output keeps scale 1");
    }

    #[test]
    fn xft_dpi_is_96_per_scale_and_unset_at_scale_1() {
        assert_eq!(told(1.0), None);
        assert_eq!(told(2.0).map(xft_dpi), Some(192));
        assert_eq!(told(3.0).map(xft_dpi), Some(288));
    }

    #[test]
    fn an_xft_dpi_resource_is_read_in_1024ths_from_1_to_4096() {
        assert_eq!(dpi_in_1024ths(" 120"), Some(120 * 1024));
        assert_eq!(dpi_in_1024ths("96.5"), Some(98816));
        for bad in ["", "0", "-96", "5000", "nan", "inf", "big"] {
            assert_eq!(dpi_in_1024ths(bad), None, "{bad:?} is no dpi");
        }
    }

    #[test]
    fn xft_dpi_replaces_its_own_line_and_keeps_the_others() {
        let old = "Xft.antialias:\t1\nXft.dpi: 120\nXcursor.theme:\tAdwaita\n";
        let kept = "Xft.antialias:\t1\nXcursor.theme:\tAdwaita\n";
        assert_eq!(
            with_xft_dpi(old, Some("192")),
            (format!("{kept}Xft.dpi:\t192\n"), Some("120".into()))
        );
        assert_eq!(with_xft_dpi(old, None), (kept.into(), Some("120".into())));
        assert_eq!(
            with_xft_dpi("", Some("144")),
            ("Xft.dpi:\t144\n".into(), None)
        );
    }
}
