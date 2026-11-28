use crate::access::{self, Tree, accesskit};
use crate::controls::pagelist::{self, Pick};
use crate::controls::{navrow, searchfield, tabstrip};
use crate::text::TextRenderer;
use accesskit::{NodeId, Role};

use super::{Nav, PropSheet};

impl PropSheet {
    /// The sheet's `access` part: tabs, or the nav row or search field and page list, then the open page as a
    /// panel named by its tab or item, or its label when filtered out, its controls under a
    /// scroll view while the page scrolls, then the sheet's buttons. Returns the panel and the
    /// focus.
    pub fn access(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> (NodeId, Option<NodeId>) {
        let l = self.layout(text, px);
        let open = self.tabs.open;
        let row = l.row.map(|lay| {
            let (field, cm) = (self.address_field(), self.open().controls());
            navrow::access(&self.row, &lay, field, text, px, &cm, tree, parent)
        });
        let field = l.search.map(|f| {
            let font = text.dialog(self.font);
            searchfield::access(&self.row.search, f, font, px, tree, parent, "search")
        });
        let field = field.or(row.map(|r| r.search));
        let address = row.map(|r| r.address).filter(|_| self.editing_address());
        let (page, nav, role) = match (&self.nav, &l.list) {
            (Nav::List(list), Some(lay)) => {
                let nodes = pagelist::access(list, &self.tabs, lay, tree, parent, "pages");
                let nav = match list.current(open) {
                    Pick::Page(k) => nodes.pages.get(k),
                    Pick::Link(k) => nodes.links.get(k),
                };
                (
                    nodes.pages.get(open).copied().flatten(),
                    nav.copied().flatten(),
                    Role::Group,
                )
            }
            _ => {
                let tabs = tabstrip::access(&self.tabs, &l.tabs, tree, parent, "tabs");
                let tab = tabs.get(open).copied();
                (tab, tab, Role::TabPanel)
            }
        };
        let mut panel = access::node(role, l.page);
        match page {
            Some(t) => panel.push_labelled_by(t),
            None => {
                if let Some(label) = self.tabs.labels.get(open) {
                    panel.set_label(label.as_str());
                }
            }
        }
        // Keyed by the page, so a switch replaces the panel whole.
        let panel = tree.push(parent, ("page", open), panel);
        let view = self.scrolls().then(|| {
            let lay = self.page_view(l.page);
            self.scroll
                .access(&self.view_frame(), &lay, tree, panel, "scroll")
        });
        // OK, Cancel and Apply sit below the page, so they hang under the sheet, not its panel.
        let focus = (self.open()).access_in(tree, parent, Some(view.unwrap_or(panel)), text, px);
        let nav = nav.filter(|_| self.tabs.focused);
        let field = field.filter(|_| self.search_focused);
        (panel, address.or(field).or(nav).or(focus))
    }
}
