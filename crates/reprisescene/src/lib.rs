//! A retained scene tree for the compositor, turned into Smithay render elements per output.
//!
//! A [`Scene`] holds a root tree; trees hold children bottom first. Leaves are rects, buffers (a
//! CPU canvas or a texture), client surface trees and host-made custom nodes. Handles ([`NodeId`]
//! and its typed forms) are plain values; a verb on a destroyed node does nothing.
//!
//! Each frame, [`Scene::render_elements`] gives an output's elements front to back, and Smithay's
//! `OutputDamageTracker` works out the damage from their Ids, commit counters and geometry. After
//! the render, [`Scene::update_surfaces`], [`Scene::send_frames`] and
//! [`Scene::take_presentation_feedback`] serve the client surfaces on it from one
//! [`Scene::surface_pass`].
//!
//! A surface wholly under opaque leaves takes no frames from that output; the primary output is the
//! one drawing it whose overlap with its box is largest.

mod cover;
mod grid;
mod node;
mod query;
mod render;
mod scene;
mod surface;

#[doc(hidden)]
pub use grid::tree_walks;
pub use grid::{plane_format, surface_elements};
pub use node::{
    BufferId, CustomElement, CustomId, CustomNode, Input, NodeId, RectId, SurfaceId, TreeId,
};
pub use query::{Hit, copied, mode, output_rect, own_size, set_copied, shown_size};
pub use render::{BufferElement, Mark, SceneElement, View};
pub use scene::{Prepared, Scene};
pub use surface::SurfacePass;

#[cfg(test)]
mod tests;
