use std::ffi::{CStr, CString};

use reprisekit::controls::calendar::{DateNames, DateOrder};
use reprisekit::tr;
use std::sync::OnceLock;

/// Broken-down local time of `secs` (thread-safe `localtime_r`).
pub fn localtime(secs: i64) -> libc::tm {
    // SAFETY: `libc::tm` is plain data, and `localtime_r` writes only the
    // local `tm`.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = secs as libc::time_t;
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// The epoch of a local date-time, the inverse of `localtime`: -1 when
/// libc cannot represent it, which a caller treats as no date.
pub fn mktime(y: i32, mo: i32, d: i32, h: i32, mi: i32, s: i32) -> i64 {
    // SAFETY: `libc::tm` is plain data, and `mktime` reads and normalizes
    // only the local `tm`.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = y - 1900;
        tm.tm_mon = mo - 1;
        tm.tm_mday = d;
        tm.tm_hour = h;
        tm.tm_min = mi;
        tm.tm_sec = s;
        tm.tm_isdst = -1;
        libc::mktime(&mut tm) as i64
    }
}

/// `tm` through strftime's `fmt` in the environment's LC_TIME locale (the
/// one `LC_ALL`, `LC_TIME` or `LANG` names), whatever the process's global
/// locale is, so every program names days and months in the same
/// language. The C locale's names when the environment's does not load.
pub fn strftime(tm: &libc::tm, fmt: &CStr) -> String {
    strftime_in(env_locale(), tm, fmt)
}

fn env_locale() -> Option<&'static TimeLocale> {
    static ENV: OnceLock<Option<TimeLocale>> = OnceLock::new();
    ENV.get_or_init(|| TimeLocale::load(c"").or_else(|| TimeLocale::load(c"C")))
        .as_ref()
}

/// The LC_TIME locale's own date ("11/14/2026" in en_US, "14.11.2026" in de_DE): its `%x`, in [`strftime`].
pub fn short_date(tm: &libc::tm) -> String {
    strftime(tm, SHORT_DATE)
}

/// The weekday and the date with the month named, in the order [`short_date`] writes day, month
/// and year ("Saturday, November 14, 2026" in en_US, "Samstag 14 November 2026" in de_DE).
pub fn long_date(tm: &libc::tm) -> String {
    long_date_in(env_locale(), tm)
}

/// [`long_date`]'s strftime pattern, which holds `%A` for the weekday.
pub fn long_date_format() -> String {
    static FORMAT: OnceLock<String> = OnceLock::new();
    FORMAT.get_or_init(|| long_format_in(env_locale())).clone()
}

const SHORT_DATE: &CStr = c"%x";

/// The LC_TIME locale dates are written in, as the environment names it ("hu_HU.UTF-8"); "C"
/// when it names none or one that does not load.
pub fn time_locale() -> String {
    let named = ["LC_ALL", "LC_TIME", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    let loads = |n: &String| CString::new(n.as_str()).is_ok_and(|c| TimeLocale::load(&c).is_some());
    named.filter(loads).unwrap_or_else(|| "C".into())
}

/// The calendar's month and weekday names in the language [`long_date`] writes.
pub fn date_names() -> &'static DateNames {
    static NAMES: OnceLock<DateNames> = OnceLock::new();
    NAMES.get_or_init(|| date_names_in(env_locale(), &time_locale()))
}

