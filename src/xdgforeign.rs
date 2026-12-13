//! xdg-foreign v1 (zxdg_*_v1, still used by GTK 3, older Qt and Chromium) and v2, after
//! Smithay's `src/wayland/xdg_foreign/handlers.rs` (MIT). Both versions share one handle
//! table, so a window exported through either can be imported through the other. The portal
//! also exports X11 windows into it (`reprise_input_v1.export_x11_window`), so a dialog it opens
//! for an X11 program imports its parent the same way.

use crate::mutex::lock;
use std::collections::HashMap;
use std::sync::Mutex;

use smithay::{
    reexports::{
        wayland_protocols::xdg::foreign::{
            zv1::server::{
                zxdg_exported_v1::{self, ZxdgExportedV1},
                zxdg_exporter_v1::{self, ZxdgExporterV1},
                zxdg_imported_v1::{self, ZxdgImportedV1},
                zxdg_importer_v1::{self, ZxdgImporterV1},
            },
            zv2::server::{
                zxdg_exported_v2::{self, ZxdgExportedV2},
                zxdg_exporter_v2::{self, ZxdgExporterV2},
                zxdg_imported_v2::{self, ZxdgImportedV2},
                zxdg_importer_v2::{self, ZxdgImporterV2},
            },
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::{ClientId, ObjectId},
            protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        Dispatch2, GlobalDispatch2, compositor,
        shell::{
            is_valid_parent,
            xdg::{XDG_TOPLEVEL_ROLE, XdgToplevelSurfaceData},
        },
    },
};

use crate::compositor::State;

/// Exported toplevels by handle, whichever version exported them.
pub struct Foreign {
    exported: HashMap<String, Exported>,
}

struct Exported {
    target: Target,
    /// The child an import parented, and that import's object.
    child: Option<(WlSurface, ObjectId)>,
}

/// What a handle names.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Surface(WlSurface),
    /// An X11 window, by its id.
    X11(u32),
}

/// The X11 window an import made an xdg toplevel's parent, kept beside xdg-shell's parent, which
/// can only be a wl_surface.
#[derive(Default)]
struct X11Parent(Mutex<Option<u32>>);

/// The X11 window an import made toplevel `surface`'s parent.
pub fn x11_parent(surface: &WlSurface) -> Option<u32> {
    compositor::with_states(surface, |states| {
        (states.data_map.get::<X11Parent>()).and_then(|p| *lock(&p.0))
    })
}

impl Foreign {
    pub fn new(dh: &DisplayHandle) -> Foreign {
        dh.create_global::<State, ZxdgExporterV1, _>(1, Global);
        dh.create_global::<State, ZxdgImporterV1, _>(1, Global);
        dh.create_global::<State, ZxdgExporterV2, _>(1, Global);
        dh.create_global::<State, ZxdgImporterV2, _>(1, Global);
        Foreign {
            exported: HashMap::new(),
        }
    }
}

pub struct Global;

pub struct Handle(String);

