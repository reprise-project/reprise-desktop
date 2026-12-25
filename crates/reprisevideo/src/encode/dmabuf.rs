use super::EncodeError;
use memmap2::{Mmap, MmapOptions};
use std::os::fd::{AsRawFd, OwnedFd};

/// A dma-buf mapped for reading, inside a CPU access window the driver keeps coherent.
pub struct DmabufRead<'a> {
    fd: &'a OwnedFd,
    map: Mmap,
}

/// `struct dma_buf_sync` and `DMA_BUF_IOCTL_SYNC` from linux/dma-buf.h.
#[repr(C)]
struct DmaBufSync {
    flags: u64,
}
const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
const DMA_BUF_SYNC_READ: u64 = 1;
const DMA_BUF_SYNC_END: u64 = 4;

impl<'a> DmabufRead<'a> {
    pub fn new(fd: &'a OwnedFd, len: usize) -> Result<DmabufRead<'a>, EncodeError> {
        // SAFETY: a dma-buf keeps its size, and the driver keeps the window coherent.
        let map = unsafe { MmapOptions::new().len(len).map(fd) }
            .map_err(|e| EncodeError(format!("dma-buf map: {e}")))?;
        sync(fd, DMA_BUF_SYNC_READ).map_err(|e| EncodeError(format!("dma-buf sync: {e}")))?;
        Ok(DmabufRead { fd, map })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.map
    }
}

fn sync(fd: &OwnedFd, flags: u64) -> std::io::Result<()> {
    let arg = DmaBufSync { flags };
    loop {
        // SAFETY: DMA_BUF_IOCTL_SYNC reads one dma_buf_sync from `arg`, which outlives the call.
        if unsafe { libc::ioctl(fd.as_raw_fd(), DMA_BUF_IOCTL_SYNC, &arg) } == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
            return Err(e);
        }
    }
}

/// Runs before `map` is unmapped.
impl Drop for DmabufRead<'_> {
    fn drop(&mut self) {
        if let Err(e) = sync(self.fd, DMA_BUF_SYNC_READ | DMA_BUF_SYNC_END) {
            log::warn!("dma-buf sync end: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::FromRawFd;

    #[test]
    fn a_buffer_without_a_cpu_access_window_is_not_read() {
        // SAFETY: a fresh memfd, owned from here on.
        let fd = unsafe { OwnedFd::from_raw_fd(libc::memfd_create(c"frame".as_ptr(), 0)) };
        std::fs::File::from(fd.try_clone().unwrap()).set_len(4096).unwrap();
        let Err(EncodeError(e)) = DmabufRead::new(&fd, 4096) else {
            panic!("a memfd has no DMA_BUF_IOCTL_SYNC, so it is not mapped");
        };
        assert!(e.starts_with("dma-buf sync:"), "{e}");
    }
}
