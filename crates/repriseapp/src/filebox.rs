//! The boxes a file dialog asks or tells with ([`crate::filedlg::Host::asking`]), made and run here
//! so every program with a file dialog shows them. They take turns as [`crate::asks::Asks`] has it.

use crate::asks::Asks;
use crate::oneshot::Outcome;
use crate::{App, Caption, Child, Ctx, Event, Host, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::raster::Canvas;

pub(crate) const FILE_BOX: WinId = WinId::named("reprise file dialog box");
/// The password box of a share, a form that takes its events as a program's do.
pub(crate) const LOGIN_BOX: WinId = WinId::named("reprise file dialog login");

/// One of the windows the boxes take.
pub(crate) fn owns(win: WinId) -> bool {
    win == LOGIN_BOX || Asks::<()>::new(FILE_BOX).owns(win)
}

/// The host of the dialog that the password box in `win` is over; None for any other window.
pub(crate) fn login<'a>(
    app: &'a mut dyn App,
    shown: &Option<(WinId, Child)>,
    win: WinId,
) -> Option<&'a mut crate::filedlg::Host> {
    let owner = owner(shown, win).filter(|_| win == LOGIN_BOX)?;
    Some(app.drop_file_dialog(owner)?.host)
}

/// The dialog the box in `win` is over: its host takes the box's events, draws and reader tree.
pub(crate) fn owner(shown: &Option<(WinId, Child)>, win: WinId) -> Option<WinId> {
    shown.as_ref().filter(|_| owns(win)).map(|(o, _)| *o)
}

/// [`crate::Extended::takes_password`], the box over a file dialog included.
pub(crate) fn takes_password(
    app: &mut dyn App,
    shown: &Option<(WinId, Child)>,
    win: WinId,
) -> bool {
    match login(app, shown, win) {
        Some(host) => host.login_form().is_some_and(|f| crate::keys::has_password_field(f)),
        None => app.takes_password(win),
    }
}

/// The box's window, and whether what it shows changed.
pub(crate) fn follow(app: &mut dyn App, owner: WinId, ctx: &mut Ctx) -> (Option<Child>, bool) {
    let Some(f) = app.drop_file_dialog(owner) else {
        return (None, false);
    };
    let changed = f.host.land_connection(ctx) | f.host.prime_box(&mut ctx.icons);
    (f.host.box_child(ctx), changed)
}

pub(crate) fn event(app: &mut dyn App, owner: WinId, win: WinId, ev: &Event, ctx: &Ctx) -> Outcome {
    match app.drop_file_dialog(owner) {
        Some(f) => f.host.box_event(f.dlg, win, ev, &ctx.text, &ctx.forms()),
        None => Outcome::None,
    }
}

/// A box opened in one turn with the window it sits over waits for that one to map. Before it, the
/// box would map alone, and the window would take its input.
pub(crate) fn parents_first(
    mut kids: Vec<Child>,
    parent: impl Fn(WinId) -> Option<WinId>,
) -> Vec<Child> {
    let mut out = Vec::with_capacity(kids.len());
    while !kids.is_empty() {
        let waits = |c: &Child| kids.iter().any(|k| parent(c.id) == Some(k.id) && k.id != c.id);
        let next = kids.iter().position(|c| !waits(c)).unwrap_or(0);
        out.push(kids.remove(next));
    }
    out
}

impl Host {
    pub(crate) fn children(&self) -> Vec<Child> {
        let mut out = self.app.children(&self.ctx);
        for c in &mut out {
            c.size.0 += self.bar_room(c.id);
        }
        if let Some((owner, c)) = &self.file_box
            && self.slots.iter().any(|s| s.id == *owner)
        {
            out.push(c.clone());
        }
        parents_first(out, |w| self.parent_of(w))
    }

    pub(crate) fn bar_room(&self, win: WinId) -> i32 {
        self.slot(win).map_or(0, |s| s.bar_room)
    }

    pub(crate) fn parent_of(&self, win: WinId) -> Option<WinId> {
        owner(&self.file_box, win).or_else(|| self.app.parent(win))
    }

    /// A prompt's for a box.
    pub(crate) fn caption_of(&self, win: WinId) -> Caption {
        match owns(win) {
            true => Caption::Prompt,
            false => self.app.caption(win),
        }
    }

    /// After each event: notes the box up now, and redraws it when it changed.
    pub(crate) fn follow_file_box(&mut self, win: WinId) {
        let owner = self.file_box.as_ref().map_or(win, |(o, _)| *o);
        let (child, changed) = follow(&mut *self.app, owner, &mut self.ctx);
        self.file_box = child.map(|c| (owner, c));
        if changed && let Some((_, c)) = &self.file_box {
            self.mark_dirty(c.id);
        }
    }

    pub(crate) fn file_box_event(&mut self, win: WinId, ev: Event) {
        let Some((owner, _)) = self.file_box else {
            return;
        };
        let reply = match event(&mut *self.app, owner, win, &ev, &self.ctx) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Closed(_) => {
                self.mark_dirty(owner);
                Reply::none()
            }
        };
        self.apply(win, reply);
    }

    pub(crate) fn draw_file_box(app: &mut dyn App, owner: WinId, c: &mut Canvas, ctx: &Ctx) {
        let Some(f) = app.drop_file_dialog(owner) else {
            return;
        };
        if let Some(form) = f.host.login_form() {
            crate::oneshot::draw_form(c, form, ctx);
        } else if let Some(m) = f.host.asking() {
            m.draw(c, &ctx.forms(), &ctx.text);
        }
    }

    pub(crate) fn access_file_box(app: &mut dyn App, owner: WinId, tree: &mut Tree, ctx: &Ctx) {
        let Some(f) = app.drop_file_dialog(owner) else {
            return;
        };
        if let Some(form) = f.host.login_form() {
            crate::oneshot::access_form(form, tree, &ctx.text, ctx.forms().fonts.size_px);
        } else if let Some(m) = f.host.asking() {
            m.access(tree, &ctx.text, &ctx.forms());
        }
    }
}
