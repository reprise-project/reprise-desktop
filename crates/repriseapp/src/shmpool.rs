//! Shm pools whose buffers each fill whole pages of a memfd sealed against shrinking, so the
//! compositor can wrap a buffer's pages as a dma-buf instead of copying them.
//!
//! SCTK's `RawPool` makes the file a sealed memfd. A pool starts at whole pages and each buffer
//! takes a slot of whole pages, so `SlotPool`'s growth (to the end of the new slot, or double the
//! pool) keeps every slot offset and the file's length on page boundaries. A buffer costs under
//! one page more than its pixels.

use smithay_client_toolkit::{
    globals::ProvidesBoundGlobal,
    shm::{
        CreatePoolError,
        slot::{Buffer, CreateBufferError, SlotPool},
    },
};
use wayland_client::protocol::wl_shm;

/// `bytes` rounded up to whole pages, at least one.
pub(crate) fn whole_pages(bytes: usize) -> usize {
    let page = page_size();
    bytes.max(1).div_ceil(page) * page
}

fn page_size() -> usize {
    // SAFETY: sysconf only reads a system value.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(page)
        .ok()
        .filter(|&p| p > 0)
        .unwrap_or(4096)
}

/// A pool with room for `bytes`.
pub(crate) fn new_pool(
    bytes: usize,
    shm: &impl ProvidesBoundGlobal<wl_shm::WlShm, 1>,
) -> Result<SlotPool, CreatePoolError> {
    SlotPool::new(whole_pages(bytes), shm)
}