/// Narrow weekday names, Sunday first, for the languages whose abbreviations' first letters
/// split a digraph or a vowel sign off its letter, or name several days alike.
const NARROW_DAYS: [(&str, [&str; 7]); 19] = [
    ("az", ["7", "1", "2", "3", "4", "5", "6"]),
    ("bn", ["র", "সো", "ম", "বু", "বৃ", "শু", "শ"]),
    ("br", ["Su", "L", "Mz", "Mc", "Y", "G", "Sa"]),
    ("ca", ["dg.", "dl.", "dt.", "dc.", "dj.", "dv.", "ds."]),
    ("cy", ["S", "Ll", "M", "M", "I", "G", "S"]),
    ("gd", ["D", "L", "M", "C", "A", "H", "S"]),
    ("gu", ["ર", "સો", "મં", "બુ", "ગુ", "શુ", "શ"]),
    ("hi", ["र", "सो", "मं", "बु", "गु", "शु", "श"]),
    ("hu", ["V", "H", "K", "Sze", "Cs", "P", "Szo"]),
    ("kab", ["C", "R", "R", "H", "M", "S", "S"]),
    ("mn", ["Ня", "Да", "Мя", "Лх", "Пү", "Ба", "Бя"]),
    ("mr", ["र", "सो", "मं", "बु", "गु", "शु", "श"]),
    ("mt", ["Ħd", "Tn", "Tl", "Er", "Ħm", "Ġm", "Sb"]),
    ("ne", ["आ", "सो", "म", "बु", "बि", "शु", "श"]),
    ("or", ["ର", "ସୋ", "ମ", "ବୁ", "ଗୁ", "ଶୁ", "ଶ"]),
    ("so", ["A", "I", "T", "A", "Kh", "J", "S"]),
    ("sq", ["d", "h", "m", "m", "e", "p", "sh"]),
    ("ta", ["ஞா", "தி", "செ", "பு", "வி", "வெ", "ச"]),
    ("vi", ["CN", "T2", "T3", "T4", "T5", "T6", "T7"]),
];

/// `name` with its first character upper-cased.
fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// Months in their standalone form (`%OB`, which differs from `%B` where a date declines
/// them). A weekday's head is its narrow name where [`NARROW_DAYS`] holds the language of
/// `locale` ("hu_HU.UTF-8"), else its abbreviation's first letter, capitalised either way. The
/// year goes first when the locale's `date(1)` format writes it before the month; dates follow
/// its short date's order.
fn date_names_in(loc: Option<&TimeLocale>, locale: &str) -> DateNames {
    let name = |mon: i32, wday: i32, fmt: &CStr| {
        // SAFETY: `libc::tm` is plain data; `%OB` reads only `tm_mon`, `%A` and `%a` `tm_wday`.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_mon = mon;
        tm.tm_wday = wday;
        strftime_in(loc, &tm, fmt)
    };
    let lang = locale.split(['_', '.', '@']).next().unwrap_or_default();
    let narrow = NARROW_DAYS
        .iter()
        .find(|(l, _)| *l == lang)
        .map(|(_, days)| days);
    DateNames {
        months: std::array::from_fn(|m| name(m as i32, 0, c"%OB")),
        weekdays: std::array::from_fn(|d| name(0, d as i32, c"%A")),
        letters: std::array::from_fn(|d| match narrow {
            Some(days) => capitalised(days[d]),
            None => (name(0, d as i32, c"%a").chars().next())
                .map_or_else(String::new, |c| c.to_uppercase().collect()),
        }),
        year_first: langinfo(loc, NL_DATE_FMT).and_then(|f| year_first(&f)),
        order: match date_order(
            langinfo(loc, libc::D_FMT)
                .as_deref()
                .unwrap_or("%D")
                .as_bytes(),
        ) {
            "dmy" => DateOrder::Dmy,
            "ymd" => DateOrder::Ymd,
            _ => DateOrder::Mdy,
        },
    }
}

/// glibc's `_DATE_FMT`, the format `date(1)` writes, which names the month.
pub(crate) const NL_DATE_FMT: libc::nl_item = 0x2006c;

