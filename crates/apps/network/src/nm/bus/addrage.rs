//! An interface's age from the kernel's per-address creation stamp (rtnetlink `IFA_CACHEINFO`), so
//! a link that came up before the tray started shows its real Duration.

use std::io;
use std::time::{Duration, Instant};

use crate::netlink::{
    NLMSG_DONE, NLMSG_ERROR, NLMSG_HDR, attrs, messages, recv, send, socket, u32_of,
};

const IFADDRMSG: usize = 8;

/// None when `iface` has no global address or the kernel does not answer.
pub fn since(iface: &str) -> Option<Instant> {
    let name = std::ffi::CString::new(iface).ok()?;
    // SAFETY: a NUL-terminated name; the call only reads it.
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return None;
    }
    let stamp = oldest_stamp(index).ok()??;
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: fills the one timespec passed.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return None;
    }
    let now_cs = now.tv_sec as u64 * 100 + now.tv_nsec as u64 / 10_000_000;
    let age = now_cs.checked_sub(u64::from(stamp))?;
    Instant::now().checked_sub(Duration::from_millis(age * 10))
}

/// In hundredths of a second since boot, on the monotonic clock.
fn oldest_stamp(index: u32) -> io::Result<Option<u32>> {
    let fd = socket(libc::NETLINK_ROUTE)?;
    let mut req = [0u8; NLMSG_HDR + IFADDRMSG];
    let len = req.len() as u32;
    req[0..4].copy_from_slice(&len.to_ne_bytes());
    req[4..6].copy_from_slice(&libc::RTM_GETADDR.to_ne_bytes());
    let flags = (libc::NLM_F_REQUEST | libc::NLM_F_DUMP) as u16;
    req[6..8].copy_from_slice(&flags.to_ne_bytes());
    req[8..12].copy_from_slice(&1u32.to_ne_bytes());
    send(&fd, &req)?;
    let mut buf = vec![0u8; 32 * 1024];
    let mut oldest = None;
    loop {
        let chunk = recv(&fd, &mut buf)?;
        if chunk.is_empty() || scan(chunk, index, &mut oldest) {
            return Ok(oldest);
        }
    }
}

/// True once the dump is over.
fn scan(chunk: &[u8], index: u32, oldest: &mut Option<u32>) -> bool {
    for (kind, body) in messages(chunk) {
        match kind {
            NLMSG_DONE | NLMSG_ERROR => return true,
            libc::RTM_NEWADDR => {
                if let Some(stamp) = stamp(body, index) {
                    *oldest = Some(oldest.map_or(stamp, |o: u32| o.min(stamp)));
                }
            }
            _ => {}
        }
    }
    false
}

/// None unless `msg` is a global address of interface `index`.
fn stamp(msg: &[u8], index: u32) -> Option<u32> {
    if *msg.get(3)? != libc::RT_SCOPE_UNIVERSE || u32_of(msg.get(4..)?)? != index {
        return None;
    }
    let (_, info) = attrs(msg.get(IFADDRMSG..)?).find(|(kind, _)| *kind == libc::IFA_CACHEINFO)?;
    // `ifa_cacheinfo`: preferred, valid, cstamp, tstamp.
    u32_of(info.get(8..)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newaddr(index: u32, scope: u8, cstamp: u32) -> Vec<u8> {
        let mut m = vec![libc::AF_INET as u8, 24, 0, scope];
        m.extend(index.to_ne_bytes());
        m.extend(8u16.to_ne_bytes());
        m.extend(libc::IFA_ADDRESS.to_ne_bytes());
        m.extend([192, 168, 1, 2]);
        m.extend(20u16.to_ne_bytes());
        m.extend(libc::IFA_CACHEINFO.to_ne_bytes());
        for v in [u32::MAX, u32::MAX, cstamp, cstamp + 500] {
            m.extend(v.to_ne_bytes());
        }
        message(libc::RTM_NEWADDR, &m)
    }

    fn message(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = ((NLMSG_HDR + body.len()) as u32).to_ne_bytes().to_vec();
        out.extend(kind.to_ne_bytes());
        out.extend([0; 10]);
        out.extend(body);
        out
    }

    #[test]
    fn the_oldest_global_address_of_the_interface_dates_it() {
        let mut chunk = Vec::new();
        chunk.extend(newaddr(2, libc::RT_SCOPE_UNIVERSE, 9_000));
        chunk.extend(newaddr(2, libc::RT_SCOPE_UNIVERSE, 4_000));
        chunk.extend(newaddr(2, libc::RT_SCOPE_LINK, 100));
        chunk.extend(newaddr(3, libc::RT_SCOPE_UNIVERSE, 50));
        let mut oldest = None;
        assert!(!scan(&chunk, 2, &mut oldest), "the dump goes on");
        assert_eq!(oldest, Some(4_000));
        assert!(scan(&message(libc::NLMSG_DONE as u16, &[0; 4]), 2, &mut oldest));
        assert_eq!(oldest, Some(4_000));
    }

    #[test]
    fn an_interface_with_no_global_address_has_no_date() {
        let mut oldest = None;
        scan(&newaddr(2, libc::RT_SCOPE_LINK, 100), 2, &mut oldest);
        assert_eq!(oldest, None);
        assert_eq!(since("lo"), None, "loopback's addresses are host scope");
    }
}
