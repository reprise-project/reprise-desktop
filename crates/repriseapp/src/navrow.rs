//! A program's nav row, for a window under a look whose frame's glass runs under the client's
//! top: the kit's [`NavRow`] with the pointer, the keys and the caret wired. The address edits
//! in the crumbs' own field ([`Breadcrumb::edit`](reprisekit::controls::breadcrumb::Breadcrumb)),
//! which holds the keyboard exactly while it shows.
//!
//! Keys anywhere in the window: Alt+Left and Alt+Right go back and forward, Alt+Up to the crumb
//! before the last, Alt+D and F4 edit the address, Ctrl+E and Ctrl+F take the search field. In
//! the address, Enter goes and Esc returns to the crumbs; in the search, Esc empties it, then
//! hands the keyboard back. Tab walks the address, then the search, then leaves the row.
//! Ctrl+C, Ctrl+X and Ctrl+V reach the clipboard through [`Nav::clipboard`] and [`Nav::paste`].
//! A pick in a field is offered as the primary selection when the left button or Shift
//! ([`Nav::key_up`]) is let go, and a middle press on one asks for the primary selection, which
//! [`Nav::paste`] puts there.
//! [`panel`] fills the row for a window that sits under a Settings heading.

pub mod panel;

use crate::{BTN_LEFT, BTN_MIDDLE, Ctx, Event, KeyInput, PointerInput, Reply};
use reprisekit::access::{Tree, accesskit::NodeId};
use reprisekit::controls::addressbar;
use reprisekit::controls::breadcrumb::{self, Crumb};
use reprisekit::controls::form;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::navrow::{self, Focus, Hit, Layout, NavRow};
use reprisekit::controls::searchfield;
use reprisekit::icontheme::IconCache;
use reprisekit::look::Paint;
use reprisekit::pointer::Shape;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::{Caret, TextEdit, keysym};
use reprisekit::theme::TextUnits;

/// The theme icon of the box an [`panel::unknown`] address gets, and its size (logical px).
pub const ERROR_ICON: &str = "dialog-error";
pub const ERROR_ICON_PX: i32 = 32;

/// A menu the row asks the program to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// The places behind and ahead.
    Recent,
    /// The chevron after crumb `i`: the places under it.
    Chevron(usize),
    /// «: the crumbs folded into it, [`Nav::folded`].
    Folded,
}

/// What an input on the row asks of the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    None,
    Redraw,
    Back,
    Forward,
    /// A crumb's target, or the text typed into the address.
    Go(String),
    Refresh,
    /// The search field's text changed.
    Search,
    /// The menu opens under this box; [`Nav::menu_closed`] once it is gone.
    Menu(Menu, Rect),
    /// The row handed the keyboard back: the program's next part takes it.
    Leave,
}

/// A window's place icon in its crumbs, fetched at the crumbs' icon size for their text size.
#[derive(Clone, Debug, Default)]
pub struct PlaceIcon {
    /// The size (logical px) and scale it was fetched at.
    at: Option<(i32, i32)>,
    /// The names it was fetched by.
    names: Vec<String>,
    icon: Option<Canvas>,
}

impl PlaceIcon {
    /// Fetches the first of `names` the theme has, for crumbs at text `u`, when that size,
    /// `icons`' scale or `names` moved since the last fetch; true when it fetched.
    pub fn follow(&mut self, names: &[&str], u: TextUnits, icons: &mut IconCache) -> bool {
        self.follow_px(names, addressbar::field_icon_px(u), icons)
    }

    /// [`PlaceIcon::follow`] at `px` (logical) whatever the text size.
    pub fn follow_px(&mut self, names: &[&str], px: i32, icons: &mut IconCache) -> bool {
        let at = (px, icons.scale());
        if self.at == Some(at) && self.names.iter().eq(names) {
            return false;
        }
        self.at = Some(at);
        self.names = names.iter().map(|n| n.to_string()).collect();
        self.icon = names.iter().find_map(|n| icons.get(n, at.0));
        true
    }