/// Item `item` of `loc`, None for no locale or an item glibc lacks.
fn langinfo(loc: Option<&TimeLocale>, item: libc::nl_item) -> Option<String> {
    // SAFETY: `loc` is a live locale object; `nl_langinfo_l` returns null or a NUL-terminated
    // string that stays valid while it lives, and it is copied out before `loc` can go.
    unsafe {
        let p = libc::nl_langinfo_l(item, loc?.0);
        (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
    }
}

/// The text after the year when strftime format `fmt` writes the year before the month
/// (". " in hu_HU's "%Y. %b. %-e., %A"), else None.
fn year_first(fmt: &str) -> Option<String> {
    let b = fmt.as_bytes();
    let (mut i, mut after_year) = (0, None);
    while i < b.len() {
        if b[i] != b'%' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < b.len() && (b"-_0^#EO".contains(&b[i]) || b[i].is_ascii_digit()) {
            i += 1;
        }
        let Some(&c) = b.get(i) else { break };
        i += 1;
        match c {
            b'Y' | b'y' if after_year.is_none() => after_year = Some((i, None)),
            b'b' | b'B' | b'h' | b'm' => {
                return after_year.map(|(from, to)| fmt[from..to.unwrap_or(start)].to_string());
            }
            b'%' => {}
            _ => {
                if let Some((_, to @ None)) = &mut after_year {
                    *to = Some(start);
                }
            }
        }
    }
    None
}

fn long_date_in(loc: Option<&TimeLocale>, tm: &libc::tm) -> String {
    let fmt = CString::new(long_format_in(loc)).unwrap_or_default();
    strftime_in(loc, tm, &fmt)
}

fn long_format_in(loc: Option<&TimeLocale>) -> String {
    long_format_for(
        langinfo(loc, libc::D_FMT).as_deref().unwrap_or("%D"),
        langinfo(loc, NL_DATE_FMT).as_deref(),
    )
}

/// The long date's strftime pattern for a locale whose short date is `d_fmt` (its `D_FMT`) and
/// whose `date(1)` format is `date_fmt`. glibc has no long date: a year-first locale's comes from
/// `date_fmt` ([`date_part`]), else it is reprisefs's `long-date` for the order `d_fmt` puts day,
/// month and year in.
pub(crate) fn long_format_for(d_fmt: &str, date_fmt: Option<&str>) -> String {
    let order = date_order(d_fmt.as_bytes());
    (order == "ymd")
        .then(|| date_fmt.and_then(date_part))
        .flatten()
        .unwrap_or_else(|| long_pattern(order))
}

/// glibc's `date_fmt` for a locale that sets none.
const DEFAULT_DATE_FMT: &str = "%a %b %e %H:%M:%S %Z %Y";

/// The date in `date_fmt` as a long date: the clock and zone go with the separators next to them,
/// names widen to the full month and weekday (dropping a "." after an abbreviated month), numbers
/// lose their padding, bidi marks go, and ", %A" follows when it names no weekday. None unless it
/// writes a year, a month and a day, and names the month or the weekday, or when a word after a
/// separator leads into the clock (fa_IR's "، ساعت", "hour"), which the clock's going would strand.
fn date_part(date_fmt: &str) -> Option<String> {
    if date_fmt == DEFAULT_DATE_FMT {
        return None;
    }
    const SEPARATORS: [char; 3] = [',', '\u{060C}', '\u{3001}'];
    let trim = |c: char| c.is_whitespace() || SEPARATORS.contains(&c);
    let bidi = |c: char| matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
    let (mut out, mut lit) = (String::new(), String::new());
    // What a date part left before the clock, once a date part is written; None outside the clock.
    let mut cut: Option<Option<String>> = None;
    let (mut seen, mut named, mut abbrev) = (Vec::new(), false, false);
    let b = date_fmt.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        if b[i] != b'%' || b.get(i + 1) == Some(&b'%') {
            i += if b[i] == b'%' { 2 } else { 1 };
            while i < b.len() && b[i] != b'%' {
                i += 1;
            }
            let mut text = &date_fmt[start..i];
            if std::mem::take(&mut abbrev) {
                text = text
                    .strip_prefix('.')
                    .filter(|r| r.starts_with(char::is_whitespace) || r.is_empty() && i == b.len())
                    .unwrap_or(text);
            }
            lit.extend(text.chars().filter(|&c| !bidi(c)));
            continue;
        }
        i += 1;
        while i < b.len() && (b"-_0^#EO:".contains(&b[i]) || b[i].is_ascii_digit()) {
            i += 1;
        }
        let Some(&c) = b.get(i) else { break };
        if !c.is_ascii() {
            i += date_fmt[i..].chars().next().map_or(1, char::len_utf8);
            lit.push_str(&date_fmt[start..i]);
            continue;
        }
        let flags = &date_fmt[start + 1..i];
        i += 1;
        abbrev = false;
        if matches!(c, b'n' | b't') {
            lit.push(' ');
            continue;
        }
        if b"HIklMSTrRpPZzsXc".contains(&c) {
            if cut.is_none() {
                let before = lit.trim_end_matches(trim);
                let stranded = before
                    .find(SEPARATORS)
                    .is_some_and(|at| before[at..].chars().any(char::is_alphabetic));
                if stranded {
                    return None;
                }
                cut = Some((!out.is_empty()).then(|| before.to_string()));
            }
            lit.clear();
            continue;
        }
        match cut.take() {
            Some(before) => {
                let after = lit.trim_start_matches(trim);
                let before = before.unwrap_or_default();
                let gap = if before.is_empty() && after.is_empty() && !out.is_empty() {
                    " "
                } else {
                    ""
                };
                out.extend([before.as_str(), gap, after]);
            }
            None => out.push_str(&lit),
        }
        lit.clear();
        let (flags, c) = match c {
            b'b' | b'h' => {
                abbrev = true;
                (flags, 'B')
            }
            b'a' => (flags, 'A'),
            b'd' | b'e' | b'm' if flags.is_empty() => ("-", c as char),
            _ => (flags, c as char),
        };
        named |= matches!(c, 'A' | 'B');
        seen.push(c);
        out.push('%');
        out.push_str(flags);
        out.push(c);
    }
    match cut {
        Some(before) => out.push_str(&before.unwrap_or_default()),
        None => out.push_str(lit.trim_end_matches(trim)),
    }
    let has = |cs: &[char]| seen.iter().any(|c| cs.contains(c));
    if !(named && has(&['Y', 'y']) && has(&['m', 'B']) && has(&['d', 'e'])) {
        return None;
    }
    if !seen.contains(&'A') {
        out.push_str(", %A");
    }
    Some(out)
}

