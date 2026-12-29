//! AccessKit trees: a control's `access` part adds nodes for its rect to a [`Tree`]; the host
//! publishes one tree per surface through [`Published`], which sends only what changed.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub use accesskit;
use accesskit::{
    Action, ActionData, Node, NodeId, Role, TextDirection, TextPosition, TextSelection, TreeId,
    TreeInfo,
};

use crate::raster::Rect;
use crate::text::TextRenderer;
use unicode_segmentation::UnicodeSegmentation;

pub const ROOT: NodeId = NodeId(1);

#[derive(Clone, Debug)]
pub struct Tree {
    nodes: Vec<(NodeId, Node)>,
    index: HashMap<NodeId, usize>,
    /// Nodes pushed disabled or under a disabled one.
    greyed: HashSet<NodeId>,
    opening: HashSet<NodeId>,
    /// Where each text run starts in its field's value, bytes.
    starts: HashMap<NodeId, usize>,
    focus: NodeId,
}

impl Tree {
    pub fn new(root: Node) -> Tree {
        Tree {
            nodes: vec![(ROOT, root)],
            index: HashMap::from([(ROOT, 0)]),
            greyed: HashSet::new(),
            opening: HashSet::new(),
            starts: HashMap::new(),
            focus: ROOT,
        }
    }

    pub fn window(title: &str, size: (i32, i32)) -> Tree {
        let mut root = node(Role::Window, Rect::new(0, 0, size.0, size.1));
        root.set_label(title);
        Tree::new(root)
    }

    pub fn id_of(parent: NodeId, key: impl Hash) -> NodeId {
        let mut h = DefaultHasher::new();
        parent.0.hash(&mut h);
        key.hash(&mut h);
        NodeId(h.finish())
    }

    /// A repeated key gets an id of its own. A row's key tells its item: a reader is silent when
    /// another one takes the focused node over. Panics if `parent` is not in the tree.
    pub fn push(&mut self, parent: NodeId, key: impl Hash, mut node: Node) -> NodeId {
        let greyed = node.is_disabled() || self.greyed.contains(&parent);
        if !greyed && node.bounds().is_some() {
            pickable(&mut node);
        }
        let mut id = Tree::id_of(parent, key);
        while id == ROOT || self.index.contains_key(&id) {
            id = Tree::id_of(id, 0u8);
        }
        if greyed {
            self.greyed.insert(id);
        }
        let p = self.index[&parent];
        self.nodes[p].1.push_child(id);
        self.index.insert(id, self.nodes.len());
        self.nodes.push((id, node));
        id
    }

    /// Row `id` opens its thing on a click, which the arrows do not: a reader's Focus is no click.
    pub fn opens(&mut self, id: NodeId) {
        self.opening.insert(id);
    }

    /// The nodes held, the root included: where [`Tree::clip`] starts for those pushed next.
    pub fn pushed(&self) -> usize {
        self.nodes.len()
    }

    /// Cut the bounds of the nodes pushed from `from` on to `r` where they cross it. A node wholly
    /// outside keeps its bounds, by which a scroll view around it reveals it; so do a group box,
    /// which holds the controls in it, and an open combo's drop list ([`drops`]), which shows over
    /// the view.
    pub fn clip(&mut self, from: usize, r: Rect) {
        let r = bounds(r);
        // A node's children are pushed after it.
        let mut over = HashSet::new();
        for (id, n) in self.nodes.iter().skip(from) {
            let under = over.contains(id);
            for c in n.children() {
                if under || drops(n, &self.nodes[self.index[c]].1) {
                    over.insert(*c);
                }
            }
        }
        for (id, n) in self.nodes.iter_mut().skip(from) {
            if over.contains(id) || n.role() == Role::Group {
                continue;
            }
            let Some(b) = n.bounds() else { continue };
            let v = b.intersect(r);
            if v.width() > 0.0 && v.height() > 0.0 && v != b {
                n.set_bounds(v);
            }
        }
    }

    /// Makes the window an alert: a reader says its title and all of `question` as it opens, where
    /// it would leave out a loose text of one or two words.
    pub fn ask(&mut self, question: String) {
        self.nodes[0].1.set_role(Role::AlertDialog);
        self.nodes[0].1.set_description(question);
    }

    /// Adds what a window that asks says, with a word that it waits, as a text that a reader speaks
    /// wherever the focus is.
    fn ask_aloud(&mut self) {
        let root = &self.nodes[0].1;
        let Some(question) = root.description() else { return };
        let said = [root.label().unwrap_or_default(), question, &tr!("asks-elsewhere")].join("\n");
        let mut n = Node::new(Role::Label);
        n.set_value(said);
        n.set_live(accesskit::Live::Polite);
        self.push(ROOT, "aloud", n);
    }

    /// The texts pushed from `from` on that no control says, a line for each row they stand in. A
    /// reader that comes to a page leaves out those of one or two words.
    pub fn loose_texts(&self, from: usize) -> String {
        let nodes = &self.nodes[from..];
        let said = |id: NodeId, text: &str| {
            nodes.iter().any(|(_, n)| {
                n.labelled_by().contains(&id)
                    || is_control(n) && [n.label(), n.description()].contains(&Some(text))
            })
        };
        let mut out = String::new();
        let mut row: Option<accesskit::Rect> = None;
        for (id, n) in nodes {
            let text = n.value().filter(|t| n.role() == Role::Label && !t.is_empty());
            // A live text is announced by itself, when it comes and at each change.
            let Some(text) = text.filter(|t| n.live().is_none() && !said(*id, t)) else { continue };
            let b = n.bounds().unwrap_or_default();
            if let Some(r) = row.replace(b) {
                out.push(if b.y0 < r.y1 && r.y0 < b.y1 { ' ' } else { '\n' });
            }
            out.push_str(text);
        }
        out
    }

    pub fn set_focus(&mut self, id: NodeId) {
        self.focus = id;
    }

    pub fn focus(&self) -> NodeId {
        self.focus
    }

    /// Where the focused node lies in the space the root is placed in, for the magnifier: a row's
    /// part in its list, or the list's bounds when the row is wholly out of it. None without
    /// bounds, or when it hangs nowhere under the root.
    pub fn focus_bounds(&self) -> Option<accesskit::Rect> {
        fn down(
            t: &Tree,
            id: NodeId,
            want: NodeId,
            at: accesskit::Affine,
            list: Option<accesskit::Rect>,
        ) -> Option<accesskit::Rect> {
            let n = t.get(id)?;
            let at = n.transform().map_or(at, |a| at * *a);
            let b = n.bounds().map(|b| at.transform_rect_bbox(b));
            if id == want {
                return match (b, list) {
                    (Some(b), Some(f)) => Some(in_view(b, f)),
                    _ => b,
                };
            }
            let list = if is_list(n) { b } else { list };
            n.children().iter().find_map(|&c| down(t, c, want, at, list))
        }
        down(self, ROOT, self.focus, accesskit::Affine::IDENTITY, None)
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.index.get(&id).map(|&i| &self.nodes[i].1)
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.index.get(&id).map(|&i| &mut self.nodes[i].1)
    }

    pub fn nodes(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes.iter().map(|(id, n)| (*id, n))
    }

    /// The first node of `role` whose own text reads `name`: a Label's value, any other node's
    /// label.
    pub fn find(&self, role: Role, name: &str) -> Option<NodeId> {
        fn own(n: &Node) -> Option<&str> {
            match n.role() {
                Role::Label => n.value(),
                _ => n.label(),
            }
        }
        self.nodes().find(|(_, n)| n.role() == role && own(n) == Some(name)).map(|(id, _)| id)
    }

    /// The innermost group box under `parent` whose bounds hold `r`, else `parent`: where a host
    /// hangs a control it draws over a form, so the control sits in its group.
    pub fn group_holding(&self, parent: NodeId, r: Rect) -> NodeId {
        let want = bounds(r);
        let holds = |b: accesskit::Rect| {
            b.x0 <= want.x0 && b.y0 <= want.y0 && want.x1 <= b.x1 && want.y1 <= b.y1
        };
        let mut found = parent;
        let mut stack = vec![parent];
        while let Some(id) = stack.pop() {
            let Some(n) = self.get(id) else { continue };
            if id != parent && n.role() == Role::Group && !n.bounds().is_some_and(holds) {
                continue;
            }
            if id != parent && n.role() == Role::Group {
                found = id;
            }
            stack.extend(n.children());
        }
        found
    }

