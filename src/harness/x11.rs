//! X11 programs for tests: the harness starts a real Xwayland as a session's first X11 program
//! does, and an [`X11Client`] opens windows on it.

use std::os::fd::{AsRawFd, OwnedFd};

use x11rb::{
    connection::Connection,
    properties::{WmHints, WmHintsState, WmSizeHints},
    protocol::shape::{ConnectionExt as _, SK, SO},
    protocol::xproto::{
        AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering, ConnectionExt,
        CreateWindowAux, EventMask, PropMode, Rectangle, WindowClass,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

use super::Harness;
use crate::window::{Kind, Window, WindowId};

/// An X client on the harness's display. Its requests need no reply, so none waits on the loop.
/// Dropping it kills the Xwayland it started and waits for it to die.
pub struct X11Client {
    conn: RustConnection,
    root: u32,
    server: OwnedFd,
}

/// No idle timer ends a test's Xwayland. The wait leaves the exit status (`WNOWAIT`) to Smithay's
/// child handle, which stays its one reaper.
impl Drop for X11Client {
    fn drop(&mut self) {
        let _ = crate::screenrecord::signal(&self.server, libc::SIGKILL);
        // SAFETY: waitid only writes the zeroed siginfo it is given.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let fd = self.server.as_raw_fd() as libc::id_t;
            libc::waitid(libc::P_PIDFD, fd, &mut info, libc::WEXITED | libc::WNOWAIT);
        }
    }
}

/// The folder X11 path sockets live in. A session's tmpfiles make it; a test container may have
/// none.
pub fn make_socket_dir() {
    let sockets = std::path::Path::new("/tmp/.X11-unix");
    if std::fs::create_dir(sockets).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(sockets, std::fs::Permissions::from_mode(0o1777))
            .expect("the X11 socket folder's mode");
    }
}

impl X11Client {
    pub fn conn(&self) -> &RustConnection {
        &self.conn
    }

    pub fn root(&self) -> u32 {
        self.root
    }

    pub fn atom(&self, name: &str) -> u32 {
        x_atom(&self.conn, name)
    }

    pub fn set_property(&self, xid: u32, name: &str, value: &[u32]) {
        (self.conn)
            .change_property32(PropMode::REPLACE, xid, self.atom(name), AtomEnum::CARDINAL, value)
            .expect("the property");
    }

    /// Atoms, as `_NET_WM_STATE` and `_NET_WM_WINDOW_TYPE` hold.
    pub fn set_atoms(&self, xid: u32, name: &str, value: &[&str]) {
        let value: Vec<u32> = value.iter().map(|a| self.atom(a)).collect();
        (self.conn)
            .change_property32(PropMode::REPLACE, xid, self.atom(name), AtomEnum::ATOM, &value)
            .expect("the property");
    }

    /// The EWMH message `name` about X window `xid` to the root window.
    pub fn ask(&self, xid: u32, name: &str, data: [u32; 5]) {
        let event = ClientMessageEvent::new(32, xid, self.atom(name), data);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        (self.conn).send_event(false, self.root, mask, event).expect("the message");
        self.conn.flush().expect("X flush");
    }

