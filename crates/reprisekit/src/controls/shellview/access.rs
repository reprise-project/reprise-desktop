use super::details::DetailsRows;
use super::layout::cell_parts;
use super::rename::rename_rect;
use super::{Layout, Mode, ShellView};
use crate::access::{self, Tree, accesskit};
use crate::classic::widgets;
use crate::controls::listview;
use crate::raster::Rect;
use crate::text::TextRenderer;
use accesskit::{NodeId, Role};

/// The part of `lay.body` the cells show in: below the header in Details.
pub(super) fn cells_area(sv: &ShellView, lay: &Layout) -> Rect {
    let b = lay.body;
    match sv.mode {
        Mode::Details => {
            let head = lay.controls.list_header;
            Rect::new(b.x, b.y + head, b.width, (b.height - head).max(0))
        }
        _ => b,
    }
}

/// The shell view's `access` part, the same in every mode but for Details' column headers
/// ([`listview::ListView::access_header`]) before it: a list named `name` (the folder it
/// shows) with one option per entry in view, plus the focused entry and the one being
/// renamed, each named by its name, described by its Details columns ("Size: 2 KB, Type: Text
/// Document") and placed in the set by its index, the selected ones marked. The
/// entries of a group sit in a group node named by its title, so a reader says the group as the
/// focus enters it. The list's bounds are the cells' area, so a focused entry scrolled out lies
/// outside them, where a reader can ask to scroll it in ([`reveal`]). A rename in progress is a text
/// input, and a [`super::Note`] its text and button. Returns the node that has the focus: the rename field, else the focused entry, else the list.
#[allow(clippy::too_many_arguments)]
pub fn access(
    sv: &ShellView,
    lay: &Layout,
    text: &TextRenderer,
    px: u32,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
    name: &str,
) -> NodeId {
    if sv.mode == Mode::Details {
        let (lv, lv_lay) = super::details::details_in(sv, lay);
        lv.access_header(&lv_lay, tree, parent, (&key, "header"));
    }
    let area = cells_area(sv, lay);
    let mut n = access::titled(Role::ListBox, area, name);
    n.set_multiselectable();
    access::focusable(&mut n, true);
    n.set_size_of_set(sv.entries.len());
    let id = tree.push(parent, key, n);
    let rows = DetailsRows(&sv.entries, &sv.fields);
    let mut focus = id;
    let renamed = sv.edit.as_ref().map(|(k, _)| *k);
    let published = |i: usize| {
        sv.selection.focus == Some(i)
            || renamed == Some(i)
            || lay.cells.get(i).is_some_and(|c| c.intersects(area))
    };
    let shown: Vec<usize> = (0..sv.entries.len()).filter(|&i| published(i)).collect();
    let heads = groups_of(sv, lay, area, &shown);
    let mut under = (usize::MAX, id);
    for i in shown {
        let e = &sv.entries[i];
        let parent = match heads.iter().find(|h| h.span.contains(&i)) {
            Some(h) if under.0 != h.span.start => {
                let g = access::titled(Role::Group, h.bounds, &sv.groups[h.index].title);
                under = (h.span.start, tree.push(id, ("group", h.index), g));
                under.1
            }
            Some(_) => under.1,
            None => id,
        };
        let mut o = accesskit::Node::new(Role::ListBoxOption);
        o.set_label(e.name.as_str());
        let rest: Vec<String> = sv
            .columns
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(k, c)| {
                let v = listview::Rows::cell(&rows, i, k);
                (!v.is_empty()).then(|| format!("{}: {v}", c.title))
            })
            .collect();
        if !rest.is_empty() {
            o.set_description(rest.join(", "));
        }
        o.set_selected(sv.selection.is(i));
        o.set_position_in_set(i);
        if let Some(&cell) = lay.cells.get(i) {
            // A reader clicks the middle, which in a tile's cell can lie past a short name.
            let r = match sv.mode {
                Mode::Tiles => cell_parts(sv, lay, i, text, px)[0],
                _ => cell,
            };
            o.set_bounds(access::row_bounds(area, r));
        }
        let oid = tree.push(parent, e.id, o);
        if sv.selection.focus == Some(i) {
            focus = oid;
        }
        if let Some((k, edit)) = &sv.edit
            && *k == i
        {
            let r = rename_rect(sv, lay, i, text, px).unwrap_or_default();
            focus = widgets::access_edit(edit, 0, false, r, true, text, px, tree, oid, "rename");
        }
    }
    super::note::access(sv, lay, text, px, tree, id);
    focus
}

/// A group with entries published: its index in `sv.groups`, the entries it covers, and its
/// bounds, its header and published cells within the cells' area.
struct Head {
    index: usize,
    span: std::ops::Range<usize>,
    bounds: Rect,
}

/// The groups of `shown`, each with its header.
fn groups_of(sv: &ShellView, lay: &Layout, area: Rect, shown: &[usize]) -> Vec<Head> {
    let ends = (sv.groups.iter().skip(1).map(|g| g.first)).chain([sv.entries.len()]);
    (sv.groups.iter().zip(ends).enumerate())
        .filter_map(|(index, (g, end))| {
            let span = g.first..end;
            let cells = (shown.iter().filter(|i| span.contains(i)))
                .filter_map(|&i| lay.cells.get(i))
                .fold(Rect::default(), |a, c| a.join(c));
            if cells.is_empty() {
                return None;
            }
            let head = lay.headers.get(index).copied().unwrap_or_default();
            let bounds = cells.join(&head.intersect(&area));
            Some(Head {
                index,
                span,
                bounds,
            })
        })
        .collect()
}
