use std::collections::HashMap;
use std::sync::mpsc::Receiver;

use reprisebus::testbus::{CEILING, bus_with_no_services, connect, serve, until};
use reprisekit::access::{ROOT, Tree, accesskit::Role, node};
use reprisekit::raster::Rect;
use smithay_client_toolkit::reexports::calloop::channel::{Channel, channel};
use zbus::{OwnedObjectPath, OwnedVariant};

use super::{Msg, SlotAccess};
use crate::MAIN;

struct Status(bool);

#[zbus::interface(name = "org.a11y.Status")]
impl Status {
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        self.0
    }
}

struct Launcher(String);

#[zbus::interface(name = "org.a11y.Bus")]
impl Launcher {
    fn get_address(&self) -> String {
        self.0.clone()
    }
}

struct Registry;

#[zbus::interface(name = "org.a11y.atspi.Socket")]
impl Registry {
    fn embed(&self, plug: (String, OwnedObjectPath)) -> ((String, OwnedObjectPath),) {
        (plug,)
    }
}

/// `address` is the session's and the accessibility bus in one.
struct Reader {
    conn: zbus::Connection,
    events: Receiver<String>,
}

impl Reader {
    fn new(address: &str) -> Reader {
        let (conn, signals) = zbus::block_on(async {
            let conn = connect(address).await;
            serve(&conn, "/org/a11y/bus", Status(false)).await;
            serve(&conn, "/org/a11y/bus", Launcher(address.to_string())).await;
            serve(&conn, "/org/a11y/atspi/accessible/root", Registry).await;
            for name in ["org.a11y.Bus", "org.a11y.atspi.Registry"] {
                conn.request_name(name).await.unwrap();
            }
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .path_namespace("/org/a11y/atspi/accessible")
                .build()
                .unwrap();
            let signals = zbus::MessageStream::for_match_rule(rule, &conn, None);
            let signals = signals.await.unwrap();
            (conn, signals)
        });
        let (tx, events) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for m in reprisebus::blocking_iter(signals) {
                if let Some(e) = m.ok().and_then(|m| event(&m)) {
                    let _ = tx.send(e);
                }
            }
        });
        Reader { conn, events }
    }

    fn turn(&self, on: bool) {
        zbus::block_on(async {
            let server = self.conn.object_server();
            let status = server.interface::<_, Status>("/org/a11y/bus").await.unwrap();
            status.get_mut().await.0 = on;
            let emitter = status.signal_emitter();
            status.get().await.is_enabled_changed(emitter).await.unwrap();
        });
    }

    /// Adds the window and focus events up to the next `last` to `heard`.
    fn hear(&self, last: &str, heard: &mut Vec<String>) {
        loop {
            match self.events.recv_timeout(CEILING) {
                Ok(e) => heard.push(e),
                Err(_) => panic!("no {last}, only {heard:?}"),
            }
            if heard.last().is_some_and(|e| e == last) {
                return;
            }
        }
    }
}

/// The member of a window event or an announcement, "focused" for the node that took the focus, or
/// a property that changed.
fn event(m: &zbus::Message) -> Option<String> {
    let header = m.header();
    let member = header.member()?.to_string();
    if header.interface()? == "org.a11y.atspi.Event.Window" {
        return (member != "Create").then_some(member);
    }
    if member == "Announcement" {
        return Some(member);
    }
    type Body = (String, i32, i32, OwnedVariant, HashMap<String, OwnedVariant>);
    let (state, on, ..) = m.body().deserialize::<Body>().ok()?;
    let focused = member == "StateChanged" && state == "focused" && on == 1;
    (focused || member == "PropertyChange").then_some(state)
}

fn next(rx: &Channel<Msg>) -> Msg {
    let mut msg = None;
    until("the adapter's message", || {
        msg = rx.try_recv().ok();
        msg.is_some()
    });
    msg.unwrap()
}

fn sheet(owner: &str) -> Tree {
    let mut tree = Tree::window("notes.txt Properties", (200, 100));
    let mut page = node(Role::Group, Rect::new(0, 0, 200, 100));
    page.set_description(owner);
    let page = tree.push(ROOT, "page", page);
    let edit = node(Role::TextInput, Rect::new(0, 20, 200, 20));
    let edit = tree.push(page, "edit", edit);
    tree.set_focus(edit);
    tree
}

/// The test session leaves its bus at the runtime folder's empty `bus`.
fn join_session(address: &str) {
    let socket = address.split(',').next().unwrap();
    let socket = socket.strip_prefix("unix:path=").expect("a socket path");
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").expect("a test session");
    std::os::unix::fs::symlink(socket, std::path::Path::new(&runtime).join("bus")).unwrap();
}

#[test]
fn a_window_with_the_keyboard_is_activated_once_each_time_a_reader_takes_its_tree() {
    // accesskit_unix joins its process's session bus once, for good.
    if !reprisebus::testsession::alone(|_| ()) {
        return;
    }
    let bus = bus_with_no_services();
    let address = &bus.1;
    join_session(address);
    let reader = Reader::new(address);
    let (tx, rx) = channel();
    let mut win = SlotAccess::new(MAIN, None);
    win.window_focus(true);
    win.connect(MAIN, &tx);
    win.publish(true, false, || sheet("Owner: 1000"));
    let mut heard = Vec::new();
    for _ in 0..2 {
        reader.turn(true);
        assert_eq!(next(&rx), Msg::Activate(MAIN));
        win.held(true);
        win.publish(true, false, || sheet("Owner: 1000"));
        win.publish(true, false, || sheet("Owner: 1000"));
        // The adapter drops the events still queued when the bus goes off.
        reader.hear("focused", &mut heard);
        reader.turn(false);
        assert_eq!(next(&rx), Msg::Deactivate(MAIN));
        win.held(false);
    }
    reader.turn(true);
    assert_eq!(next(&rx), Msg::Activate(MAIN));
    win = SlotAccess::new(MAIN, Some(&tx));
    assert_eq!(next(&rx), Msg::Activate(MAIN));
    // The first draw publishes before the loop comes to the adapter's message, and the owner's name
    // is there before the keyboard.
    win.publish(false, false, || sheet("Owner: 1000"));
    win.held(true);
    win.publish(false, false, || sheet("Owner: Eve"));
    win.publish(true, false, || sheet("Owner: Eve"));
    win.window_focus(false);
    let one = ["Activate", "focused"];
    reader.hear("Deactivate", &mut heard);
    assert_eq!(heard, [&one[..], &one, &["Announcement"], &one, &["Deactivate"]].concat());
}
