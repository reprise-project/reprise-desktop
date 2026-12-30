//! UI strings through Fluent. docs/i18n.md has the workflow.

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::types::FluentNumberOptions;
use fluent_bundle::{FluentArgs, FluentError, FluentResource};
use rustc_hash::{FxHashSet, FxHasher};
use std::borrow::Cow;
use std::hash::Hasher;
use std::num::NonZeroU32;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;
use unic_langid::LanguageIdentifier;

pub use fluent_bundle::FluentValue as Value;

type Bundle = FluentBundle<FluentResource>;

/// Declares the calling crate's `i18n::STRINGS`, which [`tr!`](crate::tr) reads; it goes at the
/// crate root. `domain` names the installed `<lang>/<domain>.ftl` files. Under `cfg(test)` strings
/// and number separators are English whatever the locale, unless `REPRISE_TEST_LOCALE=1`.
#[macro_export]
macro_rules! strings {
    ($domain:literal) => {
        pub(crate) mod i18n {
            pub(crate) static STRINGS: $crate::i18n::Strings = $crate::i18n::Strings::new(
                $domain,
                include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/locale/en.ftl")),
                cfg!(test),
            );

            // Runs before main, so a dependency that formats the first number sees it too.
            #[cfg(test)]
            #[used]
            #[unsafe(link_section = ".init_array")]
            static MARK_TEST_BUILD: extern "C" fn() = {
                extern "C" fn mark() {
                    $crate::i18n::mark_test_build();
                }
                mark
            };
        }
    };
}

/// The calling crate's string `id`, with Fluent variables: `tr!("window-title", name =
/// "notes.txt")`. The id is a literal so `scripts/i18n-check` can list every one.
#[macro_export]
// `crate` is the caller's: each crate reads its own strings.
#[allow(clippy::crate_in_macro_def)]
macro_rules! tr {
    ($id:literal) => {
        crate::i18n::STRINGS.tr($id)
    };
    ($id:literal, $($name:ident = $value:expr),+ $(,)?) => {
        crate::i18n::STRINGS.tr_args(
            $id,
            &[$((stringify!($name), $crate::i18n::Value::from($value))),+],
        )
    };
}

/// reprisekit's own strings.
pub static STRINGS: Strings =
    Strings::new("reprisekit", include_str!("../locale/en.ftl"), cfg!(test));

/// reprisekit's string `id` (the common buttons: `ok`, `cancel`, `yes`...) from any crate.
#[macro_export]
macro_rules! kit_tr {
    ($id:literal) => {
        $crate::i18n::STRINGS.tr($id)
    };
    ($id:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::STRINGS.tr_args(
            $id,
            &[$((stringify!($name), $crate::i18n::Value::from($value))),+],
        )
    };
}

/// One crate's strings; the user's locale is loaded on first use.
pub struct Strings {
    domain: &'static str,
    en: &'static str,
    english_only: bool,
    catalog: OnceLock<Catalog>,
}

impl Strings {
    pub const fn new(domain: &'static str, en: &'static str, english_only: bool) -> Strings {
        Strings { domain, en, english_only, catalog: OnceLock::new() }
    }

    pub fn tr(&self, id: &str) -> String {
        self.catalog().tr_args(id, &[])
    }

    pub fn tr_args(&self, id: &str, args: &[(&str, Value)]) -> String {
        self.catalog().tr_args(id, args)
    }

    /// `id`'s English, for a name that a file keeps; None without one.
    pub fn english(&self, id: &str) -> Option<String> {
        self.catalog().languages.last()?.format(id, None).map(|(text, _)| text)
    }

    /// [`Catalog::words_in`].
    pub fn words_in(&self, id: &str, locale: &str) -> bool {
        self.catalog().words_in(id, locale)
    }

    fn catalog(&self) -> &Catalog {
        self.catalog.get_or_init(|| {
            if self.english_only && env("REPRISE_TEST_LOCALE").is_none_or(|v| v == "0") {
                Catalog::english(self.en)
            } else {
                let (dirs, langs) = (locale_dirs(), requested(env));
                Catalog::load_from(self.domain, self.en, &langs, &dirs, home_wait)
            }
        })
    }
}