fn new_handle() -> String {
    let mut bytes = [0u8; 16];
    // SAFETY: `bytes` is a live buffer of the length passed.
    let n = unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
    if n != bytes.len() as isize {
        // getrandom on a 16-byte buffer does not come up short; fall back
        // to the clock rather than a fixed handle.
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        bytes = t.to_ne_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Why an import could not parent a child.
enum Refused {
    NotToplevel,
    /// The parent would close a cycle, or is no longer a toplevel.
    BadParent,
}

impl State {
    /// Parent `child` to `parent`, or with None unparent it if `of` is still its parent.
    fn set_foreign_parent(&mut self, child: &WlSurface, parent: Option<&Target>, of: &Target) {
        let mut changed = false;
        compositor::with_states(child, |states| {
            let Some(data) = states.data_map.get::<XdgToplevelSurfaceData>() else {
                return;
            };
            states
                .data_map
                .insert_if_missing_threadsafe(X11Parent::default);
            let Some(x11) = states.data_map.get::<X11Parent>() else {
                return;
            };
            let mut role = lock(data);
            let mut x11 = lock(&x11.0);
            let was = match (&role.parent, *x11) {
                (Some(s), _) => Some(Target::Surface(s.clone())),
                (None, x) => x.map(Target::X11),
            };
            let now = match parent {
                Some(p) => Some(p.clone()),
                None if was.as_ref() == Some(of) => None,
                None => {
                    // An xdg-shell parent the client set since hides the X11 one; drop it too, so
                    // unsetting that parent cannot bring it back.
                    if let Target::X11(x) = of
                        && *x11 == Some(*x)
                    {
                        *x11 = None;
                    }
                    return;
                }
            };
            changed = was != now;
            (role.parent, *x11) = match now {
                Some(Target::Surface(s)) => (Some(s), None),
                Some(Target::X11(x)) => (None, Some(x)),
                None => (None, None),
            };
        });
        if changed && let Some(w) = self.window_for_surface(child) {
            self.on_parent_changed(w);
        }
    }

    fn export_foreign(&mut self, target: Target) -> String {
        let handle = new_handle();
        self.foreign.exported.insert(
            handle.clone(),
            Exported {
                target,
                child: None,
            },
        );
        handle
    }

    /// A handle for X11 window `xid`, None unless Reprise has a window for it whose X client is
    /// process `pid`.
    pub fn export_x11(&mut self, xid: u32, pid: u32) -> Option<String> {
        let w = self.window_for_x11_id(xid)?;
        if self.client_pid(w) != Some(i32::try_from(pid).ok()?) {
            log::info!("x11 window {xid:#x} is not process {pid}'s; not exported");
            return None;
        }
        Some(self.export_foreign(Target::X11(xid)))
    }

    /// X11 window `xid` was destroyed: its handles go, and the parent they gave.
    pub fn unexport_x11(&mut self, xid: u32) {
        let gone: Vec<String> = (self.foreign.exported.iter())
            .filter(|(_, e)| e.target == Target::X11(xid))
            .map(|(h, _)| h.clone())
            .collect();
        for handle in gone {
            self.unexport_foreign(&handle);
        }
    }

    /// Xwayland went away: every X11 handle goes, as a restarted server reuses XIDs.
    pub fn unexport_all_x11(&mut self) {
        let gone: Vec<String> = (self.foreign.exported.iter())
            .filter(|(_, e)| matches!(e.target, Target::X11(_)))
            .map(|(h, _)| h.clone())
            .collect();
        for handle in gone {
            self.unexport_foreign(&handle);
        }
    }

    /// Make the window exported as `handle` the parent of `child`, on behalf of import `by`.
    /// A handle no longer exported is ignored, as its import has been told `destroyed`.
    fn import_parent_of(
        &mut self,
        handle: &str,
        child: WlSurface,
        by: ObjectId,
    ) -> Result<(), Refused> {
        let Some(parent) = self.foreign.exported.get(handle).map(|e| e.target.clone()) else {
            return Ok(());
        };
        if compositor::get_role(&child) != Some(XDG_TOPLEVEL_ROLE) {
            return Err(Refused::NotToplevel);
        }
        if let Target::Surface(p) = &parent
            && !is_valid_parent(&child, p)
        {
            return Err(Refused::BadParent);
        }
        if let Some(e) = self.foreign.exported.get_mut(handle) {
            e.child = Some((child.clone(), by));
        }
        self.set_foreign_parent(&child, Some(&parent), &parent);
        Ok(())
    }

    /// Drop the parent `handle`'s import set: any import's when `by` is None (the export
    /// went away), else only import `by`'s.
    fn unparent_foreign(&mut self, handle: &str, by: Option<&ObjectId>) {
        let Some(e) = self.foreign.exported.get_mut(handle) else {
            return;
        };
        if by.is_some_and(|by| e.child.as_ref().is_none_or(|(_, i)| i != by)) {
            return;
        }
        let Some((child, _)) = e.child.take() else {
            return;
        };
        let target = e.target.clone();
        self.set_foreign_parent(&child, None, &target);
    }

    pub fn unexport_foreign(&mut self, handle: &str) {
        self.unparent_foreign(handle, None);
        self.foreign.exported.remove(handle);
    }
}

macro_rules! bind_global {
    ($($iface:ty),*) => {$(
        impl GlobalDispatch2<$iface, State> for Global {
            fn bind(
                &self,
                _state: &mut State,
                _dh: &DisplayHandle,
                _client: &Client,
                resource: New<$iface>,
                data_init: &mut DataInit<'_, State>,
            ) {
                data_init.init(resource, Global);
            }
        }
    )*};
}

bind_global!(
    ZxdgExporterV1,
    ZxdgImporterV1,
    ZxdgExporterV2,
    ZxdgImporterV2
);

impl Dispatch2<ZxdgExporterV1, State> for Global {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZxdgExporterV1,
        request: zxdg_exporter_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_exporter_v1::Request::Export { id, surface } = request {
            // v1 has no error for it: a surface that is not a toplevel is
            // never given a handle.
            if compositor::get_role(&surface) != Some(XDG_TOPLEVEL_ROLE) {
                data_init.init(id, Handle(String::new()));
                return;
            }
            let handle = state.export_foreign(Target::Surface(surface));
            data_init.init(id, Handle(handle.clone())).handle(handle);
        }
    }
}

impl Dispatch2<ZxdgExporterV2, State> for Global {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZxdgExporterV2,
        request: zxdg_exporter_v2::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_exporter_v2::Request::ExportToplevel { id, surface } = request {
            if compositor::get_role(&surface) != Some(XDG_TOPLEVEL_ROLE) {
                resource.post_error(
                    zxdg_exporter_v2::Error::InvalidSurface,
                    "exported surface is not an xdg_toplevel",
                );
                return;
            }
            let handle = state.export_foreign(Target::Surface(surface));
            data_init.init(id, Handle(handle.clone())).handle(handle);
        }
    }
}

