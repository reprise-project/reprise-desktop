//! A context menu on popups of its own ([`crate::Extended::popup`]).

use crate::{Ctx, Event, KeyInput, PointerInput, Reply};
use reprisekit::access::Tree;
use reprisekit::access::accesskit::NodeId;
use reprisekit::controls::hosted::Chain;
use reprisekit::controls::menu::{MenuAction, MenuCtx, MenuItem, MenuKey, MenuTree, PopupMenu};
use reprisekit::raster::Canvas;

pub struct Popup<A> {
    tree: MenuTree,
    chain: PopupMenu,
    /// Parallel to the rows: `None` for a separator or a greyed row.
    actions: Vec<Option<A>>,
}

impl<A> Chain for Popup<A> {
    fn chain(&self) -> &PopupMenu {
        &self.chain
    }
    fn chain_mut(&mut self) -> &mut PopupMenu {
        &mut self.chain
    }
}

pub enum Step<A> {
    /// The menu is closed.
    Chosen(Option<A>),
    Closed,
    Redraw,
    None,
}

impl<A: Clone> Popup<A> {
    /// `by_keyboard` (Shift+F10, the Menu key) picks the first row and underlines the keys.
    pub fn open(
        rows: Vec<(MenuItem, Option<A>)>,
        x: i32,
        y: i32,
        ctx: &Ctx,
        by_keyboard: bool,
    ) -> Option<Popup<A>> {
        if rows.is_empty() {
            return None;
        }
        let (items, actions): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let tree = MenuTree::flat(items);
        let chain = PopupMenu::open(&tree, (x, y), &menu_ctx(ctx), by_keyboard);
        Some(Popup { tree, chain, actions })
    }

    fn step(&self, act: MenuAction) -> Step<A> {
        match act {
            MenuAction::Chosen(path) => {
                Step::Chosen(path.first().and_then(|&i| self.actions.get(i).cloned()).flatten())
            }
            MenuAction::Close => Step::Closed,
            MenuAction::Redraw => Step::Redraw,
            MenuAction::None => Step::None,
        }
    }

    pub fn press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Step<A> {
        let act = self.chain.click(&self.tree, x, y, &menu_ctx(ctx));
        self.step(act)
    }

    pub fn motion(&mut self, x: i32, y: i32, ctx: &Ctx) -> bool {
        self.chain.motion(&self.tree, x, y, &menu_ctx(ctx))
    }

    pub fn key(&mut self, k: &KeyInput, ctx: &Ctx) -> Step<A> {
        let Some(mk) = MenuKey::from_keysym(k.sym, k.utf8.as_deref()) else {
            return Step::None;
        };
        let act = self.chain.key(&self.tree, mk, &menu_ctx(ctx));
        self.step(act)
    }

    pub fn draw(&self, c: &mut Canvas, ctx: &Ctx) {
        self.chain.draw(c, &ctx.theme, &ctx.text, ctx.theme.access_keys);
    }

    pub fn access(&self, tree: &mut Tree, parent: NodeId) -> NodeId {
        self.chain.access(tree, parent, "popup")
    }
}

/// What [`event`] made of an event.
pub enum Menu<A> {
    /// No menu is open, or the event is the program's: a wake, a tick, a resize, a close request.
    Passed,
    Taken(Box<Reply>),
    /// The menu is gone.
    Closed,
    /// The menu is gone.
    Chosen(A),
}

/// For a program whose window gets the events of its menu's popups. The open menu takes the pointer
/// and the keys, and goes when the window loses the keyboard.
pub fn event<A: Clone>(open: &mut Option<Popup<A>>, ev: &Event, ctx: &Ctx) -> Menu<A> {
    let Some(menu) = open else {
        return Menu::Passed;
    };
    let step = match ev {
        Event::Pointer(PointerInput::Press { x, y, .. }) => menu.press(*x, *y, ctx),
        Event::Pointer(PointerInput::Motion { x, y }) if menu.motion(*x, *y, ctx) => Step::Redraw,
        Event::Pointer(_) | Event::KeyUp(_) => Step::None,
        Event::Key(k) => menu.key(k, ctx),
        Event::Focus(false) => Step::Closed,
        _ => return Menu::Passed,
    };
    let chosen = match step {
        Step::None => return Menu::Taken(Reply::none().into()),
        Step::Redraw => return Menu::Taken(Reply::redraw().into()),
        Step::Closed => None,
        Step::Chosen(act) => act,
    };
    *open = None;
    chosen.map_or(Menu::Closed, Menu::Chosen)
}

pub fn item(label: &str, enabled: bool) -> MenuItem {
    MenuItem::item(label).enabled(enabled)
}

fn menu_ctx(ctx: &Ctx) -> MenuCtx<'_> {
    MenuCtx { text: &ctx.text, theme: &ctx.theme, within: ctx.menu_within() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BTN_LEFT, Mods};
    use reprisekit::textedit::keysym;

    #[test]
    fn an_open_menu_takes_the_pointer_and_the_keys_and_leaves_the_program_its_own_events() {
        let ctx = crate::tests::test_ctx(reprisekit::theme::Theme::default()).with_size((300, 200));
        let key = |sym| KeyInput { sym, utf8: None, mods: Mods::default(), edit: None };
        let outside = PointerInput::Press {
            x: 290,
            y: 190,
            button: BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        };
        for (ev, want, stays) in [
            (Event::Wake, "passed", true),
            (Event::Tick, "passed", true),
            (Event::Resized, "passed", true),
            (Event::CloseRequest, "passed", true),
            (Event::KeyUp(key(keysym::RETURN)), "taken", true),
            (Event::Pointer(PointerInput::Scroll { x: 290, y: 190, rows: 1 }), "taken", true),
            (Event::Pointer(outside), "closed", false),
            (Event::Focus(false), "closed", false),
            (Event::Key(key(keysym::ESCAPE)), "closed", false),
            (Event::Key(key(keysym::RETURN)), "chosen", false),
        ] {
            let mut open = Popup::open(vec![(item("Run", true), Some(()))], 10, 10, &ctx, true);
            let got = match event(&mut open, &ev, &ctx) {
                Menu::Passed => "passed",
                Menu::Taken(_) => "taken",
                Menu::Closed => "closed",
                Menu::Chosen(()) => "chosen",
            };
            assert_eq!((got, open.is_some()), (want, stays), "{ev:?}");
        }
    }
}