/// Languages, the most preferred first and English last: an id missing from a translation, or
/// failing to format there, falls through to the next.
pub struct Catalog {
    languages: Vec<Messages>,
}

impl Catalog {
    /// `en` alone, with English separators whatever the locale.
    pub fn english(en: &'static str) -> Catalog {
        Catalog::with_separators([(english(), en.into())], true)
    }

    /// Earlier `dirs` win. One that `waited` gives a worker for is read there, and left out when it
    /// does not answer within the wait (a network mount that stopped answering).
    pub(crate) fn load_from<'w>(
        domain: &str,
        en: &'static str,
        requested: &[LanguageIdentifier],
        dirs: &[PathBuf],
        waited: impl Fn(&Path) -> Option<(&'w reprisexdg::worker::Worker, Duration)>,
    ) -> Catalog {
        let wanted = negotiate(requested, |_| true);
        let mut found: Vec<(LanguageIdentifier, String)> = Vec::new();
        for dir in dirs.iter().filter(|_| !wanted.is_empty()) {
            let (at, file, langs) = (dir.clone(), format!("{domain}.ftl"), wanted.clone());
            let read = move || domain_files(&at, &file, &langs);
            match waited(dir) {
                None => found.extend(read()),
                Some((worker, wait)) => match worker.ask(wait, read) {
                    Some(files) => found.extend(files),
                    None => log::warn!(
                        "{} is not answering; its {domain} translations are left out",
                        dir.display()
                    ),
                },
            }
        }
        let chosen = negotiate(requested, |l| found.iter().any(|(f, _)| f == l));
        let mut chain: Vec<(LanguageIdentifier, Cow<'static, str>)> = Vec::new();
        for lang in &chosen {
            let texts = found.iter_mut().filter(|(l, _)| l == lang);
            chain.extend(texts.map(|(l, t)| (l.clone(), std::mem::take(t).into())));
        }
        chain.push((english(), en.into()));
        Catalog::with_separators(chain, false)
    }

    /// `(language, ftl text)` pairs, most preferred first; the last should be English and hold
    /// every id.
    pub fn from_texts(chain: &[(LanguageIdentifier, &str)]) -> Catalog {
        let owned = |(lang, text): &(LanguageIdentifier, &str)| (lang.clone(), text.to_string());
        Catalog::with_separators(chain.iter().map(owned).map(|(l, t)| (l, t.into())), false)
    }

    fn with_separators(
        chain: impl IntoIterator<Item = (LanguageIdentifier, Cow<'static, str>)>,
        english: bool,
    ) -> Catalog {
        let languages =
            (chain.into_iter()).map(|(lang, text)| Messages::new(lang, text, english)).collect();
        Catalog { languages }
    }

    /// Whether the text that answers `id` is in the language of `locale` (`hu_HU.UTF-8`; `C` is
    /// English), so it can sit among words that locale writes.
    pub fn words_in(&self, id: &str, locale: &str) -> bool {
        let want = if is_posix(locale) { Some(english()) } else { langid(locale) };
        let answers = self.languages.iter().find(|l| l.has(id));
        answers.zip(want).is_some_and(|(l, w)| l.lang.language == w.language)
    }

    /// The id itself when no language has it.
    pub fn tr_args(&self, id: &str, args: &[(&str, Value)]) -> String {
        let fargs = (!args.is_empty()).then(|| {
            let mut a = FluentArgs::with_capacity(args.len());
            for (name, value) in args {
                a.set(*name, value.clone());
            }
            a
        });
        let last = self.languages.len().saturating_sub(1);
        for (i, language) in self.languages.iter().enumerate() {
            let Some((text, errors)) = language.format(id, fargs.as_ref()) else {
                continue;
            };
            if errors.is_empty() || i == last {
                if !errors.is_empty() {
                    log::warn!("string {id}: {errors:?}");
                }
                return text;
            }
            log::warn!("string {id} in {}: {errors:?}", language.lang);
        }
        log::warn!("no string {id}");
        id.to_string()
    }
}

/// One language's messages: one that is a single line without placeables is a slice of the text,
/// any other is parsed once, when asked for, and kept.
struct Messages {
    lang: LanguageIdentifier,
    text: Cow<'static, str>,
    index: Index,
    parsed: RwLock<Parsed>,
}

/// By hash; entries of one name come in file order, as the first one wins.
struct Index(Box<[Entry]>);

/// Byte offsets into the text.
struct Entry {
    /// [`name_hash`] of the name.
    hash: u32,
    start: u32,
    end: u32,
    /// Where the value starts, in a message that is one line without placeables and has its hash to
    /// itself.
    plain: Option<NonZeroU32>,
}

struct Parsed {
    bundle: Bundle,
    /// The `start` of each entry added, those that do not parse too.
    tried: FxHashSet<u32>,
}

impl Messages {
    fn new(lang: LanguageIdentifier, text: Cow<'static, str>, english: bool) -> Messages {
        let mut bundle = Bundle::new_concurrent(vec![lang.clone()]);
        // FSI/PDI marks around placeables would reach the text renderer as glyphs.
        bundle.set_use_isolating(false);
        bundle.set_formatter(Some(if english {
            english_number_formatter
        } else {
            number_formatter
        }));
        if let Err(e) = bundle.add_builtins() {
            log::warn!("{lang}: {e:?}");
        }
        Messages {
            lang,
            index: Index::new(&text),
            text,
            parsed: RwLock::new(Parsed { bundle, tried: FxHashSet::default() }),
        }
    }

    fn slice(&self, start: u32, end: u32) -> &str {
        &self.text[start as usize..end as usize]
    }

    /// In file order.
    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Entry> {
        (self.index.hashed(name_hash(name))).filter(move |e| self.is_named(e, name))
    }

    fn is_named(&self, entry: &Entry, name: &str) -> bool {
        let text = &self.text.as_bytes()[entry.start as usize..entry.end as usize];
        let text = text.strip_prefix(b"-").unwrap_or(text);
        let rest = text.strip_prefix(name.as_bytes());
        rest.is_some_and(|r| matches!(r, [b' ' | b'=', ..]))
    }

    fn has(&self, id: &str) -> bool {
        self.plain(id).is_some()
            || self.with_parsed(id, |b| b.get_message(id).is_some_and(|m| m.value().is_some()))
    }

    /// The text and what went wrong in it; None for an id this language lacks.
    fn format(&self, id: &str, args: Option<&FluentArgs>) -> Option<(String, Vec<FluentError>)> {
        if let Some(text) = self.plain(id) {
            return Some((text.to_string(), Vec::new()));
        }
        self.with_parsed(id, |bundle| {
            let pattern = bundle.get_message(id)?.value()?;
            let mut errors = Vec::new();
            let text = bundle.format_pattern(pattern, args, &mut errors);
            Some((text.into_owned(), errors))
        })
    }

    fn plain(&self, id: &str) -> Option<&str> {
        let entry = self.named(id).next()?;
        Some(self.slice(entry.plain?.get(), entry.end))
    }

    /// `read` on the bundle once it holds `id` and all it refers to.
    fn with_parsed<T>(&self, id: &str, read: impl FnOnce(&Bundle) -> T) -> T {
        // A number formats through `separators`, which reads strings itself the first time: it
        // must not find `parsed` locked.
        if !READING_SEPARATORS.get() {
            separators();
        }
        let ready = |p: &Parsed| {
            p.bundle.has_message(id) || self.named(id).all(|e| p.tried.contains(&e.start))
        };
        let mut parsed = self.parsed.read().unwrap_or_else(|e| e.into_inner());
        if !ready(&parsed) {
            drop(parsed);
            self.parse(id);
            parsed = self.parsed.read().unwrap_or_else(|e| e.into_inner());
        }
        read(&parsed.bundle)
    }

    /// Adds the entries named `id`, and those they refer to.
    fn parse(&self, id: &str) {
        let mut parsed = self.parsed.write().unwrap_or_else(|e| e.into_inner());
        let Parsed { bundle, tried } = &mut *parsed;
        let mut names = vec![id];
        while let Some(name) = names.pop() {
            for entry in self.named(name) {
                if !tried.insert(entry.start) {
                    continue;
                }
                let text = self.slice(entry.start, entry.end);
                if text.contains('{') {
                    // Every word, so prose that is also an id is parsed for nothing.
                    let words = text.split(|c| !is_name_char(c));
                    names.extend(words.map(|w| w.trim_start_matches('-')));
                }
                let resource =
                    FluentResource::try_new(text.to_string()).unwrap_or_else(|(r, e)| {
                        log::warn!("{}: {name}: {e:?}", self.lang);
                        r
                    });
                if let Err(e) = bundle.add_resource(resource) {
                    log::warn!("{}: {e:?}", self.lang);
                }
            }
        }
    }
}

impl Index {
    /// An entry runs to the next one or a comment.
    fn new(text: &str) -> Index {
        let mut starts = Vec::new();
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            if line.starts_with('#') || entry_name(line).is_some() {
                starts.push(at);
            }
            at += line.len();
        }
        let ends = starts.iter().skip(1).copied().chain([text.len()]);
        let mut entries: Box<[Entry]> = starts
            .iter()
            .zip(ends)
            .filter_map(|(&start, end)| Entry::new(text, start, end))
            .collect();
        entries.sort_by_key(|e| e.hash);
        for run in entries.chunk_by_mut(|a, b| a.hash == b.hash).filter(|run| run.len() > 1) {
            run.iter_mut().for_each(|e| e.plain = None);
        }
        Index(entries)
    }

    fn hashed(&self, hash: u32) -> impl Iterator<Item = &Entry> {
        let from = self.0.partition_point(|e| e.hash < hash);
        self.0[from..].iter().take_while(move |e| e.hash == hash)
    }
}

impl Entry {
    /// None for a comment, or past 4 GB.
    fn new(text: &str, start: usize, end: usize) -> Option<Entry> {
        let entry = &text[start..end];
        let hash = name_hash(entry_name(entry)?);
        let value = plain_value(entry);
        Some(Entry {
            hash,
            start: start.try_into().ok()?,
            end: (value.as_ref().map_or(end, |v| start + v.end)).try_into().ok()?,
            plain: value.and_then(|v| u32::try_from(start + v.start).ok()?.try_into().ok()),
        })
    }
}

fn name_hash(name: &str) -> u32 {
    let mut hasher = FxHasher::default();
    hasher.write(name.as_bytes());
    hasher.finish() as u32
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_')
}

/// The name of the message or term that starts `text`. Fluent text goes on in indented lines, so no
/// other line of an entry reads as one.
fn entry_name(text: &str) -> Option<&str> {
    let text = text.strip_prefix('-').unwrap_or(text);
    let end = text.bytes().position(|b| !is_name_char(b.into()))?;
    let (name, rest) = text.split_at(end);
    let starts = name.starts_with(|c: char| c.is_ascii_alphabetic());
    (starts && rest.trim_start_matches(' ').starts_with('=')).then_some(name)
}

/// Where the value is, when it is one line without placeables.
fn plain_value(entry: &str) -> Option<Range<usize>> {
    const BLANK: [char; 3] = [' ', '\r', '\n'];
    let (name, value) = entry.split_once('=')?;
    let entry = entry.trim_end_matches(BLANK);
    let start = name.len() + 1 + (value.len() - value.trim_start_matches(' ').len());
    let value = entry.get(start..)?;
    let plain = !name.starts_with('-') && !value.is_empty() && !value.contains(['\n', '{', '}']);
    plain.then_some(start..entry.len())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Separators {
    pub group: String,
    pub decimal: String,
    /// Digits in the group beside the decimal separator, and in each one further left.
    pub sizes: (usize, usize),
}

impl Separators {
    /// Grouped in threes.
    pub fn new(group: impl Into<String>, decimal: impl Into<String>) -> Separators {
        Separators { group: group.into(), decimal: decimal.into(), sizes: (3, 3) }
    }
}

thread_local! {
    /// Set while the separators format, so a number in their own strings takes Fluent's plain
    /// form instead of re-entering [`separators`]'s `OnceLock`.
    static READING_SEPARATORS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn number_formatter<M>(v: &Value, _: &M) -> Option<String> {
    match v {
        Value::Number(_) if READING_SEPARATORS.get() => None,
        Value::Number(n) => Some(format_number(n.value, &n.options, separators())),
        _ => None,
    }
}

fn english_number_formatter<M>(v: &Value, _: &M) -> Option<String> {
    match v {
        Value::Number(_) if READING_SEPARATORS.get() => None,
        Value::Number(n) => Some(format_number(n.value, &n.options, english_separators())),
        _ => None,
    }
}

static TEST_BUILD: AtomicBool = AtomicBool::new(false);

/// Called by [`strings!`](crate::strings) before main.
#[doc(hidden)]
pub fn mark_test_build() {
    TEST_BUILD.store(true, Ordering::Relaxed);
}

pub fn is_test_build() -> bool {
    cfg!(test) || TEST_BUILD.load(Ordering::Relaxed)
}

/// The environment's LC_NUMERIC separators, read once; reprisekit's strings where that locale has
/// none (C, POSIX, not installed).
pub fn separators() -> &'static Separators {
    static SEPARATORS: OnceLock<Separators> = OnceLock::new();
    SEPARATORS.get_or_init(|| {
        if is_test_build() && env("REPRISE_TEST_LOCALE").is_none_or(|v| v == "0") {
            return english_separators().clone();
        }
        numeric_locale(env).and_then(|l| locale_separators(&l)).unwrap_or_else(|| {
            separators_from(|| [tr!("number-group-separator"), tr!("number-decimal-separator")])
        })
    })
}

fn english_separators() -> &'static Separators {
    static ENGLISH: OnceLock<Separators> = OnceLock::new();
    ENGLISH.get_or_init(|| {
        let c = Catalog::english(include_str!("../locale/en.ftl"));
        separators_from(|| {
            [c.tr_args("number-group-separator", &[]), c.tr_args("number-decimal-separator", &[])]
        })
    })
}

fn numeric_locale(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_NUMERIC", "LANG"].iter().find_map(|n| env(n))
}

/// glibc's `GROUPING`, which the libc crate leaves out.
const GROUPING: libc::nl_item = libc::THOUSEP + 1;

/// None for C or POSIX, a locale that does not load, or one without a UTF-8 decimal separator.
pub fn locale_separators(locale: &str) -> Option<Separators> {
    if is_posix(locale) {
        return None;
    }
    let name = std::ffi::CString::new(locale).ok()?;
    // SAFETY: `name` is NUL-terminated and a null base asks for a fresh object, freed below.
    // `nl_langinfo_l` returns null or a NUL-terminated string valid until `freelocale`, and
    // both are copied out before it.
    unsafe {
        let loc = libc::newlocale(libc::LC_NUMERIC_MASK, name.as_ptr(), std::ptr::null_mut());
        if loc.is_null() {
            return None;
        }
        let item = |i| {
            let p = libc::nl_langinfo_l(i, loc);
            if p.is_null() {
                Some(String::new())
            } else {
                std::ffi::CStr::from_ptr(p).to_str().ok().map(str::to_string)
            }
        };
        let (decimal, group) = (item(libc::RADIXCHAR), item(libc::THOUSEP));
        let sizes = libc::nl_langinfo_l(GROUPING, loc);
        let sizes = match sizes.is_null() {
            true => (3, 3),
            false => group_sizes(std::ffi::CStr::from_ptr(sizes).to_bytes()),
        };
        libc::freelocale(loc);
        let (decimal, group) = (decimal?, group?);
        (!decimal.is_empty()).then_some(Separators { group, decimal, sizes })
    }
}

/// [`Separators::sizes`] of glibc's `grouping`: a byte a group from the right, the last for all
/// further ones, and `CHAR_MAX` for none.
fn group_sizes(grouping: &[u8]) -> (usize, usize) {
    let mut sizes = grouping.iter().take_while(|&&n| n < 127).map(|&n| usize::from(n));
    let first = sizes.next().unwrap_or(3);
    (first, sizes.next().unwrap_or(first))
}

fn separators_from(read: impl FnOnce() -> [String; 2]) -> Separators {
    struct Reading;
    impl Drop for Reading {
        fn drop(&mut self) {
            READING_SEPARATORS.set(false);
        }
    }
    READING_SEPARATORS.set(true);
    let _reading = Reading;
    let [group, decimal] = read();
    Separators::new(group, decimal)
}

/// `value` as Fluent's `NUMBER()` asks: 0 to 3 fraction digits by default, as in
/// `Intl.NumberFormat`, and digits grouped by `seps` unless `useGrouping: "false"`.
pub fn format_number(value: f64, opts: &FluentNumberOptions, seps: &Separators) -> String {
    let min = opts.minimum_fraction_digits.unwrap_or(0);
    let max = opts.maximum_fraction_digits.unwrap_or(3).max(min);
    let fixed = format!("{:.*}", max, value.abs());
    let (int, frac) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let keep = frac.trim_end_matches('0').len().max(min);
    let mut out = String::new();
    if value < 0.0 && fixed.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        out.push('-');
    }
    let (first, rest) = seps.sizes;
    for (i, c) in int.chars().enumerate() {
        let past = (int.len() - i).checked_sub(first);
        if opts.use_grouping && i > 0 && past.is_some_and(|n| n.is_multiple_of(rest)) {
            out += &seps.group;
        }
        out.push(c);
    }
    if keep > 0 {
        out += &seps.decimal;
        out += &frac[..keep];
    }
    out
}