    /// An unmapped window at `at`; one with `managed` unset goes past the window manager.
    fn create_window(&self, (w, h): (u16, u16), at: (i16, i16), managed: bool) -> u32 {
        let id = self.conn.generate_id().expect("an X id");
        let mut aux =
            CreateWindowAux::new().background_pixel(self.conn.setup().roots[0].white_pixel);
        if !managed {
            aux = aux.override_redirect(1);
        }
        (self.conn)
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                self.root,
                at.0,
                at.1,
                w,
                h,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &aux,
            )
            .expect("create_window");
        id
    }

    /// The window manager's own window, as `_NET_SUPPORTING_WM_CHECK` names it.
    pub fn wm_window(&self) -> u32 {
        let check = self.atom("_NET_SUPPORTING_WM_CHECK");
        (self.conn)
            .get_property(false, self.root, check, AtomEnum::WINDOW, 0, 1)
            .expect("get_property")
            .reply()
            .expect("the property")
            .value32()
            .and_then(|mut v| v.next())
            .expect("the window manager's window")
    }

    /// The first number of X window `xid`'s property `name`, whose type is `name` too.
    pub fn first_value(&self, xid: u32, name: &str) -> Option<u32> {
        let atom = self.atom(name);
        let reply = self.conn.get_property(false, xid, atom, atom, 0, 1).expect("get_property");
        reply.reply().expect("the property").value32().and_then(|mut v| v.next())
    }

    /// X window `xid` shows only inside `rects`, whole again for None.
    pub fn cut_out(&self, xid: u32, rects: Option<&[Rectangle]>) {
        let (set, kind, order) = (SO::SET, SK::BOUNDING, ClipOrdering::UNSORTED);
        match rects {
            Some(rects) => self.conn.shape_rectangles(set, kind, order, xid, 0, 0, rects),
            None => self.conn.shape_mask(set, kind, xid, 0, 0, x11rb::NONE),
        }
        .expect("the shape");
        self.conn.flush().expect("X flush");
    }

    /// WM_HINTS on X window `xid` that refuse input.
    pub fn refuse_input(&self, xid: u32) {
        let hints = WmHints { input: Some(false), ..WmHints::new() };
        hints.set(&self.conn, xid).expect("WM_HINTS");
        self.conn.flush().expect("X flush");
    }

    /// `x`'s program starts a drag of text, as from its X window `xid`.
    pub fn drag_text(&self, xid: u32) {
        self.enter_drag(xid, ["TEXT", "TEXT"]);
        self.move_drag(xid, x11rb::CURRENT_TIME);
    }

    /// `x`'s program takes `XdndSelection` with its X window `xid` and offers `types`.
    pub fn enter_drag(&self, xid: u32, types: [&str; 2]) {
        (self.conn)
            .set_selection_owner(xid, self.atom("XdndSelection"), x11rb::CURRENT_TIME)
            .expect("set_selection_owner");
        let [a, b] = types.map(|t| self.atom(t));
        self.say_drag("XdndEnter", [xid, 5 << 24, a, b, 0]);
    }

    pub fn move_drag(&self, xid: u32, time: u32) {
        self.say_drag("XdndPosition", [xid, 0, 0, time, self.atom("XdndActionCopy")]);
    }

    pub fn drop_drag(&self, xid: u32, time: u32) {
        self.say_drag("XdndDrop", [xid, 0, time, 0, 0]);
    }

    /// Goes to the window manager's own window, since a refused drag has no window to send to.
    fn say_drag(&self, kind: &str, data: [u32; 5]) {
        let to = self.wm_window();
        let message = ClientMessageEvent::new(32, to, self.atom(kind), data);
        (self.conn).send_event(false, to, EventMask::NO_EVENT, message).expect("the message");
        self.conn.flush().expect("X flush");
    }

    /// The `remove:` startup message for `id`, from X window `xid`.
    fn say_started(&self, xid: u32, id: &str) {
        let mut text = format!("remove: ID=\"{id}\"").into_bytes();
        text.push(0);
        let mut kind = self.atom("_NET_STARTUP_INFO_BEGIN");
        for piece in text.chunks(20) {
            let mut data = [0u8; 20];
            data[..piece.len()].copy_from_slice(piece);
            let message = ClientMessageEvent::new(8, xid, kind, data);
            (self.conn)
                .send_event(false, self.root, EventMask::PROPERTY_CHANGE, message)
                .expect("the message");
            kind = self.atom("_NET_STARTUP_INFO");
        }
    }
}

impl Harness {
    /// An X client on a display of the harness's own, Xwayland started for it.
    pub fn connect_x11(&mut self) -> X11Client {
        let path = std::env::var_os("PATH").unwrap_or_default();
        assert!(
            std::env::split_paths(&path).any(|d| d.join("Xwayland").is_file()),
            "the X11 tests need Xwayland, see docs/install.md"
        );
        make_socket_dir();
        let end = std::time::Instant::now() + super::CEILING;
        let conn = loop {
            // A display given up before its server ran refuses the waiting connection; a fresh one
            // is held then.
            if self.state.xwayland.display().is_none() {
                crate::xwayland::start(&mut self.state);
            }
            let (display, cookie) = self.state.xwayland.display().expect("an X11 display");
            // The server answers only once it is up, which takes this loop's turns.
            let connecting = std::thread::spawn(move || {
                crate::xwayland::connect(display, cookie).map_err(|e| e.to_string())
            });
            self.until("Xwayland answers", |_| connecting.is_finished());
            let why = match connecting.join().expect("connect") {
                Ok(conn) => break conn,
                Err(why) => why,
            };
            assert!(
                std::time::Instant::now() < end,
                "an X connection within {:?}; the last attempt: {why}",
                super::CEILING
            );
            self.run_for(5);
        };
        let root = conn.setup().roots[0].root;
        let server = self.state.xwayland.server().expect("Xwayland's pidfd");
        // A message sent to the root window before the helper listens is lost.
        self.until("the helper listens", |s| s.xwayland.listening);
        X11Client { conn, root, server }
    }

