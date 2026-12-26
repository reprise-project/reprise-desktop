//! What the renderer does to itself once its fonts are mapped and before it reads the file
//! ([`repriseconfine::child`]). hayro and its rasterizer start no threads, so the filter lets none
//! be made.

use std::io;

use repriseconfine::child::{self, Landlock};
use repriseconfine::seccomp::single_threaded;

use super::Limits;

/// Room for the libraries and the heap's slack, past the executable's own size.
const PROGRAM: u64 = 256 << 20;
/// The main thread's stack when RLIMIT_STACK sets none.
const STACK: u64 = 8 << 20;
/// The most one page's drawing may hold: its picture, the rasterizer's strips, decoded
/// images and the render cache.
pub const HEAP: u64 = 1 << 30;

pub fn limits(limits: Limits, exe: u64, fonts: u64, stack: u64) -> child::Limits {
    child::Limits {
        address_space: PROGRAM
            .saturating_add(exe)
            .saturating_add(stack)
            .saturating_add(limits.file)
            .saturating_add(fonts)
            .saturating_add(HEAP),
        cpu_seconds: limits.cpu_seconds.max(1),
        arenas: 1,
    }
}

/// `fonts` is the bytes mapped. Refused once the process has started a thread.
pub fn confine(limits: Limits, fonts: u64) -> io::Result<Landlock> {
    let exe = std::fs::metadata("/proc/self/exe").map_or(0, |m| m.len());
    let set = self::limits(limits, exe, fonts, child::stack_size(STACK));
    child::confine(&set, &single_threaded(std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_space_holds_the_program_the_file_the_fonts_and_the_heap() {
        let l = Limits { file: 64 << 20, cpu_seconds: 600 };
        let set = limits(l, 100 << 20, 20 << 20, 8 << 20);
        assert_eq!(
            set.address_space,
            (256 << 20) + (100 << 20) + (8 << 20) + (64 << 20) + (20 << 20) + (1 << 30)
        );
        assert_eq!((set.cpu_seconds, set.arenas), (600, 1));
    }
}
