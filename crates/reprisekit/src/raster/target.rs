//! What a canvas's device pixels land on: the scale it draws at and, for smoothed text on an
//! opaque ground, the order of the screen's subpixels across the canvas. Text draws per subpixel
//! only on a real output at fractional scale 1 whose subpixels run horizontally after
//! the output's turn; [`Target::screen`] and [`Target::client`] hold that rule.

/// The order of a pixel's red, green and blue stripes, left to right across the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lcd {
    Rgb,
    Bgr,
}

/// A panel's physical subpixel layout, as wl_output names it. `Vrgb` stacks red over blue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Order {
    Unknown,
    None,
    Rgb,
    Bgr,
    Vrgb,
    Vbgr,
}

/// An output's transform, as wl_output names it: the content is turned counter-clockwise onto
/// the panel, a flipped one mirrored left to right first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Turn {
    Normal,
    R90,
    R180,
    R270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

/// The `[fonts] subpixel` setting: off, each output's reported order, or an order for all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Subpixel {
    #[default]
    Off,
    Auto,
    Rgb,
    Bgr,
}

/// The device scale a canvas draws at, and the subpixel order its text may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    scale: i32,
    lcd: Option<Lcd>,
}

impl Target {
    /// Drawing at `scale` (at least 1) with greyscale text.
    pub fn plain(scale: i32) -> Target {
        Target {
            scale: scale.max(1),
            lcd: None,
        }
    }

    /// An output the compositor draws for: `physical` is the connector's order, `turn` the
    /// output's transform and `fractional` its scale.
    pub fn screen(
        setting: Subpixel,
        physical: Order,
        turn: Turn,
        fractional: f64,
        is_virtual: bool,
    ) -> Target {
        let order = published(setting, physical, is_virtual);
        Target::drawn(setting, order, turn, fractional)
    }

    /// A program's surface on an output whose wl_output carries `order`. The setting applies
    /// here as well, since wl_output keeps the order it had when the monitor connected.
    pub fn client(setting: Subpixel, order: Order, turn: Turn, fractional: f64) -> Target {
        Target::drawn(setting, published(setting, order, false), turn, fractional)
    }

    fn drawn(setting: Subpixel, order: Order, turn: Turn, fractional: f64) -> Target {
        let scale = draw_scale(fractional);
        // `draw_scale`'s tolerance: a hair over 1 draws at scale 1.
        let lcd = if setting != Subpixel::Off && (fractional - 1.0).abs() < 1e-3 {
            across(order, turn)
        } else {
            None
        };
        Target { scale, lcd }
    }

    pub fn scale(&self) -> i32 {
        self.scale
    }

    pub fn lcd(&self) -> Option<Lcd> {
        self.lcd
    }

    /// A canvas's own target, read back from the order it was made with.
    pub(super) fn with_lcd(self, lcd: Option<Lcd>) -> Target {
        Target { lcd, ..self }
    }
}

/// The order an output publishes on wl_output: the `rgb` or `bgr` setting's on a real output,
/// else the connector's. A virtual output, or a connector without subpixels, has none.
pub fn published(setting: Subpixel, drm: Order, is_virtual: bool) -> Order {
    match (setting, drm) {
        _ if is_virtual => Order::None,
        (_, Order::None) => Order::None,
        (Subpixel::Rgb, _) => Order::Rgb,
        (Subpixel::Bgr, _) => Order::Bgr,
        (Subpixel::Off | Subpixel::Auto, _) => drm,
    }
}

/// The whole scale a canvas draws at on an output at `fractional`: rounded up, a hair above a
/// whole number counting as it, within 1..=4.
pub fn draw_scale(fractional: f64) -> i32 {
    if fractional.is_finite() {
        ((fractional - 1e-3).ceil() as i32).clamp(1, 4)
    } else {
        1
    }
}

/// A direction on the panel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dir {
    Right,
    Left,
    Down,
    Up,
}

impl Dir {
    fn back(self) -> Dir {
        match self {
            Dir::Right => Dir::Left,
            Dir::Left => Dir::Right,
            Dir::Down => Dir::Up,
            Dir::Up => Dir::Down,
        }
    }
}