    /// A `w`x`h` window of class `class` from `x`, mapped with its first buffer. The server
    /// paints its background into each size it is configured to.
    pub fn map_x11(&mut self, x: &X11Client, class: &str, w: i32, h: i32) -> WindowId {
        self.map_x11_with(x, class, (w, h), None, &[], None)
    }

    /// [`Harness::map_x11`] for a window its program draws its own frame in, as GTK does: no
    /// Motif decorations, and `shadow` (left, right, top, bottom) drawn inside it around the
    /// frame it shows, as its `_GTK_FRAME_EXTENTS` says.
    pub fn map_x11_csd(
        &mut self,
        x: &X11Client,
        class: &str,
        (w, h): (i32, i32),
        shadow: [u32; 4],
    ) -> WindowId {
        let props: [(&str, &[u32]); 2] =
            [("_MOTIF_WM_HINTS", &[2, 0, 0, 0, 0]), ("_GTK_FRAME_EXTENTS", &shadow)];
        self.map_x11_with(x, class, (w, h), None, &props, None)
    }

    /// A window that has the keyboard, its program hearing `events`.
    pub fn focus_x11(&mut self, x: &X11Client, events: EventMask) -> WindowId {
        let w = self.map_x11(x, "editor", 400, 300);
        self.state.focus_window(w);
        let xid = self.x11_id(w);
        let has_focus =
            |c: &RustConnection| c.get_input_focus().unwrap().reply().unwrap().focus == xid;
        assert!(x_answer(self, x, &true, has_focus), "the X11 window has the keyboard");
        x_once(self, x, |c| {
            let events = ChangeWindowAttributesAux::new().event_mask(events);
            c.change_window_attributes(xid, &events).unwrap().check().unwrap();
        });
        w
    }

    /// [`Harness::map_x11`] for a window whose program sets its 32-bit property `name` to `value`
    /// before mapping it.
    pub fn map_x11_set(
        &mut self,
        x: &X11Client,
        class: &str,
        (w, h): (i32, i32),
        (name, value): (&str, &[u32]),
    ) -> WindowId {
        self.map_x11_with(x, class, (w, h), None, &[(name, value)], None)
    }

    /// [`Harness::map_x11`] for a window whose properties hold these atoms before it maps.
    pub fn map_x11_atoms(
        &mut self,
        x: &X11Client,
        class: &str,
        size: (i32, i32),
        props: &[(&str, &[&str])],
    ) -> WindowId {
        let id = Self::create_x11(x, class, size, None, &[], None);
        for (name, value) in props {
            x.set_atoms(id, name, value);
        }
        self.show_x11(x, id)
    }

    /// [`Harness::map_x11_set`] for a dialog transient for X window `owner`.
    pub fn map_x11_owned_set(
        &mut self,
        x: &X11Client,
        class: &str,
        (w, h): (i32, i32),
        owner: u32,
        (name, value): (&str, &[u32]),
    ) -> WindowId {
        self.map_x11_with(x, class, (w, h), Some(owner), &[(name, value)], None)
    }

    /// [`Harness::map_x11`] for a window transient for the root window, as a program marks a main
    /// window of a window group: it has a parent handle and no owner.
    pub fn map_x11_for_root(&mut self, x: &X11Client, class: &str, w: i32, h: i32) -> WindowId {
        self.map_x11_with(x, class, (w, h), Some(x.root), &[], None)
    }

