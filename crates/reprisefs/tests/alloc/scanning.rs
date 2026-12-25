//! A global allocator that searches each block it frees for a secret, for the tests that show that
//! none is left behind. Each is a binary of its own and first frees a copy that the search must see.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static COPIES: Cell<usize> = const { Cell::new(0) };
}

/// Holds the search: whether a block has the secret in it.
pub struct Scanning(pub fn(&[u8]) -> bool);

// SAFETY: forwards every call to `System`, zero-filling fresh blocks so `dealloc` can read them
// whole before freeing them. `realloc` keeps the default, so an outgrown block is freed here too.
unsafe impl GlobalAlloc for Scanning {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract is `System::alloc_zeroed`'s.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ARMED.try_with(Cell::get).unwrap_or(false) {
            // SAFETY: `ptr` is a live block of `layout.size()` bytes until the call below, and
            // `alloc` zero-filled it, so spare capacity past a `Vec`'s length is initialised.
            let block = unsafe { std::slice::from_raw_parts(ptr, layout.size()) };
            if (self.0)(block) {
                let _ = COPIES.try_with(|n| n.set(n.get() + 1));
            }
        }
        // SAFETY: the caller's contract is `System::dealloc`'s.
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// The blocks with the secret that `f` frees on this thread.
pub fn copies_freed_by(f: impl FnOnce()) -> usize {
    COPIES.set(0);
    ARMED.set(true);
    f();
    ARMED.set(false);
    COPIES.get()
}
