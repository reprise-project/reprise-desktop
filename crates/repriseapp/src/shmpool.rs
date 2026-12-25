//! Shm pools whose buffers each fill whole pages of a memfd sealed against shrinking, so the
//! compositor can wrap a buffer's pages as a dma-buf instead of copying them. Starting at whole
//! pages, `SlotPool`'s growth keeps every slot offset and the file's length on page boundaries.

use smithay_client_toolkit::{
    globals::ProvidesBoundGlobal,
    shm::{
        CreatePoolError,
        slot::{Buffer, CreateBufferError, SlotPool},
    },
};
use wayland_client::protocol::wl_shm;

pub(crate) fn whole_pages(bytes: usize) -> usize {
    let page = page_size();
    bytes.max(1).div_ceil(page) * page
}

fn page_size() -> usize {
    // SAFETY: sysconf only reads a system value.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(page).ok().filter(|&p| p > 0).unwrap_or(4096)
}

pub(crate) fn new_pool(
    bytes: usize,
    shm: &impl ProvidesBoundGlobal<wl_shm::WlShm, 1>,
) -> Result<SlotPool, CreatePoolError> {
    SlotPool::new(whole_pages(bytes), shm)
}

pub(crate) fn create_buffer(
    pool: &mut SlotPool,
    bw: i32,
    bh: i32,
) -> Result<(Buffer, &mut [u8]), CreateBufferError> {
    let stride = bw * 4;
    let len = bh as usize * stride as usize;
    let slot = pool.new_slot(whole_pages(len))?;
    let buffer = pool.create_buffer_in(&slot, bw, bh, stride, wl_shm::Format::Argb8888)?;
    Ok((buffer, &mut pool.raw_data_mut(&slot)[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay_client_toolkit::registry::SimpleGlobal;
    use std::os::unix::net::UnixStream;
    use wayland_client::{Connection, delegate_noop, protocol::wl_registry};

    struct State;
    delegate_noop!(State: ignore wl_registry::WlRegistry);
    delegate_noop!(State: ignore wl_shm::WlShm);

    #[test]
    fn whole_pages_rounds_up_to_at_least_one_page() {
        let page = page_size();
        assert_eq!(whole_pages(0), page);
        assert_eq!(whole_pages(1), page);
        assert_eq!(whole_pages(page), page);
        assert_eq!(whole_pages(page + 1), 2 * page);
    }

    #[test]
    fn the_pool_stays_whole_pages_as_it_grows() {
        // Nothing answers: the pool only sends.
        let (ours, _peer) = UnixStream::pair().unwrap();
        let conn = Connection::from_socket(ours).unwrap();
        let queue = conn.new_event_queue::<State>();
        let registry = conn.display().get_registry(&queue.handle(), ());
        let shm = registry.bind::<wl_shm::WlShm, _, _>(1, 1, &queue.handle(), ());
        let mut pool = new_pool(100 * 30 * 4, &SimpleGlobal::<_, 1>::from_bound(shm)).unwrap();
        let mut buffers = Vec::new();
        for (w, h) in [(100, 30), (100, 30), (333, 77), (7, 3)] {
            let (buffer, pixels) = create_buffer(&mut pool, w, h).unwrap();
            assert_eq!(pixels.len(), (w * h * 4) as usize);
            buffers.push(buffer);
            assert_eq!(pool.len() % page_size(), 0, "{} bytes after {w}x{h}", pool.len());
        }
    }
}
