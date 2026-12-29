//! How the parts of an entry stand in the history's file. A path is percent-encoded, as it need not
//! be UTF-8, and is read back only as what its field may hold, so that a damaged or a strange file
//! names nothing that Reprise would not have written.

use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::{FileId, ItemId};
use crate::rights::{Moded, Stand};
use crate::trash::{Trashed, percent_decode, percent_encode};
use crate::zipwrite::is_copy_name;

fn path<E: Error>(text: &str, holds: impl Fn(&Path) -> bool) -> Result<PathBuf, E> {
    let bytes = percent_decode(text);
    let nul = bytes.contains(&0);
    Some(PathBuf::from(OsString::from_vec(bytes)))
        .filter(|p| !nul && holds(p))
        .ok_or_else(|| E::custom("no path that its field may hold"))
}

fn plain(p: &Path) -> bool {
    p.components().all(|c| matches!(c, Component::Normal(_)))
}

fn below(p: &Path) -> bool {
    plain(p) && !p.as_os_str().is_empty()
}

macro_rules! paths {
    ($($(#[$doc:meta])* $name:ident: $holds:expr, $shown:expr;)+) => {$(
        $(#[$doc])*
        pub(crate) mod $name {
            use super::*;

            pub(crate) fn serialize<S: Serializer>(p: &Path, s: S) -> Result<S::Ok, S::Error> {
                let shown: fn(&Path) -> &Path = $shown;
                s.serialize_str(&percent_encode(shown(p)))
            }

            pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
                path(&String::deserialize(d)?, $holds)
            }
        }
    )+};
}

paths! {
    full: Path::is_absolute, |p| p;
    /// Of plain names under a folder.
    inner: below, |p| p;
    /// [`inner`], or empty for the folder itself.
    inside: plain, |p| p;
    /// By its name alone, which [`super::Undoable::place_copies`] gives its folder.
    copy: |p| is_copy_name(p.as_os_str()), |p| Path::new(p.file_name().unwrap_or_default());
}

/// Each as [`inner`].
pub(crate) mod roots {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(all: &[PathBuf], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(all.iter().map(|p| percent_encode(p)))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PathBuf>, D::Error> {
        Vec::<String>::deserialize(d)?.iter().map(|text| path(text, below)).collect()
    }
}

/// What a link says, which may be anything.
pub(crate) mod link {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(p: &Option<PathBuf>, s: S) -> Result<S::Ok, S::Error> {
        p.as_deref().map(percent_encode).serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<PathBuf>, D::Error> {
        Option::<String>::deserialize(d)?.map(|text| path(&text, |_| true)).transpose()
    }
}

pub(crate) mod shared {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(all: &[Moded], s: S) -> Result<S::Ok, S::Error> {
        all.serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<[Moded]>, D::Error> {
        Vec::deserialize(d).map(Into::into)
    }
}

/// A [`Trashed`], which has its record's path from `files`.
#[derive(Serialize, Deserialize)]
pub(crate) struct Listed(
    #[serde(with = "full")] PathBuf,
    String,
    #[serde(with = "full")] PathBuf,
    Option<i64>,
    #[serde(with = "link")] Option<PathBuf>,
);

impl From<Trashed> for Listed {
    fn from(t: Trashed) -> Listed {
        Listed(t.original, t.name, t.files, t.deleted, t.folder)
    }
}

impl TryFrom<Listed> for Trashed {
    type Error = std::io::Error;

    fn try_from(
        Listed(original, name, files, deleted, folder): Listed,
    ) -> std::io::Result<Trashed> {
        let info = crate::trash::info_path(&files)?;
        let absolute = folder.as_ref().is_none_or(|dir| dir.is_absolute());
        match absolute && files.parent().is_some_and(|dir| dir.ends_with("files")) {
            true => Ok(Trashed { original, name, files, info, deleted, folder }),
            false => Err(std::io::ErrorKind::InvalidData.into()),
        }
    }
}

/// A [`Moded`] without the names of its fields, as a change holds one for each item.
#[derive(Serialize, Deserialize)]
pub(crate) struct Row(#[serde(with = "inside")] PathBuf, FileId, Option<u64>, u32, u32, u32);

impl From<Moded> for Row {
    fn from(it: Moded) -> Row {
        let ItemId { file, born } = it.id;
        Row(it.rel, file, born, it.group, it.was.number(), it.left.number())
    }
}

impl TryFrom<Row> for Moded {
    type Error = &'static str;

    fn try_from(Row(rel, file, born, group, was, left): Row) -> Result<Moded, &'static str> {
        let stand = |number| Stand::of(number).ok_or("no mode");
        Ok(Moded { rel, id: ItemId { file, born }, group, was: stand(was)?, left: stand(left)? })
    }
}