/// Three significant digits past a kilobyte ("1.24 KB"), rounded up as the file list's Size column
/// does ([`crate::controls::shellview::size_text`]).
pub fn short_size(bytes: u64) -> String {
    sized(bytes, u128::div_ceil)
}

/// [`short_size`] cut, not rounded up, so a free space, room or limit never reads as more than it
/// is.
pub fn short_size_floor(bytes: u64) -> String {
    sized(bytes, |a, b| a / b)
}

fn sized(bytes: u64, div: fn(u128, u128) -> u128) -> String {
    if bytes < 1024 {
        return tr!("size-bytes", bytes = bytes);
    }
    let units = ["kb", "mb", "gb", "tb"];
    let b = u128::from(bytes);
    let mut unit_bytes: u128 = 1024;
    let mut unit = 0;
    while div(b, unit_bytes) >= 1000 && unit + 1 < units.len() {
        unit_bytes *= 1024;
        unit += 1;
    }
    let (h, t) = (div(b * 100, unit_bytes), div(b * 10, unit_bytes));
    let (n, places) = if h < 1_000 {
        (h as f64 / 100.0, "hundredths")
    } else if t < 1_000 {
        (t as f64 / 10.0, "tenths")
    } else {
        (div(b, unit_bytes) as f64, "whole")
    };
    tr!("size-short", n = n, places = places, unit = units[unit])
}

