//! Reprise Glass's backdrop: what lies behind glass chrome, blurred, streaked and tinted, drawn by
//! GLES shaders as one Smithay render element per piece of glass. [`flip`], [`colorfx`], [`dimfx`],
//! [`water`], [`fluid`] and [`strokes`] are the other effects.
//!
//! Without a [`Source`] glass copies and blurs the frame beneath it, other glass included; with one
//! it draws from the blurred [`Picture`] of a backdrop the host drew.
//!
//! The host puts a glass element directly below the chrome it backs, and keeps the picture, capture
//! and water textures off other contexts: their frames end with `GlesFrame::finish_unsynced`, no
//! flush or fence, and the frame that reads them flushes.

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
pub use element::{Glass, GlassElement, GlassFrame, GlassFx, Shape, shrink};
pub use flip::{FlipCard, FlipCardElement, FlipFx, mipmaps};
pub use fluid::{FluidElement, FluidFx, FluidPool};
pub use lens::Lens;
pub use picture::{Drawing, Picture, Source, Update};
pub use strokes::{Stroke, StrokeElement, StrokeFx, Strokes};
pub use water::{Pool, WaterElement, WaterFx};