    pub fn icon(&self) -> Option<&Canvas> {
        self.icon.as_ref()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Nav {
    pub row: NavRow,
    /// The row's part with the keyboard.
    focus: Option<Focus>,
    /// The window has the keyboard, for the caret.
    keyboard: bool,
    /// The field a Ctrl+V or a middle press asked the clipboard for.
    paste_to: Option<Focus>,
    icon: PlaceIcon,
    /// The icon of the box [`panel::not_found`] words.
    error_icon: PlaceIcon,
}

impl Nav {
    /// The place's icon follows the row's text size and the scale ([`PlaceIcon::follow`]), the
    /// error icon the scale. A program calls it on its events and before each draw
    /// ([`Extended::follow_scale`](crate::Extended::follow_scale)).
    pub fn follow(&mut self, names: &[&str], ctx: &mut Ctx) {
        if self.icon.follow(names, ctx.theme.text, &mut ctx.icons) {
            self.row.crumbs.set_icon(self.icon.icon().cloned());
        }
        (self.error_icon).follow_px(&[ERROR_ICON], ERROR_ICON_PX, &mut ctx.icons);
    }

    /// The icon of the box an [`panel::unknown`] address gets.
    pub fn error_icon(&self) -> Option<Canvas> {
        self.error_icon.icon().cloned()
    }

    /// The address edits `typed` again, selected, so typing replaces it: the program answered it
    /// with a box.
    pub fn retype(&mut self, typed: &str) {
        self.set_focus(Some(Focus::Address));
        self.row.crumbs.retype(typed);
    }

    /// A new place: its crumbs, the text the address edits from and the place the search cue
    /// names. The crumbs wear the place's icon ([`Nav::follow`]).
    pub fn set_place(&mut self, crumbs: Vec<Crumb>, text: &str, cue: &str) {
        let icon = self.icon.icon().cloned();
        self.row.crumbs.set_place(crumbs, icon, text);
        self.row.search.set_cue(cue);
        if self.focus == Some(Focus::Address) {
            self.focus = None;
        }
    }

    pub fn focus(&self) -> Option<Focus> {
        self.focus
    }

    /// The keyboard goes to `f`, or out of the row: the address edits exactly while it has it.
    pub fn set_focus(&mut self, f: Option<Focus>) {
        let editing = self.row.crumbs.editing();
        match (f == Some(Focus::Address), editing) {
            (true, false) => self.row.crumbs.start_edit(),
            (false, true) => {
                self.row.crumbs.focus_lost();
            }
            _ => {}
        }
        if f == Some(Focus::Search) && self.focus != f {
            self.row.search.focus();
        }
        self.focus = f;
    }

    pub fn blur(&mut self) {
        self.set_focus(None);
    }

    /// The window took or lost the keyboard.
    pub fn keyboard(&mut self, on: bool) {
        self.keyboard = on;
    }

    /// A part of the row has the caret, which blinks.
    pub fn blinks(&self) -> bool {
        self.focus.is_some()
    }

    /// The menu the row asked for closed.
    pub fn menu_closed(&mut self) {
        self.row.menu_closed();
    }

    /// The row across the top of a `ctx.size` client.
    pub fn layout(&self, ctx: &Ctx) -> Layout {
        let cm = ctx.theme.controls();
        let row = Rect::new(0, 0, ctx.size.0.max(1), navrow::height(&cm));
        navrow::layout(row, &cm)
    }

    fn field(&self) -> Option<&addressbar::AddressBar> {
        self.row.crumbs.editing().then_some(&self.row.crumbs.edit)
    }

    /// The pointer in the window: Some for a press on the row and for the release that ends a
    /// hold there, which are the row's alone; None with whether it relit for the rest. A press
    /// off the row takes the keyboard out of it.
    pub fn pointer(&mut self, p: &PointerInput, l: &Layout, ctx: &Ctx) -> (Option<Out>, bool) {
        let (text, px, cm) = (&ctx.text, ctx.theme.fonts.size_px, ctx.theme.controls());
        match *p {
            PointerInput::Motion { x, y } => {
                let editing = self.row.crumbs.editing();
                (None, self.row.hover(l, editing, text, px, &cm, x, y))
            }
            PointerInput::Leave => (None, self.row.leave()),
            PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                mods,
                ..
            } => {
                let Some(hit) = navrow::hit(&self.row, l, self.field(), text, px, &cm, x, y) else {
                    let had = self.focus.is_some();
                    self.blur();
                    return (None, had);
                };
                (Some(self.press(hit, x, mods.shift, l, ctx)), false)
            }
            PointerInput::Press {
                x,
                y,
                button: BTN_MIDDLE,
                ..
            } => {
                let hit = navrow::hit(&self.row, l, self.field(), text, px, &cm, x, y);
                (hit.and_then(|h| self.middle_press(h, x, l, ctx)), false)
            }
            PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                ..
            } => {
                let out = self.row.release(l, text, px, &cm, x, y);
                crate::keys::note_pick(self.focused_edit_mut().and_then(TextEdit::settle_pick));
                match out {
                    Some(ev) => (Some(self.event(ev, l, ctx)), false),
                    None => (None, false),
                }
            }
            _ => (None, false),
        }
    }

