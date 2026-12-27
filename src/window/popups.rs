use smithay::{
    desktop::{PopupKind, PopupManager, find_popup_root_surface, get_popup_toplevel_coords},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle},
    wayland::shell::xdg::PopupSurface,
};

use reprisescene::{NodeId, TreeId};

use crate::compositor::State;
use crate::raster::Rect;

use super::WindowId;

/// The popups of `root` as they stack, a menu before the one that it opened: the library lists the
/// topmost first.
pub(crate) fn bottom_up(root: &WlSurface) -> Vec<(PopupKind, Point<i32, Logical>)> {
    let mut open: Vec<_> = PopupManager::popups_for_surface(root).collect();
    open.reverse();
    open
}

impl State {
    pub(super) fn scene_surface_origin(&self, w: WindowId) -> (i32, i32) {
        self.win(w).and_then(|x| self.scene.coords(x.surface)).map_or((0, 0), |(p, _)| (p.x, p.y))
    }

    pub fn sync_popups(&mut self, w: WindowId) {
        let Some(win) = self.win(w) else {
            return;
        };
        let content = win.content;
        let open = bottom_up(win.wl_surface());
        let mut kept = Vec::new();
        let mut old = win.popups.clone();
        for (popup, offset) in open {
            let surface = popup.wl_surface().clone();
            let node = match old.iter().position(|(s, _)| *s == surface) {
                Some(i) => old.swap_remove(i).1,
                None => self.scene.surface_create(content, surface.clone()),
            };
            // Popup offsets are from the window geometry origin, the content tree's.
            let at = offset - popup.geometry().loc;
            self.scene.set_position(node, at.x, at.y);
            self.scene.raise_to_top(node);
            kept.push((surface, node));
        }
        for (_, node) in old {
            self.scene.destroy(node);
        }
        if let Some(win) = self.win_mut(w) {
            win.popups = kept;
        }
        crate::peek::hoist(self);
    }

    /// The focused window's layer, and the menus and tooltips there that another window of its
    /// family may cover.
    pub(crate) fn family_menus(&self) -> Option<(TreeId, Vec<NodeId>)> {
        let focused = self.focused?;
        let layer = self.scene.parent(self.win(focused)?.tree)?;
        let menus = (self.windows.iter())
            .filter(|x| !x.popups.is_empty() && self.home(x.id) == self.home(focused))
            .filter(|x| self.owner(x.id).is_some() || !self.owned_by(x.id).is_empty())
            .flat_map(|x| x.popups.iter().map(|&(_, node)| node.into()));
        Some((layer, menus.collect()))
    }

    /// Whether the menus [`crate::peek::hoist`] lifted draw above `w`.
    pub(crate) fn menus_cover(&self, w: WindowId) -> bool {
        !self.peek.active() && self.focused.is_some_and(|f| self.home(f) == self.home(w))
    }

    pub fn window_for_popup(&self, surface: &WlSurface) -> Option<WindowId> {
        let kind = self.popups.find_popup(surface)?;
        let root = find_popup_root_surface(&kind).ok()?;
        self.window_for_surface(&root)
    }

    /// The window whose own surface `surface` is, or a popup of it.
    pub fn window_for_surface_or_popup(&self, surface: &WlSurface) -> Option<WindowId> {
        self.window_for_surface(surface).or_else(|| self.window_for_popup(surface))
    }

    /// A window's popups stay inside the area of the output under their anchor point (the taskbar
    /// stacks above them), a panel's inside its output.
    pub fn unconstrain_popup(&self, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        let parent = get_popup_toplevel_coords(&kind);
        let anchor = popup.with_pending_state(|s| s.positioner.get_anchor_point()) + parent;
        let bounds =
            find_popup_root_surface(&kind).ok().and_then(|root| self.popup_bounds(&root, anchor));
        popup.with_pending_state(|s| {
            s.geometry = match bounds {
                Some((area, (ox, oy))) => {
                    let target = Rectangle::new(
                        (area.x - ox - parent.x, area.y - oy - parent.y).into(),
                        (area.width, area.height).into(),
                    );
                    s.positioner.get_unconstrained_geometry(target)
                }
                None => s.positioner.get_geometry(),
            };
        });
    }

    /// The layout rect a popup under `root` anchored at `anchor` (from the root's origin) stays
    /// inside, and the layout point its offsets are from.
    fn popup_bounds(
        &self,
        root: &WlSurface,
        anchor: Point<i32, Logical>,
    ) -> Option<(Rect, (i32, i32))> {
        if let Some(w) = self.window_for_surface(root) {
            let origin = self.win(w)?.client_origin();
            let at = (origin.0 + anchor.x, origin.1 + anchor.y);
            let area = Some(self.anchor_area(w, at).unwrap_or_else(|| self.fit_target(w)))
                .filter(|r| r.width > 0 && r.height > 0)
                .unwrap_or_else(|| self.output_box_for_window(w));
            return Some((area, origin));
        }
        self.layer_popup_bounds(root)
    }

    /// The usable area of the output under layout point `at`, for a popup of normal window `w`
    /// anchored there; a fullscreen window's popups keep to the output it fills.
    fn anchor_area(&self, w: WindowId, at: (i32, i32)) -> Option<Rect> {
        if self.win(w)?.fullscreen || crate::console::remote_side(self) {
            return None;
        }
        let out = self
            .output_at(f64::from(at.0), f64::from(at.1))
            .filter(|o| self.layout_box(Some(o)).contains(at.0, at.1))?;
        Some(self.usable_area(Some(&out))).filter(|r| r.width > 0 && r.height > 0)
    }
}