fn long_pattern(order: &str) -> String {
    tr!("long-date", order = order)
}

/// "dmy" or "ymd" when the strftime format `fmt` writes day, month and year in that order, else
/// "mdy".
fn date_order(fmt: &[u8]) -> &'static str {
    let mut order = Vec::new();
    let mut i = 0;
    while i < fmt.len() {
        if fmt[i] != b'%' {
            i += 1;
            continue;
        }
        i += 1;
        while i < fmt.len() && b"-_0^#EO".contains(&fmt[i]) {
            i += 1;
        }
        let part: &[u8] = match fmt.get(i) {
            Some(b'd' | b'e') => b"d",
            Some(b'm' | b'b' | b'B' | b'h') => b"m",
            Some(b'y' | b'Y') => b"y",
            Some(b'D') => b"mdy",
            Some(b'F') => b"ymd",
            _ => b"",
        };
        for &c in part {
            if !order.contains(&c) {
                order.push(c);
            }
        }
        i += 1;
    }
    match order.as_slice() {
        b"dmy" => "dmy",
        b"ymd" => "ymd",
        _ => "mdy",
    }
}

fn strftime_in(loc: Option<&TimeLocale>, tm: &libc::tm, fmt: &CStr) -> String {
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is writable for `buf.len()` bytes, `fmt` is
    // NUL-terminated, `tm` is a valid broken-down time and `loc` a live
    // locale object; strftime writes at most that many bytes and returns
    // 0 when the text does not fit.
    let n = unsafe {
        match loc {
            Some(l) => libc::strftime_l(buf.as_mut_ptr().cast(), buf.len(), fmt.as_ptr(), tm, l.0),
            None => libc::strftime(buf.as_mut_ptr().cast(), buf.len(), fmt.as_ptr(), tm),
        }
    };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

struct TimeLocale(libc::locale_t);

// SAFETY: a locale object is only read by the `_l` functions, which may
// use it from any thread at once; nothing changes it after `newlocale`.
unsafe impl Send for TimeLocale {}
// SAFETY: as for Send.
unsafe impl Sync for TimeLocale {}

impl TimeLocale {
    fn load(name: &CStr) -> Option<TimeLocale> {
        // SAFETY: `name` is NUL-terminated; a null base asks for a fresh
        // object.
        let loc =
            unsafe { libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut()) };
        (!loc.is_null()).then(|| TimeLocale(loc))
    }
}

impl Drop for TimeLocale {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `newlocale` and is freed once, here.
        unsafe { libc::freelocale(self.0) };
    }
}

