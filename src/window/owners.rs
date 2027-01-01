use smithay::xwayland::X11Surface;

use crate::compositor::State;
use crate::xwayland::Managed;

use super::{DialogTag, Handle, Window, WindowId};

/// Visit windows below `root` owner-first, siblings in `children`'s order; iterative with a visited
/// set so parent cycles (X11 transients) are safe.
pub(super) fn walk_owned<T: Copy + Eq + std::hash::Hash, S: Copy>(
    root: T,
    state: S,
    mut children: impl FnMut(T) -> Vec<T>,
    mut visit: impl FnMut(T, S) -> S,
) {
    let mut seen = std::collections::HashSet::from([root]);
    let mut stack: Vec<(T, S)> = children(root).into_iter().rev().map(|k| (k, state)).collect();
    while let Some((w, owner_state)) = stack.pop() {
        if !seen.insert(w) {
            continue;
        }
        let s = visit(w, owner_state);
        stack.extend(children(w).into_iter().rev().map(|k| (k, s)));
    }
}

pub(super) fn owner_chain_has<T: Copy + Eq + std::hash::Hash>(
    w: T,
    owner: T,
    mut parent: impl FnMut(T) -> Option<T>,
) -> bool {
    let mut seen = std::collections::HashSet::from([w]);
    let mut at = w;
    while let Some(p) = parent(at) {
        if p == owner {
            return true;
        }
        if !seen.insert(p) {
            return false;
        }
        at = p;
    }
    false
}

/// The owner of `w` that has [`Window::no_size`], also behind one that its program never shows, as
/// Inno Setup's wizard has.
pub(crate) fn sizeless_owner<'a>(windows: &'a [Window], w: &Window) -> Option<&'a Window> {
    let parent = w.parent_handle()?;
    let behind = || windows.iter().find(|x| x.no_size() && x.x11_pid == w.x11_pid);
    (windows.iter().find(|x| x.handle() == parent).or_else(behind)).filter(|x| x.no_size())
}

/// [`State::prompt_rank`], the lowest first. A box that is no consent prompt ranks with its
/// program's other dialogs until a prompt waits behind it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PromptRank {
    None,
    Waits,
    Front,
}

impl State {
    pub fn parent_window(&self, w: WindowId) -> Option<WindowId> {
        let p = self.win(w)?.parent_handle()?;
        self.windows.iter().find(|x| x.handle() == p).map(|x| x.id)
    }

    /// The window that owns `w`: the first mapped one up its parent chain. An unmapped parent
    /// stands in for its own, as xdg-shell has it; a parent Reprise doesn't manage owns nothing.
    pub fn owner(&self, w: WindowId) -> Option<WindowId> {
        self.owner_from(self.win(w)?.parent_handle())
    }

    /// [`State::owner`] of a window whose parent is `parent`.
    pub(crate) fn owner_from(&self, mut parent: Option<Handle>) -> Option<WindowId> {
        for _ in 0..=self.windows.len() {
            let p = parent?;
            let win = self.windows.iter().find(|x| x.handle() == p)?;
            if win.mapped {
                return Some(win.id);
            }
            parent = win.parent_handle();
        }
        None
    }

    /// The form that has the task button of `owner`, one of [`Window::no_size`]: the first made, as
    /// they may come back in another order, and a splash screen or a tool window only alone.
    pub(crate) fn button_form(&self, owner: WindowId) -> Option<WindowId> {
        (self.windows.iter())
            .filter(|x| x.mapped && !x.override_redirect && x.x11_kind() == Managed::Normal)
            .filter(|x| sizeless_owner(&self.windows, x).is_some_and(|o| o.id == owner))
            .min_by_key(|x| (x.csd, x.x11().map(X11Surface::window_id)))
            .map(|x| x.id)
    }

    /// X11 `w` asks to be minimized: one of [`Window::no_size`] maps so, for its task button.
    pub(crate) fn map_minimized(&mut self, w: WindowId) {
        if let Some(win) = self.win_mut(w).filter(|x| !x.mapped && x.no_size()) {
            win.asked_minimized = true;
            win.last_frame = None;
            self.map_window(w);
        }
    }

    /// `w` maps: its owner of [`Window::no_size`] that was restored for it leaves it the button.
    pub(super) fn relieve_owner(&mut self, w: WindowId) {
        let owner = self.win(w).and_then(|x| sizeless_owner(&self.windows, x));
        if let Some(o) = owner.filter(|o| o.mapped && !o.minimized).map(|o| o.id) {
            self.unmap_window(o);
        }
    }