impl Turn {
    /// The panel directions the canvas's +x and +y point along once this turn lays it on the panel.
    fn axes(self) -> (Dir, Dir) {
        match self {
            Turn::Normal => (Dir::Right, Dir::Down),
            Turn::R90 => (Dir::Up, Dir::Right),
            Turn::R180 => (Dir::Left, Dir::Up),
            Turn::R270 => (Dir::Down, Dir::Left),
            Turn::Flipped => (Dir::Left, Dir::Down),
            Turn::Flipped90 => (Dir::Down, Dir::Right),
            Turn::Flipped180 => (Dir::Right, Dir::Up),
            Turn::Flipped270 => (Dir::Up, Dir::Left),
        }
    }
}

impl Order {
    /// This panel order as read on a canvas `turn` lays on the panel: across it (`Rgb`, `Bgr`) or
    /// down it (`Vrgb`, `Vbgr`). `Unknown` and `None` stay as they are.
    pub fn turned(self, turn: Turn) -> Order {
        let red_to_blue = match self {
            Order::Unknown | Order::None => return self,
            Order::Rgb => Dir::Right,
            Order::Bgr => Dir::Left,
            Order::Vrgb => Dir::Down,
            Order::Vbgr => Dir::Up,
        };
        let (x, y) = turn.axes();
        if red_to_blue == x {
            Order::Rgb
        } else if red_to_blue == x.back() {
            Order::Bgr
        } else if red_to_blue == y {
            Order::Vrgb
        } else {
            Order::Vbgr
        }
    }
}

