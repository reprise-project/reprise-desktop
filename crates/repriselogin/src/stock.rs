//! Which stock picture an account without one of its own shows, as an index into reprisekit's
//! `art::userpic::ALL`. reprise-login gives each account it has not seen before one that no other
//! account shows and keeps it in [`STORE`], so it stays as other accounts come and go.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::users::{PasswdEntry, Source};

/// How many stock pictures there are.
pub const COUNT: usize = 8;
/// Root's, readable by all.
pub const STORE: &str = "/var/lib/reprise-login/pictures.toml";
/// Holds each account's own picture as a file named after the account.
pub const PICTURES: &str = "/var/lib/AccountsService/icons";

const MAX_STORE: u64 = 1 << 20;
/// More than a saved stock picture takes, in bytes.
const MAX_SAVED: u64 = 64 * 1024;

/// [`fnv`] of the file User Accounts and Welcome save for each stock picture, a line for all eight,
/// so root knows a pick without decoding it. A new encoder or drawing adds a line: accounts keep
/// files of the old one.
const SAVED: &str = include_str!("stock-files.txt");

/// The picture an account has of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Own {
    None,
    Stock(usize),
    Other,
}

/// The own picture of the account `name` in the folder `pictures`.
pub fn own(pictures: &Path, name: &str) -> Own {
    let path = pictures.join(name);
    if name.contains('/') || !path.is_file() {
        return Own::None;
    }
    let mut bytes = Vec::new();
    let read = File::open(path).and_then(|f| f.take(MAX_SAVED).read_to_end(&mut bytes));
    if read.is_err() {
        return Own::Other;
    }
    let hash = format!("{:016x}", fnv(&bytes));
    (SAVED.lines())
        .find_map(|line| line.split(' ').position(|h| h == hash))
        .map_or(Own::Other, Own::Stock)
}

