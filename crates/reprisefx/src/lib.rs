//! Reprise Glass's backdrop: what lies behind glass chrome, blurred, streaked and tinted, drawn by
//! GLES shaders as one Smithay render element per piece of glass. [`flip`], [`colorfx`], [`dimfx`],
//! [`water`], [`fluid`] and [`strokes`] are the other effects.
//!
//! # How a frame draws glass
//!
//! Without a [`Source`], [`GlassElement`] is a framebuffer effect. When anything below it changed
//! within its geometry, or the element did, the damage tracker damages its whole geometry and calls
//! `capture_framebuffer` before `draw`:
//!
//! 1. capture: blit the framebuffer under the element into a texture of half the resolution (a
//!    quarter for the coarse blur or at output scale 2 and up), blur it in two passes and blend the
//!    streaks (`reprisekit::glass::streak`) over it, unless the style lays them over the drawn
//!    glass. The textures live in the tracker's per-element cache.
//! 2. draw: each [`Shape`] draws the blurred picture through the glass program, holes left out of
//!    the drawn damage.
//!
//! The geometry is the shapes' bounds grown by [`blur::reach`] and the lens's, so a change that
//! close recaptures it. With no damage there it draws from the cached picture.
//!
//! A capture sees everything beneath the element, glass included. A host that keeps chrome out of
//! glass draws its own backdrop per output and blurs it once into the output's [`Picture`]. Glass
//! given its [`Source`] is a plain element, damaged only where the picture changed.
//!
//! # What the host does
//!
//! - Put a glass element directly below the chrome it backs.
//! - Glass beneath other glass, drawn into that glass's own backdrop, is a second [`Glass`] with
//!   [`GlassFrame::downscale`] the [`blur::backdrop_downscale`], the shapes laid out on the output,
//!   and a source.
//! - Keep the picture, capture and water textures off other contexts: their frames end with
//!   `GlesFrame::finish_unsynced`, no flush or fence, and the frame that reads them flushes.
//! - `[glass] fast_drag`: pass [`blur::quality`]. A new quality changes the element's commit, so
//!   the drag's end blurs at full quality in the next frame. A host with its own backdrop may show
//!   the coarse picture and update it after the frame is submitted; [`Source::changed_since`] says
//!   where that changed it.
//! - `[glass] blur_rate`: while only client commits changed what lies under glass and its last blur
//!   is younger than `1 / blur_rate` seconds, hold ([`Update::hold`], [`GlassFrame::hold`]). When
//!   the cap's timer fires, call `refresh` and schedule a frame.
//!
//! # Rotated outputs and region captures
//!
//! A rotated or flipped output draws into a framebuffer in the panel's orientation, so the picture
//! lies in that orientation and the draw maps shapes, corners and streaks through the frame's
//! transform (`space`). Shapes and holes are kept relative to the element (`dst`), so a region
//! capture that relocates every element shows the glass where it is on the output.

pub mod blur;
pub mod colorfx;
pub mod dimfx;
mod element;
pub mod flip;
pub mod fluid;
mod fluid_gl;
mod fluid_shaders;
pub mod headless;
pub mod lens;
mod picture;
mod shaders;
mod space;
pub mod strokes;
pub mod water;

pub use blur::Quality;
pub use colorfx::{ColorElement, ColorFx};
pub use dimfx::DimFx;
pub use element::{Glass, GlassElement, GlassFrame, GlassFx, Shape};
pub use flip::{FlipCard, FlipCardElement, FlipFx, mipmaps};
pub use fluid::{FluidElement, FluidFx, FluidPool};
pub use lens::Lens;
pub use picture::{Drawing, Picture, Source, Update};
pub use strokes::{Stroke, StrokeElement, StrokeFx, Strokes};
pub use water::{Pool, WaterElement, WaterFx};
