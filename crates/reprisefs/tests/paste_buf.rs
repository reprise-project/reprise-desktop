//! A `PasteBuf` never hands the allocator a block that still holds the pasted bytes.
//! Its own binary: the check is a global allocator that scans every block as
//! it is freed.

use reprisefs::pipe::PasteBuf;
use zeroize::Zeroize;

const NEEDLE: &[u8] = b"qZ7";

#[path = "alloc/scanning.rs"]
mod scanning;
use scanning::{Scanning, copies_freed_by};

#[global_allocator]
static GLOBAL: Scanning = Scanning(|block| block.windows(NEEDLE.len()).any(|w| w == NEEDLE));

fn filled(tail: &[u8]) -> PasteBuf {
    let mut buf = PasteBuf::default();
    assert!(buf.push(NEEDLE));
    for _ in 0..8 {
        assert!(buf.push(&[b'x'; 4096]));
    }
    assert!(buf.push(tail));
    buf
}

#[test]
fn a_paste_buffer_leaves_no_copy_of_its_bytes_in_freed_memory() {
    let planted = copies_freed_by(|| drop(std::hint::black_box(NEEDLE.to_vec())));
    assert_eq!(planted, 1, "the search sees a planted copy");
    let left = copies_freed_by(|| {
        let mut text = filled(b"end").into_text();
        assert!(text.starts_with("qZ7") && text.ends_with("end"));
        text.zeroize();
        let mut text = filled(b"\xff").into_text();
        assert!(text.starts_with("qZ7") && text.ends_with('\u{fffd}'));
        text.zeroize();
        let buf = filled(b"");
        assert!(buf.bytes().starts_with(NEEDLE));
        drop(buf);
    });
    assert_eq!(left, 0, "no freed block holds the pasted bytes");
}
