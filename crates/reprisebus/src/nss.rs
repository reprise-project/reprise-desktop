//! Accounts and groups through NSS, so those of homed, sssd and LDAP resolve too.

use std::io;

/// A group's entry holds the name of every member.
const ENTRY_MAX: usize = 1 << 22;

/// `call` is a `get*_r` look-up. `copy` runs while the buffer the entry points into is live.
pub fn look_up<E, T>(
    mut entry: E,
    call: impl Fn(&mut E, &mut [u8], &mut *mut E) -> libc::c_int,
    copy: impl Fn(&E) -> T,
) -> io::Result<Option<T>> {
    let mut buf = vec![0u8; 1024];
    loop {
        let mut result: *mut E = std::ptr::null_mut();
        let rc = call(&mut entry, &mut buf, &mut result);
        if rc == libc::ERANGE && buf.len() < ENTRY_MAX {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        return Ok((!result.is_null()).then(|| copy(&entry)));
    }
}