    /// The name AT-SPI reads for `n`: a Label's value, any other node's label, else the text of
    /// the nodes labelling it.
    pub fn name_of(&self, n: &Node) -> Option<String> {
        if n.role() == Role::Label {
            return n.value().filter(|v| !v.is_empty()).map(str::to_owned);
        }
        if let Some(l) = n.label().filter(|l| !l.is_empty()) {
            return Some(l.to_owned());
        }
        let said: Vec<&str> = (n.labelled_by().iter())
            .filter_map(|id| self.get(*id))
            .filter_map(|m| match m.role() {
                Role::Label => m.value(),
                _ => m.label(),
            })
            .filter(|s| !s.is_empty())
            .collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// What a reader cannot name, tell from its sibling or press, each with where it lies. A page's
    /// test asserts it empty.
    pub fn unnamed(&self) -> Vec<String> {
        let at = |n: &Node| {
            let b = n.bounds().unwrap_or_default();
            format!("{:?} at {},{} {}x{}", n.role(), b.x0, b.y0, b.width(), b.height())
        };
        let mut found: Vec<String> = (self.nodes())
            .filter(|(_, n)| {
                // AT-SPI reads a Label's value, never its label.
                let shown = n.role() == Role::Heading
                    || n.role() == Role::Label && n.label().is_some_and(|l| !l.is_empty());
                let marked = |name: String| crate::text::split_mnemonic(&name).1.is_some();
                (is_control(n) || shown) && self.name_of(n).is_none_or(marked)
            })
            .map(|(_, n)| at(n))
            .collect();
        let pressed =
            |n: &Node| matches!(n.role(), Role::Button | Role::DefaultButton | Role::Link);
        found.extend(
            (self.nodes())
                .filter(|(_, n)| {
                    pressed(n) && !n.is_disabled() && !n.supports_action(Action::Click)
                })
                .map(|(_, n)| format!("{} cannot be pressed", at(n))),
        );
        for (_, parent) in self.nodes() {
            let mut seen: HashMap<String, &Node> = HashMap::new();
            let by_control = |n: &Node| {
                (n.labelled_by().iter())
                    .any(|&l| self.get(l).is_some_and(|m| m.role() != Role::Label))
            };
            let controls = (parent.children().iter())
                .filter_map(|&c| self.get(c))
                .filter(|n| is_control(n) && !by_control(n));
            for n in controls {
                let Some(name) = self.name_of(n) else {
                    continue;
                };
                if let Some(first) = seen.insert(name.clone(), n) {
                    found.push(format!("{} and {} share \"{name}\"", at(first), at(n)));
                }
            }
        }
        found
    }
}

/// A control a reader names: a node other than a row or tab (its list or strip names those)
/// that offers Focus, or a greyed one of a control's role.
fn is_control(n: &Node) -> bool {
    let item = matches!(
        n.role(),
        Role::Tab | Role::ListItem | Role::ListBoxOption | Role::TreeItem | Role::Row | Role::Cell
    );
    let role = matches!(
        n.role(),
        Role::Button
            | Role::DefaultButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::Switch
            | Role::ComboBox
            | Role::EditableComboBox
            | Role::Slider
            | Role::SpinButton
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::PasswordInput
            | Role::ListBox
            | Role::Tree
            | Role::Grid
            | Role::Link
            | Role::ColorWell
    );
    !item && (n.supports_action(Action::Focus) || (n.is_disabled() && role))
}

type TextProp = (fn(&Node) -> Option<&str>, fn(&mut Node, String));

/// A D-Bus string cannot hold NUL, and one that does fails the whole window's tree on AT-SPI. A
/// space stands in: one byte, as NUL is, so a text run's character lengths still add up.
fn without_nul(n: &mut Node) {
    const PROPS: [TextProp; 6] = [
        (Node::label, |n, v| n.set_label(v)),
        (Node::value, |n, v| n.set_value(v)),
        (Node::description, |n, v| n.set_description(v)),
        (Node::placeholder, |n, v| n.set_placeholder(v)),
        (Node::tooltip, |n, v| n.set_tooltip(v)),
        (Node::state_description, |n, v| n.set_state_description(v)),
    ];
    for (get, set) in PROPS {
        if let Some(clean) = get(n).filter(|s| s.contains('\0')).map(|s| s.replace('\0', " ")) {
            set(n, clean);
        }
    }
}

#[derive(Debug, Default)]
pub struct Published {
    nodes: HashMap<NodeId, Node>,
    parents: HashMap<NodeId, NodeId>,
    opening: HashSet<NodeId>,
    starts: HashMap<NodeId, usize>,
    focus: Option<NodeId>,
    live: bool,
    /// The adapter was told that its window has the keyboard.
    focused: bool,
    /// It was told so once: a reader went there and said what the window asks.
    heard: bool,
    /// The window lost the keyboard, and no tree came since it is back: a hidden one sends none.
    left: bool,
    /// Set as the adapter starts over, which it does before the host reads [`Msg::Activate`].
    anew: Arc<AtomicBool>,
}

impl Published {
    /// The update that brings an adapter holding what was published last to `tree`: the new and
    /// changed nodes, and always the focus. A removed node leaves by its parent's changed children.
    pub fn update(&mut self, mut tree: Tree) -> accesskit::TreeUpdate {
        let first = !self.is_live();
        let parents: HashMap<NodeId, NodeId> = (tree.nodes.iter())
            .flat_map(|(id, n)| n.children().iter().map(|&c| (c, *id)))
            .collect();
        if !first {
            self.hush(&mut tree, &parents);
        }
        self.anew.store(false, Relaxed);
        self.live = true;
        let focus = tree.focus;
        self.focus = Some(focus);
        let mut out = Vec::new();
        let mut next = HashMap::with_capacity(tree.nodes.len());
        self.parents = parents;
        for (id, mut n) in tree.nodes {
            without_nul(&mut n);
            if first || self.nodes.get(&id) != Some(&n) {
                out.push((id, n.clone()));
            }
            next.insert(id, n);
        }
        self.nodes = next;
        self.left &= !self.focused;
        self.opening = tree.opening;
        self.starts = tree.starts;
        accesskit::TreeUpdate {
            nodes: out,
            tree: first.then(|| TreeInfo {
                root: ROOT,
                toolkit_name: Some("reprisekit".into()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    /// Holds back what a reader says though nobody asked: a row picked in a list without the
    /// keyboard, new figures in the focused row, and a page read whole for its few new lines.
    fn hush(&self, tree: &mut Tree, parents: &HashMap<NodeId, NodeId>) {
        let was: HashSet<NodeId> =
            self.focus.map(|f| path(&self.parents, f).collect()).unwrap_or_default();
        let around: HashSet<NodeId> = path(parents, tree.focus).collect();
        let role = |id: &NodeId| tree.get(*id).map(Node::role);
        let attended = |list: NodeId| {
            around.contains(&list)
                || path(parents, list).any(|up| {
                    let combo = matches!(role(&up), Some(Role::ComboBox | Role::EditableComboBox));
                    up == tree.focus || combo && around.contains(&up)
                })
        };
        let picked = |n: &Node| n.is_selected() == Some(true);
        let unasked = |(id, n): &&(NodeId, Node)| {
            matches!(n.role(), Role::ListBoxOption | Role::TreeItem)
                && picked(n)
                && !self.nodes.get(id).is_some_and(picked)
                && path(parents, *id)
                    .find(|up| matches!(role(up), Some(Role::ListBox | Role::Tree)))
                    .is_some_and(|list| !attended(list))
        };
        let rows: Vec<NodeId> = tree.nodes.iter().filter(unasked).map(|(id, _)| *id).collect();
        for id in rows {
            tree.get_mut(id).expect("a row of the tree").clear_selected();
        }
        let words = |text: &str| text.replace(|c| matches!(c, '0'..='9' | '.' | ','), "");
        let mut news: Vec<String> = Vec::new();
        for id in was.intersection(&around).filter(|_| !self.left) {
            let (Some(old), Some(n)) = (self.nodes.get(id), tree.get_mut(*id)) else { continue };
            let [had, has] = [old, &*n].map(|n| n.description().unwrap_or_default());
            let held = match n.role() {
                Role::ScrollView => true,
                // Another item can take the node over: a file list keys its rows by place.
                Role::ListBoxOption => n.label() == old.label() && words(has) == words(had),
                Role::Group if !had.is_empty() => {
                    let known: Vec<String> = had.lines().map(words).collect();
                    let new = has.lines().filter(|l| !known.contains(&words(l)));
                    news.extend(new.map(str::to_owned));
                    true
                }
                _ => false,
            };
            if let Some(d) = old.description().filter(|_| held) {
                n.set_description(d);
            }
            if let Some(l) = old.label().filter(|_| n.role() == Role::ScrollView) {
                n.set_label(l);
            }
        }
        if !news.is_empty() {
            tree.push(ROOT, "news", live_text(Rect::default(), &news.join("\n")));
        }
    }

    /// [`Published::update`] where a window that `waits` without the keyboard asks aloud, which
    /// takes a second tree: `update` to it only as the adapter, which may start over, takes it.
    pub fn update_waiting(
        &mut self,
        mut tree: Tree,
        waits: bool,
    ) -> (accesskit::TreeUpdate, Option<Tree>) {
        if !waits || self.heard {
            return (self.update(tree), None);
        }
        let first = (!self.is_live()).then(|| self.update(tree.clone()));
        tree.ask_aloud();
        match first {
            Some(first) => (first, Some(tree)),
            None => (self.update(tree), None),
        }
    }

    /// Node `id` as last published, aimed at the middle of its part inside its list ([`in_view`]).
    /// Only a root carries a transform; the nodes under it lay out in its space. None without
    /// bounds, or when it or a list around it is scrolled out.
    pub fn target(&self, id: NodeId) -> Option<Target> {
        let n = self.nodes.get(&id)?;
        if self.out_of_view(id) {
            return None;
        }
        let b = n.bounds()?;
        let list = self.list_of(id).and_then(|l| self.nodes.get(&l)?.bounds());
        // A row that opens a submenu is published as a menu; a reader's Focus hovers it as a row,
        // and one of an open drop list, where a click picks and closes.
        let role = match n.role() {
            Role::Menu if n.has_popup() == Some(accesskit::HasPopup::Menu) => Role::MenuItem,
            Role::ListBoxOption if self.dropped(id) => Role::MenuItem,
            _ if self.opening.contains(&id) => Role::Button,
            r => r,
        };
        Some(Target { role, at: self.place(list.map_or(b, |f| in_view(b, f))) })
    }

    /// What a reader's ScrollIntoView on node `id` scrolls: a row out of its list's bounds
    /// ([`Published::scrolled_out`]), counted by its row index, else its position in set (which in a
    /// tree counts among siblings), else its place among the list's rows; in a scroll view, the
    /// child holding the node. A list itself out of the list around it comes in first.
    pub fn reveal(&self, id: NodeId) -> Option<Reveal> {
        self.reveal_in(id, id)
    }

    /// [`Published::reveal`] of node `id`, counted as node `row_of` (`id`, or the row holding it)
    /// is.
    fn reveal_in(&self, id: NodeId, row_of: NodeId) -> Option<Reveal> {
        if let Some(outer) = self.list_of(id).and_then(|list| self.reveal(list)) {
            return Some(outer);
        }
        let list = self.scrolled_out(id)?;
        let bounds = self.nodes.get(&id)?.bounds()?;
        let node = self.nodes.get(&row_of)?;
        let at = self.middle(list)?;
        let reveal = |row| {
            Some(Reveal {
                at,
                row,
                node: self.placed(bounds),
                view: self.nodes.get(&list)?.role() == Role::ScrollView,
            })
        };
        if let Some(row) = node.row_index() {
            return reveal(row);
        }
        if let Some(pos) = node.position_in_set() {
            return reveal(pos);
        }
        let children = self.nodes.get(&list)?.children();
        if self.nodes.get(&list)?.role() == Role::ScrollView {
            let mut child = row_of;
            while self.parents.get(&child)? != &list {
                child = *self.parents.get(&child)?;
            }
            return reveal(children.iter().position(|&c| c == child)?);
        }
        let role = node.role();
        let mut row = 0;
        let mut stack: Vec<NodeId> = children.iter().rev().copied().collect();
        while let Some(at) = stack.pop() {
            if at == row_of {
                return reveal(row);
            }
            let Some(n) = self.nodes.get(&at) else {
                continue;
            };
            if n.role() == role {
                row += 1;
            }
            stack.extend(n.children().iter().rev());
        }
        None
    }

    /// How a host carries out `req`. A row out of view is scrolled in first: `then` asks the host
    /// to publish again and route `req` again, so one Focus or Click lands on it. A node that does
    /// not offer the action passes it to the first node it controls; Expand and Collapse act on its
    /// disclosure triangle.
    pub fn route(&self, req: Request) -> Route {
        if let Some(reveal) = self.reveal(req.node) {
            return Route::Reveal { reveal, then: req.act != Act::ScrollIntoView };
        }
        let node = match self.nodes.get(&req.node) {
            // The window and a scroll view are no control: what lies at their middle is another
            // node's.
            Some(n) if req.node == ROOT || n.role() == Role::ScrollView => return Route::None,
            Some(n) if matches!(req.act, Act::Expand | Act::Collapse) => {
                let triangle = (n.children().iter().copied())
                    .find(|c| self.nodes.get(c).map(Node::role) == Some(Role::DisclosureTriangle));
                let Some(t) = triangle.filter(|_| Act::offered(req.act, n)) else {
                    return Route::None;
                };
                // Scrolled sideways, the row shows and its triangle doesn't.
                if let Some(reveal) = self.reveal_in(t, req.node) {
                    return Route::Reveal { reveal, then: true };
                }
                Some(t)
            }
            Some(n) if !Act::offered(req.act, n) => n.controls().first().copied(),
            _ => None,
        };
        match (req.act, self.target(node.unwrap_or(req.node))) {
            (Act::ScrollIntoView, _) | (_, None) => Route::None,
            (_, Some(t)) => Route::Act(t),
        }
    }

    /// The bytes of `field`'s value that a reader's `sel` names, anchor first. None for a password
    /// field, whose runs hold bullets, and when a run is gone since.
    pub fn selected(&self, field: NodeId, sel: TextSelection) -> Option<(usize, usize)> {
        if self.nodes.get(&field)?.role() == Role::PasswordInput {
            return None;
        }
        let byte = |p: TextPosition| {
            let lengths = self.nodes.get(&p.node)?.character_lengths();
            let before: usize = lengths.iter().take(p.character_index).map(|&l| l as usize).sum();
            Some(self.starts.get(&p.node)? + before)
        };
        Some((byte(sel.anchor)?, byte(sel.focus)?))
    }

    /// Whether `id` is the window's focus: a field there takes what is typed.
    pub fn has_focus(&self, id: NodeId) -> bool {
        self.focus == Some(id)
    }

    /// The list `id` is a row of, when the row lies out of the list's bounds ([`out_of`]).
    fn scrolled_out(&self, id: NodeId) -> Option<NodeId> {
        let b = self.nodes.get(&id)?.bounds()?;
        let list = self.list_of(id)?;
        out_of(b, self.nodes.get(&list)?.bounds()?).then_some(list)
    }

    fn out_of_view(&self, id: NodeId) -> bool {
        self.scrolled_out(id).is_some() || self.list_of(id).is_some_and(|l| self.out_of_view(l))
    }

    /// Whether `id` is a row of an open combo's drop list.
    fn dropped(&self, id: NodeId) -> bool {
        let up = |id| Some((self.parents.get(&id)?, self.nodes.get(self.parents.get(&id)?)?));
        up(id).is_some_and(|(at, list)| up(*at).is_some_and(|(_, combo)| drops(combo, list)))
    }

    /// The nearest list above node `id`. An open combo's drop list ([`drops`]) shows over the
    /// lists around its combo, so it lies in none of them.
    fn list_of(&self, id: NodeId) -> Option<NodeId> {
        let mut at = id;
        loop {
            let up = *self.parents.get(&at)?;
            let parent = self.nodes.get(&up)?;
            if drops(parent, self.nodes.get(&at)?) {
                return None;
            }
            if is_list(parent) {
                return Some(up);
            }
            at = up;
        }
    }

    /// The middle of node `id`'s bounds, placed by the root's transform.
    fn middle(&self, id: NodeId) -> Option<(f64, f64)> {
        Some(self.place(self.nodes.get(&id)?.bounds()?))
    }

    /// The middle of `b`, placed by the root's transform.
    fn place(&self, b: accesskit::Rect) -> (f64, f64) {
        let centre = accesskit::Point::new((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
        let root = self.nodes.get(&ROOT).and_then(|r| r.transform().copied());
        let p = root.map_or(centre, |t| t * centre);
        (p.x, p.y)
    }

    /// `b` placed by the root's transform.
    fn placed(&self, b: accesskit::Rect) -> accesskit::Rect {
        let root = self.nodes.get(&ROOT).and_then(|r| r.transform().copied());
        root.map_or(b, |t| t.transform_rect_bbox(b))
    }

    /// Whether an update went out since the last [`Published::reset`] and since the adapter last
    /// started over: the next one is not the adapter's first tree.
    pub fn is_live(&self) -> bool {
        self.live && !self.anew.load(Relaxed)
    }

    /// A handler for this tree's adapter, posting what it is asked for as window `key`.
    pub fn handler<K: Copy, P: Fn(Msg<K>)>(&self, key: K, post: P) -> Handler<K, P> {
        let anew = self.anew.clone();
        Handler { key, post, anew }
    }

    pub fn reset(&mut self) {
        self.nodes.clear();
        self.parents.clear();
        self.live = false;
    }

    /// What to tell the adapter of its window's keyboard, None when it knows. An adapter whose
    /// first tree is focused already sends no `window:activate`, so the focus waits for that tree.
    pub fn window_focus(&mut self, on: bool) -> Option<bool> {
        let on = on && self.live;
        self.heard |= on;
        let moved = std::mem::replace(&mut self.focused, on) != on;
        self.left |= moved && !on;
        moved.then_some(on)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg<K> {
    Activate(K),
    Deactivate(K),
    Act(K, Request),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub node: NodeId,
    pub act: Act,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Click,
    Focus,
    ContextMenu,
    ScrollIntoView,
    Expand,
    Collapse,
    /// The caret or a selection in a field ([`Published::selected`]).
    Select(TextSelection),
}

impl Act {
    /// Whether `n` lists `act` among its actions; ScrollIntoView and Select are always offered.
    fn offered(act: Act, n: &Node) -> bool {
        match act {
            Act::Click => n.supports_action(Action::Click),
            Act::Focus => n.supports_action(Action::Focus),
            Act::ContextMenu => n.supports_action(Action::ShowContextMenu),
            Act::ScrollIntoView | Act::Select(_) => true,
            Act::Expand => n.supports_action(Action::Expand),
            Act::Collapse => n.supports_action(Action::Collapse),
        }
    }

    fn of(req: &accesskit::ActionRequest) -> Option<Act> {
        Some(match req.action {
            Action::Click => Act::Click,
            Action::Focus => Act::Focus,
            Action::ShowContextMenu => Act::ContextMenu,
            Action::ScrollIntoView => Act::ScrollIntoView,
            Action::Expand => Act::Expand,
            Action::Collapse => Act::Collapse,
            Action::SetTextSelection => match req.data {
                Some(ActionData::SetTextSelection(sel)) => Act::Select(sel),
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub role: Role,
    pub at: (f64, f64),
}

/// A list to scroll so its row `row` shows whole, without picking it. `row` counts in published
/// order (a tree's visible order, a scroll view's children); `at` is the list's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reveal {
    pub at: (f64, f64),
    pub row: usize,
    /// The node to bring in, placed as `at` is: what a host scrolls a view around the list to.
    pub node: accesskit::Rect,
    /// The list is a scroll view, which scrolls to `node` rather than to a row.
    pub view: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Route {
    Reveal { reveal: Reveal, then: bool },
    Act(Target),
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    Click((f64, f64)),
    RightClick((f64, f64)),
    Hover((f64, f64)),
    /// Give the control at the point the keyboard, as Tab would, without acting on it.
    Focus((f64, f64)),
}

/// Focus is a click only where that does no more than Tab or the arrows would (a field, a row, a
/// tab). None for what the host does itself ([`Published::reveal`], [`Published::selected`]).
pub fn gesture(act: Act, target: Target) -> Option<Gesture> {
    let at = target.at;
    match act {
        Act::Click | Act::Expand | Act::Collapse => Some(Gesture::Click(at)),
        Act::ContextMenu => Some(Gesture::RightClick(at)),
        Act::Focus => match target.role {
            Role::TextInput
            | Role::MultilineTextInput
            | Role::PasswordInput
            | Role::SearchInput
            | Role::EditableComboBox
            | Role::ListItem
            | Role::ListBoxOption
            | Role::TreeItem
            | Role::Row
            | Role::Cell
            | Role::Tab => Some(Gesture::Click(at)),
            Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio => {
                Some(Gesture::Hover(at))
            }
            _ => Some(Gesture::Focus(at)),
        },
        Act::ScrollIntoView | Act::Select(_) => None,
    }
}

pub struct Handler<K, P> {
    key: K,
    post: P,
    anew: Arc<AtomicBool>,
}

impl<K: Copy, P: Fn(Msg<K>)> accesskit::ActivationHandler for Handler<K, P> {
    fn request_initial_tree(&mut self) -> Option<accesskit::TreeUpdate> {
        self.anew.store(true, Relaxed);
        (self.post)(Msg::Activate(self.key));
        None
    }
}

impl<K: Copy, P: Fn(Msg<K>)> accesskit::DeactivationHandler for Handler<K, P> {
    fn deactivate_accessibility(&mut self) {
        (self.post)(Msg::Deactivate(self.key));
    }
}

impl<K: Copy, P: Fn(Msg<K>)> accesskit::ActionHandler for Handler<K, P> {
    fn do_action(&mut self, req: accesskit::ActionRequest) {
        match Act::of(&req) {
            Some(act) => (self.post)(Msg::Act(self.key, Request { node: req.target_node, act })),
            None => log::debug!("{:?} is not carried out", req.action),
        }
    }
}

/// `id` and the nodes above it, up to the root.
fn path(parents: &HashMap<NodeId, NodeId>, id: NodeId) -> impl Iterator<Item = NodeId> + use<'_> {
    std::iter::successors(Some(id), |at| parents.get(at).copied())
}

/// A node whose rows scroll inside it: a list's role, or a tab list that publishes how far it
/// scrolled.
fn is_list(n: &Node) -> bool {
    matches!(
        n.role(),
        Role::ListBox
            | Role::Tree
            | Role::List
            | Role::ListGrid
            | Role::TreeGrid
            | Role::ScrollView
    ) || (n.role() == Role::TabList && n.scroll_x().is_some())
}

/// Whether `child` is the drop list of `parent`, an open combo.
fn drops(parent: &Node, child: &Node) -> bool {
    matches!(parent.role(), Role::ComboBox | Role::EditableComboBox)
        && parent.is_expanded() == Some(true)
        && child.role() == Role::ListBox
}

/// Partly above or below the list, or wholly beside it: a row cut by a side edge, as a deep tree
/// row is, stays in. A node taller than the list, as a group box can be, is in while any of it
/// shows.
fn out_of(b: accesskit::Rect, f: accesskit::Rect) -> bool {
    let rows_out = match b.height() > f.height() {
        true => b.y1 <= f.y0 || b.y0 >= f.y1,
        false => b.y0 < f.y0 || b.y1 > f.y1,
    };
    rows_out || b.x1 <= f.x0 || b.x0 >= f.x1
}

/// The part of a row with bounds `b` inside its list's bounds `f`, or `f` when none of it is.
fn in_view(b: accesskit::Rect, f: accesskit::Rect) -> accesskit::Rect {
    let v = b.intersect(f);
    if v.width() > 0.0 && v.height() > 0.0 { v } else { f }
}

pub fn bounds(r: Rect) -> accesskit::Rect {
    accesskit::Rect { x0: r.x.into(), y0: r.y.into(), x1: r.right().into(), y1: r.bottom().into() }
}

/// The row itself while any of it shows, else a row of its size just past the edge it went out by.
/// Every row out on one side shares that place, so a scroll changes only the rows crossing the
/// edge.
pub fn row_bounds(view: Rect, row: Rect) -> accesskit::Rect {
    let r = if row.bottom() <= view.y {
        Rect::new(row.x, view.y - row.height, row.width, row.height)
    } else if row.y >= view.bottom() {
        Rect::new(row.x, view.bottom(), row.width, row.height)
    } else if row.right() <= view.x {
        Rect::new(view.x - row.width, row.y, row.width, row.height)
    } else if row.x >= view.right() {
        Rect::new(view.right(), row.y, row.width, row.height)
    } else {
        row
    };
    bounds(r)
}

pub fn node(role: Role, r: Rect) -> Node {
    let mut n = Node::new(role);
    n.set_bounds(bounds(r));
    n
}

pub fn named(role: Role, r: Rect, label: &str) -> Node {
    titled(role, r, &crate::text::split_mnemonic(label).0)
}

/// [`named`] for a label drawn as it is, with no access key: an `&` in it is read.
pub fn titled(role: Role, r: Rect, label: &str) -> Node {
    let mut n = node(role, r);
    if !label.is_empty() {
        n.set_label(label);
    }
    n
}

/// The box that opens or closes the row `name`, read as "Expand name" or "Collapse name".
pub fn expander(name: &str, open: bool, b: accesskit::Rect) -> Node {
    let action = if open { "collapse" } else { "expand" };
    let mut t = Node::new(Role::DisclosureTriangle);
    t.set_label(tr!("expander-name", action = action, name = name));
    t.set_expanded(open);
    // AT-SPI offers a reader only Click, so the triangle carries the toggle there.
    t.add_action(Action::Click);
    t.set_bounds(b);
    t
}

/// Offering `Focus` makes a node focusable to an assistive tool, and `Click` gives it the AT-SPI
/// action a reader runs ([`gesture`]). A greyed one is marked disabled instead.
pub fn focusable(n: &mut Node, enabled: bool) {
    if enabled {
        n.add_action(Action::Focus);
        n.add_action(Action::Click);
    } else {
        n.set_disabled();
    }
}

/// A live row or tab (an item with a selected state) offers Focus and Click, so a reader picks
/// it as a user's click would: a tab turns to its page, a row is selected.
fn pickable(n: &mut Node) {
    let item = matches!(
        n.role(),
        Role::Tab | Role::ListItem | Role::ListBoxOption | Role::TreeItem | Role::Row | Role::Cell
    );
    if item && n.is_selected().is_some() {
        n.add_action(Action::Focus);
        n.add_action(Action::Click);
    }
}

pub fn button(r: Rect, label: &str, enabled: bool, default: bool) -> Node {
    let role = if default { Role::DefaultButton } else { Role::Button };
    let mut n = named(role, r, label);
    focusable(&mut n, enabled);
    n
}

/// A button that the keyboard never rests on, `label` as it is drawn.
pub fn press_only(r: Rect, label: &str) -> Node {
    let mut n = titled(Role::Button, r, label);
    n.add_action(Action::Click);
    n
}

pub fn toggle(role: Role, r: Rect, label: &str, state: accesskit::Toggled, enabled: bool) -> Node {
    let mut n = named(role, r, label);
    n.set_toggled(state);
    focusable(&mut n, enabled);
    n
}

/// A static label read from `text`, its `&` access key marker dropped.
pub fn label(r: Rect, text: &str, enabled: bool) -> Node {
    static_text(r, &crate::text::split_mnemonic(text).0, enabled)
}

/// A heading reading `text` as drawn, `&` and all. Its text is its label: AT-SPI reads a value
/// as the name only on a [`label`].
pub fn heading(r: Rect, text: &str) -> Node {
    titled(Role::Heading, r, text)
}

/// A [`static_text`] that a reader speaks when it comes or changes, wherever the focus is.
pub fn live_text(r: Rect, text: &str) -> Node {
    let mut n = static_text(r, text, true);
    n.set_live(accesskit::Live::Polite);
    n
}

/// A static label reading `text` as drawn, `&` and all.
pub fn static_text(r: Rect, text: &str, enabled: bool) -> Node {
    let mut n = node(Role::Label, r);
    n.set_value(text);
    if !enabled {
        n.set_disabled();
    }
    n
}

pub fn range(role: Role, r: Rect, value: f64, min: f64, max: f64, enabled: bool) -> Node {
    let mut n = node(role, r);
    n.set_numeric_value(value);
    n.set_min_numeric_value(min);
    n.set_max_numeric_value(max);
    n.set_numeric_value_step(1.0);
    focusable(&mut n, enabled);
    n
}

/// One line of an edit's text as drawn. `start` is its byte offset in the value; with `hard_break`
/// a newline ends it there, which its run carries as its last character, as AccessKit wants.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    pub text: &'a str,
    pub start: usize,
    pub rect: Rect,
    pub hard_break: bool,
}

pub fn text_runs(
    tree: &mut Tree,
    parent: NodeId,
    lines: &[Line],
    text: &TextRenderer,
    px: u32,
    anchor: usize,
    caret: usize,
) {
    let placed: Vec<Placed> = (lines.iter())
        .map(|&line| Placed {
            parent,
            line,
            places: places(text, line.text, false, px),
            down: false,
        })
        .collect();
    placed_runs(tree, parent, &placed, anchor, caret);
}

/// Each of `s`'s [`characters`] as its x from the pen and its width, px. In bidi text it takes its
/// caret span ([`TextRenderer::cluster_spans`]): a ligature's characters share its width.
pub fn places(text: &TextRenderer, s: &str, bold: bool, px: u32) -> Vec<(f32, f32)> {
    let text = text.lang_of(s);
    if !text.bidi(s) {
        let mut x = 0.0;
        return (characters(s))
            .map(|ch| {
                let w = text.measure(ch, bold, px) as f32;
                x += w;
                (x - w, w)
            })
            .collect();
    }
    let spans = text.cluster_spans(s, bold, px);
    character_starts(s)
        .map(|at| {
            let (_, l, r) = spans[spans.partition_point(|sp| sp.0 <= at).saturating_sub(1)];
            (l as f32, (r - l) as f32)
        })
        .collect()
}

/// A line whose characters (grapheme clusters) are already placed: `places` holds each one's
/// position and width along `line.rect` from its left, px, in reading order, stepping right or
/// left; a line whose places turn gets a run per way. With `down` the line is a column, placed from
/// its top.
#[derive(Clone, Debug)]
pub struct Placed<'a> {
    pub parent: NodeId,
    pub line: Line<'a>,
    pub places: Vec<(f32, f32)>,
    pub down: bool,
}

/// The runs of `lines`, each under its own parent, with the selection from byte `anchor` to
/// byte `caret` of the value set on `root`, which holds every parent.
pub fn placed_runs(tree: &mut Tree, root: NodeId, lines: &[Placed], anchor: usize, caret: usize) {
    let mut split = Vec::with_capacity(lines.len());
    for line in lines {
        split_run(line, &mut split);
    }
    let lines = &split[..];
    let mut ids = Vec::with_capacity(lines.len());
    // The last run when it ended in a soft wrap.
    let mut soft: Option<NodeId> = None;
    for (k, placed) in lines.iter().enumerate() {
        let line = placed.line;
        // Runs share a line only when a soft wrap joins them; rows left out sit between others.
        let prev = soft.filter(|_| {
            let before = &lines[k - 1].line;
            before.start + before.text.len() == line.start
        });
        let mut n = node(Role::TextRun, line.rect);
        let mut value = String::with_capacity(line.text.len() + 1);
        value.push_str(line.text);
        let mut lengths = Vec::with_capacity(line.text.len() + 1);
        let mut positions = Vec::with_capacity(line.text.len() + 1);
        let mut widths = Vec::with_capacity(line.text.len() + 1);
        let mut words = Vec::new();
        let mut prev_space = true;
        let mut end = 0.0f32;
        // Split by turns, a run's places step one way; one stepping left counts from its right.
        let left =
            !placed.down && (placed.places.windows(2)).any(|w| leftwards(w[0], w[1]) == Some(true));
        let width = line.rect.width as f32;
        for (i, (ch, &(x, w))) in characters(line.text).zip(&placed.places).enumerate() {
            let x = if left { width - x - w } else { x };
            lengths.push(ch.len() as u8);
            positions.push(x);
            widths.push(w);
            let space = ch.chars().all(char::is_whitespace);
            if prev_space && !space {
                words.push(i as u8);
            }
            prev_space = space;
            end = x + w;
        }
        if line.hard_break {
            value.push('\n');
            lengths.push(1);
            positions.push(end);
            widths.push(0.0);
        }
        n.set_value(value);
        n.set_character_lengths(lengths);
        n.set_character_positions(positions);
        n.set_character_widths(widths);
        n.set_word_starts(words);
        if let Some(p) = prev {
            n.set_previous_on_line(p);
        }
        // A run without a direction gets no character boxes or hit tests over AT-SPI.
        n.set_text_direction(match (placed.down, left) {
            (true, _) => TextDirection::TopToBottom,
            (false, true) => TextDirection::RightToLeft,
            (false, false) => TextDirection::LeftToRight,
        });
        let id = tree.push(placed.parent, k, n);
        if let Some(p) = prev
            && let Some(pn) = tree.get_mut(p)
        {
            pn.set_next_on_line(id);
        }
        soft = (!line.hard_break).then_some(id);
        tree.starts.insert(id, line.start);
        ids.push(id);
    }
    if ids.is_empty() {
        let mut n = node(Role::TextRun, Rect::default());
        n.set_value("");
        n.set_character_lengths(Vec::<u8>::new());
        let id = tree.push(root, 0usize, n);
        tree.starts.insert(id, 0);
        ids.push(id);
    }
    let lines: Vec<Line> = lines.iter().map(|p| p.line).collect();
    let at = |b: usize| position(&lines, &ids, b);
    let selection = TextSelection { anchor: at(anchor), focus: at(caret) };
    if let Some(p) = tree.get_mut(root) {
        p.set_text_selection(selection);
    }
}

/// Most characters a run holds: word starts are `u8` character indices.
const RUN_CHARS: usize = u8::MAX as usize;

/// How many runs [`placed_runs`] makes of `line`.
pub fn run_count(line: &Placed) -> usize {
    let starts: Vec<usize> = character_starts(line.line.text).collect();
    run_bounds(line, &starts).len() - 1
}

/// The characters of `line` where its runs start, then its end: a run per way its places step
/// ([`turns`]), one longer than [`RUN_CHARS`] cut after its last space when it has one.
fn run_bounds(line: &Placed, starts: &[usize]) -> Vec<usize> {
    let text = line.line.text;
    let n = starts.len().min(line.places.len());
    let space = |i: usize| {
        characters(&text[starts[i]..]).next().is_some_and(|c| c.chars().all(char::is_whitespace))
    };
    let mut bounds = vec![0];
    let turned = match line.down {
        true => Vec::new(),
        false => turns(&line.places[..n]),
    };
    for end in turned.into_iter().chain([n]) {
        let mut a = bounds[bounds.len() - 1];
        while end - a > RUN_CHARS {
            a = (a..a + RUN_CHARS).rev().find(|&i| space(i)).map_or(a + RUN_CHARS, |i| i + 1);
            bounds.push(a);
        }
        bounds.push(end);
    }
    bounds
}

/// The pieces of `line` ([`run_bounds`]) join by soft wraps; only the last keeps the line's break.
/// The piece holding the line's first (last) place reaches to the line's start (end).
fn split_run<'a>(line: &Placed<'a>, out: &mut Vec<Placed<'a>>) {
    let text = line.line.text;
    let starts: Vec<usize> = character_starts(text).collect();
    let n = starts.len().min(line.places.len());
    let bounds = run_bounds(line, &starts);
    if bounds.len() <= 2 {
        out.push(line.clone());
        return;
    }
    let (r, down) = (line.line.rect, line.down);
    let (origin, length) = match down {
        true => (r.y, r.height),
        false => (r.x, r.width),
    };
    let ends = |p: &[(f32, f32)]| {
        p.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(x, w)| {
            (lo.min(x), hi.max(x + w))
        })
    };
    let (first, last) = ends(&line.places[..n]);
    let byte = |i: usize| starts.get(i).copied().unwrap_or(text.len());
    for (k, w) in bounds.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let tail = k + 2 == bounds.len();
        let piece = &line.places[a..b];
        let (lo, hi) = match piece.is_empty() {
            true => (0.0, 0.0),
            false => ends(piece),
        };
        let lo = if lo <= first { 0.0 } else { lo.round() };
        let hi = if hi >= last { hi.round().max(length as f32) } else { hi.round() };
        let (from, size) = (origin + lo as i32, (hi - lo).max(0.0) as i32);
        let rect = match down {
            true => Rect { y: from, height: size, ..r },
            false => Rect { x: from, width: size, ..r },
        };
        let to = if tail { text.len() } else { byte(b) };
        out.push(Placed {
            parent: line.parent,
            line: Line {
                text: &text[byte(a)..to],
                start: line.line.start + byte(a),
                rect,
                hard_break: tail && line.line.hard_break,
            },
            places: piece.iter().map(|&(x, w)| (x - lo, w)).collect(),
            down,
        });
    }
}

/// Whether the place after `a` lies left of it, by their middles; None when they share one.
fn leftwards(a: (f32, f32), b: (f32, f32)) -> Option<bool> {
    let (ma, mb) = (a.0 + a.1 / 2.0, b.0 + b.1 / 2.0);
    (ma != mb).then_some(mb < ma)
}

/// Where the places turn from stepping one way to the other (a number in a right-to-left line). A
/// character between two ways goes with the neighbour it touches; a step between shared middles
/// keeps the way before it.
fn turns(places: &[(f32, f32)]) -> Vec<usize> {
    let mut left = Vec::with_capacity(places.len());
    for w in places.windows(2) {
        let way = leftwards(w[0], w[1]).unwrap_or(left.last().copied().unwrap_or(false));
        left.push(way);
    }
    let touches = |i: usize| {
        let (a, b) = (places[i], places[i + 1]);
        let gap = match left[i] {
            true => a.0 - (b.0 + b.1),
            false => b.0 - (a.0 + a.1),
        };
        gap.abs() <= (a.1.max(b.1) / 4.0).max(1.0)
    };
    let mut cuts: Vec<usize> = Vec::new();
    for i in 1..left.len() {
        if left[i - 1] != left[i] {
            let cut = if touches(i - 1) { i + 1 } else { i };
            if cuts.last() != Some(&cut) {
                cuts.push(cut);
            }
        }
    }
    cuts
}

pub fn value_run(
    tree: &mut Tree,
    id: NodeId,
    r: Rect,
    value: &str,
    selected: std::ops::Range<usize>,
    text: &TextRenderer,
    px: u32,
) {
    let line = Line { text: value, start: 0, rect: r, hard_break: false };
    text_runs(tree, id, &[line], text, px, selected.start, selected.end);
}

/// The end of a line is its line break when it has one; at a soft wrap it is the start of the next
/// line. An offset in lines left out is the start of the run after them, one past every line the
/// end of the last.
fn position(lines: &[Line], ids: &[NodeId], b: usize) -> TextPosition {
    for (k, line) in lines.iter().enumerate() {
        if b < line.start {
            return TextPosition { node: ids[k], character_index: 0 };
        }
        let end = line.start + line.text.len();
        let last = k + 1 == lines.len();
        if b >= line.start && (b < end || (b == end && (line.hard_break || last))) {
            let within = line.text.floor_char_boundary(b - line.start);
            return TextPosition {
                node: ids[k],
                character_index: characters(&line.text[..within]).count(),
            };
        }
    }
    TextPosition {
        node: *ids.last().expect("at least one run"),
        character_index: lines.last().map_or(0, |l| characters(l.text).count()),
    }
}

/// `s` in the characters a run reports: its grapheme clusters, as the caret steps and an emoji
/// sequence draws, except that one too long for a `u8` length goes char by char.
pub fn characters(s: &str) -> impl Iterator<Item = &str> {
    s.graphemes(true).flat_map(|g| {
        let split = g.len() > usize::from(u8::MAX);
        g.split_inclusive(move |_: char| split)
    })
}

fn character_starts(s: &str) -> impl Iterator<Item = usize> + '_ {
    characters(s).map(move |c| c.as_ptr() as usize - s.as_ptr() as usize)
}

/// Node `id`'s place as AT-SPI publishes it: the one-based position, and the set's size
/// taken from the nearest container that carries one.
#[cfg(test)]
pub(crate) fn heard_place(t: &Tree, id: NodeId) -> (Option<usize>, Option<usize>) {
    let reader = accesskit_consumer::Tree::new(Published::default().update(t.clone()), true);
    let mut stack = vec![reader.state().root()];
    while let Some(n) = stack.pop() {
        if n.locate().0 == id {
            let size = n.size_of_set_from_container(&accesskit_consumer::common_filter);
            return (n.position_in_set().map(|p| p + 1), size);
        }
        stack.extend(n.children());
    }
    panic!("{id:?} is not published");
}

/// The nodes AT-SPI publishes, as a reader walks them from the root.
#[cfg(test)]
pub(crate) fn heard(t: &Tree) -> Vec<NodeId> {
    let reader = accesskit_consumer::Tree::new(Published::default().update(t.clone()), true);
    let mut out = Vec::new();
    let mut stack = vec![reader.state().root()];
    while let Some(n) = stack.pop() {
        out.push(n.locate().0);
        stack.extend(n.filtered_children(&accesskit_consumer::common_filter));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_picked_without_the_keyboard_counts_from_the_focus_on() {
        let told = |p: &mut Published, focus: &str, picked: usize| {
            let mut t = Tree::window("Pages", (200, 100));
            let whole = Rect::new(0, 0, 100, 50);
            let field = t.push(ROOT, "field", node(Role::TextInput, whole));
            for (key, up) in [("pictures", ROOT), ("completions", field)] {
                let list = t.push(up, key, node(Role::ListBox, whole));
                for i in 0..3 {
                    let mut o = node(Role::ListBoxOption, whole);
                    o.set_selected(i == picked);
                    t.push(list, i, o);
                }
            }
            t.set_focus(Tree::id_of(ROOT, focus));
            p.update(t);
            [ROOT, field].map(|up| {
                let list = Tree::id_of(up, if up == ROOT { "pictures" } else { "completions" });
                p.nodes[&Tree::id_of(list, picked)].is_selected() == Some(true)
            })
        };
        let mut p = Published::default();
        assert_eq!(told(&mut p, "field", 0), [true, true], "the first tree tells no change");
        assert_eq!(told(&mut p, "field", 1), [false, true], "a field's own list is heard");
        assert_eq!(told(&mut p, "field", 1), [false, true]);
        assert_eq!(told(&mut p, "pictures", 1), [true, true]);
        assert_eq!(told(&mut p, "pictures", 2), [true, false]);
    }

    #[test]
    fn a_group_tells_only_its_lines_with_new_words_while_the_keyboard_is_in_it() {
        let mut p = Published::default();
        let mut told = |focus: &str, size: &str| {
            let mut t = Tree::window("Properties", (200, 100));
            let whole = Rect::new(0, 0, 100, 50);
            let page = t.push(ROOT, "page", node(Role::Group, whole));
            let from = t.pushed();
            let name = t.push(page, "name", node(Role::TextInput, whole));
            t.push(page, "others_label", static_text(whole, "Everyone else:", true));
            let mut others = titled(Role::ComboBox, whole, "Everyone else:");
            focusable(&mut others, true);
            t.push(page, "others", others);
            let by = t.push(page, "caption", static_text(Rect::new(0, 60, 40, 13), "Name:", true));
            t.get_mut(name).unwrap().push_labelled_by(by);
            t.push(page, "size_label", static_text(Rect::new(0, 80, 40, 13), "Size:", true));
            t.push(page, "size", static_text(Rect::new(50, 80, 40, 13), size, true));
            t.push(page, "note", static_text(Rect::new(0, 95, 40, 13), "A folder", true));
            t.push(page, "live", live_text(Rect::new(0, 110, 40, 13), "Caps Lock is on"));
            let texts = t.loose_texts(from);
            t.get_mut(page).unwrap().set_description(texts);
            let ok = t.push(ROOT, "ok", node(Role::Button, whole));
            t.set_focus(if focus == "ok" { ok } else { name });
            p.update(t);
            p.window_focus(true);
            let news = p.nodes.get(&Tree::id_of(ROOT, "news")).and_then(|n| n.value());
            [p.nodes[&page].description(), news].map(|t| t.map(str::to_owned))
        };
        let [first, last] =
            ["Size: 1 KB\nA folder", "Size: 9 KB\nA folder"].map(|s| Some(s.into()));
        assert_eq!(told("name", "1 KB"), [first.clone(), None]);
        assert_eq!(told("name", "9 KB"), [first.clone(), None]);
        assert_eq!(told("name", "Not known"), [first, Some("Size: Not known".into())]);
        assert_eq!(told("ok", "9 KB"), [last.clone(), None]);
        assert_eq!(told("name", "9 KB"), [last, None]);
    }

    #[test]
    fn a_row_s_new_figures_wait_only_for_the_same_item_in_a_window_with_the_keyboard() {
        let (cpu, size) = ("CPU: 0%, Status: Running", "Size: 1 KB");
        let (here, away, back): (&[bool], &[bool], &[bool]) =
            (&[true], &[true, false], &[true, false, true]);
        for (mut keyboard, from, to, held) in [
            (here, ("sh", cpu), ("sh", "CPU: 1,5%, Status: Running"), [true, false]),
            (here, ("sh", cpu), ("sh", "CPU: 2%, Status: Stopped"), [false, false]),
            (here, ("a.txt", size), ("b.txt", "Size: 9 KB"), [false, false]),
            (away, ("a.txt", size), ("a.txt", "Size: 9 KB"), [false, false]),
            (back, ("a.txt", size), ("a.txt", "Size: 9 KB"), [false, true]),
        ] {
            let mut p = Published::default();
            let mut told = |(label, text): (&str, &str)| {
                let mut t = Tree::window("Window", (200, 100));
                let whole = Rect::new(0, 0, 100, 50);
                let mut n = named(Role::ListBoxOption, whole, label);
                n.set_description(text);
                let id = t.push(ROOT, "item", n);
                t.set_focus(id);
                p.update(t);
                for &on in std::mem::take(&mut keyboard) {
                    p.window_focus(on);
                }
                p.nodes[&id].description().map(str::to_owned).unwrap_or_default()
            };
            assert_eq!(told(from), from.1);
            assert_eq!(told(to), if held[0] { from.1 } else { to.1 }, "{from:?} {to:?}");
            assert_eq!(told(from), if held[1] { to.1 } else { from.1 }, "{to:?} {from:?}");
        }
    }

    #[test]
    fn a_character_s_place_takes_its_line_s_language() {
        let r = TextRenderer::cjk_stub(9, 12);
        assert_eq!(places(&r, "漢字の", false, 11), [(0.0, 12.0), (12.0, 12.0), (24.0, 12.0)]);
    }

    #[test]
    fn the_focus_bounds_go_through_every_transform_above_the_node() {
        let mut root = node(Role::Window, Rect::new(0, 0, 400, 300));
        root.set_transform(accesskit::Affine::translate((100.0, 50.0)));
        let mut t = Tree::new(root);
        let mut pane = node(Role::Pane, Rect::new(10, 10, 200, 100));
        pane.set_transform(accesskit::Affine::translate((10.0, 10.0)));
        let pane = t.push(ROOT, "pane", pane);
        let field = t.push(pane, "field", node(Role::TextInput, Rect::new(5, 6, 80, 20)));
        let b = t.focus_bounds().unwrap();
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (100.0, 50.0, 500.0, 350.0), "the root");
        t.set_focus(field);
        let b = t.focus_bounds().unwrap();
        assert_eq!((b.x0, b.y0, b.x1, b.y1), (115.0, 66.0, 195.0, 86.0));
        t.set_focus(NodeId(999));
        assert_eq!(t.focus_bounds(), None, "a focus not in the tree");
    }

    #[test]
    fn a_focused_row_shows_as_its_part_in_the_list_and_as_the_list_when_scrolled_out() {
        let mut root = node(Role::Window, Rect::new(0, 0, 400, 300));
        root.set_transform(accesskit::Affine::translate((100.0, 50.0)));
        let mut t = Tree::new(root);
        let list = t.push(ROOT, "list", node(Role::ListBox, Rect::new(10, 10, 100, 40)));
        for (row, top, shown) in [
            ("whole", 10, (60.0, 70.0)),
            ("cut below", 44, (94.0, 100.0)),
            ("cut above", 4, (60.0, 64.0)),
            ("scrolled out", 50, (60.0, 100.0)),
        ] {
            let id = t.push(list, row, node(Role::ListBoxOption, Rect::new(10, top, 100, 10)));
            t.set_focus(id);
            let b = t.focus_bounds().unwrap();
            assert_eq!((b.x0, b.y0, b.x1, b.y1), (110.0, shown.0, 210.0, shown.1), "{row}");
        }
    }

    #[test]
    fn the_handler_posts_activation_and_answers_with_no_tree() {
        use accesskit::{ActivationHandler, DeactivationHandler};
        let (tx, rx) = std::sync::mpsc::channel();
        let mut h = Published::default().handler(7u8, move |m| tx.send(m).unwrap());
        assert!(
            h.request_initial_tree().is_none(),
            "the tree is built on the host's loop, not the adapter's thread"
        );
        h.deactivate_accessibility();
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Msg::Activate(7), Msg::Deactivate(7)]);
    }

    #[test]
    fn the_handler_posts_an_action_on_its_node_and_drops_the_rest() {
        use accesskit::{ActionHandler, ActionRequest, TreeId};
        let (tx, rx) = std::sync::mpsc::channel();
        let mut h = Published::default().handler(7u8, move |m| tx.send(m).unwrap());
        let req = |action| ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(42),
            data: None,
        };
        h.do_action(req(Action::Click));
        h.do_action(req(Action::ShowContextMenu));
        h.do_action(req(Action::Expand));
        h.do_action(req(Action::Increment));
        let at = TextPosition { node: NodeId(43), character_index: 2 };
        let caret = TextSelection { anchor: at, focus: at };
        h.do_action(ActionRequest {
            data: Some(ActionData::SetTextSelection(caret)),
            ..req(Action::SetTextSelection)
        });
        let on = |act| Msg::Act(7, Request { node: NodeId(42), act });
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [on(Act::Click), on(Act::ContextMenu), on(Act::Expand), on(Act::Select(caret))],
            "Increment has no Act and is dropped"
        );
    }

    #[test]
    fn a_target_is_its_nodes_centre_placed_by_the_root() {
        let mut root = node(Role::Window, Rect::new(0, 0, 800, 30));
        root.set_transform(accesskit::Affine::translate((0.0, 570.0)));
        let mut t = Tree::new(root);
        let ok = t.push(ROOT, "ok", button(Rect::new(10, 4, 20, 22), "OK", true, false));
        let mut p = Published::default();
        p.update(t);
        assert_eq!(p.target(ok), Some(Target { role: Role::Button, at: (20.0, 585.0) }));
        assert_eq!(p.target(NodeId(9)), None, "a node not published");
    }

    #[test]
    fn a_readers_focus_hovers_a_submenu_row_but_not_its_menu() {
        let mut t = Tree::window("w", (200, 100));
        let menu = t.push(ROOT, "menu", node(Role::Menu, Rect::new(0, 0, 100, 40)));
        let mut row = node(Role::Menu, Rect::new(0, 0, 100, 20));
        row.set_has_popup(accesskit::HasPopup::Menu);
        let row = t.push(menu, 0, row);
        let mut p = Published::default();
        p.update(t);
        let focus = |id| gesture(Act::Focus, p.target(id).unwrap());
        assert_eq!(focus(row), Some(Gesture::Hover((50.0, 10.0))));
        assert_eq!(focus(menu), Some(Gesture::Focus((50.0, 20.0))));
    }

    #[test]
    fn a_readers_focus_clicks_a_row_that_a_click_only_picks() {
        let mut t = Tree::window("w", (200, 100));
        let mut combo = node(Role::ComboBox, Rect::new(0, 0, 100, 20));
        combo.set_expanded(true);
        let combo = t.push(ROOT, "combo", combo);
        let r = Rect::new(0, 0, 100, 20);
        let [picks, opens, drops] = [(ROOT, "list"), (ROOT, "places"), (combo, "drop")].map(|at| {
            let list = t.push(at.0, at.1, node(Role::ListBox, r));
            t.push(list, 0, node(Role::ListBoxOption, r))
        });
        t.opens(opens);
        let mut p = Published::default();
        p.update(t);
        let focus = |id| gesture(Act::Focus, p.target(id).unwrap());
        let at = (50.0, 10.0);
        assert_eq!(focus(picks), Some(Gesture::Click(at)));
        assert_eq!(focus(opens), Some(Gesture::Focus(at)));
        assert_eq!(focus(drops), Some(Gesture::Hover(at)));
    }

    #[test]
    fn expand_clicks_the_rows_disclosure_triangle_and_only_while_offered() {
        let mut t = Tree::window("w", (200, 100));
        let list = t.push(ROOT, "list", node(Role::ListBox, Rect::new(0, 0, 200, 100)));
        let mut row = node(Role::ListBoxOption, Rect::new(0, 0, 200, 16));
        row.add_action(Action::Expand);
        let row = t.push(list, 0, row);
        t.push(row, "expander", node(Role::DisclosureTriangle, Rect::new(4, 2, 12, 12)));
        let mut p = Published::default();
        p.update(t);
        let route = |act| p.route(Request { node: row, act });
        assert_eq!(
            route(Act::Expand),
            Route::Act(Target { role: Role::DisclosureTriangle, at: (10.0, 8.0) })
        );
        assert_eq!(route(Act::Collapse), Route::None, "a closed row offers no Collapse");
        assert_eq!(
            gesture(Act::Expand, Target { role: Role::DisclosureTriangle, at: (10.0, 8.0) }),
            Some(Gesture::Click((10.0, 8.0)))
        );
    }

    #[test]
    fn an_adapter_that_started_over_gets_a_whole_tree_before_the_host_hears_of_it() {
        use accesskit::ActivationHandler as _;
        let tree = || Tree::window("w", (100, 100));
        let mut p = Published::default();
        let mut adapter = p.handler((), |_| {});
        p.update(tree());
        assert_eq!(p.update(tree()).tree, None, "the adapter has the tree");
        assert_eq!(adapter.request_initial_tree(), None);
        assert!(!p.is_live(), "the new adapter has none");
        // Panics on an update without a root.
        accesskit_consumer::Tree::new(p.update(tree()), false);
        assert_eq!(p.update(tree()).tree, None, "now it has");
    }

    #[test]
    fn a_nul_in_a_nodes_text_is_published_as_a_space() {
        let build = || {
            let mut t = Tree::window("a\0b", (100, 100));
            let mut run = node(Role::TextRun, Rect::new(0, 0, 50, 13));
            run.set_value("abc\0def\n");
            run.set_character_lengths(vec![1u8; 8]);
            run.set_description("x\0");
            let id = t.push(ROOT, "run", run);
            (t, id)
        };
        let (t, run) = build();
        let mut p = Published::default();
        let up = p.update(t);
        let get = |id| &up.nodes.iter().find(|(i, _)| *i == id).unwrap().1;
        assert_eq!(get(ROOT).label(), Some("a b"));
        assert_eq!(get(run).value(), Some("abc def\n"));
        assert_eq!(get(run).description(), Some("x "));
        assert_eq!(get(run).character_lengths(), &[1u8; 8]);
        assert!(p.update(build().0).nodes.is_empty(), "nothing changed");
    }

    #[test]
    fn a_cell_cut_by_its_lists_side_edge_is_aimed_at_its_part_in_the_list() {
        let mut root = node(Role::Window, Rect::new(0, 0, 200, 100));
        root.set_transform(accesskit::Affine::translate((100.0, 50.0)));
        let mut t = Tree::new(root);
        let list = t.push(ROOT, "list", node(Role::ListBox, Rect::new(10, 10, 100, 40)));
        let row = t.push(list, "row", node(Role::ListBoxOption, Rect::new(12, 12, 96, 10)));
        let cut = t.push(row, "cut", node(Role::ListBoxOption, Rect::new(90, 12, 60, 10)));
        let mut p = Published::default();
        p.update(t);
        assert_eq!(
            p.target(cut).map(|t| t.at),
            Some((200.0, 67.0)),
            "the middle of x 90..110, not of the whole cell's 90..150"
        );
        assert_eq!(p.target(row).map(|t| t.at), Some((160.0, 67.0)));
    }

    #[test]
    fn a_tree_row_out_of_view_is_revealed_by_its_place_in_the_visible_order() {
        let mut root = node(Role::Window, Rect::new(0, 0, 200, 100));
        root.set_transform(accesskit::Affine::translate((100.0, 50.0)));
        let mut t = Tree::new(root);
        let tree = t.push(ROOT, "tree", node(Role::Tree, Rect::new(10, 10, 100, 40)));
        let row = |y| node(Role::TreeItem, Rect::new(12, y, 90, 10));
        let a = t.push(tree, "a", row(12));
        t.push(a, "edit", node(Role::TextInput, Rect::new(14, 12, 40, 10)));
        let b = t.push(a, "b", row(22));
        t.push(tree, "c", row(32));
        let d = t.push(tree, "d", row(52));
        t.push(d, "e", row(62));
        let mut p = Published::default();
        p.update(t);
        assert_eq!(p.reveal(b), None, "a row in view");
        assert_eq!(
            p.reveal(d),
            Some(Reveal {
                at: (160.0, 80.0),
                row: 3,
                node: accesskit::Rect::new(112.0, 102.0, 202.0, 112.0),
                view: false,
            }),
            "the fourth row in tree order, other roles not counted"
        );
        assert_eq!(p.target(d), None);
        assert_eq!(p.reveal(tree), None, "the tree itself is no row");
    }

    #[test]
    fn focus_or_click_on_a_row_out_of_view_scrolls_it_in_then_acts_on_it() {
        let mut t = Tree::new(node(Role::Window, Rect::new(0, 0, 200, 100)));
        let list = t.push(ROOT, "list", node(Role::ListBox, Rect::new(10, 10, 100, 40)));
        let shown = t.push(list, 0, node(Role::ListBoxOption, Rect::new(10, 10, 100, 10)));
        let below = t.push(list, 1, node(Role::ListBoxOption, Rect::new(10, 50, 100, 10)));
        let mut p = Published::default();
        p.update(t);
        let req = |node, act| Request { node, act };
        let reveal = Reveal {
            at: (60.0, 30.0),
            row: 1,
            node: accesskit::Rect::new(10.0, 50.0, 110.0, 60.0),
            view: false,
        };
        for (act, then) in [(Act::Focus, true), (Act::Click, true), (Act::ScrollIntoView, false)] {
            assert_eq!(p.route(req(below, act)), Route::Reveal { reveal, then }, "{act:?}");
        }
        let at = Target { role: Role::ListBoxOption, at: (60.0, 15.0) };
        assert_eq!(p.route(req(shown, Act::Focus)), Route::Act(at));
        assert_eq!(p.route(req(shown, Act::ScrollIntoView)), Route::None);
        assert_eq!(p.route(req(NodeId(99), Act::Click)), Route::None);
    }

    #[test]
    fn an_action_a_node_does_not_offer_goes_to_the_node_it_controls() {
        let mut t = Tree::window("T", (100, 100));
        let list = t.push(ROOT, "list", node(Role::ListBox, Rect::new(0, 0, 100, 40)));
        let row = t.push(list, 0, node(Role::ListBoxOption, Rect::new(0, 0, 100, 20)));
        let combo = t.push(list, 1, node(Role::ComboBox, Rect::new(60, 0, 40, 20)));
        let n = t.get_mut(row).unwrap();
        n.remove_action(Action::Focus);
        n.add_action(Action::Click);
        n.set_controls([combo]);
        let mut p = Published::default();
        p.update(t);
        let req = |act| Request { node: row, act };
        let on_combo = Target { role: Role::ComboBox, at: (80.0, 10.0) };
        let on_row = Target { role: Role::ListBoxOption, at: (50.0, 10.0) };
        assert_eq!(p.route(req(Act::Focus)), Route::Act(on_combo));
        assert_eq!(
            p.route(req(Act::Click)),
            Route::Act(on_row),
            "a click it offers stays on the row"
        );
    }

    #[test]
    fn a_node_out_of_a_scroll_view_is_revealed_by_the_child_holding_it() {
        let mut t = Tree::new(node(Role::Window, Rect::new(0, 0, 200, 100)));
        let view = t.push(ROOT, "view", node(Role::ScrollView, Rect::new(0, 0, 100, 80)));
        let group = |x| node(Role::Group, Rect::new(x, 0, 50, 80));
        let slider = |x| node(Role::Slider, Rect::new(x + 10, 10, 20, 60));
        let a = t.push(view, "a", group(0));
        let shown = t.push(a, "slider", slider(0));
        let b = t.push(view, "b", group(50));
        t.push(b, "slider", slider(50));
        let c = t.push(view, "c", group(100));
        let beyond = t.push(c, "slider", slider(100));
        let mut p = Published::default();
        p.update(t);
        assert_eq!(p.reveal(shown), None, "a slider in view");
        assert_eq!(
            p.reveal(beyond),
            Some(Reveal {
                at: (50.0, 40.0),
                row: 2,
                node: accesskit::Rect::new(110.0, 10.0, 130.0, 70.0),
                view: true,
            }),
            "the third column, whatever the slider's role"
        );
        assert_eq!(p.reveal(c).map(|r| r.row), Some(2));
        assert_eq!(p.target(beyond), None);
    }

    #[test]
    fn a_row_of_a_list_out_of_a_scroll_view_brings_the_list_in_first() {
        let mut t = Tree::new(node(Role::Window, Rect::new(0, 0, 200, 200)));
        let view = t.push(ROOT, "view", node(Role::ScrollView, Rect::new(0, 0, 100, 80)));
        let tree = t.push(view, "tree", node(Role::Tree, Rect::new(0, 100, 100, 40)));
        let row = t.push(tree, 0, node(Role::TreeItem, Rect::new(2, 102, 96, 10)));
        let mut p = Published::default();
        p.update(t);
        let reveal = p.reveal(row).expect("revealed");
        assert!(reveal.view, "the view scrolls first");
        assert_eq!(reveal.node, accesskit::Rect::new(0.0, 100.0, 100.0, 140.0));
        assert_eq!(p.target(row), None, "never acted on where it lies hidden");
        let click = Request { node: row, act: Act::Click };
        assert!(matches!(p.route(click), Route::Reveal { then: true, .. }));
    }

    #[test]
    fn the_window_and_a_scroll_view_take_no_action() {
        let mut t = Tree::window("T", (100, 100));
        let view = t.push(ROOT, "view", node(Role::ScrollView, Rect::new(0, 0, 100, 80)));
        t.push(view, "ok", button(Rect::new(30, 30, 40, 20), "OK", true, false));
        let mut p = Published::default();
        p.update(t);
        for node in [ROOT, view] {
            for act in [Act::Click, Act::Focus] {
                assert_eq!(p.route(Request { node, act }), Route::None, "{act:?}");
            }
        }
    }

    #[test]
    fn a_clip_cuts_the_nodes_it_shows_in_part_and_keeps_the_ones_it_hides() {
        let mut t = Tree::window("T", (100, 100));
        t.push(ROOT, "before", node(Role::Label, Rect::new(0, 70, 50, 20)));
        let from = t.pushed();
        let cut = t.push(ROOT, "cut", node(Role::Label, Rect::new(0, 70, 50, 20)));
        let hidden = t.push(ROOT, "hidden", node(Role::Label, Rect::new(0, 90, 50, 20)));
        t.clip(from, Rect::new(0, 0, 100, 80));
        let b = |id| t.get(id).and_then(|n| n.bounds());
        assert_eq!(b(cut), Some(bounds(Rect::new(0, 70, 50, 10))));
        assert_eq!(b(hidden), Some(bounds(Rect::new(0, 90, 50, 20))));
        assert_eq!(
            t.nodes().nth(1).and_then(|(_, n)| n.bounds()),
            Some(bounds(Rect::new(0, 70, 50, 20))),
            "a node pushed before is left as it is"
        );
    }

    #[test]
    fn a_clip_leaves_a_group_box_whole_around_its_controls() {
        let mut t = Tree::window("T", (100, 200));
        let from = t.pushed();
        let group =
            t.push(ROOT, "group", named(Role::Group, Rect::new(0, 70, 100, 100), "Shortcuts"));
        let list = t.push(group, "list", node(Role::ListBox, Rect::new(5, 90, 90, 70)));
        t.clip(from, Rect::new(0, 0, 100, 76));
        let b = |id| t.get(id).and_then(|n| n.bounds());
        assert_eq!(b(group), Some(bounds(Rect::new(0, 70, 100, 100))));
        assert_eq!(b(list), Some(bounds(Rect::new(5, 90, 90, 70))));
    }

    #[test]
    fn the_name_check_reports_unnamed_controls_greyed_or_not_and_names_siblings_share() {
        let mut t = Tree::window("T", (300, 300));
        let group = t.push(ROOT, "group", titled(Role::Group, Rect::new(0, 0, 300, 300), "Date"));
        let mut month = node(Role::ComboBox, Rect::new(10, 20, 100, 20));
        focusable(&mut month, true);
        t.push(group, "month", month);
        let mut zone = node(Role::ComboBox, Rect::new(10, 50, 100, 20));
        focusable(&mut zone, false);
        t.push(group, "zone", zone);
        let label = t.push(group, "label", static_text(Rect::new(10, 80, 40, 13), "Volume:", true));
        let mut slider = node(Role::Slider, Rect::new(60, 80, 100, 20));
        focusable(&mut slider, true);
        slider.push_labelled_by(label);
        t.push(group, "slider", slider);
        t.push(group, "a", button(Rect::new(10, 110, 75, 23), "Browse...", true, false));
        t.push(group, "b", button(Rect::new(10, 140, 75, 23), "Browse...", false, false));
        t.push(ROOT, "c", button(Rect::new(10, 400, 75, 23), "Browse...", true, false));
        t.push(ROOT, "d", press_only(Rect::new(10, 430, 75, 23), "Close"));
        t.push(ROOT, "e", titled(Role::Button, Rect::new(10, 460, 75, 23), "New Tab"));
        assert_eq!(
            t.unnamed(),
            vec![
                "ComboBox at 10,20 100x20".to_string(),
                "ComboBox at 10,50 100x20".to_string(),
                "Button at 10,460 75x23 cannot be pressed".to_string(),
                "Button at 10,110 75x23 and Button at 10,140 75x23 share \"Browse...\"".to_string(),
            ],
            "a group box names nothing in it, and a button outside the group is no sibling"
        );
    }

    #[test]
    fn the_name_check_reports_a_heading_by_its_value_and_a_label_by_its_label() {
        let mut t = Tree::window("T", (300, 300));
        let mut valued = label(Rect::new(10, 10, 200, 13), "Choose a network", true);
        valued.set_role(Role::Heading);
        t.push(ROOT, "valued", valued);
        t.push(ROOT, "named", heading(Rect::new(10, 30, 200, 13), "Choose a network"));
        t.push(ROOT, "titled", titled(Role::Label, Rect::new(10, 50, 100, 13), "Volume:"));
        assert_eq!(
            t.unnamed(),
            vec!["Heading at 10,10 200x13".to_string(), "Label at 10,50 100x13".to_string(),]
        );
    }

    #[test]
    fn a_label_is_named_by_its_value_alone() {
        let mut t = Tree::window("T", (300, 300));
        let mut titled_label = node(Role::Label, Rect::new(10, 10, 100, 13));
        titled_label.set_label("Volume:");
        let titled_label = t.push(ROOT, "titled", titled_label);
        let valued =
            t.push(ROOT, "valued", static_text(Rect::new(10, 30, 100, 13), "Balance:", true));
        let head = t.push(ROOT, "head", heading(Rect::new(10, 50, 200, 13), "Sales & Marketing"));
        let name = |id| t.get(id).and_then(|n| t.name_of(n));
        assert_eq!(name(titled_label), None);
        assert_eq!(name(valued).as_deref(), Some("Balance:"));
        assert_eq!(name(head).as_deref(), Some("Sales & Marketing"), "its ampersand is no key");
    }

    #[test]
    fn a_group_box_taller_than_its_scroll_view_is_a_target_while_any_of_it_shows() {
        let mut t = Tree::window("T", (200, 200));
        let view = t.push(ROOT, "view", node(Role::ScrollView, Rect::new(0, 0, 200, 100)));
        let from = t.pushed();
        let tall = t.push(view, "tall", named(Role::Group, Rect::new(0, 60, 200, 300), "Tall"));
        let below = t.push(view, "below", named(Role::Group, Rect::new(0, 400, 200, 50), "Low"));
        t.clip(from, Rect::new(0, 0, 200, 100));
        let mut p = Published::default();
        p.update(t);
        let click = |node| p.route(Request { node, act: Act::Click });
        assert!(matches!(click(tall), Route::Act(_)), "{:?}", click(tall));
        assert!(matches!(click(below), Route::Reveal { .. }), "{:?}", click(below));
    }

    #[test]
    fn a_host_hangs_a_control_in_the_innermost_group_box_holding_it() {
        let mut t = Tree::window("T", (300, 300));
        let outer = t.push(ROOT, "outer", node(Role::Group, Rect::new(0, 0, 300, 300)));
        t.push(outer, "other", node(Role::Group, Rect::new(0, 0, 100, 100)));
        let inner = t.push(outer, "inner", node(Role::Group, Rect::new(0, 150, 300, 150)));
        assert_eq!(t.group_holding(ROOT, Rect::new(10, 160, 50, 50)), inner);
        assert_eq!(t.group_holding(ROOT, Rect::new(150, 10, 50, 50)), outer);
        assert_eq!(t.group_holding(inner, Rect::new(10, 10, 50, 50)), inner);
    }

    #[test]
    fn a_cell_wholly_beside_a_list_or_cut_by_its_bottom_is_revealed() {
        let mut t = Tree::new(node(Role::Window, Rect::new(0, 0, 200, 100)));
        let list = t.push(ROOT, "list", node(Role::ListBox, Rect::new(10, 10, 100, 40)));
        let cell = |x| node(Role::ListBoxOption, Rect::new(x, 12, 40, 10));
        let shown = t.push(list, 0, cell(12));
        let cut = t.push(list, 1, cell(90));
        let left = t.push(list, 2, cell(-40));
        let low = t.push(list, 3, node(Role::ListBoxOption, Rect::new(12, 45, 40, 10)));
        let mut p = Published::default();
        p.update(t);
        assert_eq!(p.reveal(shown), None);
        assert_eq!(p.reveal(cut), None, "a cell cut by a side edge");
        assert_eq!(p.reveal(left).map(|r| r.row), Some(2), "a cell left of the list");
        assert_eq!(p.reveal(low).map(|r| r.row), Some(3), "a row cut by the bottom edge");
    }

    #[test]
    fn rows_out_of_view_share_a_place_past_the_edge_they_left_by() {
        let view = Rect::new(10, 10, 100, 40);
        let at = |x, y| row_bounds(view, Rect::new(x, y, 50, 10));
        assert_eq!(at(10, -100), at(10, 0), "every row above shares one place");
        assert_eq!(at(10, 0), bounds(Rect::new(10, 0, 50, 10)));
        assert_eq!(at(10, 5), bounds(Rect::new(10, 5, 50, 10)), "a cut row keeps its own");
        assert_eq!(at(10, 300), bounds(Rect::new(10, 50, 50, 10)));
        assert_eq!(at(-300, 20), bounds(Rect::new(-40, 20, 50, 10)));
        assert_eq!(at(300, 20), bounds(Rect::new(110, 20, 50, 10)));
    }

    #[test]
    fn a_readers_focus_clicks_only_what_a_click_just_picks() {
        let at = (5.0, 6.0);
        let on = |role| Target { role, at };
        assert_eq!(gesture(Act::Click, on(Role::Button)), Some(Gesture::Click(at)));
        assert_eq!(gesture(Act::ContextMenu, on(Role::Button)), Some(Gesture::RightClick(at)));
        assert_eq!(gesture(Act::Focus, on(Role::Button)), Some(Gesture::Focus(at)));
        assert_eq!(gesture(Act::Focus, on(Role::CheckBox)), Some(Gesture::Focus(at)));
        assert_eq!(gesture(Act::Focus, on(Role::TextInput)), Some(Gesture::Click(at)));
        assert_eq!(gesture(Act::Focus, on(Role::MenuItem)), Some(Gesture::Hover(at)));
        assert_eq!(gesture(Act::ScrollIntoView, on(Role::ListItem)), None);
    }

    #[test]
    fn a_pushed_node_keeps_its_id_from_one_tree_to_the_next() {
        let build = || {
            let mut t = Tree::window("Title", (100, 50));
            let a = t.push(ROOT, "ok", button(Rect::new(1, 2, 3, 4), "OK", true, true));
            (t, a)
        };
        let (_, a) = build();
        let (t, b) = build();
        assert_eq!(a, b);
        assert_eq!(t.get(ROOT).unwrap().children(), &[a]);
    }

    #[test]
    fn a_repeated_key_still_gets_a_unique_id() {
        let mut t = Tree::window("T", (1, 1));
        let a = t.push(ROOT, "x", Node::new(Role::Label));
        let b = t.push(ROOT, "x", Node::new(Role::Label));
        assert_ne!(a, b);
        assert_eq!(t.get(ROOT).unwrap().children(), &[a, b]);
    }

    #[test]
    fn a_selectable_row_or_tab_offers_click_and_a_greyed_or_plain_one_none() {
        let mut t = Tree::window("T", (100, 100));
        let item = |role, selected: Option<bool>, greyed| {
            let mut n = node(role, Rect::new(0, 0, 10, 10));
            if let Some(s) = selected {
                n.set_selected(s);
            }
            if greyed {
                n.set_disabled();
            }
            n
        };
        let tab = t.push(ROOT, 0, item(Role::Tab, Some(false), false));
        let row = t.push(ROOT, 1, item(Role::ListBoxOption, Some(true), false));
        let tree_row = t.push(ROOT, 2, item(Role::TreeItem, Some(false), false));
        let greyed = t.push(ROOT, 3, item(Role::ListBoxOption, Some(false), true));
        let plain = t.push(ROOT, 4, item(Role::ListBoxOption, None, false));
        let label = t.push(ROOT, 5, item(Role::Label, Some(false), false));
        for id in [tab, row, tree_row] {
            let n = t.get(id).unwrap();
            assert!(n.supports_action(Action::Click), "{:?} picks by click", n.role());
            assert!(n.supports_action(Action::Focus));
        }
        for id in [greyed, plain, label] {
            assert!(!t.get(id).unwrap().supports_action(Action::Click));
        }
    }

    #[test]
    fn a_row_under_a_greyed_node_or_without_bounds_offers_no_click() {
        let mut t = Tree::window("T", (100, 100));
        let row = || {
            let mut n = node(Role::ListBoxOption, Rect::new(0, 0, 10, 10));
            n.set_selected(false);
            n
        };
        let mut grey = node(Role::Group, Rect::new(0, 0, 50, 50));
        grey.set_disabled();
        let grey = t.push(ROOT, "grey", grey);
        let list = t.push(grey, "list", node(Role::ListBox, Rect::new(0, 0, 50, 50)));
        let under = t.push(list, 0, row());
        let mut unplaced = row();
        unplaced.clear_bounds();
        let unplaced = t.push(ROOT, 1, unplaced);
        let live = t.push(ROOT, 2, row());
        for id in [under, unplaced] {
            let n = t.get(id).unwrap();
            assert!(!n.supports_action(Action::Click), "{id:?} offers no click");
            assert!(!n.supports_action(Action::Focus), "{id:?} offers no focus");
        }
        assert!(t.get(live).unwrap().supports_action(Action::Click));
    }

    #[test]
    fn a_button_is_named_without_its_access_key_marker() {
        let n = button(Rect::new(0, 0, 75, 23), "&Apply", true, false);
        assert_eq!(n.label(), Some("Apply"));
        assert_eq!(n.role(), Role::Button);
        assert!(n.supports_action(Action::Focus));
        assert!(n.supports_action(Action::Click), "a reader can press it");
        let n = button(Rect::new(0, 0, 75, 23), "&Apply", false, false);
        assert!(n.is_disabled());
        assert!(!n.supports_action(Action::Focus));
        assert!(!n.supports_action(Action::Click));
    }

    #[test]
    fn the_second_update_carries_only_what_changed() {
        let tree = |label: &str| {
            let mut t = Tree::window("T", (10, 10));
            t.push(ROOT, "a", named(Role::Button, Rect::new(0, 0, 5, 5), "A"));
            t.push(ROOT, "b", named(Role::Button, Rect::new(5, 0, 5, 5), label));
            t
        };
        let mut p = Published::default();
        let first = p.update(tree("B"));
        assert_eq!(first.nodes.len(), 3);
        assert!(first.tree.is_some());
        let second = p.update(tree("B2"));
        assert_eq!(second.nodes.len(), 1);
        assert_eq!(second.nodes[0].1.label(), Some("B2"));
        assert!(second.tree.is_none());
        p.reset();
        assert_eq!(p.update(tree("B2")).nodes.len(), 3);
    }

    #[test]
    fn a_question_that_comes_up_without_the_keyboard_is_spoken_until_it_had_it_once() {
        let tree = |question: Option<&str>| {
            let mut t = Tree::window("Run As", (10, 10));
            if let Some(question) = question {
                t.ask(question.into());
            }
            t
        };
        let spoken = |update: &accesskit::TreeUpdate| {
            let live = update.nodes.iter().find(|(_, n)| n.live().is_some());
            live.and_then(|(_, n)| n.value().map(str::to_owned))
        };
        let asks = || tree(Some("Type it."));
        let mut p = Published::default();
        let (first, aloud) = p.update_waiting(asks(), true);
        assert_eq!(spoken(&first), None, "a first tree speaks nothing");
        let said =
            "Run As\nType it.\nThis window does not have the keyboard. Switch to it to answer.";
        let aloud = p.update(aloud.expect("a second tree"));
        assert_eq!(spoken(&aloud).as_deref(), Some(said));
        p.window_focus(true);
        assert!(p.update_waiting(asks(), false).1.is_none());
        p.window_focus(false);
        assert_eq!(spoken(&p.update_waiting(asks(), true).0), None, "left on purpose");
        let mut p = Published::default();
        p.update(asks());
        assert_eq!(spoken(&p.update_waiting(asks(), true).0).as_deref(), Some(said));
        let mut p = Published::default();
        let (_, aloud) = p.update_waiting(tree(None), true);
        assert_eq!(spoken(&p.update(aloud.expect("a second tree"))), None);
    }

    #[test]
    fn a_caret_maps_onto_its_run_and_the_line_break() {
        let value = "ab\ncd";
        let lines = [
            Line { text: "ab", start: 0, rect: Rect::new(0, 0, 20, 13), hard_break: true },
            Line { text: "cd", start: 3, rect: Rect::new(0, 13, 20, 13), hard_break: false },
        ];
        assert_eq!(value.len(), 5);
        let ids = [NodeId(10), NodeId(11)];
        assert_eq!(position(&lines, &ids, 2).node, NodeId(10));
        assert_eq!(position(&lines, &ids, 2).character_index, 2);
        assert_eq!(position(&lines, &ids, 3).node, NodeId(11));
        assert_eq!(position(&lines, &ids, 3).character_index, 0);
        assert_eq!(position(&lines, &ids, 5).character_index, 2);
    }

    #[test]
    fn an_offset_in_lines_left_out_is_the_start_of_the_run_after_them() {
        let line =
            |text, start| Line { text, start, rect: Rect::new(0, 0, 20, 13), hard_break: true };
        // "ab\n", then bytes 3..9 in rows with no run, then "cd\n".
        let lines = [line("ab", 0), line("cd", 9)];
        let ids = [NodeId(10), NodeId(11)];
        let at = |b| {
            let p = position(&lines, &ids, b);
            (p.node, p.character_index)
        };
        assert_eq!(at(2), (ids[0], 2), "the first line's break");
        for b in 3..=9 {
            assert_eq!(at(b), (ids[1], 0), "byte {b}");
        }
        assert_eq!(at(20), (ids[1], 2), "past every line, the end of the last");
    }

    #[test]
    fn a_readers_selection_comes_back_in_the_bytes_of_the_value() {
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let line = |text, start, hard_break| Line {
            text,
            start,
            rect: Rect::new(2, 2, 90, 13),
            hard_break,
        };
        let lines = [line("n\u{e9}", 0, true), line("a\u{f1}b", 4, false)];
        let published = |role| {
            let mut t = Tree::window("T", (100, 100));
            let edit = t.push(ROOT, "e", node(role, Rect::new(0, 0, 100, 100)));
            text_runs(&mut t, edit, &lines, &text, 11, 1, 7);
            let sel = *t.get(edit).unwrap().text_selection().unwrap();
            let mut p = Published::default();
            p.update(t);
            (p, edit, sel)
        };
        let (mut p, edit, sel) = published(Role::MultilineTextInput);
        assert_eq!(p.selected(edit, sel), Some((1, 7)), "from the first run into the second");
        let mut left = Tree::window("T", (100, 100));
        left.push(ROOT, "e", node(Role::MultilineTextInput, Rect::new(0, 0, 100, 100)));
        p.update(left);
        assert_eq!(p.selected(edit, sel), None, "the runs are gone");
        let (p, edit, sel) = published(Role::PasswordInput);
        assert_eq!(p.selected(edit, sel), None, "a password's bullets");
    }

    #[test]
    fn runs_carry_their_characters_and_the_selection() {
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut t = Tree::window("T", (100, 100));
        let edit = t.push(ROOT, "e", node(Role::MultilineTextInput, Rect::new(0, 0, 100, 100)));
        let lines = [
            Line { text: "hi", start: 0, rect: Rect::new(2, 2, 90, 13), hard_break: true },
            Line { text: "", start: 3, rect: Rect::new(2, 15, 90, 13), hard_break: false },
        ];
        text_runs(&mut t, edit, &lines, &text, 11, 0, 3);
        let e = t.get(edit).unwrap();
        let runs = e.children().to_vec();
        assert_eq!(runs.len(), 2);
        let first = t.get(runs[0]).unwrap();
        assert_eq!(first.value(), Some("hi\n"));
        assert_eq!(first.character_lengths(), &[1, 1, 1]);
        let sel = e.text_selection().unwrap();
        assert_eq!(sel.anchor.node, runs[0]);
        assert_eq!(sel.focus.node, runs[1]);
        assert_eq!(sel.focus.character_index, 0);
    }

    #[test]
    fn a_right_to_left_runs_characters_step_leftwards_where_they_draw() {
        crate::pins::fonts();
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let m = |s: &str| text.measure(s, false, 11) as f32;
        let p = places(&text, "ab سل", false, 11);
        assert_eq!(p[..3], [(0.0, m("a")), (m("a"), m("b")), (m("ab"), m(" "))]);
        let (sin, lam) = (p[3], p[4]);
        assert_eq!(sin.0 + sin.1, m("ab سل"), "س at the line's right end");
        assert_eq!(lam.0 + lam.1, sin.0, "ل left of it");
        assert_eq!(lam.0, m("ab "));
        assert_eq!(places(&text, "ab", false, 11), [(0.0, m("a")), (m("a"), m("b"))]);
    }

    #[test]
    fn a_readers_adapter_gets_each_characters_box_and_hits_it() {
        let mut t = Tree::window("T", (200, 100));
        let edit = t.push(ROOT, "e", node(Role::MultilineTextInput, Rect::new(0, 0, 200, 100)));
        let line = |text, start, y, places| Placed {
            parent: edit,
            line: Line { text, start, rect: Rect::new(10, y, 100, 12), hard_break: true },
            places,
            down: false,
        };
        let six = |xs: &[f32]| xs.iter().map(|&x| (x, 6.0)).collect::<Vec<_>>();
        let lines = [
            line("ab", 0, 0, vec![(0.0, 6.0), (6.0, 8.0)]),
            line("wxyz", 3, 20, six(&[18.0, 12.0, 6.0, 0.0])),
            // Right to left with a number in it: "AB " leftwards, then "12" left of it.
            line("AB 12", 8, 40, six(&[30.0, 24.0, 18.0, 6.0, 12.0])),
        ];
        placed_runs(&mut t, edit, &lines, 0, 0);
        let reader = accesskit_consumer::Tree::new(Published::default().update(t), true);
        let edit = (reader.state().root().children()).find(|n| n.locate().0 == edit).unwrap();
        let range_box = |from: usize, to: usize| {
            let at = |i| edit.text_position_from_global_usv_index(i).unwrap();
            let mut range = at(from).to_degenerate_range();
            range.set_end(at(to));
            let boxes = range.bounding_boxes();
            assert_eq!(boxes.len(), 1, "{from}..{to}: {boxes:?}");
            (boxes[0].x0, boxes[0].y0, boxes[0].x1, boxes[0].y1)
        };
        assert_eq!(range_box(1, 2), (16.0, 0.0, 24.0, 12.0));
        assert_eq!(
            range_box(3, 4),
            (28.0, 20.0, 34.0, 32.0),
            "a right-to-left line's first character at its right"
        );
        assert_eq!(range_box(4, 6), (16.0, 20.0, 28.0, 32.0), "x and y");
        assert_eq!(
            range_box(7, 8),
            (10.0, 20.0, 10.0, 32.0),
            "the line break at the line's left end"
        );
        assert_eq!(range_box(8, 10), (34.0, 40.0, 46.0, 52.0), "A and B");
        assert_eq!(range_box(11, 13), (16.0, 40.0, 28.0, 52.0), "1 and 2");
        let hit =
            |x, y| (edit.text_position_at_point(accesskit::Point::new(x, y))).to_global_usv_index();
        assert_eq!(hit(20.0, 5.0), 1);
        assert_eq!(hit(12.0, 25.0), 6);
        assert_eq!(hit(18.0, 45.0), 11);
        assert_eq!(hit(43.0, 45.0), 8);
    }

    #[test]
    fn an_emoji_sequence_is_one_character_of_its_run() {
        crate::pins::fonts();
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut t = Tree::window("T", (100, 100));
        let edit = t.push(ROOT, "e", node(Role::MultilineTextInput, Rect::new(0, 0, 100, 100)));
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let value = format!("a{family}b");
        let lines =
            [Line { text: &value, start: 0, rect: Rect::new(2, 2, 90, 13), hard_break: false }];
        let after = 1 + family.len();
        text_runs(&mut t, edit, &lines, &text, 11, after, after);
        let e = t.get(edit).unwrap();
        let run = t.get(e.children()[0]).unwrap();
        assert_eq!(run.character_lengths(), &[1, family.len() as u8, 1]);
        let (a, fam) = (text.measure("a", false, 11), text.measure(family, false, 11));
        assert_eq!(run.character_positions(), Some(&[0.0, a as f32, (a + fam) as f32][..]));
        assert_eq!(
            run.character_widths(),
            Some(&[a as f32, fam as f32, text.measure("b", false, 11) as f32][..])
        );
        assert_eq!(e.text_selection().unwrap().focus.character_index, 2);
    }

    #[test]
    fn a_long_line_splits_into_linked_runs_that_keep_word_starts() {
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let mut t = Tree::window("T", (100, 100));
        let edit = t.push(ROOT, "e", node(Role::MultilineTextInput, Rect::new(0, 0, 100, 100)));
        let value = "word ".repeat(120);
        let lines =
            [Line { text: &value, start: 0, rect: Rect::new(2, 2, 5000, 13), hard_break: true }];
        text_runs(&mut t, edit, &lines, &text, 11, 300, 300);
        let runs = t.get(edit).unwrap().children().to_vec();
        assert_eq!(runs.len(), 3, "600 characters make three runs");
        let nodes: Vec<_> = runs.iter().map(|&r| t.get(r).unwrap()).collect();
        let joined: String = nodes.iter().map(|n| n.value().unwrap()).collect();
        assert_eq!(joined, format!("{value}\n"), "the runs hold the line in order");
        assert_eq!(nodes[0].value().unwrap().len(), 255, "a run ends after a space");
        for (k, n) in nodes.iter().enumerate() {
            assert!(n.value().unwrap().chars().count() <= 256);
            assert_eq!(n.word_starts().first(), Some(&0), "run {k} starts a word");
            assert_eq!(n.word_starts().len(), n.value().unwrap().len() / 5);
            assert_eq!(n.previous_on_line(), (k > 0).then(|| runs[k - 1]));
            assert_eq!(n.next_on_line(), runs.get(k + 1).copied());
        }
        let (a, b) = (nodes[0].bounds().unwrap(), nodes[1].bounds().unwrap());
        assert_eq!(b.x0, a.x1, "the second run starts where the first ends");
        let caret = t.get(edit).unwrap().text_selection().unwrap().focus;
        assert_eq!((caret.node, caret.character_index), (runs[1], 45));
    }

    #[test]
    fn a_long_right_to_left_line_or_column_splits_along_its_places() {
        let value = "a".repeat(300);
        let runs = |places: Vec<(f32, f32)>, rect: Rect, down: bool| {
            let mut t = Tree::window("T", (100, 100));
            let doc = t.push(ROOT, "d", node(Role::Document, rect));
            let line = Placed {
                parent: doc,
                line: Line { text: &value, start: 0, rect, hard_break: false },
                places,
                down,
            };
            placed_runs(&mut t, doc, &[line], 0, 0);
            let ids = t.get(doc).unwrap().children().to_vec();
            (ids.iter()).map(|&id| t.get(id).unwrap().clone()).collect::<Vec<_>>()
        };
        let leftwards = (0..300).map(|i| ((299 - i) as f32 * 2.0, 2.0)).collect();
        let rtl = runs(leftwards, Rect::new(10, 0, 600, 12), false);
        let bounds: Vec<_> = rtl.iter().map(|n| n.bounds().unwrap()).collect();
        assert_eq!(
            (bounds[0].x0, bounds[0].x1),
            (100.0, 610.0),
            "the first 255 characters at the right"
        );
        assert_eq!((bounds[1].x0, bounds[1].x1), (10.0, 100.0), "the rest left of them");
        assert_eq!(
            rtl[0].character_positions().unwrap()[0],
            0.0,
            "the first character at the first run's right"
        );
        assert_eq!(rtl[1].character_positions().unwrap()[44], 88.0);
        assert!(
            (rtl.iter()).all(|n| n.text_direction() == Some(TextDirection::RightToLeft)),
            "a line stepping left reads right to left"
        );
        let downwards = (0..300).map(|i| (i as f32 * 2.0, 2.0)).collect();
        let column = runs(downwards, Rect::new(5, 20, 12, 600), true);
        let bounds: Vec<_> = column.iter().map(|n| n.bounds().unwrap()).collect();
        assert_eq!(
            (bounds[0].x0, bounds[0].y0, bounds[0].x1, bounds[0].y1),
            (5.0, 20.0, 17.0, 530.0)
        );
        assert_eq!(
            (bounds[1].x0, bounds[1].y0, bounds[1].x1, bounds[1].y1),
            (5.0, 530.0, 17.0, 620.0)
        );
        assert!((column.iter()).all(|n| n.text_direction() == Some(TextDirection::TopToBottom)));
    }
}