/// A `bw` x `bh` Argb8888 buffer in `pool`, and its pixels.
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
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;
    use wayland_client::{Connection, EventQueue, Proxy, delegate_noop, protocol::wl_registry};

    struct State;
    delegate_noop!(State: ignore wl_registry::WlRegistry);
    delegate_noop!(State: ignore wl_shm::WlShm);

    /// A client bound to a `wl_shm` that nothing serves; the test reads its requests off `peer`.
    struct Client {
        conn: Connection,
        _queue: EventQueue<State>,
        shm: SimpleGlobal<wl_shm::WlShm, 1>,
        peer: UnixStream,
    }

    fn client() -> Client {
        let (ours, peer) = UnixStream::pair().expect("socket pair");
        let conn = Connection::from_socket(ours).expect("connection");
        let queue = conn.new_event_queue::<State>();
        let qh = queue.handle();
        let registry = conn.display().get_registry(&qh, ());
        let shm = registry.bind::<wl_shm::WlShm, _, _>(1, 1, &qh, ());
        Client {
            conn,
            _queue: queue,
            shm: SimpleGlobal::from_bound(shm),
            peer,
        }
    }

    /// A request as its object id, opcode and argument words.
    struct Request {
        object: u32,
        opcode: u16,
        args: Vec<u32>,
    }

    /// Every request `c` sent so far, and the fds passed with them.
    fn sent(c: &Client) -> (Vec<Request>, Vec<OwnedFd>) {
        c.conn.flush().expect("flush");
        let (mut bytes, mut fds) = (Vec::new(), Vec::new());
        loop {
            let mut buf = [0u8; 4096];
            let mut control = [0u64; 32];
            let mut iov = libc::iovec {
                iov_base: buf.as_mut_ptr().cast(),
                iov_len: buf.len(),
            };
            // SAFETY: msghdr is plain data; the pointers set below outlive the recvmsg call.
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = std::mem::size_of_val(&control);
            let flags = libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC;
            // SAFETY: `msg` points at live buffers of the lengths it states.
            let n = unsafe { libc::recvmsg(c.peer.as_raw_fd(), &mut msg, flags) };
            if n <= 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..n as usize]);
            // SAFETY: the CMSG macros walk the control buffer recvmsg filled; each SCM_RIGHTS
            // entry holds `count` fds the kernel installed in this process.
            unsafe {
                let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
                while !cmsg.is_null() {
                    if (*cmsg).cmsg_level == libc::SOL_SOCKET
                        && (*cmsg).cmsg_type == libc::SCM_RIGHTS
                    {
                        let data = libc::CMSG_DATA(cmsg).cast::<i32>();
                        let count = ((*cmsg).cmsg_len - libc::CMSG_LEN(0) as usize) / 4;
                        for i in 0..count {
                            fds.push(OwnedFd::from_raw_fd(data.add(i).read_unaligned()));
                        }
                    }
                    cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
                }
            }
        }
        let words: Vec<u32> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_ne_bytes(*w))
            .collect();
        let mut requests = Vec::new();
        let mut at = 0;
        while at + 2 <= words.len() {
            let len = (words[at + 1] >> 16) as usize / 4;
            requests.push(Request {
                object: words[at],
                opcode: (words[at + 1] & 0xffff) as u16,
                args: words[at + 2..at + len].to_vec(),
            });
            at += len;
        }
        (requests, fds)
    }

    /// The pool's size as created and after each resize, and each buffer's offset and length.
    fn layout(c: &Client, requests: &[Request]) -> (Vec<usize>, Vec<(usize, usize)>) {
        let shm = c.shm.get().expect("bound").id().protocol_id();
        let (mut sizes, mut buffers, mut pool) = (Vec::new(), Vec::new(), None);
        for r in requests {
            match (r.object, r.opcode) {
                (o, 0) if o == shm => {
                    pool = Some(r.args[0]);
                    sizes.push(r.args[1] as usize);
                }
                (o, 0) if Some(o) == pool => {
                    let [_, offset, _, h, stride, _] = r.args[..] else {
                        panic!("create_buffer takes six arguments");
                    };
                    buffers.push((offset as usize, h as usize * stride as usize));
                }
                (o, 2) if Some(o) == pool => sizes.push(r.args[0] as usize),
                _ => {}
            }
        }
        (sizes, buffers)
    }

    #[test]
    fn whole_pages_rounds_up_to_at_least_one_page() {
        let page = page_size();
        assert_eq!(whole_pages(0), page);
        assert_eq!(whole_pages(1), page);
        assert_eq!(whole_pages(page), page);
        assert_eq!(whole_pages(page + 1), 2 * page);
    }

    #[test]
    fn buffers_and_the_pool_file_stay_on_page_boundaries_as_the_pool_grows() {
        let c = client();
        let page = page_size();
        let mut pool = new_pool(100 * 30 * 4, &c.shm).expect("pool");
        let mut buffers = Vec::new();
        for (w, h) in [(100, 30), (100, 30), (333, 77), (7, 3)] {
            let (buffer, pixels) = create_buffer(&mut pool, w, h).expect("buffer");
            assert_eq!(
                pixels.len(),
                (w * h * 4) as usize,
                "the pixels of a {w}x{h} buffer"
            );
            buffers.push(buffer);
        }
        let (requests, fds) = sent(&c);
        let (sizes, made) = layout(&c, &requests);
        let first = whole_pages(100 * 30 * 4);
        assert_eq!(
            sizes[0], first,
            "the pool starts at the first buffer's pages"
        );
        for size in &sizes {
            assert_eq!(size % page, 0, "pool size {size} is whole pages");
        }
        let offsets: Vec<usize> = made.iter().map(|&(o, _)| o).collect();
        let big = whole_pages(333 * 77 * 4);
        assert_eq!(
            offsets,
            [0, first, 2 * first, 2 * first + big],
            "each buffer starts where the previous one's pages end"
        );
        let end = sizes.last().copied().unwrap_or_default();
        for (offset, len) in made {
            assert!(
                offset + len <= end,
                "{offset} + {len} lies inside the pool's {end} bytes"
            );
        }
        let [fd] = &fds[..] else {
            panic!("one pool passes one fd, got {}", fds.len());
        };
        let file = std::fs::File::from(fd.try_clone().expect("dup"));
        let on_disk = file.metadata().expect("fstat").len() as usize;
        assert_eq!(on_disk, end, "the file is as long as the pool, whole pages");
    }

    #[test]
    fn a_pool_is_a_memfd_sealed_against_shrinking_but_not_writes() {
        let c = client();
        let _pool = new_pool(64, &c.shm).expect("pool");
        let (_, fds) = sent(&c);
        let fd = fds.first().expect("the pool's fd");
        let target = std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd())).expect("link");
        assert!(
            target.to_string_lossy().starts_with("/memfd:"),
            "the pool's file is a memfd, got {target:?}"
        );
        // SAFETY: F_GET_SEALS takes no argument and only reads the fd's seals.
        let seals = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GET_SEALS) };
        assert!(
            seals >= 0 && seals & libc::F_SEAL_SHRINK != 0,
            "shrink is sealed: {seals:#x}"
        );
        assert_eq!(
            seals & (libc::F_SEAL_WRITE | libc::F_SEAL_FUTURE_WRITE),
            0,
            "writes stay open"
        );
    }
}
