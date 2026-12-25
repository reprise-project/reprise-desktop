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
