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

use std::borrow::Cow;

use crate::textedit::mask::BULLET;

use super::field::visible_from;
use super::layout::{check_parts, choice_area, icon_list_layout, radio_parts};
use super::{Control, Form, Indent};

impl Form {
    /// The form's `access` part: one node per control under `parent`, each inside the group box
    /// whose rect holds it. A field without a name is labelled by the static text before it (a
    /// note under a check box only when the field sits under it too or beside it), else by the
    /// check box or radio just before it, left of it on its row in the same group (a "Lock after
    /// [5] minutes" line). An editable combo's field carries its combo's name. Decoration is left
    /// out. Returns the node that has the focus.
    pub fn access(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        text: &TextRenderer,
        px: u32,
    ) -> Option<NodeId> {
        self.access_in(tree, parent, None, text, px)
    }

    /// [`Form::access`] for a form scrolled under a [`View`](super::View): the controls it
    /// scrolls go under `view`, the scroll view node a host made for it, when there is one, and
    /// the ones it keeps under `parent`. A scrolled control's nodes are cut to the view.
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

    /// [`Form::access_in`] with only the items `keep` passes, as [`draw_only`](super::draw_only)
    /// draws them.
    pub fn access_only(
        &self,
        tree: &mut Tree,
        parent: NodeId,
        view: Option<NodeId>,
        text: &TextRenderer,
        px: u32,
        keep: &dyn Fn(&super::Item) -> bool,
    ) -> Option<NodeId> {
        let mut groups: Vec<(Rect, NodeId)> = Vec::new();
        let mut clip: Option<(usize, Rect)> = None;
        let mut label: Option<NodeId> = None;
        // The label's rect when it is indented under a check box: it names only a field indented
        // with it or beside it on its row.
        let mut noted: Option<Rect> = None;
        let mut beside: Option<(NodeId, accesskit::Rect, NodeId)> = None;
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
                .map_or(
                    if kept { parent } else { view.unwrap_or(parent) },
                    |(_, id)| *id,
                );
            let key = (it.id, i);
            let (target, bare) = match &it.control {
                Control::Label {
                    text: t, enabled, ..
                } => {
                    let n = match &it.tip {
                        Some(whole) => access::static_text(r, whole, *enabled),
                        None => access::label(r, t, *enabled),
                    };
                    let id = tree.push(up, key, said(it, n));
                    label = (!t.is_empty()).then_some(id);
                    noted = (it.indent == Indent::UnderCheck).then_some(r);
                    continue;
                }
                Control::Lines(lines) | Control::GreyedLines(lines) => {
                    let enabled = matches!(it.control, Control::Lines(_));
                    // Drawn as written: an `&` in it is no access key.
                    let n = access::static_text(r, &lines.join(" "), enabled);
                    label = Some(tree.push(up, key, said(it, n)));
                    noted = None;
                    continue;
                }
                Control::GroupTitle(t) => {
                    label = Some(tree.push(up, key, access::label(r, t, true)));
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
                Control::Check {
                    label: l,
                    checked,
                    enabled,
                    mixed,
                } => {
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
                    let mut n = access::toggle(Role::CheckBox, b, l, state, *enabled);
                    if let Some(why) = &it.tip {
                        n.set_description(why.as_str());
                    }
                    (tree.push(up, key, renamed(it, n)), None)
                }
                Control::Radio {
                    label: l,
                    checked,
                    enabled,
                    ..
                } => {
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
                Control::Button {
                    label: l, enabled, ..
                } => {
                    let mut n = access::button(r, l, *enabled, self.ringed(i));
                    if it.shield {
                        n.set_description(tr!("shield-button-description"));
                    }
                    (tree.push(up, key, renamed(it, n)), None)
                }
                Control::Link {
                    label: l, enabled, ..
                } => {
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
                Control::Edit {
                    edit,
                    first,
                    enabled,
                } => {
                    // A secret field reads out its bullets, never the value, even while drawn
                    // shown; `first` then counts in the value, so it moves onto the bullets.
                    let (shown, from) = if edit.is_secret() {
                        let from = match edit.is_shown() {
                            true => {
                                edit.text()[..visible_from(edit, first)].chars().count()
                                    * BULLET.len()
                            }
                            false => first.get(),
                        };
                        let masked = edit.masked();
                        let from = visible_from(&masked, &std::cell::Cell::new(from));
                        (Cow::Owned(masked), from)
                    } else {
                        (Cow::Borrowed(edit), visible_from(edit, first))
                    };
                    let id = widgets::access_edit(
                        &shown,
                        from,
                        edit.is_secret(),
                        r,
                        *enabled,
                        text,
                        px,
                        tree,
                        up,
                        key,
                    );
                    (id, Some(id))
                }
                Control::Combo(c) => {
                    let lay = self.combo_layout(i, c, r);
                    let target = combo::access_unlabelled(c, &lay, text, px, tree, up, key);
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
                    let id = colorbutton::access(b, r, tree, up, key);
                    (id, Some(id))
                }
                Control::Calendar(cal) => {
                    let lay = calendar::layout(r, &self.rendered.controls.get());
                    let id = calendar::field_access(cal, &lay, text, px, tree, up, key);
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
            let above = label.filter(|_| {
                noted.is_none_or(|l| {
                    it.indent == Indent::UnderCheck
                        || (l.y < r.bottom() && r.y < l.bottom() && r.x >= l.right())
                })
            });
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
            }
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
}

/// `n` as a polite live region when `it` is [`live`](super::Item::live).
/// `n` under the item's [`Item::named`](super::Item::named) name, when it has one.
fn renamed(it: &super::Item, mut n: accesskit::Node) -> accesskit::Node {
    if let Some(name) = &it.name {
        n.set_label(name.as_str());
    }
    n
}

fn said(it: &super::Item, mut n: accesskit::Node) -> accesskit::Node {
    if it.live {
        n.set_live(accesskit::Live::Polite);
    }
    n
}