    /// [`Harness::map_x11`] for a window created at `at` whose program sets its
    /// WM_NORMAL_HINTS to `hints` before mapping it.
    pub fn map_x11_hinted(
        &mut self,
        x: &X11Client,
        class: &str,
        (w, h): (i32, i32),
        at: (i16, i16),
        hints: &WmSizeHints,
    ) -> WindowId {
        self.map_x11_with(x, class, (w, h), None, &[], Some((at, hints)))
    }

    fn map_x11_with(
        &mut self,
        x: &X11Client,
        class: &str,
        (w, h): (i32, i32),
        transient_for: Option<u32>,
        props: &[(&str, &[u32])],
        hinted: Option<((i16, i16), &WmSizeHints)>,
    ) -> WindowId {
        let id = Self::create_x11(x, class, (w, h), transient_for, props, hinted);
        self.show_x11(x, id)
    }

    /// The X window [`Harness::map_x11_with`] maps, still unmapped.
    pub fn create_x11(
        x: &X11Client,
        class: &str,
        (w, h): (i32, i32),
        transient_for: Option<u32>,
        props: &[(&str, &[u32])],
        hinted: Option<((i16, i16), &WmSizeHints)>,
    ) -> u32 {
        let size = |v: i32| u16::try_from(v).expect("a size in range");
        let at = hinted.map_or((0, 0), |(at, _)| at);
        let id = x.create_window((size(w), size(h)), at, true);
        let wm_class = format!("{class}\0{class}\0");
        x.conn
            .change_property8(
                PropMode::REPLACE,
                id,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                wm_class.as_bytes(),
            )
            .expect("WM_CLASS");
        if let Some(owner) = transient_for {
            x.conn
                .change_property32(
                    PropMode::REPLACE,
                    id,
                    AtomEnum::WM_TRANSIENT_FOR,
                    AtomEnum::WINDOW,
                    &[owner],
                )
                .expect("WM_TRANSIENT_FOR");
        }
        if let Some((_, hints)) = hinted {
            (hints.set(&x.conn, id, AtomEnum::WM_NORMAL_HINTS)).expect("WM_NORMAL_HINTS");
        }
        for &(name, value) in props {
            x.set_property(id, name, value);
        }
        id
    }

    /// [`Harness::map_x11`] for a window whose WM_HINTS ask to start minimized.
    pub fn map_x11_iconic(&mut self, x: &X11Client, class: &str) -> WindowId {
        let xid = Self::create_x11(x, class, (300, 200), None, &[], None);
        let hints = WmHints { initial_state: Some(WmHintsState::Iconic), ..WmHints::new() };
        hints.set(&x.conn, xid).expect("WM_HINTS");
        self.show_x11(x, xid)
    }

    /// [`Harness::map_x11`] for a program started with startup id `id`, which it gives in its
    /// window's `_NET_STARTUP_ID`, or, as Wine does, in a `remove:` message from it (`by_message`).
    pub fn map_x11_started(
        &mut self,
        x: &X11Client,
        class: &str,
        id: &str,
        by_message: bool,
    ) -> WindowId {
        let xid = Self::create_x11(x, class, (300, 200), None, &[], None);
        if by_message {
            x.say_started(xid, id);
            x.conn.flush().expect("X flush");
            // The helper hears it on a connection of its own, so it could come after the map.
            self.until("the startup message is heard", |s| s.xwayland.startup_heard(xid));
        } else {
            let (name, utf8) = (x.atom("_NET_STARTUP_ID"), x.atom("UTF8_STRING"));
            x.conn
                .change_property8(PropMode::REPLACE, xid, name, utf8, id.as_bytes())
                .expect("_NET_STARTUP_ID");
        }
        self.show_x11(x, xid)
    }

    /// Turns of the loop until the window manager has handled all `x` sent before, which the title
    /// `mark` it gives mapped `window` shows.
    pub fn x11_handled(&mut self, x: &X11Client, window: WindowId, mark: &str) {
        let xid = self.x11_id(window);
        x.conn
            .change_property8(
                PropMode::REPLACE,
                xid,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                mark.as_bytes(),
            )
            .expect("WM_NAME");
        x.conn.flush().expect("X flush");
        self.until("the window manager handles what was sent", |s| {
            s.win(window).is_some_and(|w| w.title() == mark)
        });
    }