/// FNV-1a.
pub fn fnv(bytes: &[u8]) -> u64 {
    (bytes.iter()).fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The picture the user name `name` gives, whatever other accounts show.
fn named(name: &str) -> usize {
    let hash = (name.bytes()).fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    hash as usize % COUNT
}

/// The stock picture of each account by its user name, None before reprise-login first stored
/// them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stock(Option<BTreeMap<String, usize>>);

#[derive(Serialize, Deserialize)]
struct Stored {
    pictures: BTreeMap<String, usize>,
}

impl Stock {
    /// What `store` holds. A file that is no list of pictures reads as none.
    pub fn read(store: &Path) -> io::Result<Stock> {
        let mut text = Vec::new();
        match File::open(store) {
            Ok(f) => f.take(MAX_STORE).read_to_end(&mut text)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Stock(None)),
            Err(e) => return Err(e),
        };
        Ok(Stock::parse(&text))
    }

    fn parse(text: &[u8]) -> Stock {
        let stored = toml::from_slice::<Stored>(text).ok();
        Stock(stored.map(|mut s| {
            s.pictures.retain(|_, p| *p < COUNT);
            s.pictures
        }))
    }

    /// What reprise-login stored last.
    pub fn stored() -> Stock {
        Stock::read(Path::new(STORE)).unwrap_or_default()
    }

    /// [`Stock::stored`] with the accounts added since, each with the picture reprise-login will
    /// store for it.
    pub fn now() -> Stock {
        Stock::stored().with(&Source::read().listed(), |name| {
            own(Path::new(PICTURES), name)
        })
    }

    /// The stock picture of the account `name`.
    pub fn of(&self, name: &str) -> usize {
        let stored = self.0.as_ref().and_then(|s| s.get(name).copied());
        stored.unwrap_or_else(|| named(name))
    }

    /// The pictures once the computer has just the `accounts`, whose own pictures `own` gives. A
    /// stored one stays. A new account gets the picture the fewest others show, the one its name
    /// gives before the ones after it. The first time every account keeps what its name gives.
    pub fn with(&self, accounts: &[PasswdEntry], own: impl Fn(&str) -> Own) -> Stock {
        let Some(stored) = &self.0 else {
            let given = accounts.iter().map(|a| (a.name.clone(), named(&a.name)));
            return Stock(Some(given.collect()));
        };
        let mut shown = [0; COUNT];
        for a in accounts {
            match (own(&a.name), stored.get(&a.name)) {
                (Own::Stock(p), _) | (Own::None, Some(&p)) => shown[p] += 1,
                (Own::None, None) | (Own::Other, _) => {}
            }
        }
        let mut accounts: Vec<_> = accounts.iter().collect();
        accounts.sort_by_key(|a| a.uid);
        let pictures = accounts.into_iter().map(|a| {
            let picture = stored.get(&a.name).copied().unwrap_or_else(|| {
                let first = named(&a.name);
                let picture = (0..COUNT)
                    .map(|i| (first + i) % COUNT)
                    .min_by_key(|p| shown[*p])
                    .unwrap_or(first);
                shown[picture] += 1;
                picture
            });
            (a.name.clone(), picture)
        });
        Stock(Some(pictures.collect()))
    }

    /// The text of [`STORE`].
    pub fn render(&self) -> Result<String, toml::ser::Error> {
        let pictures = self.0.clone().unwrap_or_default();
        toml::to_string(&Stored { pictures })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(name: &str, uid: u32) -> PasswdEntry {
        PasswdEntry {
            name: name.into(),
            uid,
            gid: uid,
            gecos: String::new(),
            home: Path::new("/home").join(name),
            shell: "/bin/bash".into(),
        }
    }

    fn accounts(names: &[&str]) -> Vec<PasswdEntry> {
        (names.iter().zip(1000..))
            .map(|(name, uid)| account(name, uid))
            .collect()
    }

    /// `count` user names that all give the same picture.
    fn alike(count: usize) -> Vec<String> {
        let names = (0..).map(|i| format!("user{i}"));
        names
            .filter(|n| named(n) == named("user0"))
            .take(count)
            .collect()
    }

    fn none(_: &str) -> Own {
        Own::None
    }

    #[test]
    fn a_user_name_can_give_every_picture() {
        let given: std::collections::BTreeSet<_> =
            (0..64).map(|i| named(&format!("user{i}"))).collect();
        assert_eq!(given.len(), COUNT);
    }

    #[test]
    fn accounts_there_before_the_first_store_keep_the_picture_of_their_name() {
        let names = alike(3);
        let before = accounts(&[&names[0], &names[1]]);
        let stock = Stock::default().with(&before, none);
        for n in &names {
            assert_eq!(stock.of(n), named("user0"), "{n}");
        }
        let after = accounts(&[&names[0], &names[1], &names[2]]);
        let stock = stock.with(&after, none);
        assert_eq!(stock.of(&names[1]), named("user0"));
        assert_ne!(stock.of(&names[2]), named("user0"), "a new one");
    }

    #[test]
    fn new_accounts_get_pictures_no_other_shows_while_there_are_free_ones() {
        let names = alike(COUNT + 1);
        let mut stock = Stock::default().with(&accounts(&[&names[0]]), none);
        for n in 2..=names.len() {
            let there: Vec<_> = names[..n].iter().map(String::as_str).collect();
            stock = stock.with(&accounts(&there), none);
            let shown: std::collections::BTreeSet<_> =
                there.iter().map(|name| stock.of(name)).collect();
            assert_eq!(shown.len(), n.min(COUNT), "{n} accounts");
        }
        // All added at once, they get the same ones.
        let all: Vec<_> = names.iter().map(String::as_str).collect();
        let once = Stock::default().with(&accounts(&all[..1]), none);
        assert_eq!(once.with(&accounts(&all), none), stock);
    }

    #[test]
    fn a_picture_another_account_picked_is_not_given_and_a_photo_leaves_its_picture_free() {
        let names = alike(2);
        let given = named("user0");
        let of_new = |others: Own| {
            let stock = Stock::default().with(&accounts(&[&names[0]]), none);
            let own = |name: &str| if name == names[0] { others } else { Own::None };
            let there = accounts(&[&names[0], &names[1]]);
            stock.with(&there, own).of(&names[1])
        };
        assert_eq!(of_new(Own::Other), given);
        assert_eq!(of_new(Own::Stock((given + 1) % COUNT)), given);
        assert_ne!(of_new(Own::Stock(given)), given);
        assert_ne!(of_new(Own::None), given);
    }

    #[test]
    fn a_picture_stays_as_other_accounts_go_and_a_deleted_accounts_is_free_again() {
        let names = alike(3);
        let all = accounts(&[&names[0], &names[1], &names[2]]);
        let stock = Stock::default().with(&all[..1], none).with(&all, none);
        let (second, third) = (stock.of(&names[1]), stock.of(&names[2]));
        let left = stock.with(&all[1..], none);
        assert_eq!((left.of(&names[1]), left.of(&names[2])), (second, third));
        let back = left.with(&all, none);
        assert_eq!(back.of(&names[0]), named("user0"));
        assert_eq!((back.of(&names[1]), back.of(&names[2])), (second, third));
    }

    #[test]
    fn the_store_reads_back_and_a_broken_one_reads_as_none() {
        let mut odd = accounts(&["anna", "a.b", "k\u{e9}t"]);
        odd[0].name = "x\"\n[y]".into();
        let stock = Stock::default().with(&odd, none);
        assert_eq!(Stock::parse(stock.render().unwrap().as_bytes()), stock);
        let read = Stock::parse(b"[pictures]\nanna = 8\nbert = 7\n");
        assert_eq!((read.of("anna"), read.of("bert")), (named("anna"), 7));
        for broken in ["", "pictures = 3\n", "[pictures]\nanna = -1\n", "\0"] {
            assert_eq!(Stock::parse(broken.as_bytes()), Stock(None), "{broken:?}");
        }
    }
}