/// The installed languages for `requested`, most preferred first. Each tag takes its exact match,
/// then its less specific forms (`sr-Latn-RS`, `sr-Latn`, `sr`), never a sibling region; one
/// without a script also tries its likely script (`zh-CN` finds `zh-Hans`) before the bare
/// language. English ends the list: the built-in text answers it, and an installed `en` is never
/// loaded over it.
fn negotiate(
    requested: &[LanguageIdentifier],
    installed: impl Fn(&LanguageIdentifier) -> bool,
) -> Vec<LanguageIdentifier> {
    let mut chosen: Vec<LanguageIdentifier> = Vec::new();
    for req in requested {
        let mut tag = req.clone();
        let mut forms = vec![tag.clone()];
        tag.clear_variants();
        forms.push(tag.clone());
        let region = tag.region.take();
        forms.push(tag.clone());
        if let Some(script) = tag
            .script
            .is_none()
            .then(|| likely_script(tag.language.as_str(), region.as_ref().map(|r| r.as_str())))
            .flatten()
        {
            tag.script = script.parse().ok();
            forms.push(tag.clone());
        }
        tag.script = None;
        forms.push(tag);
        forms.dedup();
        for form in forms {
            if form != english() && installed(&form) && !chosen.contains(&form) {
                chosen.push(form);
            }
        }
        if req.language == english().language {
            break;
        }
    }
    chosen
}

