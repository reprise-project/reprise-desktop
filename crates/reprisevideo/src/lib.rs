//! The screen's PipeWire stream, sound capture and the video encoders, shared by the remote desktop
//! server and the screen recorder.

pub mod encode;
pub mod monitor;
pub mod stream;

#[cfg(test)]
pub(crate) mod testgpu;
