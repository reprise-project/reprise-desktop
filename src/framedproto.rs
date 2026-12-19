//! `reprise_framed_source_manager_v1`: ext-image-capture sources of a window with its frame, for
//! the portal's Screenshot box alone. A source carries the window and [`Framed`]; `capture` draws
//! it from the window's scene tree.

use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1;
use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use smithay::reexports::wayland_server::{Client, DataInit, DisplayHandle, New};
use smithay::wayland::foreign_toplevel_list::ForeignToplevelHandle;
use smithay::wayland::image_capture_source::{ImageCaptureSource, ImageCaptureSourceData};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;

use proto::reprise_framed_source_manager_v1::{self, RepriseFramedSourceManagerV1};

#[allow(
    dead_code,
    non_camel_case_types,
    non_upper_case_globals,
    unused_imports,
    clippy::all
)]
pub mod proto {
    // The scanner macros open the XML with File::open, which leaves cargo no
    // dependency edge; this keeps an edit to the protocol rebuilding us.
    const _: &[u8] = include_bytes!("../protocols/reprise-framed-source-v1.xml");

    use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::*;
    use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::*;
    use smithay::reexports::wayland_server;
    use smithay::reexports::wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::wayland_protocols::ext::foreign_toplevel_list::v1::server::__interfaces::*;
        use smithay::reexports::wayland_protocols::ext::image_capture_source::v1::server::__interfaces::*;
        use smithay::reexports::wayland_server::backend as wayland_backend;
        use smithay::reexports::wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/reprise-framed-source-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("protocols/reprise-framed-source-v1.xml");
}

pub const GLOBAL: &str = "reprise_framed_source_manager_v1";
const VERSION: u32 = 1;

/// Marks a window's capture source as showing its frame too.
pub struct Framed;

pub fn advertise(dh: &DisplayHandle) {
    dh.create_global::<State, RepriseFramedSourceManagerV1, _>(VERSION, FramedGlobal);
}

pub struct FramedGlobal;

pub struct FramedData;

impl GlobalDispatch2<RepriseFramedSourceManagerV1, State> for FramedGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<RepriseFramedSourceManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, FramedData);
    }

    fn can_view(&self, client: &Client) -> bool {
        crate::sandbox::client_may_see(client, GLOBAL)
    }
}

impl Dispatch2<RepriseFramedSourceManagerV1, State> for FramedData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &RepriseFramedSourceManagerV1,
        request: reprise_framed_source_manager_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            reprise_framed_source_manager_v1::Request::CreateSource {
                source,
                toplevel_handle,
            } => create_source(state, source, &toplevel_handle, data_init),
            reprise_framed_source_manager_v1::Request::Destroy => {}
        }
    }
}

/// A source over a listed window, tagged with it and [`Framed`]. One for a handle no longer
/// listed stays untagged, so its sessions stop at once.
fn create_source(
    state: &mut State,
    source: New<ExtImageCaptureSourceV1>,
    toplevel: &ExtForeignToplevelHandleV1,
    data_init: &mut DataInit<'_, State>,
) {
    let capture = ImageCaptureSource::new();
    let resource = data_init.init(
        source,
        ImageCaptureSourceData {
            source: capture.clone(),
        },
    );
    capture.add_instance(&resource);
    let w =
        ForeignToplevelHandle::from_resource(toplevel).and_then(|h| state.toplevels.window_of(&h));
    if let Some(w) = w {
        capture.user_data().insert_if_missing(|| w);
        capture.user_data().insert_if_missing(|| Framed);
    }
}
