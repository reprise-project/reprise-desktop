//! Show in Groups: a folder's items under headings by the sort column. Name groups by first
//! letter in ranges, Type by type, Size in bands with the folders apart, the dates by age from
//! today. Groups come in the sort's direction, and within each the items keep the sort's order.

use crate::mediaprobe::MediaProbes;
use crate::place::{folder_of, row_rank, sized, sort_order};
use crate::space::Spaces;
use reprisefs::listing::Item;
use reprisefs::locale;
use reprisekit::controls::shellview::Field;
use reprisekit::names::{fold_char, whole_letters};
use reprisekit::tr;
use std::path::PathBuf;

/// A group's heading, ordered as an ascending sort lists the groups.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Heading {
    Letters(Letters),
    /// Folders first, then by type, case-insensitively.
    Kind {
        file: bool,
        key: String,
    },
    Size(Band),
    Age(Age),
    Folder(PathBuf),
}

/// A name's first letter, folded ("É" as "e").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Letters {
    Digits,
    AToH,
    IToP,
    QToZ,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Band {
    Folders,
    Tiny,
    Small,
    Medium,
    Large,
    Huge,
}

/// The upper bound, exclusive, of each band from Tiny to Large in bytes; Huge is the rest.
const BANDS: [(u64, Band); 4] = [
    (16 << 10, Band::Tiny),
    (1 << 20, Band::Small),
    (128 << 20, Band::Medium),
    (1 << 30, Band::Large),
];

/// Oldest first, as an ascending date sort lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Age {
    LongAgo,
    EarlierThisYear,
    LastMonth,
    EarlierThisMonth,
    LastWeek,
    EarlierThisWeek,
    Yesterday,
    Today,
}

/// Where each [`Age`] from Today to Earlier this year starts, local time, newest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ages([(i64, Age); 7]);

impl Ages {
    /// The ages at `now`, the week starting on `first_weekday` (0 for Sunday).
    pub fn at(now: i64, first_weekday: u32) -> Ages {
        let tm = locale::localtime(now);
        let (y, mo, d) = (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday);
        let back = ((tm.tm_wday as u32 + 7 - first_weekday % 7) % 7) as i32;
        let day = |mo: i32, d: i32| locale::mktime(y, mo, d, 0, 0, 0);
        Ages([
            (day(mo, d), Age::Today),
            (day(mo, d - 1), Age::Yesterday),
            (day(mo, d - back), Age::EarlierThisWeek),
            (day(mo, d - back - 7), Age::LastWeek),
            (day(mo, 1), Age::EarlierThisMonth),
            (day(mo - 1, 1), Age::LastMonth),
            (day(1, 1), Age::EarlierThisYear),
        ])
    }

    /// The ages now, in the locale's week.
    pub fn now() -> Ages {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Ages::at(now, locale::first_weekday())
    }

    /// The newest age whose start `t` is at or past; no time is long ago.
    pub fn of(&self, t: Option<i64>) -> Age {
        let Some(t) = t else { return Age::LongAgo };
        (self.0.iter())
            .find(|(start, _)| t >= *start)
            .map_or(Age::LongAgo, |(_, age)| *age)
    }
}

/// `it`'s heading in a view sorted by `field`; None for a column that doesn't group.
pub fn heading(it: &Item, field: Field, ages: &Ages) -> Option<Heading> {
    Some(match field {
        Field::Name => Heading::Letters(letters(it.label())),
        Field::Kind => Heading::Kind {
            file: !it.is_folder(),
            key: it.kind.to_lowercase(),
        },
        Field::Size if it.is_folder() => Heading::Size(Band::Folders),
        Field::Size => Heading::Size(band(if sized(it) { it.size } else { 0 })),
        Field::Modified => Heading::Age(ages.of(it.modified)),
        Field::Deleted => Heading::Age(ages.of(it.trashed.as_ref().and_then(|t| t.deleted))),
        Field::Folder => Heading::Folder(folder_of(it).map(PathBuf::from).unwrap_or_default()),
        Field::Total | Field::Free | Field::Artist | Field::Album | Field::Length => return None,
    })
}

fn letters(name: &str) -> Letters {
    let first = whole_letters(name).next().and_then(|c| fold_char(c).next());
    match first {
        Some('0'..='9') => Letters::Digits,
        Some('a'..='h') => Letters::AToH,
        Some('i'..='p') => Letters::IToP,
        Some('q'..='z') => Letters::QToZ,
        _ => Letters::Other,
    }
}

fn band(bytes: u64) -> Band {
    (BANDS.iter())
        .find(|(below, _)| bytes < *below)
        .map_or(Band::Huge, |(_, b)| *b)
}

