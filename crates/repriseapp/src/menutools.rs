//! A toolbar under a program's menu bar whose buttons run menu rows: the button a left press
//! holds until its release, the hot button, and the tip naming a button once the pointer has
//! rested on it. The program lays the buttons out and says which one is under the pointer.

use std::time::{Duration, Instant};

use reprisekit::controls::rebar::{Band, Rebar};
use reprisekit::controls::toolbar::{self, ToolBar};
use reprisekit::controls::tooltip;
use reprisekit::metrics::ControlMetrics;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;

use crate::tip::Rest;
use crate::{Ctx, Reply};

const TIP_DELAY: Duration = Duration::from_millis(tooltip::SHOW_MS as u64);

/// The toolbar with the button a left press holds and the pointer's rest for a tip.
pub struct Tools {
    pub bar: ToolBar,
    pub held: Option<usize>,
    pub rest: Option<Rest<usize>>,
    pub tip_up: bool,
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
            rest: None,
            tip_up: false,
        }
    }

    /// The pointer moved to `at`, over button `on`: the hot button and the tip's rest follow
    /// it. Whether the toolbar changed and whether a tip waits on ticks.
    pub fn motion(&mut self, on: Option<usize>, at: (i32, i32)) -> (bool, bool) {
        let lit = std::mem::replace(&mut self.bar.hot, on) != on;
        let (was, up) = (self.rest, self.tip_up);
        let resting = on.filter(|_| self.held.is_none());
        self.rest = Rest::moved(was, resting, at, up, Instant::now());
        self.tip_up = up && self.rest == was;
        (
            lit || (up && !self.tip_up),
            self.rest.is_some() && !self.tip_up,
        )
    }

    /// [`Tools::motion`] on a strip [`toolbar::fold`] may have folded, `on` from
    /// [`toolbar::hit_folded`]: the » lights while the pointer is on it.
    pub fn motion_folded(&mut self, on: Option<toolbar::Hit>, at: (i32, i32)) -> (bool, bool) {
        let more = on == Some(toolbar::Hit::More);
        let relit = std::mem::replace(&mut self.bar.more_hot, more) != more;
        let (changed, tick) = self.motion(on.and_then(toolbar::Hit::item), at);
        (changed || relit, tick)
    }

    /// A left press on the chrome over button `hit`, held until its release; `tip_was_up` from
    /// the [`Tools::hide_tip`] the press made first.
    pub fn press(&mut self, hit: Option<usize>, tip_was_up: bool) -> Reply {
        if hit.is_none() {
            return if tip_was_up {
                Reply::redraw()
            } else {
                Reply::none()
            };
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

    /// The pointer left the window or the window lost focus: no hot button and no tip. Whether
    /// the toolbar changed.
    pub fn leave(&mut self) -> bool {
        let hot = self.bar.hot.take().is_some();
        let more = std::mem::take(&mut self.bar.more_hot);
        self.hide_tip() || hot || more
    }

    /// Drops the tip and its rest; `true` when it was up.
    pub fn hide_tip(&mut self) -> bool {
        self.rest = None;
        std::mem::take(&mut self.tip_up)
    }

    /// A tick while the pointer rests on a button: the tip comes up once the rest is long enough.
    pub fn tick(&mut self) -> Reply {
        let Some(rest) = self.rest.filter(|_| !self.tip_up) else {
            return Reply::none();
        };
        if rest.due(Instant::now(), TIP_DELAY) {
            self.tip_up = true;
            return Reply::redraw();
        }
        Reply {
            tick: true,
            ..Reply::none()
        }
    }

    /// Draws the tip that is up, `text` naming its button, inside `client`.
    pub fn draw_tip(
        &self,
        c: &mut Canvas,
        ctx: &Ctx,
        client: Rect,
        text: impl FnOnce(usize) -> Option<String>,
    ) {
        let Some(rest) = self.rest.filter(|_| self.tip_up) else {
            return;
        };
        let Some(text) = text(rest.on) else {
            return;
        };
        let tc = tooltip::draw_tip_at(&ctx.theme, &ctx.text, &text, c.scale());
        let size = (tc.width as i32, tc.height as i32);
        let (x, y) = tooltip::place(rest.at, size, client, true);
        c.blit_over(x, y, &tc);
    }
}

/// The rebar behind the toolbar: one band of big buttons.
pub fn rebar_of(cm: &ControlMetrics) -> Rebar {
    Rebar {
        bands: vec![Band {
            height: toolbar::height(true, cm),
        }],
    }
}

/// A button's tip: its row's name, and its key when the row has one.
pub fn tip_text(name: &str, key: Option<&str>) -> String {
    match key {
        Some(key) => tr!("button-tip", name = name.to_string(), key = key.to_string()),
        None => name.to_string(),
    }
}