impl Dispatch2<ZxdgExportedV1, State> for Handle {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZxdgExportedV1,
        _request: zxdg_exported_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &ZxdgExportedV1) {
        state.unexport_foreign(&self.0);
    }
}

impl Dispatch2<ZxdgExportedV2, State> for Handle {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &ZxdgExportedV2,
        _request: zxdg_exported_v2::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, _resource: &ZxdgExportedV2) {
        state.unexport_foreign(&self.0);
    }
}

impl Dispatch2<ZxdgImporterV1, State> for Global {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZxdgImporterV1,
        request: zxdg_importer_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_importer_v1::Request::Import { id, handle } = request {
            let known = state.foreign.exported.contains_key(&handle);
            let imported = data_init.init(id, Handle(handle));
            if !known {
                imported.destroyed();
            }
        }
    }
}

impl Dispatch2<ZxdgImporterV2, State> for Global {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZxdgImporterV2,
        request: zxdg_importer_v2::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_importer_v2::Request::ImportToplevel { id, handle } = request {
            let known = state.foreign.exported.contains_key(&handle);
            let imported = data_init.init(id, Handle(handle));
            if !known {
                imported.destroyed();
            }
        }
    }
}

impl Dispatch2<ZxdgImportedV1, State> for Handle {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZxdgImportedV1,
        request: zxdg_imported_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_imported_v1::Request::SetParentOf { surface } = request {
            // v1 has no error for it: a child that is not a toplevel, or a
            // parent that would make a cycle, is left alone.
            let _ = state.import_parent_of(&self.0, surface, resource.id());
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZxdgImportedV1) {
        state.unparent_foreign(&self.0, Some(&resource.id()));
    }
}