    /// Recompute every [`Window::owned`] after a window mapped, unmapped, went away or changed
    /// parent. A window whose answer changed gets its chrome and capabilities again; returns
    /// those windows.
    pub(crate) fn refresh_owned(&mut self) -> Vec<WindowId> {
        let changed: Vec<WindowId> = (self.windows.iter())
            .filter(|x| (self.owner(x.id).is_some() || x.over_dialog.is_some()) != x.owned)
            .map(|x| x.id)
            .collect();
        for &k in &changed {
            let has_owner = self.owner(k).is_some();
            let Some(win) = self.win_mut(k) else {
                continue;
            };
            win.owned = !win.owned;
            win.had_owner |= has_owner;
            self.resend_capabilities(k);
        }
        if !changed.is_empty() {
            self.redraw_taskbars();
        }
        changed
    }

    pub fn is_owner_of(&self, owner: WindowId, w: WindowId) -> bool {
        owner_chain_has(w, owner, |x| self.parent_window(x))
    }

    /// Whether `w` comes from the program behind `of`: `of` is up `w`'s parent chain, or both
    /// share a Wayland client or a host process.
    pub fn same_program_as(&self, w: WindowId, of: WindowId) -> bool {
        let client = |x| self.win(x).and_then(Window::wl_client).map(|c| c.id());
        let pid = |x| self.client_pid(x);
        self.is_owner_of(of, w)
            || client(w).is_some_and(|c| client(of) == Some(c))
            || pid(w).is_some_and(|p| pid(of) == Some(p))
    }

    pub fn stays_on_top(&self, w: WindowId) -> bool {
        let mut at = w;
        for _ in 0..=self.windows.len() {
            if self.win(at).is_some_and(|x| x.on_top) {
                return true;
            }
            match self.parent_window(at) {
                Some(p) => at = p,
                None => return false,
            }
        }
        false
    }

    pub fn set_on_top(&mut self, w: WindowId, on: bool) {
        let Some(win) = self.win_mut(w) else {
            return;
        };
        if on == win.on_top {
            return;
        }
        win.on_top = on;
        let tree = win.tree;
        self.redraw_changed(|s| {
            s.restack();
            s.scene.raise_to_top(tree);
            s.raise_children(w);
        });
        self.on_top_changed(w);
    }

    /// [`State::set_on_top`] as `w`'s own program asks, which brings it over no window of its layer
    /// that has the keyboard.
    pub(crate) fn ask_on_top(&mut self, w: WindowId, on: bool) {
        if self.win(w).is_none_or(|x| x.on_top == on) {
            return;
        }
        self.redraw_changed(|s| {
            s.set_on_top(w, on);
            s.stack_behind_focus(w);
        });
    }

    /// `w`'s program made it modal or not: one now modal over the focused window takes the focus,
    /// one no longer modal keeps it.
    pub(crate) fn modal_changed(&mut self, w: WindowId, modal: bool) {
        if self.focused == Some(w) {
            self.restack();
        }
        if modal
            && !self.desktop_locked()
            && let Some(f) = self.focused
            && self.modal_target(f) != f
        {
            self.focus_window(f);
        }
    }

    pub(crate) fn owned_by(&self, w: WindowId) -> Vec<WindowId> {
        let Some(own) = self.win(w).map(Window::handle) else {
            return Vec::new();
        };
        self.windows
            .iter()
            .filter(|x| x.mapped && x.parent_handle().as_ref() == Some(&own))
            .map(|x| x.id)
            .collect()
    }

    /// `w` and every window below it in an owner chain, mapped or not.
    pub(crate) fn with_chain_below(&self, w: WindowId) -> Vec<WindowId> {
        let links: Vec<(WindowId, Handle, Option<Handle>)> =
            (self.windows.iter()).map(|x| (x.id, x.handle(), x.parent_handle())).collect();
        let handle = |k: WindowId| links.iter().find(|l| l.0 == k).map(|l| l.1.clone());
        let mut all = vec![w];
        walk_owned(
            w,
            (),
            |p| {
                let Some(h) = handle(p) else {
                    return Vec::new();
                };
                (links.iter()).filter(|l| l.2.as_ref() == Some(&h)).map(|l| l.0).collect()
            },
            |k, ()| all.push(k),
        );
        all
    }

    /// The window that takes the focus in `w`'s place: the dialog covering `w`, then the one
    /// covering that, until none does; `w` when none does. Past the first step each dialog is
    /// over the last in [`State::family_cmp`]'s order, so the walk ends; `seen` only guards it.
    pub fn modal_target(&self, w: WindowId) -> WindowId {
        let mut seen = std::collections::HashSet::from([w]);
        let mut at = w;
        while let Some(d) = self.covering(at) {
            if !seen.insert(d) {
                break;
            }
            at = d;
        }
        at
    }

