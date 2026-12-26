//! What a client of `reprise_input_v1` may hold. The compositor ends the client's whole link, and
//! with it reprise-portal's every share, remote control and capture, at one more.

pub const SHORTCUTS: usize = 16;
pub const CAPTURES: usize = 8;
/// On one capture: each pointer motion walks them all.
pub const BARRIERS: usize = 64;
