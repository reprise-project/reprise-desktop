use crate::access::{self, Tree, accesskit};
use crate::classic::widgets;
use crate::controls::arrange;
use crate::controls::calendar;
use crate::controls::colorbutton;
use crate::controls::combo;
use crate::controls::hotkey;
use crate::controls::iconlist;
use crate::controls::listbox;
use crate::controls::multiedit;
use crate::controls::timefield;
use crate::controls::treeview;
use crate::controls::updown;
use crate::raster::Rect;
use crate::text::TextRenderer;
use crate::trackbar;
use accesskit::{NodeId, Role};

use crate::textedit::mask::BULLET;

use super::field::visible_from;
use super::layout::{check_parts, choice_area, icon_list_layout, radio_parts};
use super::{Control, Form, Indent};

/// The most between an up-down and the label of its unit.
const UNIT_GAP: i32 = 8;

impl Form {
    /// Each control is inside the group box whose rect holds it. A field without a name is labelled
    /// by the static text before it (a note under a check box only names a field under or beside
    /// it), else by the check box or radio left of it on its row. Decoration is left out. Returns
    /// the focused node.
    pub fn access(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> Option<NodeId> {
        match &self.fit {
            Some(fit) => fit.access(self, tree, parent, text, px),
            None => self.access_in(tree, parent, None, text, px),
        }
    }

    /// [`Form::access`] for a scrolled form: the controls it scrolls go under the scroll view node
    /// `view`, cut to the view, and the ones it keeps under `parent`.
    pub fn access_in(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        view: Option<NodeId>,
        text: &TextRenderer,
        px: u32,
    ) -> Option<NodeId> {
        self.access_only(tree, parent, view, text, px, &|_| true)
    }

    /// [`Form::access_in`] with only the items `keep` passes.
    pub fn access_only(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        view: Option<NodeId>,
        text: &TextRenderer,
        px: u32,
        keep: &dyn Fn(&super::Item) -> bool,
    ) -> Option<NodeId> {
        if let Some(question) = self.question() {
            tree.ask(question);
        }
        let mut groups: Vec<(Rect, NodeId)> = Vec::new();
        let mut clip: Option<(usize, Rect)> = None;
        let mut label: Option<NodeId> = None;
        // An indented label names only a field indented with it or beside it on its row.
        let mut noted: Option<Rect> = None;
        let mut beside: Option<(NodeId, accesskit::Rect, NodeId)> = None;
        let mut radios: Option<(&str, Option<NodeId>)> = None;
        let mut spun: Option<(NodeId, Rect)> = None;
        let mut focus = None;
        let cm = self.rendered.controls.get();
        let text = text.dialog(self.font);
        let room = std::cell::OnceCell::new();
        let choice = || self.choice_text(text, px, &room);
        for (i, it) in self.items.iter().enumerate() {
            if let Some((from, c)) = clip.take() {
                tree.clip(from, c);
            }
            if !keep(it) {
                continue;
            }
            clip = self.clip_of(it).map(|c| (tree.pushed(), c));
            let r = self.at(it);
            let within = |g: &Rect| {
                g.contains(r.x, r.y) && r.right() <= g.right() && r.bottom() <= g.bottom()
            };
            // A kept control stays out of the groups the view scrolls under it.
            let kept = self.view.is_some_and(|v| v.keep.contains(&it.id));
            let up = (groups.iter().rev())
                .find(|(g, _)| !kept && within(g))
                .map_or(if kept { parent } else { view.unwrap_or(parent) }, |(_, id)| *id);
            let key = it.id;
            let above = label.filter(|_| {
                noted.is_none_or(|l| {
                    it.indent == Indent::UnderCheck
                        || (l.y < r.bottom() && r.y < l.bottom() && r.x >= l.right())
                })
            });
            let (target, bare) = match &it.control {
                Control::Label { text: t, enabled, .. } => {
                    let n = access::static_text(r, &spoken(it).unwrap_or_default(), *enabled);
                    let id = match it.told {
                        0 => tree.push(up, key, said(it, n)),
                        told => tree.push(up, (key, told), said(it, n)),
                    };
                    if let Some((spin, s)) = spun.take()
                        && r.y < s.bottom()
                        && s.y < r.bottom()
                        && (0..=UNIT_GAP).contains(&(r.x - s.right()))
                        && let (Some(unit), Some(n)) = (spoken(it), tree.get_mut(spin))
                    {
                        n.set_description(unit);
                    }
                    label = (!t.is_empty()).then_some(id);
                    noted = (it.indent == Indent::UnderCheck).then_some(r);
                    continue;
                }
                Control::Lines(_) | Control::GreyedLines(_) => {
                    let enabled = matches!(it.control, Control::Lines(_));
                    let n = access::static_text(r, &spoken(it).unwrap_or_default(), enabled);
                    label = Some(tree.push(up, key, said(it, n)));
                    noted = None;
                    continue;
                }
                Control::Group { title, enabled } => {
                    let mut n = access::named(Role::Group, r, title);
                    if !enabled {
                        n.set_disabled();
                    }
                    let id = tree.push(up, key, n);
                    groups.push((r, id));
                    label = None;
                    beside = None;
                    continue;
                }
                Control::Picture { .. } if it.name.is_some() => {
                    let name = it.name.as_deref().unwrap_or_default();
                    tree.push(up, key, access::named(Role::Image, r, name));
                    continue;
                }
                Control::Separator
                | Control::Rule
                | Control::Blank
                | Control::Picture { .. }
                | Control::Monitor(_)
                | Control::Spectrum
                | Control::Pie { .. }
                | Control::PieKey(_)
                | Control::Sample { .. }
                | Control::Clock(_) => continue,
                Control::Check { label: l, checked, enabled, mixed } => {
                    let b = choice_area(check_parts(
                        it,
                        i,
                        r,
                        l,
                        &self.rendered.controls.get(),
                        &choice(),
                    ));
                    let l = &l.replace('\n', " ");
                    let state = match (mixed, checked) {
                        (Some(true), _) => accesskit::Toggled::Mixed,
                        (_, c) => (*c).into(),
                    };
                    let n = access::toggle(Role::CheckBox, b, l, state, *enabled);
                    (tree.push(up, key, renamed(it, n)), None)
                }
                Control::Radio { label: l, checked, enabled, group } => {
                    if radios.is_none_or(|(g, _)| g != *group) {
                        // Orca says the name at every arrow, so a paragraph there is none.
                        let caption = above.filter(|_| {
                            let before = self.items[..i].last().map(|p| &p.control);
                            matches!(before, Some(Control::Label { .. }))
                        });
                        let named = |by| {
                            let mut n = accesskit::Node::new(Role::RadioGroup);
                            n.push_labelled_by(by);
                            tree.push(up, ("radios", group), n)
                        };
                        radios = Some((group, caption.map(named)));
                    }
                    let up = radios.and_then(|(_, node)| node).unwrap_or(up);
                    let b = choice_area(radio_parts(
                        it,
                        i,
                        r,
                        l,
                        &self.rendered.controls.get(),
                        &choice(),
                    ));
                    let n = access::toggle(Role::RadioButton, b, l, (*checked).into(), *enabled);
                    (tree.push(up, key, renamed(it, n)), None)
                }
                Control::Button { label: l, enabled, .. } => {
                    let mut n = access::button(r, l, *enabled, self.ringed(i));
                    if it.shield {
                        n.set_description(tr!("shield-button-description"));
                    }
                    (tree.push(up, key, renamed(it, n)), None)
                }
                Control::Link { label: l, enabled, .. } => {
                    let mut n = access::titled(Role::Link, r, l);
                    access::focusable(&mut n, *enabled);
                    if it.shield {
                        n.set_description(tr!("shield-button-description"));
                    }
                    (tree.push(up, key, n), None)
                }
                Control::IconList(l) => {
                    let lay = icon_list_layout(l.flow, it.grows, r, &cm);
                    let (id, focus) = iconlist::access(l, &lay, tree, up, key);
                    (focus, Some(id))
                }
                Control::Arrange(a) => {
                    let lay = arrange::layout(r, a);
                    let id = arrange::access(a, &lay, tree, up, key);
                    (id, Some(id))
                }
                Control::Memo(memo) => {
                    let m = memo.metrics(px, &cm, self.units());
                    let lay = multiedit::layout(text, &m, &memo.edit, r, 1);
                    let id = multiedit::access(
                        &memo.edit,
                        self.memo_view_1x(memo),
                        &lay,
                        &m,
                        text,
                        tree,
                        up,
                        key,
                    );
                    (id, Some(id))
                }
                Control::Edit { edit, first, enabled } => {
                    // `first` counts in what is drawn: in the bullets only while they are.
                    let from = match (edit.is_masked(), visible_from(edit, first)) {
                        (true, _) => first.get(),
                        (false, from) if edit.is_secret() => {
                            edit.text()[..from].chars().count() * BULLET.len()
                        }
                        (false, from) => from,
                    };
                    let id = widgets::access_edit(edit, from, r, *enabled, text, px, tree, up, key);
                    (id, Some(id))
                }
                Control::Combo(c) => {
                    let lay = self.combo_layout(i, c, r);
                    let target = combo::access(c, &lay, text, px, tree, up, key, None);
                    if self.focus == Some(i) {
                        c.visited.set(true);
                    } else if !c.visited.get()
                        && let Some(list) = tree.get_mut(Tree::id_of(Tree::id_of(up, key), "list"))
                    {
                        // Orca goes to a list whose picked row changes, but not to a closed combo.
                        list.set_role(Role::GenericContainer);
                    }
                    self.access_completion(i, tree, Tree::id_of(up, key));
                    (target, Some(Tree::id_of(up, key)))
                }
                Control::ListBox { list, .. } => {
                    let lay = listbox::layout(list, r, &self.rendered.controls.get());
                    let target = listbox::access(list, &lay, tree, up, key);
                    (target, Some(Tree::id_of(up, key)))
                }
                Control::Tree(tv) => {
                    let lay = treeview::layout_without_text(tv, r, &self.rendered.controls.get());
                    let target = treeview::access_unlabelled(tv, &lay, text, px, tree, up, key);
                    (target, Some(Tree::id_of(up, key)))
                }
                Control::UpDown(u) => {
                    let cm = self.rendered.controls.get();
                    let id = updown::access(
                        u,
                        &updown::layout_for(u, r, &cm, self.units()),
                        text,
                        px,
                        tree,
                        up,
                        key,
                    );
                    (id, Some(id))
                }
                Control::Progress { done, of, .. } => {
                    let mut n = access::node(Role::ProgressIndicator, r);
                    n.set_numeric_value(f64::from(*done));
                    n.set_min_numeric_value(0.0);
                    n.set_max_numeric_value(f64::from(*of));
                    let id = tree.push(up, key, n);
                    (id, Some(id))
                }
                Control::TrackBar(t) => {
                    let lay = self.track_layout(t, r);
                    let id = trackbar::access(t, &lay, tree, up, key);
                    (id, Some(id))
                }
                Control::Color(b) => {
                    let target = colorbutton::access(b, r, self.units(), tree, up, key);
                    (target, Some(Tree::id_of(up, key)))
                }
                Control::Calendar(cal) => {
                    let lay = calendar::layout(r, &self.rendered.controls.get());
                    let id = calendar::field_access(cal, &lay, tree, up, key);
                    (id, Some(id))
                }
                Control::Time(tf) => {
                    let cm = self.rendered.controls.get();
                    let lay = timefield::layout(r, &cm);
                    let id = timefield::access(tf, &lay, text, px, tree, up, key);
                    (id, Some(id))
                }
                Control::HotKey(h) => {
                    let focused = self.focus == Some(i);
                    let id = hotkey::access(h, hotkey::layout(r), focused, text, px, tree, up, key);
                    (id, Some(id))
                }
            };
            let row = beside
                .filter(|(_, b, g)| {
                    let f = access::bounds(r);
                    *g == up && b.y0 < f.y1 && f.y0 < b.y1 && f.x0 >= b.x1
                })
                .map(|(id, _, _)| id);
            let edit = matches!(&it.control, Control::Combo(c) if c.edit.is_some())
                .then(|| bare.map(|b| Tree::id_of(b, "edit")))
                .flatten();
            for n in [bare, edit].into_iter().flatten() {
                let Some(n) = tree.get_mut(n) else { continue };
                match (it.name.as_deref(), above.or(row)) {
                    (Some(name), _) => n.set_label(name),
                    (None, Some(l)) => n.push_labelled_by(l),
                    (None, None) => {}
                }
            }
            if let Some(n) = bare.and_then(|b| tree.get_mut(b))
                && let Some(Control::Label { text, .. }) =
                    it.value.and_then(|id| self.item(id)).map(|v| &v.control)
            {
                n.set_value(text.as_str());
                // AT-SPI hears only a slider's number, a position here, and its description.
                let end = text
                    .find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
                    .unwrap_or(text.len());
                let unit = match text[..end].replace(',', ".").parse() {
                    Ok(number) => {
                        n.set_numeric_value(number);
                        // Orca says how many percent of its range a number is, but for an empty one.
                        n.set_min_numeric_value(number);
                        n.set_max_numeric_value(number);
                        text[end..].trim_start()
                    }
                    Err(_) => {
                        n.clear_numeric_value();
                        text
                    }
                };
                if !unit.is_empty() {
                    n.set_description(unit);
                }
            }
            spun = matches!(it.control, Control::UpDown(_)).then_some((target, r));
            label = None;
            beside = (matches!(it.control, Control::Check { .. } | Control::Radio { .. }))
                .then(|| Some((target, tree.get(target)?.bounds()?, up)))
                .flatten();
            if self.focus == Some(i) {
                focus = Some(target);
            }
        }
        if let Some((from, c)) = clip {
            tree.clip(from, c);
        }
        focus
    }

    /// See [`Form::set_question`].
    fn question(&self) -> Option<String> {
        let texts = self.question.iter().filter_map(|id| spoken(self.item(id)?));
        (!self.question.is_empty()).then(|| texts.collect::<Vec<_>>().join("\n"))
    }
}

/// An [`Item::named`](super::Item::named) name replaces the control's own, and its tip describes it.
fn renamed(it: &super::Item, mut n: accesskit::Node) -> accesskit::Node {
    if let Some(name) = &it.name {
        n.set_label(name.as_str());
    }
    if let Some(why) = &it.tip {
        n.set_description(why.as_str());
    }
    n
}

/// A text item as a reader hears it: by its [`Item::named`](super::Item::named) name, or the whole
/// of a label that its host cut short.
fn spoken(it: &super::Item) -> Option<String> {
    let own = match &it.control {
        Control::Label { text, .. } => {
            it.tip.clone().unwrap_or_else(|| crate::text::split_mnemonic(text).0)
        }
        // An `&` in a note is no access key.
        Control::Lines(lines) | Control::GreyedLines(lines) => lines.join(" "),
        Control::ListBox { list, .. } => list.items.join("\n"),
        _ => return None,
    };
    Some(it.name.clone().unwrap_or(own))
}

fn said(it: &super::Item, mut n: accesskit::Node) -> accesskit::Node {
    if it.live {
        n.set_live(accesskit::Live::Polite);
    }
    n
}
