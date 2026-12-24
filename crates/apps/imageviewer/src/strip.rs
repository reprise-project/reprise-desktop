//! The control strip across the window's foot, in place of the toolbar in a look that has one. Each
//! button runs its toolbar button's row, so the toolbar's press, release and tip code serves both.

use super::*;
use repriseapp::KeyInput;
use reprisekit::access::accesskit::NodeId;
use reprisekit::controls::imageview::Zoom;
use reprisekit::controls::picturebar::{self, Button, Key, PictureBar};
use reprisekit::textedit::keysym;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Pane {
    #[default]
    Picture,
    Commands,
    Strip,
}

/// The size button is Actual Size while the picture is fitted, Fit to Window otherwise.
fn button_id(b: Button, fitted: bool) -> &'static str {
    match b {
        Button::ZoomIn => "zoomin",
        Button::ZoomOut => "zoomout",
        Button::Size if fitted => "actual",
        Button::Size => "fit",
        Button::Previous => "previous",
        Button::SlideShow => "slideshow",
        Button::Next => "next",
        Button::RotateLeft => "rotateccw",
        Button::RotateRight => "rotatecw",
        Button::Delete => "delete",
    }
}

impl Viewer {
    /// The window draws the command bar and the strip: their look, out of full screen.
    pub(crate) fn glass(&self, ctx: &Ctx) -> bool {
        !self.full && picturebar::shown(&ctx.theme.paint())
    }

    pub(crate) fn strip_layout(&self, ctx: &Ctx) -> Option<picturebar::Layout> {
        self.glass(ctx)
            .then(|| picturebar::layout(self.client(ctx)))
    }

    fn fitted(&self) -> bool {
        self.view.zoom == Zoom::Fit
    }

    pub(crate) fn strip_index(&self, b: Button) -> Option<usize> {
        Viewer::button_index(button_id(b, self.fitted()))
    }

    fn strip_button(&self, i: usize) -> Option<Button> {
        Button::ALL
            .into_iter()
            .find(|&b| self.strip_index(b) == Some(i))
    }

    pub(crate) fn strip_model(&self) -> PictureBar {
        let mut bar = PictureBar {
            fitted: self.fitted(),
            hot: self.tools.bar.hot.and_then(|i| self.strip_button(i)),
            pressed: self.tools.bar.pressed.and_then(|i| self.strip_button(i)),
            focus: self.strip_focus.filter(|_| self.pane == Pane::Strip),
            ..PictureBar::default()
        };
        for b in Button::ALL {
            let live = (self.strip_index(b))
                .and_then(Viewer::button_row)
                .is_some_and(|(t, r)| self.row_live(t, r));
            bar.set_live(b, live);
        }
        bar
    }

    /// A greyed button takes no pointer.
    pub(crate) fn strip_at(&self, l: &picturebar::Layout, x: i32, y: i32) -> Option<usize> {
        let b = picturebar::hit(l, x, y)?;
        self.strip_model()
            .is_live(b)
            .then(|| self.strip_index(b))
            .flatten()
    }

    pub(crate) fn draw_strip(&self, c: &mut Canvas, paint: &Paint, l: &picturebar::Layout) {
        picturebar::draw(c, paint, &self.strip_model(), l);
    }

    /// The command bar and the strip start on their first live part, or their last when `back`.
    pub(crate) fn focus_pane(&mut self, pane: Pane, back: bool, ctx: &Ctx) {
        self.pane = pane;
        self.commands.blur();
        self.strip_focus = None;
        match pane {
            Pane::Picture => {}
            Pane::Commands => {
                if let Some(l) = self.cmdbar_layout(ctx) {
                    self.commands.take_focus(&l, back);
                }
            }
            Pane::Strip => {
                if let Some(l) = self.strip_layout(ctx) {
                    let stops = self.strip_model().stops(&l);
                    self.strip_focus = if back { stops.last() } else { stops.first() }.copied();
                }
            }
        }
    }

    /// The picture, the command bar, the strip, round again.
    pub(crate) fn tab(&mut self, back: bool, ctx: &Ctx) -> Reply {
        if !self.glass(ctx) {
            return Reply::none();
        }
        let order = [Pane::Picture, Pane::Commands, Pane::Strip];
        let at = order.iter().position(|&p| p == self.pane).unwrap_or(0);
        let next = match back {
            true => order[(at + order.len() - 1) % order.len()],
            false => order[(at + 1) % order.len()],
        };
        self.focus_pane(next, back, ctx);
        Reply::redraw()
    }

    pub(crate) fn strip_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let l = self.strip_layout(ctx)?;
        if k.mods.ctrl || k.mods.alt {
            return None;
        }
        let step = match k.sym {
            keysym::LEFT | keysym::KP_LEFT => Key::Prev,
            keysym::RIGHT | keysym::KP_RIGHT => Key::Next,
            keysym::HOME | keysym::KP_HOME => Key::First,
            keysym::END | keysym::KP_END => Key::Last,
            keysym::RETURN | keysym::KP_ENTER | keysym::SPACE => Key::Activate,
            keysym::ESCAPE => {
                self.focus_pane(Pane::Picture, false, ctx);
                return Some(Reply::redraw());
            }
            _ => return None,
        };
        let mut bar = self.strip_model();
        let run = bar.key(step, &l);
        self.strip_focus = bar.focus;
        let row = run
            .and_then(|b| self.strip_index(b))
            .and_then(Viewer::button_row);
        Some(match row {
            Some((t, r)) => Reply {
                redraw: true,
                ..self.command(t, r, ctx)
            },
            None => Reply::redraw(),
        })
    }

    /// Returns the button the keyboard is on, while the strip has it.
    pub(crate) fn access_strip(&self, tree: &mut Tree, ctx: &Ctx) -> Option<NodeId> {
        let l = self.strip_layout(ctx)?;
        let bar = self.strip_model();
        let name = |b: Button| {
            (self.strip_index(b))
                .and_then(|i| self.row_of(i))
                .map_or_else(String::new, |(name, _)| name.to_string())
        };
        let id = picturebar::access(&bar, &l, name, tree, reprisekit::access::ROOT, "strip");
        bar.focus.map(|b| Tree::id_of(id, b))
    }
}
