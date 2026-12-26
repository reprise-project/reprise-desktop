//! What reprise-decode does to itself before it reads the file ([`repriseconfine::child`]). The
//! decoders start no threads, so the filter lets none be made.

use std::io;

use reprise_decode_protocol::Request;
use reprise_decode_protocol::serve::{FILE_MAX, SERVE_CPU, SIDE_MAX, SIZES_MAX};
use repriseconfine::child::{self, Landlock};
use repriseconfine::seccomp::single_threaded;

/// Room for the executable, its libraries and the main heap's slack.
const PROGRAM: u64 = 256 << 20;
/// The main thread's stack when RLIMIT_STACK sets none.
const STACK: u64 = 8 << 20;

/// The one memory limit of a decode. The address space holds the file, the larger decoder's heap
/// budget, a picture's worth of slack and the stack. The CPU time is the deadline.
pub fn limits(r: Request, stack: u64) -> child::Limits {
    let heap = crate::heap_budget(r.pixels).saturating_add(r.pixels);
    child::Limits {
        address_space: PROGRAM.saturating_add(stack).saturating_add(r.len).saturating_add(heap),
        cpu_seconds: r.deadline.as_secs().max(1),
        arenas: 1,
    }
}

const _: () = assert!(
    FILE_MAX == reprisesvg::SVG_MAX_BYTES as u64 && SIDE_MAX == reprisesvg::MAX_SIDE,
    "the protocol's caps are the ones reprisesvg draws within"
);

/// For `--serve`: the file, the pixmaps, the largest request's pictures and the stack.
pub fn serve_limits(stack: u64) -> child::Limits {
    let pictures = SIZES_MAX as u64 * u64::from(SIDE_MAX).pow(2) * 4;
    child::Limits {
        address_space: PROGRAM + stack + FILE_MAX + reprisesvg::SVG_MAX_PIXMAP_BYTES + pictures,
        cpu_seconds: SERVE_CPU,
        arenas: 1,
    }
}

/// Refused once the process has started a thread.
pub fn confine(r: Request) -> io::Result<Landlock> {
    let set = limits(r, child::stack_size(STACK));
    child::confine(&set, &single_threaded(std::process::id()))
}

pub fn confine_serve() -> io::Result<Landlock> {
    let set = serve_limits(child::stack_size(STACK));
    child::confine(&set, &single_threaded(std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprise_decode_protocol::Format;
    use std::time::Duration;

    #[test]
    fn the_address_space_holds_the_file_the_heap_and_the_stack() {
        let r = Request {
            format: Format::Jxl,
            len: 64 << 20,
            pixels: 96 << 20,
            deadline: Duration::from_secs(60),
        };
        let set = limits(r, 8 << 20);
        assert_eq!(
            set.address_space,
            (256 << 20) + (8 << 20) + (64 << 20) + 5 * (96 << 20) + (4 << 20)
        );
        assert_eq!((set.cpu_seconds, set.arenas), (60, 1));
    }

    #[test]
    fn a_serving_decoders_address_space_holds_the_file_the_pixmaps_and_four_1024_px_pictures() {
        let set = serve_limits(8 << 20);
        assert_eq!(
            set.address_space,
            (256 << 20) + (8 << 20) + (1 << 20) + (64 << 20) + 4 * (4 << 20)
        );
        assert_eq!((set.cpu_seconds, set.arenas), (120, 1));
    }
}
