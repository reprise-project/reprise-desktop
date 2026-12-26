//! `reprise_tabs_v1`: a client asks for one of its toplevels to join another's caption tab group.
//! The join waits in `Window::tab_leader` for `tab_on_map`.

use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel;
use smithay::reexports::wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource,
    backend::{ClientId, GlobalId},
};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use crate::compositor::State;

use proto::reprise_tabs_v1::{self, RepriseTabsV1};

crate::protocol::server_protocol!(
    "protocols/reprise-tabs-v1.xml",
    wayland_protocols::xdg::shell::server
);

const VERSION: u32 = 1;

pub fn advertise(dh: &DisplayHandle) -> GlobalId {
    dh.create_global::<State, RepriseTabsV1, _>(VERSION, TabsGlobal)
}

/// Off, joins are ignored, so the global goes and a client keeps its tabs to itself.
pub fn follow_config(state: &mut State) {
    if state.config.window_tabs {
        state.tabs_global.get_or_insert_with(|| advertise(&state.dh));
    } else if let Some(g) = state.tabs_global.take() {
        crate::backend::retire_global(state, g);
    }
}

pub struct TabsGlobal;

pub struct TabsData;

impl GlobalDispatch2<RepriseTabsV1, State> for TabsGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<RepriseTabsV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, TabsData);
    }
}

impl Dispatch2<RepriseTabsV1, State> for TabsData {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _resource: &RepriseTabsV1,
        request: reprise_tabs_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            reprise_tabs_v1::Request::Destroy => {}
            reprise_tabs_v1::Request::Join { toplevel, leader } => {
                let (Some(w), Some(l)) =
                    (state.window_of_toplevel(&toplevel), state.window_of_toplevel(&leader))
                else {
                    return;
                };
                if !joinable(client.id(), owner(&toplevel), owner(&leader), w, l) {
                    log::warn!("reprise_tabs_v1.join: {w:?} cannot join {l:?}");
                    return;
                }
                state.join_leader(w, l);
            }
        }
    }
}

fn owner(t: &XdgToplevel) -> Option<ClientId> {
    t.client().map(|c| c.id())
}

/// Both must be the asking client's own, and two windows.
fn joinable<C: PartialEq, W: PartialEq>(
    asker: C,
    w_owner: Option<C>,
    l_owner: Option<C>,
    w: W,
    l: W,
) -> bool {
    w != l && w_owner.as_ref() == Some(&asker) && l_owner.as_ref() == Some(&asker)
}

#[cfg(test)]
mod tests {
    use super::{follow_config, joinable};

    #[test]
    fn the_global_is_there_only_while_window_tabs_are_on() {
        let mut h = crate::harness::Harness::new();
        for on in [false, true, false] {
            h.state.config.window_tabs = on;
            follow_config(&mut h.state);
            assert_eq!(h.state.tabs_global.is_some(), on);
        }
    }

    #[test]
    fn only_two_windows_of_the_asking_client_join() {
        assert!(joinable(1, Some(1), Some(1), 10, 11));
        assert!(!joinable(1, Some(1), Some(1), 10, 10), "a window joins no group of its own");
        assert!(!joinable(1, Some(2), Some(1), 10, 11), "the toplevel is another client's");
        assert!(!joinable(1, Some(1), Some(2), 10, 11), "the leader is another client's");
        assert!(!joinable(1, None, Some(1), 10, 11), "the toplevel is gone");
    }
}