/// For the languages that ship in more than one script.
fn likely_script(language: &str, region: Option<&str>) -> Option<&'static str> {
    match (language, region) {
        ("zh", Some("TW" | "HK" | "MO")) => Some("Hant"),
        ("zh", _) => Some("Hans"),
        ("sr", _) => Some("Cyrl"),
        _ => None,
    }
}

fn english() -> LanguageIdentifier {
    LanguageIdentifier::from_bytes(b"en").expect("en is a language id")
}

/// A POSIX locale or language tag as a language id. `@latin` and `@cyrillic` become its script
/// (`sr_RS@latin` is `sr-Latn-RS`); other modifiers are dropped.
fn langid(s: &str) -> Option<LanguageIdentifier> {
    let base = s.split(['.', '@']).next()?.replace('_', "-");
    let mut id: LanguageIdentifier = base.parse().ok().filter(|_| !base.is_empty())?;
    let script = match s.split_once('@').map(|(_, m)| m) {
        Some("latin") => Some("Latn"),
        Some("cyrillic") => Some("Cyrl"),
        _ => None,
    };
    if let Some(script) = script {
        id.script = script.parse().ok();
    }
    Some(id)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// [`requested_locales`] as language ids.
pub fn requested(env: impl Fn(&str) -> Option<String>) -> Vec<LanguageIdentifier> {
    (requested_locales(env).iter())
        .filter_map(|l| if is_posix(l) { Some(english()) } else { langid(l) })
        .collect()
}

/// The message locales as written (`de_AT.UTF-8@euro`): `LANGUAGE`'s list, then the message locale.
/// As in gettext, a `C` or `POSIX` locale silences `LANGUAGE` and is the only one.
pub fn requested_locales(env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let Some(locale) = message_locale_in(&env) else {
        return Vec::new();
    };
    if is_posix(&locale) {
        return vec![locale];
    }
    let list = env("LANGUAGE").unwrap_or_default();
    (list.split(':')).filter(|l| !l.is_empty()).map(str::to_string).chain([locale]).collect()
}

fn message_locale_in(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|n| env(n))
}