    /// The window that takes the keyboard when `w` is picked from outside it: `w`, or the modal
    /// dialog covering it ([`State::modal_target`]), unless one of that one's
    /// [`State::boxes_of`] had the keyboard after it; then the last that did.
    pub(crate) fn last_holder(&self, w: WindowId) -> WindowId {
        let w = self.modal_target(w);
        let since = self.win(w).and_then(|x| x.keyboard_seq);
        (self.boxes_of(w))
            .filter(|d| d.keyboard_seq > since)
            .max_by_key(|d| d.keyboard_seq)
            .map_or(w, |d| d.id)
    }

    /// The newest of [`State::boxes_of`] `w`, whether or not it ever had the keyboard; an X11 menu
    /// or tooltip is none.
    pub(crate) fn newest_box(&self, w: WindowId) -> Option<WindowId> {
        (self.boxes_of(w)).filter(|d| !d.override_redirect).max_by_key(|d| d.map_seq).map(|d| d.id)
    }

    /// The windows `w` owns, directly or not, that can take the keyboard from it: left out is one
    /// hidden or rolled up, one that refuses input, and one that would leave `w` under a fullscreen
    /// window.
    fn boxes_of(&self, w: WindowId) -> impl Iterator<Item = &Window> {
        let shows_under_w = move |d: WindowId| {
            let mut at = d;
            for _ in 0..=self.windows.len() {
                match self.parent_window(at) {
                    Some(p) if !self.win(at).is_some_and(Window::hidden) => at = p,
                    _ => return false,
                }
                if at == w {
                    return true;
                }
            }
            false
        };
        (self.windows.iter())
            .filter(|d| d.mapped && !d.shaded && !d.refuses_input())
            .filter(move |d| d.id != w && shows_under_w(d.id) && !self.stays_under(w, d.id))
    }

    /// The order of `a` and `b` in their family, top last: an owned window over its owner; else,
    /// under the owner they share, the higher [`State::prompt_rank`], then the branch with the
    /// newest [`State::branch_seq`] on top, or the oldest where both wait.
    fn family_cmp(&self, a: WindowId, b: WindowId) -> std::cmp::Ordering {
        let chain = |w| {
            let mut v = vec![w];
            while let Some(p) = self.parent_window(*v.last().expect("w"))
                && !v.contains(&p)
            {
                v.push(p);
            }
            v
        };
        let (ca, cb) = (chain(a), chain(b));
        if ca.contains(&b) {
            return std::cmp::Ordering::Greater;
        }
        if cb.contains(&a) {
            return std::cmp::Ordering::Less;
        }
        let branch = |c: &[WindowId], other: &[WindowId]| {
            let top = c[c.iter().rposition(|x| !other.contains(x)).unwrap_or(0)];
            let (rank, seq) = (self.prompt_rank(top), self.branch_seq(top));
            let seq = if rank == PromptRank::Waits { u64::MAX - seq } else { seq };
            (rank, seq)
        };
        let seq = |w| self.win(w).map_or(0, |x| x.map_seq);
        (branch(&ca, &cb), seq(a), a.0).cmp(&(branch(&cb, &ca), seq(b), b.0))
    }

    /// How `w`, with the mapped windows it owns, directly or not, stands by the prompts in it.
    fn prompt_rank(&self, w: WindowId) -> PromptRank {
        let queued = self.windows.iter().any(|x| x.waits);
        (self.windows.iter())
            .filter(|x| x.id == w || (x.mapped && self.is_owner_of(w, x.id)))
            .map(|x| match x.waits {
                true => PromptRank::Waits,
                false if x.consent || queued && self.queues(x.id) => PromptRank::Front,
                false => PromptRank::None,
            })
            .max()
            .unwrap_or(PromptRank::None)
    }

    /// The newest map of `w` and the mapped modal boxes it owns, directly or not.
    fn branch_seq(&self, w: WindowId) -> u64 {
        (self.windows.iter())
            .filter(|x| x.id == w || (x.mapped && x.is_modal() && self.is_owner_of(w, x.id)))
            .map(|x| x.map_seq)
            .max()
            .unwrap_or(0)
    }

    /// The topmost modal dialog of `w`'s family (the windows under its [`State::home`],
    /// ordered by [`State::family_cmp`]) that covers it. A dialog covers its family, siblings
    /// included, as programs gate their input, but never an owner of its own. A modal `w` is
    /// covered only by a dialog over it, so of two modal siblings the later mapped, with the boxes
    /// each owns, is on top, and a consent prompt is over the app's own dialogs. A consent prompt
    /// and a prompt that is not modal (a job's progress box) stand beside the rest: only a dialog
    /// they own covers them. Nothing covers a prompt or its boxes but the boxes it owns, as programs
    /// gate a prompt's input (`stands_beside` of repriseapp).
    fn covering(&self, w: WindowId) -> Option<WindowId> {
        let me = self.win(w)?;
        let home = self.home(w);
        let beside = me.consent || (me.dialog_tag == DialogTag::Prompt && !me.is_modal());
        let modal = me.is_modal();
        let mine = self.prompt_of(w);
        let other = |d| mine.is_some() && self.prompt_of(d) != mine;
        (self.windows.iter())
            .filter(|d| d.mapped && d.id != w && d.is_modal() && !other(d.id))
            .filter(|d| match beside {
                true => self.is_owner_of(w, d.id),
                false => {
                    self.home(d.id) == home
                        && !self.is_owner_of(d.id, w)
                        && (!modal || self.family_cmp(d.id, w).is_gt())
                }
            })
            .map(|d| d.id)
            .max_by(|&a, &b| self.family_cmp(a, b))
    }

