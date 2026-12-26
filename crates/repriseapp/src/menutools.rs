//! A toolbar under a program's menu bar whose buttons run menu rows. The program lays the buttons
//! out and says which one is under the pointer.

use reprisekit::controls::toolbar::{self, ToolBar};
use reprisekit::controls::tooltip;
use reprisekit::metrics::ControlMetrics;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;

use crate::tip::Tips;
use crate::{Ctx, Reply};

pub struct Tools {
    pub bar: ToolBar,
    pub held: Option<usize>,
    pub tips: Tips<usize>,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools::new()
    }
}

impl Tools {
    pub fn new() -> Tools {
        Tools {
            bar: ToolBar {
                items: Vec::new(),
                hot: None,
                pressed: None,
                latched: None,
                big: true,
                more_hot: false,
                more_held: false,
            },
            held: None,
            tips: Tips::default(),
        }
    }

    /// `on` is the button under the pointer. Returns whether the toolbar changed and whether a tip
    /// waits on ticks.
    pub fn motion(&mut self, on: Option<usize>, at: (i32, i32)) -> (bool, bool) {
        let lit = std::mem::replace(&mut self.bar.hot, on) != on;
        let (gone, waits) = match self.held {
            Some(_) => (false, false),
            None => self.tips.moved(on, at),
        };
        (lit || gone, waits)
    }

    /// [`Tools::motion`] on a strip that may be folded: the » lights too.
    pub fn motion_folded(&mut self, on: Option<toolbar::Hit>, at: (i32, i32)) -> (bool, bool) {
        let more = on == Some(toolbar::Hit::More);
        let relit = std::mem::replace(&mut self.bar.more_hot, more) != more;
        let (changed, tick) = self.motion(on.and_then(toolbar::Hit::item), at);
        (changed || relit, tick)
    }

    /// Held until its release; `tip_was_up` is what `tips.pressed()` said first.
    pub fn press(&mut self, hit: Option<usize>, tip_was_up: bool) -> Reply {
        if hit.is_none() {
            return if tip_was_up { Reply::redraw() } else { Reply::none() };
        }
        self.held = hit;
        self.bar.pressed = hit;
        Reply::redraw()
    }

    /// The left button let go: the button it held, which acts when the pointer is still on it.
    pub fn release(&mut self) -> Option<usize> {
        self.bar.pressed = None;
        self.held.take()
    }

    /// Also when the window lost focus. Whether the toolbar changed.
    pub fn leave(&mut self) -> bool {
        let hot = self.bar.hot.take().is_some();
        let more = std::mem::take(&mut self.bar.more_hot);
        self.hide_tip() || hot || more
    }

    /// `true` when a tip was up.
    pub fn hide_tip(&mut self) -> bool {
        self.tips.left()
    }

    /// The tip comes up once the pointer has rested long enough.
    pub fn tick(&mut self) -> Reply {
        self.tips.tick()
    }

    /// `text` names the tip's button.
    pub fn draw_tip(
        &self,
        c: &mut Canvas,
        ctx: &Ctx,
        client: Rect,
        text: impl FnOnce(usize) -> Option<String>,
    ) {
        let Some((on, at)) = self.tips.shown() else {
            return;
        };
        let Some(text) = text(on) else {
            return;
        };
        let tc = tooltip::draw_tip_at(&ctx.theme, &ctx.text, &text, c.scale());
        let size = (tc.width as i32, tc.height as i32);
        let (x, y) = tooltip::place(at, size, client, true);
        c.blit_over(x, y, &tc);
    }
}

/// One band of big buttons.
pub fn rebar_of(cm: &ControlMetrics) -> [i32; 1] {
    [toolbar::height(true, cm)]
}

/// The row's name, and its key when it has one.
pub fn tip_text(name: &str, key: Option<&str>) -> String {
    match key {
        Some(key) => tr!("button-tip", name = name.to_string(), key = key.to_string()),
        None => name.to_string(),
    }
}