/// This process's as written, for a service that words its messages by it: `LANGUAGE` may name one
/// that is not installed.
pub fn message_locale() -> Option<String> {
    message_locale_in(env)
}

/// This process's, read once.
pub fn ui_locales() -> &'static [String] {
    static LOCALES: OnceLock<Vec<String>> = OnceLock::new();
    LOCALES.get_or_init(|| requested_locales(env))
}

/// With or without an encoding or modifier.
pub fn is_posix(locale: &str) -> bool {
    matches!(locale.split(['.', '@']).next(), Some("C" | "POSIX"))
}

/// The `<lang>/<file>` texts in `dir` for the languages in `wanted`.
fn domain_files(
    dir: &Path,
    file: &str,
    wanted: &[LanguageIdentifier],
) -> Vec<(LanguageIdentifier, String)> {
    #[cfg(test)]
    tests::dead::stall(dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path().join(file);
        let lang = entry.file_name().to_str().and_then(langid);
        let Some(lang) = lang.filter(|l| wanted.contains(l) && path.is_file()) else {
            continue;
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => files.push((lang, text)),
            Err(e) => log::warn!("{}: {e}", path.display()),
        }
    }
    files
}

/// A dir under home can sit on a network mount that stops answering, so it is read on a worker;
/// None for a system dir.
fn home_wait(dir: &Path) -> Option<(&'static reprisexdg::worker::Worker, Duration)> {
    static HOME_READS: std::sync::LazyLock<reprisexdg::worker::Worker> =
        std::sync::LazyLock::new(|| reprisexdg::worker::Worker::new("locale"));
    reprisexdg::under_home(dir).then(|| (&*HOME_READS, reprisexdg::worker::WAIT))
}

pub fn locale_dirs() -> Vec<PathBuf> {
    let xdg = (reprisexdg::data_home().into_iter())
        .chain(reprisexdg::data_dirs())
        .map(|d| d.join("reprise/locale"));
    env("REPRISE_LOCALE_DIR").map(PathBuf::from).into_iter().chain(xdg).collect()
}

/// The languages with a translation in some locale folder.
#[derive(Clone, Debug, Default)]
pub struct Translations(Vec<LanguageIdentifier>);

impl Translations {
    /// Of [`locale_dirs`]. One lies under home, so call it off a loop.
    pub fn installed(dirs: &[PathBuf]) -> Translations {
        let entries = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten();
        Translations(entries.filter_map(|e| langid(e.file_name().to_str()?)).collect())
    }

    /// Whether Reprise has text for `locale`, as it has for English.
    pub fn serve(&self, locale: &str) -> bool {
        let Some(id) = langid(locale).filter(|_| !is_posix(locale)) else {
            return true;
        };
        id.language == english().language || !negotiate(&[id], |l| self.0.contains(l)).is_empty()
    }
}

#[cfg(test)]
mod tests;
