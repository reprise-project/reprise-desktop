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
