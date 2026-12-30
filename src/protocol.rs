//! The server side of Reprise's own Wayland protocols, read from their XML files.

/// `mod proto` for the protocol in `$xml`, which names objects of the modules after it.
macro_rules! server_protocol {
    ($xml:tt $(, $($seg:ident)::+)*) => {
        #[allow(
            dead_code,
            non_camel_case_types,
            non_upper_case_globals,
            unused_imports,
            clippy::all
        )]
        pub mod proto {
            // The scanner macros give cargo no dependency edge on the XML; this makes one.
            const _: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $xml));

            use smithay::reexports::wayland_server;
            use smithay::reexports::wayland_server::protocol::*;
            $(use smithay::reexports::$($seg)::+::*;)*

            pub mod __interfaces {
                use smithay::reexports::wayland_server::backend as wayland_backend;
                use smithay::reexports::wayland_server::protocol::__interfaces::*;
                $(use smithay::reexports::$($seg)::+::__interfaces::*;)*
                wayland_scanner::generate_interfaces!($xml);
            }
            use self::__interfaces::*;

            wayland_scanner::generate_server_code!($xml);
        }
    };
}
pub(crate) use server_protocol;

/// For an object of whose requests only destroy counts. The closure runs once it is gone, with its
/// data, the desktop's state and the object.
macro_rules! no_requests {
    ($data:ty, $iface:ty $(, |$me:pat_param, $state:pat_param, $obj:pat_param| $gone:expr)?) => {
        impl smithay::wayland::Dispatch2<$iface, $crate::compositor::State> for $data {
            fn request(
                &self,
                _: &mut $crate::compositor::State,
                _: &smithay::reexports::wayland_server::Client,
                _: &$iface,
                _: <$iface as smithay::reexports::wayland_server::Resource>::Request,
                _: &smithay::reexports::wayland_server::DisplayHandle,
                _: &mut smithay::reexports::wayland_server::DataInit<'_, $crate::compositor::State>,
            ) {
            }
            $(
                fn destroyed(
                    &self,
                    $state: &mut $crate::compositor::State,
                    _: smithay::reexports::wayland_server::backend::ClientId,
                    $obj: &$iface,
                ) {
                    let $me = self;
                    $gone
                }
            )?
        }
    };
}
pub(crate) use no_requests;

#[cfg(test)]
mod tests {
    use wayland_client::protocol::{wl_display, wl_registry};
    use wayland_client::{Proxy, backend::WaylandError};
    use wayland_protocols::xdg::shell::client::xdg_toplevel;

    use crate::focusproto::proto::reprise_focus_v1 as focus;
    use crate::harness::{Harness, focus_client::reprise_focus_v1::RepriseFocusV1};
    use crate::tabsproto::proto::reprise_tabs_v1 as tabs;
    use crate::windowproto::proto::reprise_window_v1 as window;

    #[test]
    fn a_program_that_names_another_ones_window_is_cut_off() {
        let (mut h, mut c, _) = Harness::new().screen_and_window("test.app", 300, 200);
        let theirs = h.map_toplevel(&mut c, "test.app", 300, 200);
        let shell = &c.side.shells[theirs.shell];
        let toplevel = shell.toplevel.id().protocol_id();
        let surface = shell.surface.id().protocol_id();
        for (what, opcode, args) in [
            ("reprise_tabs_v1", tabs::REQ_JOIN_OPCODE, &[toplevel, toplevel][..]),
            ("reprise_window_v1", window::REQ_SET_ON_TOP_OPCODE, &[toplevel, 1]),
            ("reprise_window_v1", window::REQ_SET_CAPTION_OPCODE, &[toplevel, 1]),
            ("reprise_window_v1", window::REQ_SET_REOPEN_OPCODE, &[toplevel, 0]),
            ("reprise_window_v1", window::REQ_HOLD_OPENS_MENU_OPCODE, &[toplevel, 0]),
            ("reprise_focus_v1", focus::REQ_SET_OPCODE, &[surface, 0, 0, 9, 9]),
            ("reprise_focus_v1", focus::REQ_CLEAR_OPCODE, &[surface]),
        ] {
            let mut other = h.connect();
            let manager = match what {
                "reprise_tabs_v1" => other.bind_tabs().id(),
                "reprise_window_v1" => other.bind_window().id(),
                _ => other.bind::<RepriseFocusV1>(what, 1).id(),
            };
            h.roundtrip(&mut other);
            let last = manager.protocol_id();
            assert!(last < toplevel.min(surface), "no object of its own has that number");
            other.send_raw(last, opcode, args);
            h.dispatch();
            let end = other.queue.prepare_read().expect("nothing is unread").read();
            assert!(
                matches!(&end, Err(WaylandError::Protocol(e))
                    if e.code == wl_display::Error::InvalidObject as u32),
                "{what}, request {opcode}: {end:?}"
            );
        }
        let win = h.state.win(theirs.id).expect("the window");
        assert!(!win.on_top && !win.bare_caption);
    }

    #[test]
    fn a_program_that_leaves_out_a_text_is_cut_off() {
        let mut h = Harness::new();
        for (what, opcode, args) in [
            ("wl_registry", wl_registry::REQ_BIND_OPCODE, &[1, 0, 1, 99][..]),
            ("xdg_toplevel", xdg_toplevel::REQ_SET_TITLE_OPCODE, &[0]),
        ] {
            let (c, t) = h.client("test.app", 300, 200);
            let object = match what {
                "wl_registry" => c.side.registry.as_ref().expect("wl_registry").id(),
                _ => c.side.shells[t.shell].toplevel.id(),
            };
            c.send_raw(object.protocol_id(), opcode, args);
            h.dispatch();
            let end = c.queue.prepare_read().expect("nothing is unread").read();
            assert!(
                matches!(&end, Err(WaylandError::Protocol(e))
                    if e.code == wl_display::Error::InvalidMethod as u32),
                "{what}: {end:?}"
            );
        }
    }
}