/// The header a group with `heading` shows, `first` being its first item.
fn title(heading: &Heading, first: &Item) -> String {
    match heading {
        Heading::Letters(l) => tr!(
            "group-letters",
            range = match l {
                Letters::Digits => "digits",
                Letters::AToH => "a-h",
                Letters::IToP => "i-p",
                Letters::QToZ => "q-z",
                Letters::Other => "other",
            }
        ),
        Heading::Kind { .. } => first.kind.clone(),
        Heading::Size(b) => tr!(
            "group-size",
            band = match b {
                Band::Folders => "folders",
                Band::Tiny => "tiny",
                Band::Small => "small",
                Band::Medium => "medium",
                Band::Large => "large",
                Band::Huge => "huge",
            }
        ),
        Heading::Age(a) => tr!(
            "group-age",
            age = match a {
                Age::Today => "today",
                Age::Yesterday => "yesterday",
                Age::EarlierThisWeek => "this-week",
                Age::LastWeek => "last-week",
                Age::EarlierThisMonth => "this-month",
                Age::LastMonth => "last-month",
                Age::EarlierThisYear => "this-year",
                Age::LongAgo => "long-ago",
            }
        ),
        Heading::Folder(dir) => dir.display().to_string(),
    }
}

/// An order of the items and each group's title and first index in it.
pub type Grouped = (Vec<usize>, Vec<(String, usize)>);

