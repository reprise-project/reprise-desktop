//! Has Mesa's Intel driver give back the buffers it keeps for reuse.
//!
//! iris holds on to the buffer of a deleted texture. It looks through the held ones only when a
//! buffer is freed: one that lay unused for two seconds is first marked for the kernel to take,
//! and two seconds later closed. The last frames of a resize free hundreds of MiB and a desktop at
//! rest frees nothing after them, so two rounds of [`REST`] past the last frame a buffer is made
//! and freed for it.

use std::time::{Duration, Instant};

use smithay::{
    backend::renderer::gles::{GlesError, GlesRenderer, ffi},
    reexports::calloop::timer::{TimeoutAction, Timer},
};

use crate::compositor::State;

/// iris counts whole seconds and wants two between a buffer's last use and each step.
const REST: Duration = Duration::from_millis(2100);

/// Over the 1 MiB up to which iris cuts buffers from a shared one, whose free skips the look.
const BUFFER: isize = 2 << 20;

pub(super) struct DriverCache {
    /// The renderer is iris.
    kept: bool,
    frame: Instant,
    armed: bool,
}

impl DriverCache {
    pub(super) fn new(renderer: &str) -> DriverCache {
        DriverCache {
            kept: renderer.starts_with("Mesa Intel"),
            frame: Instant::now(),
            armed: false,
        }
    }

    /// Notes a frame at `now`; whether the timer needs arming.
    fn drew(&mut self, now: Instant) -> bool {
        self.frame = now;
        self.kept && !std::mem::replace(&mut self.armed, true)
    }

    /// A round at `now` is done; whether another has to follow.
    fn goes_on(&mut self, now: Instant) -> bool {
        self.armed = now < self.frame + 2 * REST;
        self.armed
    }
}

/// A frame was rendered: rounds run until two of them came after it.
pub(super) fn drew(state: &mut State) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    if !b.driver_cache.drew(Instant::now()) {
        return;
    }
    let timer = Timer::from_duration(REST);
    let armed = state.handle.insert_source(timer, |_, _, state| {
        let Some(b) = state.backend.as_mut() else {
            return TimeoutAction::Drop;
        };
        if let Err(e) = free_one(&mut b.renderer) {
            log::warn!("driver cache: {e}");
        }
        match b.driver_cache.goes_on(Instant::now()) {
            true => TimeoutAction::ToDuration(REST),
            false => TimeoutAction::Drop,
        }
    });
    if let Err(e) = armed {
        log::warn!("driver cache: not looked through: {}", e.error);
    }
}

fn free_one(renderer: &mut GlesRenderer) -> Result<(), GlesError> {
    renderer.with_context(|gl| {
        let mut id = 0;
        // SAFETY: the context is current inside `with_context`; deleting the bound buffer leaves
        // the target unbound, as the renderer leaves it.
        unsafe {
            gl.GenBuffers(1, &mut id);
            gl.BindBuffer(ffi::PIXEL_PACK_BUFFER, id);
            gl.BufferData(
                ffi::PIXEL_PACK_BUFFER,
                BUFFER,
                std::ptr::null(),
                ffi::STREAM_DRAW,
            );
            gl.DeleteBuffers(1, &id);
            // Mesa queues the free until the next flush.
            gl.Flush();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When the rounds run for frames at `frames`, in ms, and nothing after them.
    fn rounds(renderer: &str, frames: &[u64]) -> Vec<u64> {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut cache = DriverCache::new(renderer);
        let (mut next, mut ran) = (None, Vec::new());
        let rest = REST.as_millis() as u64;
        for &f in frames.iter().chain(&[u64::MAX]) {
            while let Some(t) = next.filter(|&t| t < f) {
                ran.push(t);
                next = cache.goes_on(at(t)).then_some(t + rest);
            }
            if f != u64::MAX && cache.drew(at(f)) {
                next = Some(f + rest);
            }
        }
        ran
    }

    #[test]
    fn two_rounds_follow_the_last_frame_and_then_none() {
        let intel = "Mesa Intel(R) Graphics (ADL-N)";
        assert_eq!(rounds(intel, &[0]), [2100, 4200]);
        assert_eq!(
            rounds(intel, &[0, 16, 2000]),
            [2100, 4200, 6300],
            "the one 100 ms after the last frame comes too early for its buffers"
        );
        assert_eq!(rounds(intel, &[0, 10_000]), [2100, 4200, 12_100, 14_200]);
        assert_eq!(rounds("AMD Radeon 780M", &[0]), [0; 0]);
    }
}
