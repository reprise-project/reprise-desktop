use std::ffi::{CStr, CString};
use std::io;
use std::path::Path;

use reprise_accounts_helper::switch::{Shadow, shadow, today};
use repriselogin::greeter::UserEntry;
use repriselogin::stock::{self, PICTURES, STORE, Stock};
pub use repriselogin::users::{PasswdEntry, Source, by_uid, lookup};

use crate::atomic;

/// The login screen's entries for `listed`, each with its picture when `pictures` holds one,
/// in the order of the names they show (as User Accounts lists them), case ignored.
pub fn screen_entries(listed: Vec<PasswdEntry>, pictures: &Path) -> Vec<UserEntry> {
    let mut entries: Vec<UserEntry> = listed
        .into_iter()
        .map(|e| {
            let picture =
                Some(pictures.join(&e.name)).filter(|p| !e.name.contains('/') && p.is_file());
            UserEntry {
                real_name: real_name(&e),
                name: e.name,
                picture,
                note: None,
            }
        })
        .collect();
    entries.sort_by_cached_key(|u| (u.real_name.to_lowercase(), u.name.clone()));
    entries
}

/// Stores a stock picture in `store` for each account of `listed` it lacks, and drops those of
/// accounts that are gone. `pictures` holds the accounts' own ones.
fn store_stock(listed: &[PasswdEntry], store: &Path, pictures: &Path) -> io::Result<()> {
    // With no account at all NSS did not answer.
    if listed.is_empty() {
        return Ok(());
    }
    let stored = Stock::read(store)?;
    let now = stored.with(listed, |name| stock::own(pictures, name));
    if now == stored {
        return Ok(());
    }
    let text = now.render().map_err(io::Error::other)?;
    atomic::replace(store, text.as_bytes(), 0o711, 0o644)
}

/// The accounts the login screen lists, read now from NSS, the shells and login.defs, and
/// `PICTURES`, without those User Accounts switched off. Each gets its stock picture stored.
pub fn read_listed() -> Vec<UserEntry> {
    let mut listed = Source::read().listed();
    if let Err(e) = store_stock(&listed, Path::new(STORE), Path::new(PICTURES)) {
        log::warn!("{STORE}: {e}");
    }
    let today = today();
    listed.retain(|e| !switched_off(shadow(&e.name), today));
    screen_entries(listed, Path::new(PICTURES))
}

/// Whether nobody can log on with an account as User Accounts leaves one it switched off. An
/// entry that cannot be read, or an account that only expired, stays listed: PAM says why it
/// refuses it.
fn switched_off(entry: io::Result<Option<Shadow>>, today: i64) -> bool {
    matches!(entry, Ok(Some(e)) if e.locked && e.expired(today))
}

/// The full name, or the account name when there is none.
pub fn real_name(e: &PasswdEntry) -> String {
    let full = e.full_name();
    if full.is_empty() { &e.name } else { full }.to_string()
}

/// `user`'s uid and whether any of `groups` is among its groups, the primary one included;
/// `None` when there is no such account. A group that does not exist has no members.
pub fn member_of_any(user: &str, groups: &[String]) -> io::Result<Option<(u32, bool)>> {
    let Some(account) = lookup(user)? else {
        return Ok(None);
    };
    let mut gids = Vec::new();
    for g in groups {
        gids.extend(group_id(g)?);
    }
    if gids.is_empty() {
        return Ok(Some((account.uid, false)));
    }
    let cuser = CString::new(user).map_err(|_| io::ErrorKind::InvalidInput)?;
    let theirs = group_list(&cuser, account.gid)?;
    Ok(Some((account.uid, gids.iter().any(|g| theirs.contains(g)))))
}

/// The gid of group `name` through NSS.
fn group_id(name: &str) -> io::Result<Option<u32>> {
    let Ok(cname) = CString::new(name) else {
        return Ok(None);
    };
    let mut buf = vec![0u8; 1024];
    loop {
        // SAFETY: `libc::group` is a plain C struct; all zeroes is a valid value.
        let mut grp: libc::group = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::group = std::ptr::null_mut();
        // SAFETY: getgrnam_r writes only through the pointers passed, which point at live locals.
        let rc = unsafe {
            libc::getgrnam_r(
                cname.as_ptr(),
                &mut grp,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc));
        }
        return Ok((!result.is_null()).then_some(grp.gr_gid));
    }
}