/// `items` in groups by `field`: their order ([`sort_order`] within each group, the groups in
/// the sort's direction) and each group's title and first index in that order. The Desktop's
/// shell rows ([`row_rank`]) lead in their own order, ahead of the first group. None when
/// `field` doesn't group.
pub(crate) fn grouped(
    items: &[Item],
    field: Field,
    asc: bool,
    spaces: &Spaces,
    media: &MediaProbes,
    ages: &Ages,
) -> Option<Grouped> {
    let heads: Vec<Heading> = (items.iter())
        .map(|it| heading(it, field, ages))
        .collect::<Option<_>>()?;
    let mut order = sort_order(items, field, asc, spaces, media);
    let lead = order.partition_point(|&i| row_rank(&items[i]) != usize::MAX);
    order[lead..].sort_by(|&a, &b| match asc {
        true => heads[a].cmp(&heads[b]),
        false => heads[b].cmp(&heads[a]),
    });
    let groups = (lead..order.len())
        .filter(|&k| k == lead || heads[order[k]] != heads[order[k - 1]])
        .map(|k| (title(&heads[order[k]], &items[order[k]]), k))
        .collect();
    Some((order, groups))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn item(name: &str, dir: bool, size: u64, modified: Option<i64>, kind: &str) -> Item {
        Item {
            name: name.into(),
            path: Path::new("/f").join(name),
            is_dir: dir,
            is_link: false,
            exec: false,
            program: None,
            hidden: false,
            size,
            modified,
            mime: None,
            kind: kind.into(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        }
    }

    fn titles(groups: &[(String, usize)]) -> Vec<&str> {
        groups.iter().map(|(t, _)| t.as_str()).collect()
    }

    /// Thursday 17 December 2026, noon local time.
    fn thursday() -> i64 {
        locale::mktime(2026, 12, 17, 12, 0, 0)
    }

    #[test]
    fn ages_count_back_from_today_in_the_locales_week() {
        let monday = Ages::at(thursday(), 1);
        let at = |mo, d, h| Some(locale::mktime(2026, mo, d, h, 0, 0));
        let cases = [
            (at(12, 17, 0), Age::Today),
            (at(12, 18, 9), Age::Today),
            (at(12, 16, 23), Age::Yesterday),
            (at(12, 14, 0), Age::EarlierThisWeek),
            (at(12, 13, 23), Age::LastWeek),
            (at(12, 7, 0), Age::LastWeek),
            (at(12, 6, 23), Age::EarlierThisMonth),
            (at(12, 1, 0), Age::EarlierThisMonth),
            (at(11, 30, 23), Age::LastMonth),
            (at(11, 1, 0), Age::LastMonth),
            (at(10, 31, 23), Age::EarlierThisYear),
            (at(1, 1, 0), Age::EarlierThisYear),
            (Some(locale::mktime(2025, 12, 31, 23, 0, 0)), Age::LongAgo),
            (None, Age::LongAgo),
        ];
        for (t, want) in cases {
            assert_eq!(monday.of(t), want, "{t:?}");
        }
        let sunday = Ages::at(thursday(), 0);
        assert_eq!(sunday.of(at(12, 13, 12)), Age::EarlierThisWeek);
        assert_eq!(sunday.of(at(12, 12, 12)), Age::LastWeek);
    }

    #[test]
    fn a_new_year_reaches_back_into_decembers_month() {
        let jan2 = Ages::at(locale::mktime(2027, 1, 2, 12, 0, 0), 1);
        let at = |y, mo, d| Some(locale::mktime(y, mo, d, 12, 0, 0));
        assert_eq!(jan2.of(at(2027, 1, 1)), Age::Yesterday);
        assert_eq!(jan2.of(at(2026, 12, 29)), Age::EarlierThisWeek);
        assert_eq!(jan2.of(at(2026, 12, 22)), Age::LastWeek);
        assert_eq!(jan2.of(at(2026, 12, 10)), Age::LastMonth);
        assert_eq!(jan2.of(at(2026, 11, 30)), Age::LongAgo);
    }

    #[test]
    fn names_group_by_folded_first_letter() {
        let names = [
            "2026 taxes",
            "apple",
            "Émile",
            "Hat",
            "ink",
            "Pear",
            "quail",
            "zoo",
            "_x",
        ];
        let got: Vec<Letters> = names.iter().map(|n| letters(n)).collect();
        use Letters::*;
        assert_eq!(
            got,
            [Digits, AToH, AToH, AToH, IToP, IToP, QToZ, QToZ, Other]
        );
    }

    #[test]
    fn sizes_band_at_16_kb_1_mb_128_mb_and_1_gb() {
        use Band::*;
        let got: Vec<Band> = [
            0,
            (16 << 10) - 1,
            16 << 10,
            1 << 20,
            128 << 20,
            (1 << 30) - 1,
            1 << 30,
        ]
        .map(band)
        .to_vec();
        assert_eq!(got, [Tiny, Tiny, Small, Medium, Large, Large, Huge]);
    }

    #[test]
    fn a_size_sort_puts_folders_apart_and_reverses_the_groups_descending() {
        let items = [
            item("big.iso", false, 2 << 30, None, "Disk Image"),
            item("docs", true, 4096, None, "File Folder"),
            item("a.txt", false, 100, None, "Text Document"),
            item("b.txt", false, 200, None, "Text Document"),
        ];
        let spaces = Spaces::default();
        let ages = Ages::at(thursday(), 1);
        let (order, groups) = grouped(
            &items,
            Field::Size,
            true,
            &spaces,
            &MediaProbes::default(),
            &ages,
        )
        .unwrap();
        assert_eq!(order, [1, 2, 3, 0]);
        assert_eq!(titles(&groups), ["Folders", "Tiny", "Huge"]);
        assert_eq!(groups.iter().map(|g| g.1).collect::<Vec<_>>(), [0, 1, 3]);
        let (order, groups) = grouped(
            &items,
            Field::Size,
            false,
            &spaces,
            &MediaProbes::default(),
            &ages,
        )
        .unwrap();
        assert_eq!(order, [0, 3, 2, 1], "largest first, folders last");
        assert_eq!(titles(&groups), ["Huge", "Tiny", "Folders"]);
    }

    #[test]
    fn a_type_sort_groups_by_type_with_folders_first() {
        let items = [
            item("notes.txt", false, 1, None, "Text Document"),
            item("photo.jpg", false, 1, None, "JPEG Image"),
            item("Music", true, 0, None, "File Folder"),
            item("todo.txt", false, 1, None, "text document"),
        ];
        let ages = Ages::at(thursday(), 1);
        let (order, groups) = grouped(
            &items,
            Field::Kind,
            true,
            &Spaces::default(),
            &MediaProbes::default(),
            &ages,
        )
        .unwrap();
        assert_eq!(order, [2, 1, 0, 3]);
        assert_eq!(
            titles(&groups),
            ["File Folder", "JPEG Image", "Text Document"],
            "one group per type, whatever its case"
        );
    }

    #[test]
    fn a_date_sort_heads_newest_first_when_descending() {
        let ages = Ages::at(thursday(), 1);
        let at = |mo, d| Some(locale::mktime(2026, mo, d, 9, 0, 0));
        let items = [
            item("old", false, 1, at(3, 1), "File"),
            item("today", false, 1, at(12, 17), "File"),
            item("dir", true, 0, at(12, 16), "File Folder"),
        ];
        let (order, groups) = grouped(
            &items,
            Field::Modified,
            false,
            &Spaces::default(),
            &MediaProbes::default(),
            &ages,
        )
        .unwrap();
        assert_eq!(order, [1, 2, 0]);
        assert_eq!(titles(&groups), ["Today", "Yesterday", "Earlier this year"]);
    }

    #[test]
    fn the_desktops_shell_rows_lead_ahead_of_the_first_group() {
        let ages = Ages::at(thursday(), 1);
        let mut bin = item("Recycle Bin", true, 0, None, "System Folder");
        bin.path = crate::place::Place::RecycleBin
            .row_path()
            .expect("a Desktop row");
        let items = [
            item("zoo.txt", false, 1, None, "File"),
            bin,
            item("apple.txt", false, 1, None, "File"),
        ];
        for asc in [true, false] {
            let (order, groups) = grouped(
                &items,
                Field::Name,
                asc,
                &Spaces::default(),
                &MediaProbes::default(),
                &ages,
            )
            .unwrap();
            assert_eq!(order[0], 1, "the Recycle Bin leads, ascending {asc}");
            assert_eq!(groups[0].1, 1, "the first group starts after it");
            assert_eq!(
                groups.len(),
                2,
                "one group per letter range, ascending {asc}"
            );
        }
    }

    #[test]
    fn drive_columns_do_not_group() {
        let items = [item("a", false, 1, None, "File")];
        let ages = Ages::at(thursday(), 1);
        assert_eq!(
            grouped(
                &items,
                Field::Free,
                true,
                &Spaces::default(),
                &MediaProbes::default(),
                &ages
            ),
            None
        );
    }
}
