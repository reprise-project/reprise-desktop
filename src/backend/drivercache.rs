//! Has Mesa's Intel driver give back the buffers it keeps for reuse.
//!
//! iris holds on to the buffer of a deleted texture. It looks through the held ones only when a
//! buffer is freed: one that lay unused for two seconds is first marked for the kernel to take,
//! and two seconds later closed. The last frames of a resize free hundreds of MiB and a desktop at
//! rest frees nothing after them, so [`WAIT`] after a frame a buffer is made and freed for it, and
//! again [`STEP`] later. A window that comes back finds its buffers held until then, and its first
//! frames are late without them.

use std::time::{Duration, Instant};

use smithay::{
    backend::renderer::gles::{GlesError, GlesRenderer, ffi},
    reexports::calloop::timer::{TimeoutAction, Timer},
};

use crate::compositor::State;

const WAIT: Duration = Duration::from_secs(60);

/// iris counts whole seconds and wants two between a buffer's last use and each step.
const STEP: Duration = Duration::from_millis(2100);

/// Over the 1 MiB up to which iris cuts buffers from a shared one, whose free skips the look.
const BUFFER: isize = 2 << 20;

pub(super) struct DriverCache {
    /// The renderer is iris.
    kept: bool,
    frame: Instant,
    armed: bool,
    /// The first of the two looks is done.
    marked: bool,
}

impl DriverCache {
    pub(super) fn new(renderer: &str) -> DriverCache {
        DriverCache {
            kept: renderer.starts_with("Mesa Intel"),
            frame: Instant::now(),
            armed: false,
            marked: false,
        }
    }

    /// Notes a frame at `now`; whether the timer needs arming.
    fn drew(&mut self, now: Instant) -> bool {
        self.frame = now;
        self.kept && !std::mem::replace(&mut self.armed, true)
    }

    /// A look at `now` is done; when the next has to follow, if any. Both came too early for what a
    /// frame just before them freed.
    fn next(&mut self, now: Instant) -> Option<Duration> {
        self.marked = !self.marked;
        if self.marked {
            return Some(STEP);
        }
        self.armed = now < self.frame + 2 * STEP;
        self.armed.then_some(WAIT)
    }
}

/// A frame was rendered: the driver looks through its buffers twice, [`WAIT`] from now at most.
pub(super) fn drew(state: &mut State) {
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    if !b.driver_cache.drew(Instant::now()) {
        return;
    }
    let timer = Timer::from_duration(WAIT);
    let armed = state.handle.insert_source(timer, |_, _, state| {
        let Some(b) = state.backend.as_mut() else {
            return TimeoutAction::Drop;
        };
        if let Err(e) = free_one(&mut b.renderer) {
            log::warn!("driver cache: {e}");
        }
        (b.driver_cache.next(Instant::now())).map_or(TimeoutAction::Drop, TimeoutAction::ToDuration)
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

    /// When the driver looks through its buffers for frames at `frames`, in ms, and nothing after
    /// them.
    fn looks(renderer: &str, frames: &[u64]) -> Vec<u64> {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut cache = DriverCache::new(renderer);
        let (mut next, mut ran) = (None, Vec::new());
        for &f in frames.iter().chain(&[u64::MAX]) {
            while let Some(t) = next.filter(|&t| t < f) {
                ran.push(t);
                next = cache.next(at(t)).map(|d| t + d.as_millis() as u64);
            }
            if f != u64::MAX && cache.drew(at(f)) {
                next = Some(f + WAIT.as_millis() as u64);
            }
        }
        ran
    }

    #[test]
    fn the_driver_looks_twice_a_minute_after_a_frame_and_then_no_more() {
        let intel = "Mesa Intel(R) Graphics (ADL-N)";
        assert_eq!(looks(intel, &[0]), [60_000, 62_100]);
        assert_eq!(looks(intel, &[0, 16, 57_000]), [60_000, 62_100]);
        assert_eq!(
            looks(intel, &[0, 59_000]),
            [60_000, 62_100, 122_100, 124_200],
            "the first two come too early for the last frame's buffers"
        );
        assert_eq!(
            looks(intel, &[0, 100_000]),
            [60_000, 62_100, 160_000, 162_100]
        );
        let blinking: Vec<u64> = (0..240).map(|i| i * 500).collect();
        assert_eq!(
            looks(intel, &blinking).len(),
            4,
            "a caret blinks for two minutes"
        );
        assert_eq!(looks("AMD Radeon 780M", &[0]), [0; 0]);
    }
}