impl Dispatch2<ZxdgImportedV2, State> for Handle {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZxdgImportedV2,
        request: zxdg_imported_v2::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if let zxdg_imported_v2::Request::SetParentOf { surface } = request {
            // invalid_surface covers only a child that is not a toplevel. A bad
            // parent is left alone, as in v1, so a closing exporter cannot kill this client.
            if let Err(Refused::NotToplevel) =
                state.import_parent_of(&self.0, surface, resource.id())
            {
                resource.post_error(
                    zxdg_imported_v2::Error::InvalidSurface,
                    "the child is not an xdg_toplevel",
                );
            }
        }
    }

    fn destroyed(&self, state: &mut State, _client: ClientId, resource: &ZxdgImportedV2) {
        state.unparent_foreign(&self.0, Some(&resource.id()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_32_hex_digits_and_differ() {
        let (a, b) = (new_handle(), new_handle());
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    use crate::harness::{ForeignHandle, Harness, ImportGone, TestClient, Toplevel};
    use wayland_protocols::xdg::foreign::{
        zv1::client::{zxdg_exporter_v1::ZxdgExporterV1, zxdg_importer_v1::ZxdgImporterV1},
        zv2::client::{zxdg_exporter_v2::ZxdgExporterV2, zxdg_importer_v2::ZxdgImporterV2},
    };

    fn parent_of(h: &Harness, t: Toplevel) -> Option<WlSurface> {
        let surface = h.state.win(t.id).expect("window").wl_surface().clone();
        compositor::with_states(&surface, |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            lock(data.expect("toplevel role")).parent.clone()
        })
    }

    fn surface_of(h: &Harness, t: Toplevel) -> WlSurface {
        h.state.win(t.id).expect("window").wl_surface().clone()
    }

    fn two_windows() -> (Harness, TestClient, Toplevel, TestClient, Toplevel) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut app = h.connect();
        let main = h.map_toplevel(&mut app, "test.app", 400, 300);
        let mut portal = h.connect();
        let dialog = h.map_toplevel(&mut portal, "test.portal", 200, 150);
        (h, app, main, portal, dialog)
    }

    #[test]
    fn a_v2_import_parents_a_window_exported_through_v1() {
        let (mut h, mut app, main, mut portal, dialog) = two_windows();
        let heard = ForeignHandle::default();
        let exporter: ZxdgExporterV1 = app.bind("zxdg_exporter_v1", 1);
        exporter.export(
            &app.side.shells[main.shell].surface,
            &app.qh(),
            heard.clone(),
        );
        h.roundtrip(&mut app);
        let handle = lock(&heard).clone().expect("the export has a handle");

        let gone = ImportGone::default();
        let importer: ZxdgImporterV2 = portal.bind("zxdg_importer_v2", 1);
        let imported = importer.import_toplevel(handle, &portal.qh(), gone.clone());
        imported.set_parent_of(&portal.side.shells[dialog.shell].surface);
        h.roundtrip(&mut portal);

        assert!(
            !gone.load(std::sync::atomic::Ordering::Relaxed),
            "the import is live"
        );
        assert_eq!(parent_of(&h, dialog), Some(surface_of(&h, main)));
        imported.destroy();
        h.roundtrip(&mut portal);
        assert_eq!(
            parent_of(&h, dialog),
            None,
            "destroying the import unparents"
        );
    }

    #[test]
    fn a_v1_import_parents_a_window_exported_through_v2() {
        let (mut h, mut app, main, mut portal, dialog) = two_windows();
        let heard = ForeignHandle::default();
        let exporter: ZxdgExporterV2 = app.bind("zxdg_exporter_v2", 1);
        let exported = exporter.export_toplevel(
            &app.side.shells[main.shell].surface,
            &app.qh(),
            heard.clone(),
        );
        h.roundtrip(&mut app);
        let handle = lock(&heard).clone().expect("the export has a handle");

        let gone = ImportGone::default();
        let importer: ZxdgImporterV1 = portal.bind("zxdg_importer_v1", 1);
        let imported = importer.import(handle, &portal.qh(), gone.clone());
        imported.set_parent_of(&portal.side.shells[dialog.shell].surface);
        h.roundtrip(&mut portal);

        assert!(
            !gone.load(std::sync::atomic::Ordering::Relaxed),
            "the import is live"
        );
        assert_eq!(parent_of(&h, dialog), Some(surface_of(&h, main)));
        exported.destroy();
        h.roundtrip(&mut app);
        assert_eq!(parent_of(&h, dialog), None, "revoking the export unparents");
    }

    #[test]
    fn a_v2_import_parenting_a_window_to_itself_is_ignored() {
        let (mut h, _app, _main, mut portal, dialog) = two_windows();
        let heard = ForeignHandle::default();
        let exporter: ZxdgExporterV1 = portal.bind("zxdg_exporter_v1", 1);
        exporter.export(
            &portal.side.shells[dialog.shell].surface,
            &portal.qh(),
            heard.clone(),
        );
        h.roundtrip(&mut portal);
        let handle = lock(&heard).clone().expect("the export has a handle");

        let importer: ZxdgImporterV2 = portal.bind("zxdg_importer_v2", 1);
        let imported = importer.import_toplevel(handle, &portal.qh(), ImportGone::default());
        imported.set_parent_of(&portal.side.shells[dialog.shell].surface);
        h.roundtrip(&mut portal);

        assert_eq!(parent_of(&h, dialog), None);
    }

    #[test]
    fn an_unknown_handle_imports_as_destroyed() {
        let (mut h, _app, _main, mut portal, _dialog) = two_windows();
        let gone = ImportGone::default();
        let importer: ZxdgImporterV2 = portal.bind("zxdg_importer_v2", 1);
        let _imported = importer.import_toplevel("0".repeat(32), &portal.qh(), gone.clone());
        h.roundtrip(&mut portal);
        assert!(gone.load(std::sync::atomic::Ordering::Relaxed));
    }

    use crate::harness::input_client::{
        reprise_input_v1::RepriseInputV1, reprise_x11_export_v1::RepriseX11ExportV1,
    };
    use crate::window::Handle;

    /// The portal's answer to export_x11_window for `xid` and `pid`, and the export.
    fn export_x11(
        h: &mut Harness,
        portal: &mut TestClient,
        xid: u32,
        pid: u32,
    ) -> (String, RepriseX11ExportV1) {
        let heard = ForeignHandle::default();
        let input: RepriseInputV1 = portal.bind("reprise_input_v1", 14);
        let export = input.export_x11_window(xid, pid, &portal.qh(), heard.clone());
        h.roundtrip(portal);
        let handle = lock(&heard).clone().expect("an answer at once");
        (handle, export)
    }

    fn import(h: &mut Harness, portal: &mut TestClient, handle: String, child: Toplevel) {
        let importer: ZxdgImporterV2 = portal.bind("zxdg_importer_v2", 1);
        let imported = importer.import_toplevel(handle, &portal.qh(), ImportGone::default());
        imported.set_parent_of(&portal.side.shells[child.shell].surface);
        h.roundtrip(portal);
    }

    #[test]
    fn an_x11_window_exported_for_its_own_process_owns_the_import_until_the_export_goes() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let main = h.map_x11(&x, "test.app", 400, 300);
        let xid = h
            .state
            .win(main)
            .and_then(|w| w.x11())
            .expect("X11")
            .window_id();
        let mut portal = h.connect_portal();
        let dialog = h.map_toplevel(&mut portal, "test.portal", 200, 150);

        let (handle, export) = export_x11(&mut h, &mut portal, xid, std::process::id());
        assert_eq!(handle.len(), 32, "a handle for the X client's own process");
        import(&mut h, &mut portal, handle, dialog);
        assert_eq!(h.state.owner(dialog.id), Some(main));

        export.destroy();
        h.roundtrip(&mut portal);
        assert_eq!(
            h.state.owner(dialog.id),
            None,
            "revoking the export unparents"
        );
    }

    #[test]
    fn an_x11_window_is_not_exported_for_another_process() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let main = h.map_x11(&x, "test.app", 400, 300);
        let xid = h
            .state
            .win(main)
            .and_then(|w| w.x11())
            .expect("X11")
            .window_id();
        let mut portal = h.connect_portal();
        let (handle, _export) = export_x11(&mut h, &mut portal, xid, std::process::id() + 1);
        assert_eq!(handle, "");
        let (handle, _export) = export_x11(&mut h, &mut portal, xid + 1, std::process::id());
        assert_eq!(handle, "", "nor an X window Reprise has no window for");
    }

    #[test]
    fn destroying_the_x11_window_unparents_its_import() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let main = h.map_x11(&x, "test.app", 400, 300);
        let xid = h
            .state
            .win(main)
            .and_then(|w| w.x11())
            .expect("X11")
            .window_id();
        let mut portal = h.connect_portal();
        let dialog = h.map_toplevel(&mut portal, "test.portal", 200, 150);
        let (handle, _export) = export_x11(&mut h, &mut portal, xid, std::process::id());
        import(&mut h, &mut portal, handle, dialog);
        assert_eq!(
            h.state.win(dialog.id).and_then(|w| w.parent_handle()),
            Some(Handle::X11(xid))
        );

        use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
        x.conn().destroy_window(xid).expect("destroy_window");
        x.conn().flush().expect("X flush");
        h.until("the import loses its parent", |s| {
            s.win(dialog.id)
                .is_some_and(|w| w.parent_handle().is_none())
        });
    }

    #[test]
    fn an_xdg_parent_set_since_does_not_bring_back_a_revoked_x11_parent() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let main = h.map_x11(&x, "test.app", 400, 300);
        let xid = h
            .state
            .win(main)
            .and_then(|w| w.x11())
            .expect("X11")
            .window_id();
        let mut portal = h.connect_portal();
        let other = h.map_toplevel(&mut portal, "test.portal", 300, 200);
        let dialog = h.map_toplevel(&mut portal, "test.portal", 200, 150);
        let (handle, export) = export_x11(&mut h, &mut portal, xid, std::process::id());
        import(&mut h, &mut portal, handle, dialog);
        assert_eq!(h.state.owner(dialog.id), Some(main));

        let toplevel = portal.side.shells[dialog.shell].toplevel.clone();
        toplevel.set_parent(Some(&portal.side.shells[other.shell].toplevel));
        h.roundtrip(&mut portal);
        export.destroy();
        h.roundtrip(&mut portal);
        toplevel.set_parent(None);
        h.roundtrip(&mut portal);
        assert_eq!(
            h.state.win(dialog.id).and_then(|w| w.parent_handle()),
            None,
            "no parent once the client unsets its own"
        );
    }

    #[test]
    fn xwayland_going_away_revokes_its_exports() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let Some(x) = h.connect_x11() else {
            return;
        };
        let main = h.map_x11(&x, "test.app", 400, 300);
        let xid = h
            .state
            .win(main)
            .and_then(|w| w.x11())
            .expect("X11")
            .window_id();
        let mut portal = h.connect_portal();
        let dialog = h.map_toplevel(&mut portal, "test.portal", 200, 150);
        let (handle, _export) = export_x11(&mut h, &mut portal, xid, std::process::id());
        import(&mut h, &mut portal, handle, dialog);

        drop(x);
        h.until("the X11 window goes with Xwayland", |s| {
            s.win(main).is_none()
        });
        assert_eq!(
            h.state.win(dialog.id).and_then(|w| w.parent_handle()),
            None,
            "the import loses its X11 parent"
        );
        assert!(
            (h.state.foreign.exported.values()).all(|e| !matches!(e.target, Target::X11(_))),
            "no X11 handle outlives Xwayland"
        );
    }
}
