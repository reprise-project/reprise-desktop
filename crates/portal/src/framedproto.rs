//! Client bindings for Reprise's private `reprise_framed_source_manager_v1` protocol,
//! generated from the same XML the compositor builds its statics from.
#![allow(
    non_upper_case_globals,
    non_camel_case_types,
    unused_imports,
    dead_code,
    clippy::all
)]

// The scanner macros open the XML with File::open, which leaves cargo no
// dependency edge, so this keeps an edit to the protocol rebuilding us.
const _: &[u8] = include_bytes!("../../../protocols/reprise-framed-source-v1.xml");

pub mod __interfaces {
    use wayland_client::protocol::__interfaces::*;
    use wayland_protocols::ext::foreign_toplevel_list::v1::client::__interfaces::*;
    use wayland_protocols::ext::image_capture_source::v1::client::__interfaces::*;
    wayland_scanner::generate_interfaces!("../../protocols/reprise-framed-source-v1.xml");
}
use self::__interfaces::*;
use wayland_client;
use wayland_client::protocol::*;
use wayland_protocols::ext::foreign_toplevel_list::v1::client::*;
use wayland_protocols::ext::image_capture_source::v1::client::*;
wayland_scanner::generate_client_code!("../../protocols/reprise-framed-source-v1.xml");