    /// The program of mapped `window` says it was started with startup id `id`.
    pub fn x11_says_started(&mut self, x: &X11Client, window: WindowId, id: &str) {
        let xid = self.x11_id(window);
        x.say_started(xid, id);
        x.conn.flush().expect("X flush");
    }

    /// A `w`x`h` override-redirect window from `x`, its `_NET_WM_WINDOW_TYPE` the atom named
    /// `kind` (untyped for None), mapped with its first buffer.
    pub fn map_x11_override(
        &mut self,
        x: &X11Client,
        w: u16,
        h: u16,
        kind: Option<&str>,
    ) -> WindowId {
        let id = Self::create_x11_override(x, (10, 10), (w, h), kind);
        self.show_x11(x, id)
    }

    /// `x` grabs the pointer on X window `xid`, confined to it when `confine` is set.
    pub fn x_grab(&mut self, x: &X11Client, xid: u32, confine: bool) {
        use x11rb::protocol::xproto::{GrabMode, GrabStatus};
        let confine_to = if confine { xid } else { x11rb::NONE };
        let got = x_answer(self, x, &GrabStatus::SUCCESS, |c| {
            let mask = EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS;
            let (mode, time) = (GrabMode::ASYNC, x11rb::CURRENT_TIME);
            (c.grab_pointer(false, xid, mask, mode, mode, confine_to, x11rb::NONE, time))
                .unwrap()
                .reply()
                .unwrap()
                .status
        });
        assert_eq!(got, GrabStatus::SUCCESS);
    }

    /// [`Harness::map_x11_override`] for an untyped window whose WM_HINTS refuse input.
    pub fn map_x11_override_deaf(&mut self, x: &X11Client, w: u16, h: u16) -> WindowId {
        let id = Self::create_x11_override(x, (10, 10), (w, h), None);
        x.refuse_input(id);
        self.show_x11(x, id)
    }

    /// The X window [`Harness::map_x11_override`] maps, at `at` and still unmapped.
    pub fn create_x11_override(
        x: &X11Client,
        at: (i16, i16),
        size: (u16, u16),
        kind: Option<&str>,
    ) -> u32 {
        let id = x.create_window(size, at, false);
        if let Some(kind) = kind {
            x.set_atoms(id, "_NET_WM_WINDOW_TYPE", &[kind]);
        }
        id
    }

    /// `x` maps its X window `xid`, and the window that shows for it.
    pub fn show_x11(&mut self, x: &X11Client, xid: u32) -> WindowId {
        let before: Vec<WindowId> = self.state.windows.iter().map(|w| w.id).collect();
        x.conn.map_window(xid).expect("map_window");
        x.conn.flush().expect("X flush");
        let fresh =
            |w: &Window| !before.contains(&w.id) && w.mapped && matches!(w.kind, Kind::X11(_));
        self.until("the X11 window maps", |s| s.windows.iter().any(fresh));
        (self.state.windows.iter()).find(|w| fresh(w)).map(|w| w.id).expect("the X11 window")
    }

    /// `x` unmaps `window`, as a program hiding it does; the window goes with it. Returns its X
    /// window.
    pub fn hide_x11(&mut self, x: &X11Client, window: WindowId) -> u32 {
        let xid = self.x11_id(window);
        x.conn.unmap_window(xid).expect("unmap_window");
        x.conn.flush().expect("X flush");
        self.until("the X11 window goes", |s| s.win(window).is_none());
        xid
    }

    /// `x` says its X window `xid` takes the input focus only by itself, asked by WM_TAKE_FOCUS.
    pub fn x11_only_asks_for_focus(&mut self, x: &X11Client, xid: u32) {
        x.refuse_input(xid);
        let (protocols, take) = (x.atom("WM_PROTOCOLS"), x.atom("WM_TAKE_FOCUS"));
        (x.conn)
            .change_property32(PropMode::REPLACE, xid, protocols, AtomEnum::ATOM, &[take])
            .expect("WM_PROTOCOLS");
        x.conn.flush().expect("X flush");
    }

