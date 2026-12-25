//! Readers of the values that a type alone does not check, for `#[serde(deserialize_with)]`.

use serde::Serialize;
use serde::de::{Deserialize, DeserializeOwned, Deserializer, Error};
use std::fmt::Display;

/// A whole number from `LO` to `HI`.
pub(crate) fn within<'de, const LO: i64, const HI: i64, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: TryFrom<i64>,
{
    let n = i64::deserialize(d)?;
    (T::try_from(n).ok().filter(|_| (LO..=HI).contains(&n)))
        .ok_or_else(|| D::Error::custom(format_args!("must be {LO} to {HI}, got {n}")))
}

/// A whole number, cut to `LO` to `HI`.
pub(crate) fn clamped<'de, const LO: i64, const HI: i64, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: TryFrom<i64, Error: Display>,
{
    T::try_from(i64::deserialize(d)?.clamp(LO, HI)).map_err(D::Error::custom)
}

pub(crate) fn one_of<'de, D: Deserializer<'de>>(d: D, known: &[u32]) -> Result<u32, D::Error> {
    let n = u32::deserialize(d)?;
    known
        .contains(&n)
        .then_some(n)
        .ok_or_else(|| D::Error::custom(format_args!("must be one of {known:?}, got {n}")))
}

/// Seconds, as milliseconds from `LO` to `HI`.
pub(crate) fn seconds_as_ms<'de, const LO: u32, const HI: u32, D>(d: D) -> Result<u32, D::Error>
where
    D: Deserializer<'de>,
{
    let ms = f64::deserialize(d)? * 1000.0;
    let (lo, hi) = (f64::from(LO), f64::from(HI));
    // A hair of slack, so 0.3 written as 0.30000000000000004 passes.
    if (lo - 1e-6..=hi + 1e-6).contains(&ms) {
        return Ok(ms.round() as u32);
    }
    Err(D::Error::custom(format_args!("must be {LO} to {HI} milliseconds, got {ms}")))
}

/// None for an empty text.
pub(crate) fn unless_empty<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Some(String::deserialize(d)?).filter(|s| !s.is_empty()))
}

/// `defaults` with `user`'s keys in place of its own.
pub(crate) fn over<T: Serialize + DeserializeOwned>(
    defaults: T,
    user: toml::Table,
) -> Result<T, String> {
    let mut keys = toml::Table::try_from(defaults).map_err(|e| e.to_string())?;
    keys.extend(user);
    keys.try_into().map_err(|e: toml::de::Error| e.to_string())
}