/// The hour and minute as the LC_TIME locale writes them ("9:05 AM" or "09:05"), in
/// [`strftime`].
pub fn short_time(tm: &libc::tm) -> String {
    clock_text(tm, is_12h())
}

/// The hour and minute of `tm` in [`clock_format`]'s form: "9:05 AM" or "09:05".
pub fn clock_text(tm: &libc::tm, is_12h: bool) -> String {
    strftime(tm, clock_format(is_12h, false)).trim().to_string()
}

/// The clock's strftime pattern every date with a time uses: the 12-hour hour space-padded
/// (`%l`, which the caller trims), the 24-hour one zero-padded; `seconds` adds `:%S`.
pub fn clock_format(is_12h: bool, seconds: bool) -> &'static CStr {
    match (is_12h, seconds) {
        (true, true) => c"%l:%M:%S %p",
        (true, false) => c"%l:%M %p",
        (false, true) => c"%H:%M:%S",
        (false, false) => c"%H:%M",
    }
}

/// Whether the environment's LC_TIME locale writes the time in 12-hour form.
/// Reads the locale named by `LC_ALL`, `LC_TIME` or `LANG` once, whatever the
/// process's global locale is.
pub fn is_12h() -> bool {
    static IS_12H: OnceLock<bool> = OnceLock::new();
    *IS_12H.get_or_init(|| uses_12h(c"").unwrap_or(false))
}

fn uses_12h(name: &CStr) -> Option<bool> {
    // SAFETY: `name` is NUL-terminated. `loc` is a fresh locale object this
    // function owns: `nl_langinfo_l` returns null or a NUL-terminated string
    // that stays valid until `freelocale`, which runs after the scan.
    unsafe {
        let loc = libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut());
        if loc.is_null() {
            return None;
        }
        let p = libc::nl_langinfo_l(libc::T_FMT, loc);
        let twelve = !p.is_null() && fmt_is_12h(CStr::from_ptr(p).to_bytes());
        libc::freelocale(loc);
        Some(twelve)
    }
}

/// Reread the system time zone. `localtime` keeps the zone it first
/// loaded; after this it follows /etc/localtime again if that changed.
pub fn refresh_zone() {
    // SAFETY: `tzset` takes no arguments and only updates libc's own zone
    // state.
    unsafe { tzset() };
}

unsafe extern "C" {
    fn tzset();
}

/// The first day of the week in the environment's LC_TIME locale, 0 for
/// Sunday through 6 for Saturday. Sunday when the locale does not load.
pub fn first_weekday() -> u32 {
    static FIRST: OnceLock<u32> = OnceLock::new();
    *FIRST.get_or_init(|| locale_first_weekday(c"").unwrap_or(0))
}

/// glibc's `_NL_TIME_WEEK_1STDAY` and `_NL_TIME_FIRST_WEEKDAY`: the date
/// (as a number, yyyymmdd) of a day that starts a week, and the first
/// weekday counted from it, 1-based.
const NL_TIME_WEEK_1STDAY: libc::nl_item = 0x20066;
const NL_TIME_FIRST_WEEKDAY: libc::nl_item = 0x20068;

fn locale_first_weekday(name: &CStr) -> Option<u32> {
    // SAFETY: `name` is NUL-terminated and `loc` is a fresh locale object
    // this function owns until `freelocale`. `_NL_TIME_WEEK_1STDAY` is a
    // number stored in the pointer itself, never dereferenced;
    // `_NL_TIME_FIRST_WEEKDAY` points at one byte.
    unsafe {
        let loc = libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut());
        if loc.is_null() {
            return None;
        }
        let week1 = libc::nl_langinfo_l(NL_TIME_WEEK_1STDAY, loc) as usize;
        let p = libc::nl_langinfo_l(NL_TIME_FIRST_WEEKDAY, loc);
        let first = if p.is_null() { 1 } else { *p as u8 };
        libc::freelocale(loc);
        Some(week_start(week1, first))
    }
}

/// The weekday (0 Sunday) that `first` (1-based) names, counted from the
/// week-1 day `week1` (yyyymmdd). glibc locales use 19971130, a Sunday;
/// 19971201 is the Monday some older ones use.
fn week_start(week1: usize, first: u8) -> u32 {
    let base = if week1 == 19971201 { 1 } else { 0 };
    (base + u32::from(first.max(1)) - 1) % 7
}