    /// A middle press on the address field or the search field takes the keyboard there and
    /// asks for the primary selection's text at the press.
    fn middle_press(&mut self, hit: Hit, x: i32, l: &Layout, ctx: &Ctx) -> Option<Out> {
        let (text, px, cm) = (&ctx.text, ctx.theme.fonts.size_px, ctx.theme.controls());
        // Focusing the search selects all it holds, so it comes before the press places the caret.
        if hit == Hit::Search(searchfield::Hit::Field) {
            self.set_focus(Some(Focus::Search));
        }
        let row = &mut self.row;
        let to = navrow::press_middle(
            &mut row.search,
            &mut row.crumbs.edit,
            hit,
            x,
            l,
            text,
            px,
            &cm,
        )?;
        self.focus = Some(to);
        self.paste_to = Some(to);
        crate::keys::note_paste_primary();
        Some(Out::Redraw)
    }

    /// A key let go: Shift's offers the focused field's pick as the primary selection.
    pub fn key_up(&mut self, k: &KeyInput) {
        if keysym::is_shift(k.sym) {
            crate::keys::note_pick(self.focused_edit_mut().and_then(TextEdit::settle_pick));
        }
    }

    fn focused_edit_mut(&mut self) -> Option<&mut TextEdit> {
        match self.focus? {
            Focus::Address => self.row.crumbs.edit.combo.edit.as_mut(),
            Focus::Search => Some(&mut self.row.search.edit),
        }
    }

    fn press(&mut self, hit: Hit, x: i32, extend: bool, l: &Layout, ctx: &Ctx) -> Out {
        let (text, px, cm) = (&ctx.text, ctx.theme.fonts.size_px, ctx.theme.controls());
        if let Hit::Field(h) = hit {
            let edit = &mut self.row.crumbs.edit;
            let al = addressbar::field_layout(edit, l.address, &cm);
            return match edit.click(h, x, extend, &al, text, px, 1) {
                addressbar::Event::Navigate(t) => {
                    self.blur();
                    Out::Go(t)
                }
                addressbar::Event::None => Out::None,
                _ => Out::Redraw,
            };
        }
        let ev = self.row.press(hit, x, extend, l, text, px, &cm);
        match ev {
            navrow::Event::SearchFocus => self.set_focus(Some(Focus::Search)),
            navrow::Event::EditAddress | navrow::Event::Crumb(breadcrumb::Event::OpenHistory) => {
                self.set_focus(Some(Focus::Address))
            }
            _ => self.blur(),
        }
        self.event(ev, l, ctx)
    }

    fn event(&mut self, ev: navrow::Event, l: &Layout, ctx: &Ctx) -> Out {
        match ev {
            navrow::Event::None => Out::None,
            navrow::Event::Redraw
            | navrow::Event::SearchFocus
            | navrow::Event::EditAddress
            | navrow::Event::SplitterReleased
            | navrow::Event::SplitterReset => Out::Redraw,
            navrow::Event::Back => Out::Back,
            navrow::Event::Forward => Out::Forward,
            navrow::Event::Recent(r) => Out::Menu(Menu::Recent, r),
            navrow::Event::SearchCleared => Out::Search,
            navrow::Event::Crumb(ev) => self.crumb(ev, l, ctx),
        }
    }