/// Every group of `user`, whose primary group is `gid`.
pub(crate) fn group_list(user: &CStr, gid: u32) -> io::Result<Vec<u32>> {
    let mut groups: Vec<libc::gid_t> = vec![0; 64];
    loop {
        let mut n = libc::c_int::try_from(groups.len()).unwrap_or(libc::c_int::MAX);
        // SAFETY: `groups` holds `n` entries, and getgrouplist writes at most `n` of them.
        let rc = unsafe { libc::getgrouplist(user.as_ptr(), gid, groups.as_mut_ptr(), &mut n) };
        let n = usize::try_from(n).unwrap_or(0);
        if rc >= 0 {
            groups.truncate(n);
            return Ok(groups);
        }
        if n <= groups.len() || n > 1 << 16 {
            return Err(io::Error::other("getgrouplist gave no room it needs"));
        }
        groups.resize(n, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    fn entry(name: &str, uid: u32, gecos: &str, shell: &str) -> PasswdEntry {
        PasswdEntry {
            name: name.into(),
            uid,
            gid: uid,
            gecos: gecos.into(),
            home: PathBuf::from("/home").join(name),
            shell: shell.into(),
        }
    }

    #[test]
    fn only_an_account_both_locked_and_expired_is_switched_off() {
        let entry = |locked, expires| {
            Ok(Some(Shadow {
                locked,
                password: true,
                expires,
            }))
        };
        assert!(switched_off(entry(true, Some(1)), 20000));
        for listed in [
            entry(true, None),
            entry(false, Some(1)),
            entry(true, Some(20001)),
            Ok(None),
            Err(io::Error::from_raw_os_error(libc::EACCES)),
        ] {
            assert!(!switched_off(listed, 20000));
        }
    }

    #[test]
    fn a_picture_is_offered_only_when_it_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("anna"), "png").unwrap();
        std::fs::create_dir(dir.path().join("bert")).unwrap();
        let got = screen_entries(
            vec![
                entry("anna", 1000, "Anna Berg,,", "/bin/bash"),
                entry("bert", 1001, "", "/bin/bash"),
                entry("carl", 1002, "", "/bin/bash"),
            ],
            dir.path(),
        );
        let pictures: Vec<_> = got.iter().map(|u| u.picture.clone()).collect();
        assert_eq!(pictures, [Some(dir.path().join("anna")), None, None]);
        assert_eq!(got[0].real_name, "Anna Berg");
        assert_eq!(got[1].real_name, "bert");
    }

    #[test]
    fn a_new_account_gets_a_stock_picture_of_its_own_that_stays() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("pictures.toml");
        // The names give both the same picture.
        let alike = |list: &[PasswdEntry]| {
            store_stock(list, &store, dir.path()).unwrap();
            let stock = Stock::read(&store).unwrap();
            (stock.of("user"), stock.of("maximilian"))
        };
        let user = entry("user", 1000, "", "/bin/bash");
        let max = entry("maximilian", 1001, "", "/bin/bash");
        let (before, given) = alike(std::slice::from_ref(&user));
        assert_eq!(before, given);
        let (after, new) = alike(&[user.clone(), max.clone()]);
        assert_eq!(after, before, "an account there before keeps its picture");
        assert_ne!(new, after);
        let written = std::fs::metadata(&store).unwrap();
        assert_eq!(written.permissions().mode() & 0o777, 0o644);
        assert_eq!(alike(&[max.clone(), user]), (after, new));
        let again = std::fs::metadata(&store).unwrap();
        assert_eq!(again.ino(), written.ino(), "nothing new writes nothing");
        assert_eq!(alike(&[]), (after, new), "no answer from NSS drops none");
        assert_eq!(alike(&[max]).1, new, "the other account was deleted");
    }

    #[test]
    fn real_name_takes_the_first_gecos_field() {
        assert_eq!(
            real_name(&entry("anna", 1000, "Anna Berg,Room 4,555-1234", "")),
            "Anna Berg"
        );
        assert_eq!(real_name(&entry("anna", 1000, "", "")), "anna");
        assert_eq!(real_name(&entry("anna", 1000, ",,,", "")), "anna");
    }

    #[test]
    fn the_login_screen_lists_the_shared_filters_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<_> = screen_entries(repriselogin::users::sample().listed(), dir.path())
            .into_iter()
            .map(|u| u.name)
            .collect();
        assert_eq!(names, ["anna", "old", "zoe"]);
    }

    #[test]
    fn the_login_screen_orders_accounts_by_the_name_they_show_case_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let listed = vec![
            entry("e3a", 1000, "Emma Child", "/bin/bash"),
            entry("e3b", 1001, "Bob Parent,,,", "/bin/bash"),
            entry("rpb", 1002, "", "/bin/bash"),
            entry("user", 1003, "alice", "/bin/bash"),
            entry("zed", 1004, "Bob Parent", "/bin/bash"),
        ];
        let names: Vec<_> = screen_entries(listed, dir.path())
            .into_iter()
            .map(|u| u.name)
            .collect();
        assert_eq!(names, ["user", "e3b", "zed", "e3a", "rpb"]);
    }

    #[test]
    fn member_of_any_reads_the_account_and_its_groups() {
        let groups = |g: &[&str]| g.iter().map(|g| g.to_string()).collect::<Vec<_>>();
        let root = groups(&["root"]);
        assert_eq!(member_of_any("root", &root).unwrap(), Some((0, true)));
        let missing = groups(&["no-such-group-for-reprise"]);
        assert_eq!(member_of_any("root", &missing).unwrap(), Some((0, false)));
        let either = groups(&["no-such-group-for-reprise", "root"]);
        assert_eq!(
            member_of_any("root", &either).unwrap(),
            Some((0, true)),
            "a missing group does not hide the other"
        );
        assert_eq!(
            member_of_any("no-such-user-for-reprise", &root).unwrap(),
            None
        );
    }
}