fn fmt_is_12h(fmt: &[u8]) -> bool {
    fmt.windows(2)
        .any(|w| w[0] == b'%' && matches!(w[1], b'I' | b'r' | b'p'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_c_locale_writes_24_hour_time() {
        assert_eq!(uses_12h(c"C"), Some(false));
    }

    #[test]
    fn en_us_writes_12_hour_time_without_setlocale() {
        if let Some(twelve) = uses_12h(c"en_US.UTF-8") {
            assert!(twelve, "en_US.UTF-8 T_FMT is 12-hour");
        }
    }

    /// The names come from the locale handed in, not the process's: a
    /// test process never calls setlocale, so its global locale is C.
    #[test]
    fn strftime_names_the_month_in_the_locale_it_is_given() {
        let tm = localtime(mktime(2026, 10, 4, 12, 0, 0));
        let c = TimeLocale::load(c"C").expect("the C locale");
        assert_eq!(strftime_in(Some(&c), &tm, c"%B %d, %Y"), "October 04, 2026");
        if let Some(hu) = TimeLocale::load(c"hu_HU.UTF-8") {
            assert_eq!(strftime_in(Some(&hu), &tm, c"%B"), "október");
            assert_eq!(strftime_in(None, &tm, c"%B"), "October");
        }
    }

    #[test]
    fn dates_take_the_order_of_the_locale_they_are_written_in() {
        let tm = localtime(mktime(2026, 11, 14, 12, 0, 0));
        let c = TimeLocale::load(c"C").expect("the C locale");
        assert_eq!(strftime_in(Some(&c), &tm, SHORT_DATE), "11/14/26");
        assert_eq!(long_date_in(Some(&c), &tm), "Saturday, November 14, 2026");
        if let Some(us) = TimeLocale::load(c"en_US.UTF-8") {
            assert_eq!(long_date_in(Some(&us), &tm), "Saturday, November 14, 2026");
        }
        if let Some(hu) = TimeLocale::load(c"hu_HU.UTF-8") {
            let short = strftime_in(Some(&hu), &tm, SHORT_DATE);
            assert!(short.starts_with("2026"), "the year first: {short}");
            assert_eq!(long_date_in(Some(&hu), &tm), "2026. november 14., szombat");
        }
        if let Some(de) = TimeLocale::load(c"de_DE.UTF-8") {
            assert_eq!(long_date_in(Some(&de), &tm), "Samstag 14 November 2026");
        }
    }

    #[test]
    fn date_names_come_from_the_locale_they_are_read_in() {
        let c = TimeLocale::load(c"C").expect("the C locale");
        assert_eq!(&date_names_in(Some(&c), "C"), DateNames::english());
        if let Some(us) = TimeLocale::load(c"en_US.UTF-8") {
            assert_eq!(
                &date_names_in(Some(&us), "en_US.UTF-8"),
                DateNames::english()
            );
        }
        if let Some(hu) = TimeLocale::load(c"hu_HU.UTF-8") {
            let names = date_names_in(Some(&hu), "hu_HU.UTF-8");
            assert_eq!(names.month(11), "november");
            assert_eq!(names.weekday(5), "péntek");
            assert_eq!(names.letters.join(" "), "V H K Sze Cs P Szo");
            assert_eq!(names.year_first.as_deref(), Some(". "), "2026. november");
            assert_eq!(names.order, DateOrder::Ymd);
        }
        if let Some(gb) = TimeLocale::load(c"en_GB.UTF-8") {
            let names = date_names_in(Some(&gb), "en_GB.UTF-8");
            assert_eq!(names.order, DateOrder::Dmy);
            assert_eq!(names.month(11), "November");
        }
    }

    #[test]
    fn weekday_heads_are_the_tables_narrow_names_for_its_languages_else_first_letters() {
        let c = TimeLocale::load(c"C").expect("the C locale");
        let heads = |locale| date_names_in(Some(&c), locale).letters.join(" ");
        assert_eq!(heads("hu_HU.UTF-8"), "V H K Sze Cs P Szo");
        assert_eq!(heads("cy_GB"), "S Ll M M I G S");
        assert_eq!(heads("ca_ES@valencia"), "Dg. Dl. Dt. Dc. Dj. Dv. Ds.");
        assert_eq!(heads("sq_AL.UTF-8"), "D H M M E P Sh", "capitalised");
        assert_eq!(
            heads("hi_IN"),
            "र सो मं बु गु शु श",
            "a vowel sign stays on its letter"
        );
        assert_eq!(
            heads("de_DE.UTF-8"),
            "S M T W T F S",
            "the abbreviations' first letters"
        );
        assert_eq!(heads("ka_GE"), "S M T W T F S", "kab's row is not ka's");
    }

    #[test]
    fn the_year_goes_first_only_where_the_date_format_writes_it_before_the_month() {
        assert_eq!(
            year_first("%Y. %b. %-e., %A, %H:%M:%S %Z").as_deref(),
            Some(". ")
        );
        assert_eq!(year_first("%Y年 %b %e日 %A").as_deref(), Some("年 "));
        assert_eq!(year_first("%Y-%m-%d").as_deref(), Some("-"));
        assert_eq!(
            year_first("%Y %A %B").as_deref(),
            Some(" "),
            "up to the next field"
        );
        assert_eq!(year_first("%a %b %e %H:%M:%S %Z %Y"), None, "C");
        assert_eq!(year_first("%a %d %b %Y %r %Z"), None);
        assert_eq!(year_first("%A %Y"), None, "no month");
        assert_eq!(year_first("100%% %Y"), None, "no month");
    }

    #[test]
    fn a_short_dates_format_gives_the_order_of_day_month_and_year() {
        assert_eq!(date_order(b"%m/%d/%y"), "mdy", "C");
        assert_eq!(date_order(b"%D"), "mdy");
        assert_eq!(date_order(b"%d/%m/%y"), "dmy", "en_GB");
        assert_eq!(date_order(b"%d.%m.%Y"), "dmy", "de_DE");
        assert_eq!(date_order(b"%-d.%-m.%Y"), "dmy");
        assert_eq!(date_order(b"%e %b %Y"), "dmy");
        assert_eq!(date_order(b"%Y. %m. %d."), "ymd", "hu_HU");
        assert_eq!(date_order(b"%F"), "ymd");
        assert_eq!(date_order("%Y年%m月%d日".as_bytes()), "ymd", "ja_JP");
        assert_eq!(date_order(b"%Ey"), "mdy", "no day or month");
        assert_eq!(date_order(b"%d/%Y/%m"), "mdy", "another order");
    }

    #[test]
    fn the_long_date_names_the_month_in_the_short_dates_order() {
        assert_eq!(long_pattern("mdy"), "%A, %B %-d, %Y");
        assert_eq!(long_pattern("dmy"), "%A %-d %B %Y");
        assert_eq!(
            long_pattern("ymd"),
            "%A, %x",
            "a year-first locale keeps its short date"
        );
    }

    #[test]
    fn a_year_first_locale_writes_its_long_date_from_its_date_command_format() {
        let long = |d_fmt, date_fmt| long_format_for(d_fmt, Some(date_fmt));
        assert_eq!(
            long("%Y-%m-%d", "%Y. %b. %-e., %A, %H:%M:%S %Z"),
            "%Y. %B %-e., %A",
            "hu_HU"
        );
        assert_eq!(
            long("%Y年%m月%d日", "%Y年 %b %e日 %A %H:%M:%S %Z"),
            "%Y年 %B %-e日 %A",
            "ja_JP"
        );
        assert_eq!(
            long("%Y年%m月%d日", "%Y年 %m月 %d日 %A %H:%M:%S %Z"),
            "%Y年 %-m月 %-d日 %A",
            "zh_CN"
        );
        assert_eq!(
            long("西元%Y年%m月%d日", "西元%Y年%m月%d日 (%A) %H時%M分%S秒 %Z"),
            "西元%Y年%-m月%-d日 (%A)",
            "zh_TW"
        );
        assert_eq!(
            long("%Y년 %m월 %d일", "%Y. %m. %d. (%a) %H:%M:%S %Z"),
            "%Y. %-m. %-d. (%A)",
            "ko_KR"
        );
        assert_eq!(
            long("%Y-%m-%d", "%Y m. %B %d d. %T %Z"),
            "%Y m. %B %-d d., %A",
            "lt_LT names no weekday"
        );
        assert_eq!(
            long("%Y.%m.%d.", "%A, %Y. gada %e. %B, %H:%M:%S %Z"),
            "%A, %Y. gada %-e. %B",
            "lv_LV"
        );
        assert_eq!(
            long("%Y.%m.%d", "%Z %Y оны %B %e, %a %H:%M:%S"),
            "%Y оны %B %-e, %A",
            "mn_MN"
        );
        assert_eq!(
            long("%Y-%m-%d", "%a %e %b %Y %H:%M:%S %Z"),
            "%A %-e %B %Y",
            "sv_SE"
        );
        assert_eq!(
            long(
                "%Oy/%Om/%Od",
                "\u{202B}%A %Oe %B %Oy\u{060C} \u{0633}\u{0627}\u{0639}\u{062A} %OH:%OM:%OS (%Z)\u{202C}"
            ),
            "%A, %x",
            "fa_IR's word for the hour leads into the clock"
        );
        assert_eq!(
            long("%Y-%m-%d", "%a %d %b %Y %r %Z"),
            "%A %-d %B %Y",
            "en_CA"
        );
        assert_eq!(
            long("%Y-%m-%d", "%a %b %e %H:%M:%S %Z %Y"),
            "%A, %x",
            "glibc's default names nothing of the locale's own"
        );
        assert_eq!(
            long("%a, %Y.eko %bren %da", "%y-%m-%d %T %Z"),
            "%A, %x",
            "eu_ES names neither month nor weekday"
        );
        assert_eq!(
            long("%m/%d/%y", "%a %b %e %H:%M:%S %Z %Y"),
            "%A, %B %-d, %Y",
            "a month-first locale keeps its pattern"
        );
        assert_eq!(
            long("%d.%m.%Y", "%a %-d. %b %H:%M:%S %Z %Y"),
            "%A %-d %B %Y",
            "a day-first locale keeps its pattern"
        );
    }

    #[test]
    fn bidi_marks_line_breaks_and_stray_percents_do_not_reach_the_long_date() {
        assert_eq!(
            date_part("\u{200F}%Y %B %e %A%n%H:%M").as_deref(),
            Some("%Y %B %-e %A")
        );
        assert_eq!(
            date_part("%Y%年 %B %e日 %A %:z").as_deref(),
            Some("%Y%年 %B %-e日 %A"),
            "a percent before a non-ASCII letter is text"
        );
        assert_eq!(
            date_part("%Y %B %e %A %E\u{00E9}").as_deref(),
            Some("%Y %B %-e %A %E\u{00E9}")
        );
    }

    #[test]
    fn a_clock_between_date_parts_leaves_a_space() {
        assert_eq!(
            date_part("%Y %b %e %H:%M %A").as_deref(),
            Some("%Y %B %-e %A")
        );
        assert_eq!(
            date_part("%Y. %b.%e").as_deref(),
            Some("%Y. %B.%-e, %A"),
            "a dot that is not an abbreviation's stays"
        );
    }

    #[test]
    fn a_missing_locale_does_not_load() {
        assert_eq!(uses_12h(c"xx_NOPE.UTF-8"), None);
    }

    #[test]
    fn the_week_starts_on_the_locales_first_weekday() {
        assert_eq!(week_start(19971130, 1), 0, "Sunday");
        assert_eq!(week_start(19971130, 2), 1, "Monday");
        assert_eq!(week_start(19971201, 1), 1, "Monday-based week 1");
        assert_eq!(locale_first_weekday(c"C"), Some(0));
        if let Some(first) = locale_first_weekday(c"hu_HU.UTF-8") {
            assert_eq!(first, 1, "hu_HU starts on Monday");
        }
    }

    #[test]
    fn am_pm_and_12_hour_specifiers_mark_12_hour_formats() {
        assert!(fmt_is_12h(b"%r"));
        assert!(fmt_is_12h(b"%I:%M:%S %p"));
        assert!(!fmt_is_12h(b"%H:%M:%S"));
        assert!(!fmt_is_12h(b"%T"));
    }
}