/// `order` read left to right across the canvas once `turn` lays the canvas on the panel; `None`
/// when the stripes run down the canvas or the order is not known.
fn across(order: Order, turn: Turn) -> Option<Lcd> {
    match order.turned(turn) {
        Order::Rgb => Some(Lcd::Rgb),
        Order::Bgr => Some(Lcd::Bgr),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDERS: [Order; 6] = [
        Order::Unknown,
        Order::None,
        Order::Rgb,
        Order::Bgr,
        Order::Vrgb,
        Order::Vbgr,
    ];
    const TURNS: [Turn; 8] = [
        Turn::Normal,
        Turn::R90,
        Turn::R180,
        Turn::R270,
        Turn::Flipped,
        Turn::Flipped90,
        Turn::Flipped180,
        Turn::Flipped270,
    ];

    #[test]
    fn each_order_and_turn_gives_the_canvas_order() {
        use Lcd::{Bgr as B, Rgb as R};
        // Rows follow ORDERS, columns TURNS.
        let want: [[Option<Lcd>; 8]; 6] = [
            [None; 8],
            [None; 8],
            [Some(R), None, Some(B), None, Some(B), None, Some(R), None],
            [Some(B), None, Some(R), None, Some(R), None, Some(B), None],
            [None, Some(B), None, Some(R), None, Some(R), None, Some(B)],
            [None, Some(R), None, Some(B), None, Some(B), None, Some(R)],
        ];
        for (order, row) in ORDERS.iter().zip(want) {
            for (turn, lcd) in TURNS.iter().zip(row) {
                let t = Target::screen(Subpixel::Auto, *order, *turn, 1.0, false);
                assert_eq!(t.lcd(), lcd, "{order:?} turned {turn:?}");
                assert_eq!(t.scale(), 1);
            }
        }
    }

    #[test]
    fn the_rgb_and_bgr_settings_override_the_connector() {
        let t = |s| Target::screen(s, Order::Unknown, Turn::Normal, 1.0, false).lcd();
        assert_eq!(t(Subpixel::Rgb), Some(Lcd::Rgb));
        assert_eq!(t(Subpixel::Bgr), Some(Lcd::Bgr));
        assert_eq!(
            t(Subpixel::Auto),
            None,
            "auto takes the connector's unknown"
        );
        let turned = Target::screen(Subpixel::Rgb, Order::Bgr, Turn::R180, 1.0, false);
        assert_eq!(turned.lcd(), Some(Lcd::Bgr), "the override is turned too");
    }

    #[test]
    fn a_fractional_or_doubled_output_draws_grey() {
        for (f, scale) in [(1.25, 2), (2.0, 2)] {
            let t = Target::screen(Subpixel::Rgb, Order::Rgb, Turn::Normal, f, false);
            assert_eq!((t.lcd(), t.scale()), (None, scale), "scale {f}");
        }
        let near = Target::screen(Subpixel::Rgb, Order::Rgb, Turn::Normal, 1.0000001, false);
        assert_eq!(
            (near.lcd(), near.scale()),
            (Some(Lcd::Rgb), 1),
            "a hair over 1"
        );
    }

    #[test]
    fn a_virtual_output_or_the_off_setting_draws_grey() {
        let virt = Target::screen(Subpixel::Rgb, Order::Rgb, Turn::Normal, 1.0, true);
        assert_eq!(virt.lcd(), None);
        let off = Target::screen(Subpixel::Off, Order::Rgb, Turn::Normal, 1.0, false);
        assert_eq!(off.lcd(), None);
        assert_eq!(Target::plain(0), Target::plain(1));
    }

    #[test]
    fn a_client_applies_the_setting_to_its_outputs_order() {
        let c = |s, order| Target::client(s, order, Turn::Normal, 1.0).lcd();
        assert_eq!(c(Subpixel::Auto, Order::Rgb), Some(Lcd::Rgb));
        assert_eq!(c(Subpixel::Auto, Order::Unknown), None);
        assert_eq!(c(Subpixel::Off, Order::Rgb), None);
        assert_eq!(c(Subpixel::Rgb, Order::Unknown), Some(Lcd::Rgb));
        assert_eq!(c(Subpixel::Bgr, Order::Rgb), Some(Lcd::Bgr));
        assert_eq!(c(Subpixel::Rgb, Order::None), None, "a virtual output");
    }

    #[test]
    fn the_published_order_is_the_override_on_a_real_output_and_none_on_a_virtual_one() {
        for drm in ORDERS {
            assert_eq!(published(Subpixel::Off, drm, false), drm);
            assert_eq!(published(Subpixel::Auto, drm, false), drm);
            let forced = |o| if drm == Order::None { Order::None } else { o };
            assert_eq!(published(Subpixel::Rgb, drm, false), forced(Order::Rgb));
            assert_eq!(published(Subpixel::Bgr, drm, false), forced(Order::Bgr));
            for s in [Subpixel::Off, Subpixel::Auto, Subpixel::Rgb, Subpixel::Bgr] {
                assert_eq!(published(s, drm, true), Order::None);
            }
        }
    }

    #[test]
    fn chrome_draws_at_the_scale_rounded_up() {
        assert_eq!(draw_scale(1.0), 1);
        assert_eq!(draw_scale(1.25), 2);
        assert_eq!(draw_scale(1.5), 2);
        assert_eq!(draw_scale(2.0), 2);
        assert_eq!(
            draw_scale(f64::from(2.000_000_2_f32)),
            2,
            "float noise over a whole number"
        );
        assert_eq!(draw_scale(2.25), 3);
        assert_eq!(draw_scale(0.5), 1);
        assert_eq!(draw_scale(9.0), 4);
        assert_eq!(draw_scale(f64::NAN), 1);
    }

    #[test]
    fn a_turned_horizontal_panel_reads_down_the_canvas() {
        assert_eq!(Order::Rgb.turned(Turn::R90), Order::Vrgb);
        assert_eq!(Order::Rgb.turned(Turn::R270), Order::Vbgr);
        assert_eq!(Order::Bgr.turned(Turn::Flipped90), Order::Vbgr);
        assert_eq!(Order::Vrgb.turned(Turn::Normal), Order::Vrgb);
        assert_eq!(Order::Vrgb.turned(Turn::Flipped180), Order::Vbgr);
        assert_eq!(Order::Unknown.turned(Turn::R90), Order::Unknown);
    }
}