    /// A mapped `w` given an owner stands as if it had mapped over that owner: its family is
    /// restacked in place, and a family holding the focus comes up as a click on the focused
    /// window brings it, the keyboard going to a modal box that now covers that window.
    pub fn on_parent_changed(&mut self, w: WindowId) {
        // Given a parent, `w` and the windows below it take their new home's desktop.
        if self.parent_window(w).is_some() {
            self.take_home_desktop(w);
        }
        self.refresh_prompt(w);
        self.ownership_changed(w);
        // An owner on another desktop or hidden takes a mapped `w` with it; losing it brings `w`
        // back.
        if let Some(tree) = self.win(w).filter(|x| x.mapped).map(|x| x.tree) {
            let shown = self.on_current_desktop(w) && !self.minimized_along_chain(w);
            if self.scene.enabled(tree) != shown {
                self.desktops_changed();
                if !self.desktop_locked() && self.focused.is_none() {
                    self.focus_top();
                }
            }
        }
        if !self.win(w).is_some_and(|x| x.mapped) || self.owner(w).is_none() {
            return;
        }
        let home = self.home(w);
        self.redraw_changed(|s| s.stack_family(home, w));
        if !self.desktop_locked()
            && let Some(f) = self.focused
            && self.home(f) == home
        {
            self.focus_window(f);
        }
    }

    /// Frames, capabilities and the session follow a change of `w`'s parent or dialog tag.
    pub(crate) fn ownership_changed(&mut self, w: WindowId) {
        self.session.owe();
        self.toplevels.dirty = true;
        if !self.refresh_owned().contains(&w) {
            self.resend_capabilities(w);
        }
    }

    /// Sends `w` its capabilities again if its chrome changed them, then reframes it.
    fn resend_capabilities(&mut self, w: WindowId) {
        if self.win_mut(w).and_then(Window::send_capabilities) == Some(true) {
            self.send_configure(w);
        }
        self.reframe(w);
    }

    /// Reorder `home`'s family in the slots it holds in `w`'s layer, in [`State::raise_children`]'s
    /// order: each window over its owner, then the family's modal box and what it owns over every
    /// window it covers ([`State::modal_target`]).
    pub(crate) fn stack_family(&mut self, home: WindowId, w: WindowId) {
        let Some(layer) = self.win(w).and_then(|x| self.scene.parent(x.tree)) else {
            return;
        };
        let mut order = vec![home];
        walk_owned(home, (), |x| self.owned_by(x), |k, ()| order.push(k));
        let modal = self.modal_target(home);
        if modal != home {
            let (lifted, mut rest): (Vec<_>, Vec<_>) =
                (order.into_iter()).partition(|&k| k == modal || self.is_owner_of(modal, k));
            let covered = rest.iter().rposition(|&k| self.modal_target(k) == modal);
            let at = covered.map_or(0, |i| i + 1);
            rest.splice(at..at, lifted);
            order = rest;
        }
        let nodes: Vec<_> = (order.iter().filter_map(|&k| self.win(k)))
            .filter(|x| x.mapped && self.scene.parent(x.tree) == Some(layer))
            .map(|x| x.tree.node())
            .collect();
        self.scene.reorder_in_place(&nodes);
    }

    /// Raise windows owned by `w` above it, recursively.
    pub fn raise_children(&mut self, w: WindowId) {
        let mut order = Vec::new();
        walk_owned(w, (), |x| self.owned_by(x), |k, ()| order.push(k));
        for k in order {
            if let Some(tree) = self.win(k).map(|x| x.tree) {
                self.scene.raise_to_top(tree);
            }
        }
    }

    pub(crate) fn show_children(&mut self, w: WindowId, on: bool) {
        let mut shown = Vec::new();
        walk_owned(
            w,
            on,
            |x| self.owned_by(x),
            |k, owner_shown| {
                let show = owner_shown && self.win(k).is_some_and(|k| !k.hidden());
                shown.push((k, show));
                show
            },
        );
        for (k, show) in shown {
            if let Some(tree) = self.win(k).map(|x| x.tree) {
                self.scene.set_enabled(tree, show);
            }
        }
    }
}
