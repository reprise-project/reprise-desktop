use crate::access::{self, Tree, accesskit};
use crate::controls::form::Item;
use crate::controls::pagelist::{self, Pick};
use crate::controls::{navrow, searchfield, tabstrip};
use crate::text::TextRenderer;
use accesskit::{NodeId, Role};

use super::{Nav, PropSheet};

impl PropSheet {
    /// The sheet's `access` part: the open page as a panel named by its tab or item, or its label
    /// when filtered out, its controls under a scroll view while the page scrolls, then the tabs,
    /// or the nav row or search field and page list, then the sheet's buttons. While the list
    /// rests on a link the page is named after the link and holds only the line saying Enter
    /// starts it. Returns the panel and the focus.
    pub fn access(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> (NodeId, Option<NodeId>) {
        let l = self.layout(text, px);
        let open = self.tabs.open;
        let role = match (&self.nav, &l.list) {
            (Nav::List(_), Some(_)) => Role::Group,
            _ => Role::TabPanel,
        };
        // A reader hit-tests children last to first, so the tabs and nav row, pushed after the
        // page, win a point over a control scrolled out of view under them; they read after it.
        // Keyed by the page, so a switch replaces the panel whole.
        let panel = tree.push(parent, ("page", open), access::node(role, l.page));
        let cleared = self.resting_link().is_some();
        let view = (self.scrolls() && !cleared).then(|| {
            let lay = self.page_view(l.page);
            self.scroll
                .access(&self.view_frame(), &lay, tree, panel, "scroll")
        });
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
        let (page, nav) = match (&self.nav, &l.list) {
            (Nav::List(list), Some(lay)) => {
                let nodes = pagelist::access(list, &self.tabs, lay, tree, parent, "pages");
                let nav = match list.current(open) {
                    Pick::Page(k) => nodes.pages.get(k),
                    Pick::Link(k) => nodes.links.get(k),
                };
                (
                    nodes.pages.get(open).copied().flatten(),
                    nav.copied().flatten(),
                )
            }
            _ => {
                let tabs = tabstrip::access(&self.tabs, &l.tabs, tree, parent, "tabs");
                let tab = tabs.get(open).copied();
                (tab, tab)
            }
        };
        let resting = match &self.nav {
            Nav::List(list) => self.resting_link().and_then(|k| list.links.get(k)),
            Nav::Tabs => None,
        };
        if let Some(n) = tree.get_mut(panel) {
            match (resting, page) {
                (Some(link), _) => n.set_label(link.name.as_str()),
                (None, Some(t)) => n.push_labelled_by(t),
                (None, None) => {
                    if let Some(label) = self.tabs.labels.get(open) {
                        n.set_label(label.as_str());
                    }
                }
            }
        }
        if cleared {
            let (r, lines) = self.link_hint(text.dialog(self.font), l.title, 1, px);
            let hint = access::static_text(r, &lines.join(" "), true);
            tree.push(panel, "link_hint", hint);
        }
        let keep = |it: &Item| !cleared || super::kept_cleared(it);
        // OK, Cancel and Apply sit below the page, so they hang under the sheet, not its panel.
        let focus =
            (self.open()).access_only(tree, parent, Some(view.unwrap_or(panel)), text, px, &keep);
        let nav = nav.filter(|_| self.tabs.focused);
        let field = field.filter(|_| self.search_focused);
        (panel, address.or(field).or(nav).or(focus))
    }

    /// [`Tree::unnamed`] on each page in turn, each entry led by its page's label: a test's check
    /// that every control a sheet shows has a name. It turns pages without their switch hooks.
    pub fn unnamed(&mut self, text: &TextRenderer, px: u32) -> Vec<String> {
        let open = self.tabs.open;
        let mut found = Vec::new();
        for i in 0..self.tabs.labels.len() {
            self.tabs.open = i;
            let mut tree = Tree::window("", self.size);
            self.access(&mut tree, access::ROOT, text, px);
            let page = &self.tabs.labels[i];
            found.extend(tree.unnamed().into_iter().map(|n| format!("{page}: {n}")));
        }
        self.tabs.open = open;
        found
    }
}