    fn crumb(&mut self, ev: breadcrumb::Event, l: &Layout, ctx: &Ctx) -> Out {
        match ev {
            breadcrumb::Event::Go(t) => {
                self.blur();
                Out::Go(t)
            }
            breadcrumb::Event::Refresh => Out::Refresh,
            breadcrumb::Event::OpenChevron(i) => {
                let bl = self.crumbs_layout(l, ctx);
                let seg = bl.segments.iter().find(|s| s.crumb == i);
                Out::Menu(Menu::Chevron(i), seg.map_or(bl.overflow, |s| s.chevron))
            }
            breadcrumb::Event::OpenOverflow => {
                Out::Menu(Menu::Folded, self.crumbs_layout(l, ctx).overflow)
            }
            breadcrumb::Event::None => Out::None,
            _ => Out::Redraw,
        }
    }

    fn crumbs_layout(&self, l: &Layout, ctx: &Ctx) -> breadcrumb::Layout {
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        self.row.crumbs_layout(l, &ctx.text, px, &cm)
    }

    /// The «'s rows: the folded crumbs, nearest first, each with its target.
    pub fn folded(&self, l: &Layout, ctx: &Ctx) -> Vec<(MenuItem, Option<String>)> {
        let n = self.crumbs_layout(l, ctx).folded;
        (self.row.crumbs.crumbs[..n].iter().rev())
            .map(|c| (MenuItem::entry(&c.label), Some(c.target.clone())))
            .collect()
    }

    /// A key in the window: the row's keys anywhere, and the address's and the search's own
    /// while one has the keyboard. None for the keys it leaves to the program, Tab out of the
    /// row among them.
    pub fn key(&mut self, k: &KeyInput) -> Option<Out> {
        let drop = form::special_key(k.sym, k.mods.shift, k.mods.alt) == Some(form::Key::Drop);
        if drop && !k.mods.ctrl && self.focus == Some(Focus::Address) {
            return Some(self.address_key(k));
        }
        if let Some(out) = self.accelerator(k) {
            return Some(out);
        }
        let tab = matches!(k.sym, keysym::TAB | keysym::ISO_LEFT_TAB);
        if tab && !k.mods.ctrl && !k.mods.alt && self.focus.is_some() {
            let back = k.sym == keysym::ISO_LEFT_TAB || k.mods.shift;
            return self.tab(back).then_some(Out::Redraw);
        }
        if k.mods.alt {
            return None;
        }
        match self.focus? {
            Focus::Address => Some(self.address_key(k)),
            Focus::Search => self.search_key(k),
        }
    }

    fn accelerator(&mut self, k: &KeyInput) -> Option<Out> {
        let m = &k.mods;
        let letter = || (k.sym < 0x80).then(|| (k.sym as u8 as char).to_ascii_lowercase());
        let b = &self.row.buttons;
        Some(match k.sym {
            keysym::LEFT | keysym::KP_LEFT if m.alt => match b.can_back {
                true => Out::Back,
                false => Out::None,
            },
            keysym::RIGHT | keysym::KP_RIGHT if m.alt => match b.can_forward {
                true => Out::Forward,
                false => Out::None,
            },
            keysym::UP | keysym::KP_UP if m.alt => {
                let crumbs = &self.row.crumbs.crumbs;
                match crumbs.len().checked_sub(2).and_then(|i| crumbs.get(i)) {
                    Some(c) => Out::Go(c.target.clone()),
                    None => Out::None,
                }
            }
            keysym::F4 if !m.alt && !m.ctrl => self.take(Focus::Address),
            _ if m.alt && !m.ctrl && letter() == Some('d') => self.take(Focus::Address),
            _ if m.ctrl && !m.alt && matches!(letter(), Some('e' | 'f')) => {
                self.take(Focus::Search)
            }
            _ => return None,
        })
    }

    fn take(&mut self, f: Focus) -> Out {
        self.set_focus(Some(f));
        Out::Redraw
    }

    /// Tab within the row: true while the keyboard stays in it.
    pub fn tab(&mut self, back: bool) -> bool {
        let next = match (self.focus, back) {
            (None, false) => Some(Focus::Address),
            (None, true) | (Some(Focus::Address), false) => Some(Focus::Search),
            (Some(Focus::Search), true) => Some(Focus::Address),
            _ => None,
        };
        self.set_focus(next);
        next.is_some()
    }

