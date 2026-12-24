//! The rebar through the style's `Part::Rebar` and `Part::RebarBand`. The rebar hands over which
//! lines wear a band line; Blue's first band wears none.

use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};

const LINE_H: i32 = 2;

pub fn draw(st: &Style, c: &mut Canvas, p: &Paint, r: Rect, lines: &[i32]) -> bool {
    if !st.has_parts(&[Part::Rebar, Part::RebarBand]) {
        return false;
    }
    st.draw(c, r, Part::Rebar, State::Normal, p.s);
    for &y in lines {
        let line = Rect::new(r.x, y, r.width, LINE_H * p.s);
        st.draw(c, line, Part::RebarBand, State::Normal, p.s);
    }
    true
}
