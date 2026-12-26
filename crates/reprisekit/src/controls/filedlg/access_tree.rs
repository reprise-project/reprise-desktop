use super::{FileDlg, Focus, cancel_label};
use crate::access::{self, Tree, accesskit};
use crate::classic::widgets;
use crate::controls::combo;
use crate::controls::droplist;
use crate::controls::menu::access_menu;
use crate::controls::placesbar;
use crate::controls::shellview;
use crate::controls::toolbar;
use crate::raster::Rect;
use crate::text::TextRenderer;
use accesskit::NodeId;

impl FileDlg {
    pub fn access(&self, tree: &mut Tree, r: Rect, text: &TextRenderer, px: u32) {
        let root = access::ROOT;
        let lay = self.layout(text, px, r, &self.drawn.controls.get());
        let labels = self.labels();
        let label = |tree: &mut Tree, key: &str, rect: Rect, s: &str| {
            tree.push(root, key, access::label(rect, s, true))
        };
        let labelled = |tree: &mut Tree, id: NodeId, by: NodeId| {
            if let Some(n) = tree.get_mut(id) {
                n.push_labelled_by(by);
            }
        };
        let (mut lookin, mut places, mut toolbar_node) = (root, root, root);
        let mut chrome = None;
        match &lay.chrome {
            Some(ch) => chrome = self.chrome_access(ch, text, px, tree, root),
            None => {
                let l = label(tree, "lookin label", lay.lookin_label, &labels.lookin);
                lookin =
                    combo::access(&self.lookin, &lay.lookin, text, px, tree, root, "lookin", None);
                labelled(tree, Tree::id_of(root, "lookin"), l);
                toolbar_node = toolbar::access(
                    &self.toolbar,
                    lay.toolbar,
                    &lay.toolbar_rects,
                    &[],
                    tree,
                    root,
                    "toolbar",
                );
                if !lay.places.is_empty() {
                    places = placesbar::access(
                        &self.places,
                        lay.places,
                        &self.drawn.controls.get(),
                        tree,
                        root,
                        "places",
                    );
                }
            }
        }
        let folder = (self.crumbs.iter()).rfind(|c| Some(c.id) == self.folder());
        // Before the first listing names the folder.
        let unlisted = tr!("filedlg-items");
        let name = folder.map_or(unlisted.as_str(), |c| c.label.as_str());
        let shell = shellview::access(&self.shell, &lay.shell, text, px, tree, root, "shell", name);
        let l = label(tree, "filename label", lay.filename_label, &labels.filename);
        let filename = widgets::access_edit(
            &self.filename,
            self.name_first(),
            false,
            lay.filename,
            true,
            text,
            px,
            tree,
            root,
            "filename",
        );
        labelled(tree, filename, l);
        let complete = self.completion_layout(&lay);
        droplist::access(&self.complete.list, &complete, tree, filename);
        let accept =
            tree.push(root, "accept", access::button(lay.accept, &labels.accept, true, true));
        let filetype = self.has_types().then(|| {
            let l = label(tree, "filetype label", lay.filetype_label, &labels.filetype);

            let filetype = combo::access(
                &self.filetype,
                &lay.filetype,
                text,
                px,
                tree,
                root,
                "filetype",
                None,
            );
            labelled(tree, Tree::id_of(root, "filetype"), l);
            filetype
        });
        let cancel =
            tree.push(root, "cancel", access::button(lay.cancel, &cancel_label(), true, false));
        let extra = self
            .extra
            .as_ref()
            .and_then(|(f, _)| f.placed_at(self.extra_origin(r)).access(tree, root, text, px));
        if let Some(menu) = self.menu_access(tree, r, text, px) {
            return tree.set_focus(menu);
        }
        tree.set_focus(match self.focus {
            Focus::FileName => filename,
            Focus::FileType => filetype.unwrap_or(filename),
            Focus::Extra => extra.or(filetype).unwrap_or(filename),
            Focus::Accept => accept,
            Focus::Cancel => cancel,
            Focus::Places => places,
            Focus::Shell => shell,
            Focus::LookIn => lookin,
            Focus::ToolBar => match self.toolbar_stop().and_then(|i| self.toolbar.items.get(i)) {
                Some(toolbar::Item::Button { id, .. } | toolbar::Item::DropButton { id, .. }) => {
                    Tree::id_of(toolbar_node, *id)
                }
                _ => toolbar_node,
            },
            Focus::Address | Focus::Search | Focus::Commands | Focus::NavPane => {
                chrome.unwrap_or(shell)
            }
        });
    }

    /// The open menu's node, or that of its lit row.
    fn menu_access(
        &self,
        tree: &mut Tree,
        r: Rect,
        text: &TextRenderer,
        px: u32,
    ) -> Option<NodeId> {
        let sub = self.context.as_ref()?.sub;
        let (mut up, mut focus) = (access::ROOT, None);
        let levels = self.context_levels(text, px, r, self.drawn.controls.get().text);
        for (depth, l) in levels.iter().enumerate() {
            let open = sub.filter(|_| depth == 0);
            let key = ("menu", depth);
            let (menu, rows, hot) =
                access_menu(tree, up, key, &l.items, &l.layout, l.rect, l.hot, open);
            focus = Some(hot.unwrap_or(menu));
            up = open.and_then(|i| rows.get(i).copied()).unwrap_or(up);
        }
        focus
    }
}