    /// The X window of X11 `window`.
    pub fn x11_id(&self, window: WindowId) -> u32 {
        (self.state.win(window))
            .and_then(Window::x11)
            .map(|s| s.window_id())
            .expect("an X11 window")
    }

    /// `x` sets the WM_NORMAL_HINTS of its X window `xid` to `hints`, as its program does.
    pub fn set_x11_size_hints(&mut self, x: &X11Client, xid: u32, hints: &WmSizeHints) {
        (hints.set(&x.conn, xid, AtomEnum::WM_NORMAL_HINTS)).expect("WM_NORMAL_HINTS");
        x.conn.flush().expect("X flush");
    }

    /// `x` sets 32-bit property `name` of mapped `window` to `value`, as its program does.
    pub fn set_x11_property(&mut self, x: &X11Client, window: WindowId, name: &str, value: &[u32]) {
        let xid = self.x11_id(window);
        x.set_property(xid, name, value);
        x.conn.flush().expect("X flush");
    }

    /// Turns of the loop until `window` has drawn the size it was last configured to, answering
    /// its frame callbacks each turn as a render showing it would. Xwayland holds a buffer until
    /// the last one's frame is done, and may commit one at the old size first.
    pub fn x11_settle(&mut self, window: WindowId) {
        let end = std::time::Instant::now() + super::CEILING;
        while !(self.state.win(window)).is_some_and(|w| !w.size_pending()) {
            assert!(
                std::time::Instant::now() < end,
                "the X11 window draws its size within {:?}",
                super::CEILING
            );
            let surface = self.state.win(window).map(|w| w.wl_surface().clone());
            if let (Some(surface), Some(out)) = (surface, self.state.scene.outputs().first()) {
                smithay::desktop::utils::send_frames_surface_tree(
                    &surface,
                    out,
                    self.state.now(),
                    None,
                    |_, _| Some(out.clone()),
                );
            }
            self.turn(super::SHORT);
        }
    }
}

/// `ask`'s answer from the X server once it is `want`, turning the loop between asks; the last
/// answer after [`super::CEILING`].
pub fn x_answer<T: PartialEq + Send>(
    h: &mut Harness,
    x: &X11Client,
    want: &T,
    ask: impl Fn(&RustConnection) -> T + Sync,
) -> T {
    let end = std::time::Instant::now() + super::CEILING;
    loop {
        let got = x_once(h, x, &ask);
        if &got == want || std::time::Instant::now() >= end {
            return got;
        }
        h.run_for(20);
    }
}

/// The X server's atom `name`; for an `ask` of [`x_once`] too.
pub fn x_atom(conn: &RustConnection, name: &str) -> u32 {
    let asked = conn.intern_atom(false, name.as_bytes()).expect("intern_atom");
    asked.reply().expect("the atom").atom
}

/// X window `window`'s property `name` as 32-bit values, empty when unset.
pub fn x_prop32(conn: &RustConnection, window: u32, name: &str) -> Vec<u32> {
    let atom = x_atom(conn, name);
    let asked = conn.get_property(false, window, atom, AtomEnum::ANY, 0, 1024);
    let reply = asked.expect("get_property").reply().expect("the property");
    reply.value32().map(Iterator::collect).unwrap_or_default()
}

/// Where X puts window `xid` on its root, and its size, in X pixels.
pub fn x_rect(conn: &RustConnection, root: u32, xid: u32) -> (i32, i32, i32, i32) {
    let at = (conn.translate_coordinates(xid, root, 0, 0).unwrap()).reply().unwrap();
    let geo = conn.get_geometry(xid).unwrap().reply().unwrap();
    (at.dst_x.into(), at.dst_y.into(), geo.width.into(), geo.height.into())
}

/// `ask`'s answer from the X server, turning the loop while it waits.
pub fn x_once<T: Send>(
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

/// What `pick` takes from the next event it knows, for an `ask` of [`x_once`].
pub fn await_x<T>(c: &RustConnection, pick: impl Fn(&x11rb::protocol::Event) -> Option<T>) -> T {
    let end = std::time::Instant::now() + super::CEILING;
    loop {
        while let Some(e) = c.poll_for_event().expect("an X event") {
            if let Some(t) = pick(&e) {
                return t;
            }
        }
        assert!(std::time::Instant::now() < end, "the X event comes");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}