    fn address_key(&mut self, k: &KeyInput) -> Out {
        let crumbs = &mut self.row.crumbs;
        let ev = match form::special_key(k.sym, k.mods.shift, k.mods.alt) {
            Some(key) => crumbs.list_key(&key),
            None => None,
        };
        let ev = match (ev, k.edit.clone()) {
            (Some(ev), _) => ev,
            (None, Some(ek)) => crumbs.key(ek),
            (None, None) => return Out::None,
        };
        let left = !crumbs.editing();
        match ev {
            breadcrumb::Event::Go(t) => {
                self.focus = None;
                Out::Go(t)
            }
            _ if left => {
                self.focus = None;
                Out::Leave
            }
            breadcrumb::Event::None => Out::None,
            _ => Out::Redraw,
        }
    }

    fn search_key(&mut self, k: &KeyInput) -> Option<Out> {
        let search = &mut self.row.search;
        match k.sym {
            keysym::ESCAPE if !search.text().is_empty() => {
                search.clear();
                Some(Out::Search)
            }
            keysym::ESCAPE => {
                self.focus = None;
                Some(Out::Leave)
            }
            keysym::RETURN | keysym::KP_ENTER => Some(Out::None),
            _ => {
                let ek = k.edit.clone()?;
                let was = search.text().to_string();
                search.key(ek);
                Some(match search.text() == was {
                    true => Out::Redraw,
                    false => Out::Search,
                })
            }
        }
    }

    /// The field with the keyboard: the address's edit while it shows, else the search's.
    pub fn focused_edit(&self) -> Option<&TextEdit> {
        match self.focus? {
            Focus::Address => self.field()?.combo.edit.as_ref(),
            Focus::Search => Some(&self.row.search.edit),
        }
    }

    /// The clipboard half of `k`, read before [`Nav::key`] edits the field with the keyboard:
    /// Ctrl+C and Ctrl+X put its selection on the clipboard, Ctrl+V asks for the clipboard's
    /// text, which comes back through [`Nav::paste`].
    pub fn clipboard(&mut self, k: &KeyInput) -> Reply {
        let field = self.focused_edit().map(form::FocusedEdit::Line);
        let clip = crate::keys::form_clipboard(field, &Event::Key(k.clone()));
        if clip.paste {
            self.paste_to = self.focus;
        }
        clip
    }

    /// The clipboard's text into the field its Ctrl+V or middle press asked for, while that
    /// field still has the keyboard: its first line, without control characters. None when it went nowhere.
    pub fn paste(&mut self, text: &str) -> Option<Out> {
        let to = self.paste_to.take()?;
        if self.focus != Some(to) {
            return None;
        }
        let (edit, out) = match to {
            Focus::Address => (self.row.crumbs.edit.combo.edit.as_mut()?, Out::Redraw),
            Focus::Search => (&mut self.row.search.edit, Out::Search),
        };
        Some(match edit.paste_cut(text, &[]).edited {
            true => out,
            false => Out::None,
        })
    }

    pub fn shape(&self, x: i32, y: i32, l: &Layout, ctx: &Ctx) -> Option<Shape> {
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        navrow::shape(&self.row, l, self.field(), &ctx.text, px, &cm, x, y)
    }

    /// The row; the address's open lists are [`Nav::draw_lists`], drawn last.
    pub fn draw(&self, c: &mut Canvas, l: &Layout, ctx: &Ctx) {
        let p = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let caret = Caret::new(self.keyboard, ctx.caret_on);
        let field = self.field();
        navrow::draw(
            c, &ctx.text, &p, &self.row, l, field, self.focus, caret, px, &cm,
        );
    }

    pub fn draw_lists(&self, c: &mut Canvas, l: &Layout, ctx: &Ctx) {
        let Some(edit) = self.field() else {
            return;
        };
        let p = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let al = addressbar::field_layout(edit, l.address, &ctx.theme.controls());
        addressbar::draw_list(c, &ctx.text, &p, edit, &al, ctx.theme.fonts.size_px);
    }

    /// The row's nodes under `parent`, and the one with the keyboard while the row has it.
    pub fn access(&self, l: &Layout, tree: &mut Tree, parent: NodeId, ctx: &Ctx) -> Option<NodeId> {
        let (px, cm) = (ctx.theme.fonts.size_px, ctx.theme.controls());
        let field = self.field();
        let nodes = navrow::access(&self.row, l, field, &ctx.text, px, &cm, tree, parent);
        Some(match self.focus? {
            Focus::Address => nodes.address,
            Focus::Search => nodes.search,
        })
    }
}

#[cfg(test)]
mod tests;
