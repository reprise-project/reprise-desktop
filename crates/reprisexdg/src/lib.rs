//! The XDG base directories. An empty or relative `*_HOME` counts as unset, and a `*_DIRS` list
//! keeps its absolute entries, falling back to the spec's default when none is left.

pub mod keyfile;
pub mod mutex;
pub mod program;
pub mod testsession;
pub mod worker;

use std::ffi::OsString;
use std::path::PathBuf;

/// For [`names!`].
#[doc(hidden)]
pub use serde;

/// An enum of words that a file, a key or the bus holds. `named` takes the exact word alone.
#[macro_export]
macro_rules! names {
    ($(#[$meta:meta])* $vis:vis enum $name:ident {
        $($(#[$of:meta])* $variant:ident = $word:literal,)+
    }) => {
        $(#[$meta])*
        $vis enum $name {
            $($(#[$of])* $variant,)+
        }

        impl $name {
            $vis const ALL: [Self; [$($word),+].len()] = [$(Self::$variant),+];

            $vis const fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $word,)+
                }
            }

            $vis fn named(word: &str) -> Option<Self> {
                match word {
                    $($word => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl<'de> $crate::serde::Deserialize<'de> for $name {
            fn deserialize<D: $crate::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let word: String = $crate::serde::Deserialize::deserialize(d)?;
                Self::named(&word).ok_or_else(|| {
                    $crate::serde::de::Error::unknown_variant(&word, &[$($word),+])
                })
            }
        }

        impl $crate::serde::Serialize for $name {
            fn serialize<S: $crate::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.name())
            }
        }
    };
}

/// `$XDG_DATA_HOME`, else `~/.local/share`; `None` without an absolute `$HOME`.
pub fn data_home() -> Option<PathBuf> {
    home("XDG_DATA_HOME", ".local/share")
}

/// `$XDG_CONFIG_HOME`, else `~/.config`; `None` without an absolute `$HOME`.
pub fn config_home() -> Option<PathBuf> {
    home("XDG_CONFIG_HOME", ".config")
}

/// `$XDG_CACHE_HOME`, else `~/.cache`; `None` without an absolute `$HOME`.
pub fn cache_home() -> Option<PathBuf> {
    home("XDG_CACHE_HOME", ".cache")
}

/// `$XDG_STATE_HOME`, else `~/.local/state`; `None` without an absolute `$HOME`.
pub fn state_home() -> Option<PathBuf> {
    home("XDG_STATE_HOME", ".local/state")
}

/// `$XDG_RUNTIME_DIR`; `None` when it is unset, empty or relative.
pub fn runtime_dir() -> Option<PathBuf> {
    home_from(std::env::var_os("XDG_RUNTIME_DIR"), None, "")
}

/// `$XDG_DATA_DIRS`, most important first, else `/usr/local/share` and `/usr/share`.
pub fn data_dirs() -> Vec<PathBuf> {
    dirs_from(std::env::var_os("XDG_DATA_DIRS"), &["/usr/local/share", "/usr/share"])
}

/// `$XDG_CONFIG_DIRS`, most important first, else `/etc/xdg`.
pub fn config_dirs() -> Vec<PathBuf> {
    dirs_from(std::env::var_os("XDG_CONFIG_DIRS"), &["/etc/xdg"])
}

/// A home may sit on a network mount that stopped answering.
pub fn under_home(path: &std::path::Path) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    (home.into_iter())
        .chain(data_home())
        .chain(config_home())
        .chain(cache_home())
        .any(|h| h.is_absolute() && path.starts_with(h))
}

fn home(var: &str, fallback: &str) -> Option<PathBuf> {
    home_from(std::env::var_os(var), std::env::var_os("HOME"), fallback)
}

fn home_from(value: Option<OsString>, home: Option<OsString>, fallback: &str) -> Option<PathBuf> {
    let absolute = |v: OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    value.and_then(absolute).or_else(|| home.and_then(absolute).map(|h| h.join(fallback)))
}

fn dirs_from(value: Option<OsString>, default: &[&str]) -> Vec<PathBuf> {
    let dirs: Vec<PathBuf> =
        value.iter().flat_map(std::env::split_paths).filter(|p| p.is_absolute()).collect();
    if dirs.is_empty() { default.iter().map(PathBuf::from).collect() } else { dirs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_or_relative_value_counts_as_unset() {
        let home = |value: Option<&str>, home: Option<&str>| {
            home_from(value.map(Into::into), home.map(Into::into), ".local/share")
        };
        let at = |p: &str| Some(PathBuf::from(p));
        let homes = [
            (Some("/x/data"), Some("/home/u"), at("/x/data")),
            (None, Some("/home/u"), at("/home/u/.local/share")),
            (Some(""), Some("/home/u"), at("/home/u/.local/share")),
            (Some("rel/data"), Some("/home/u"), at("/home/u/.local/share")),
            (Some("/x/data"), None, at("/x/data")),
            (Some(""), None, None),
            (None, Some(""), None),
            (None, Some("rel"), None),
        ];
        for (value, h, want) in homes {
            assert_eq!(home(value, h), want, "{value:?} with HOME {h:?}");
        }

        let dirs = |value: Option<&str>| dirs_from(value.map(Into::into), &["/d1", "/d2"]);
        let list = |ps: &[&str]| ps.iter().map(PathBuf::from).collect::<Vec<_>>();
        let lists = [
            (None, list(&["/d1", "/d2"])),
            (Some(""), list(&["/d1", "/d2"])),
            (Some(":"), list(&["/d1", "/d2"])),
            (Some("rel"), list(&["/d1", "/d2"])),
            (Some("/a::/b"), list(&["/a", "/b"])),
            (Some("/a:rel:/b:"), list(&["/a", "/b"])),
        ];
        for (value, want) in lists {
            assert_eq!(dirs(value), want, "{value:?}");
        }
    }
}
